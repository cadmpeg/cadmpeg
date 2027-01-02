// SPDX-License-Identifier: Apache-2.0
//! Build IR and diagnostics from an NX native container.
//!
//! [`crate::scan::scan`] parses the container and inflates its embedded
//! streams. [`decode`] converts supported analytic and NURBS carriers to
//! millimetres, resolves supported topology, preserves each Parasolid stream as
//! an unknown record, and returns a decode body describing incomplete transfer;
//! the sealed wrapper stamps the classification onto the report. Partition and
//! deltas streams are both decoded; callers must use the report to account for
//! unresolved active-face selection and other loss.

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::{self, ContainerLayout, EntryContent};
use crate::loss::NxLossCode;
use crate::native::operation::History;
use crate::native::TypedNative;
use crate::parasolid;
use crate::scan::{scan, BodylessContent, Scan};

mod build;
mod current_bodies;
pub(crate) mod design_v11;
pub(crate) mod emit;
mod materials;
mod part_info;
pub(crate) mod report;
mod selection;
mod xt_host;

use build::try_decode_geometry;
use cadmpeg_parasolid::xt::project::retain_live_annotations;
use emit::{source_meta, unknown_stream};

pub(crate) fn decode<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
) -> Result<Decoded, CodecError> {
    let decode_digest = Sha256Digest::digest(root.window());
    let scan = scan(ctx, root)?;
    let mut decoded = decode_scan(ctx, token, &scan, decode_digest)?;
    match &scan.container.layout {
        ContainerLayout::LegacyCfb { deviations, .. } if !deviations.is_empty() => {
            give_up_damaged_streams(ctx, root, &mut decoded)?;
        }
        _ => decoded
            .body
            .losses
            .extend(scan.container.deviation_losses()),
    }
    decoded.body.losses.extend(scan.losses.iter().cloned());
    give_up_bounded_om_entries(ctx, &scan, &mut decoded)?;
    Ok(decoded)
}

/// Gives up each stream of a legacy compound file whose sector chain does not
/// read. The give-up states the deviation of its chain.
fn give_up_damaged_streams(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    let mut ledger = StreamLedger::default();
    ledger.inventory_damaged(&snapshot, "nx", &cadmpeg_ir::stream_name!("nx:"))?;
    decoded.body.losses.extend(
        snapshot
            .deviation_notes(|id| ledger.failure(id).is_some())
            .map(|note| NxLossCode::ContainerNoncanonical.note(note)),
    );
    GivenUpPart::commit_all(
        ledger.give_ups(ctx, false)?,
        ctx,
        &mut decoded.ir,
        &mut decoded.source_fidelity,
        &mut decoded.body.losses,
    )
}

fn decode_scan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &Scan<'_>,
    decode_digest: Sha256Digest,
) -> Result<Decoded, CodecError> {
    let (classification, notes) = crate::scan_notes::summarize(scan, bodyless_content(scan))?;
    let (dialects, dialect_losses) = classification.into_report_parts();

    let mut admitted_entities = 0_u64;
    if ctx.container_only() {
        let MetadataIr {
            ir,
            annotations,
            unknowns,
            losses: native_losses,
            history,
            given_up,
        } = build_metadata_ir(ctx, token, scan, &dialects)?;
        let mut body = build_container_body(scan, dialect_losses, notes);
        body.transfer = cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {};
        body.losses.extend(native_losses);
        report_untransferred_streams(scan, &mut body, TypedNative::ContainerOnly);
        return decoded(
            ctx,
            token,
            &scan.container,
            decode_digest,
            Read {
                ir,
                body,
                annotations,
                unknowns,
                history,
                given_up,
            },
            &mut admitted_entities,
        );
    }

    let refused = match try_decode_geometry(
        ctx,
        token,
        scan,
        &dialects,
        &dialect_losses,
        &notes,
        &mut admitted_entities,
    )? {
        Ok((ir, body, annotations, unknowns, history, given_up)) => {
            return decoded(
                ctx,
                token,
                &scan.container,
                decode_digest,
                Read {
                    ir,
                    body,
                    annotations,
                    unknowns,
                    history,
                    given_up,
                },
                &mut admitted_entities,
            );
        }
        Err(refused) => refused,
    };

    let MetadataIr {
        ir,
        annotations,
        unknowns,
        losses: native_losses,
        history,
        mut given_up,
    } = build_metadata_ir(ctx, token, scan, &dialects)?;
    let mut body = build_container_body(scan, dialect_losses, notes);
    body.losses.extend(native_losses);
    given_up.extend(refused.given_up);
    report_untransferred_streams(scan, &mut body, TypedNative::Available);
    decoded(
        ctx,
        token,
        &scan.container,
        decode_digest,
        Read {
            ir,
            body,
            annotations,
            unknowns,
            history,
            given_up,
        },
        &mut admitted_entities,
    )
}

struct Read {
    ir: CadIr,
    body: DecodeBody,
    annotations: cadmpeg_ir::Annotations,
    unknowns: Vec<UnknownRecord>,
    history: History,
    given_up: Vec<GivenUpPart>,
}

fn decoded(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    container: &container::Container<'_>,
    decode_digest: Sha256Digest,
    read: Read,
    admitted_entities: &mut u64,
) -> Result<Decoded, CodecError> {
    let Read {
        mut ir,
        mut body,
        annotations,
        unknowns,
        history,
        given_up,
    } = read;
    let mut annotations = if ctx.depth() >= DecodeDepth::Geometry {
        let (definition, minted) = design_v11::root_definition(ctx, &mut ir)?;
        *admitted_entities += u64::from(minted);
        part_info::attach(ctx, &mut ir, &definition, container, &mut body.losses)?;
        let mut builder = AnnotationBuilder::resume(annotations);
        if ctx.depth() >= DecodeDepth::Design {
            design_v11::project(ctx, token, &mut ir, &definition, &history, &mut body.losses)?;
            design_v11::exactness(&ir, &history, &mut builder)?;
            design_v11::states::charge(ctx, token, &ir, &history, &mut body.losses)?;
        }
        if minted {
            builder.exactness(definition, Exactness::Derived);
        }
        builder.build()
    } else {
        annotations
    };
    retain_live_annotations(&ir, &unknowns, &mut annotations);
    ctx.admit_entities(
        cadmpeg_core::decode::u64_from_index(ir.entity_count()),
        admitted_entities,
        "admit NX entities",
    )?;
    if let Some(root) = ir.state_root_definition(
        ctx,
        cadmpeg_ir::ids::ProductDefinitionId::mint(design_v11::PART_ROOT)
            .map_err(CodecError::malformed)?,
        cadmpeg_ir::ExternalDocument::default(),
    )? {
        let root = root.id.clone();
        ir.display_unresolved_meshes(&root);
    }
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations, decode_digest);
    source_fidelity.attach_native_unknown_records(&mut ir, "nx", unknowns, ctx)?;
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn give_up_bounded_om_entries(
    ctx: &DecodeContext<'_>,
    scan: &Scan<'_>,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    for entry in scan.container.bounded_indexed_om_entries() {
        let why = container::indexed_om_search_bound_reason(&entry.name);
        let Some((offset, bytes)) = entry.payload_in(&scan.container.data) else {
            decoded
                .body
                .losses
                .push(NxLossCode::SourceScanBounded.note(why));
            continue;
        };
        let end = crate::om::checked_relocate(offset, bytes.len())
            .ok_or_else(|| CodecError::malformed("NX bounded OM entry span overflows"))?;
        let part = Part::at(
            "nx",
            "om-entry",
            offset,
            bytes,
            [ArenaClass::Model, ArenaClass::Design],
        )
        .named(entry.name.clone())
        .in_stream(cadmpeg_ir::stream_name!("nx:container"));
        let part =
            if container::is_span_retained(&decoded.source_fidelity, "nx:container", offset, end) {
                part.digest_only()
            } else {
                container::within_retained_ceiling(ctx, part, bytes.len())
            };
        let part = ctx.give_up_part(part, Cause::Undecoded, CodecError::NotImplemented(why))?;
        let loss = part.commit(ctx, &mut decoded.ir, &mut decoded.source_fidelity)?;
        decoded.body.losses.push(loss);
    }
    Ok(())
}

fn report_untransferred_streams(scan: &Scan, body: &mut DecodeBody, typed_native: TypedNative) {
    let (control_count, classified_control_count) =
        crate::scan_notes::offset_store_control_counts(&scan.container);
    if classified_control_count != control_count {
        body.losses.push(NxLossCode::OffsetStoreControlUntyped.note(format!(
                "{} of {control_count} bounded offset-store control block(s) have no admitted complete grammar.",
                control_count - classified_control_count
            )));
    }
    for entry in &scan.container.entries {
        let content = entry.content();
        if content.retains_opaque_payload_at(typed_native == TypedNative::ContainerOnly)
            && entry.payload_in(&scan.container.data).is_some()
            && !(typed_native == TypedNative::Available
                && content == EntryContent::SaveToggleInfo
                && crate::native::toggle::has_complete_saved_toggle_stream(&scan.container))
        {
            body.losses.push(NxLossCode::ContainerStreamOpaque.note(format!(
                    "Named container stream {} is classified as {} and retained byte-exact; its field semantics are not completely typed.",
                    entry.name,
                    content.label()
                )));
        }
    }
    for (index, stream) in scan.streams.iter().enumerate() {
        if stream.inflated.is_empty() {
            continue;
        }
        if !stream.kind().is_parasolid() {
            body.losses
                .push(NxLossCode::NonParasolidStreamOmitted.note(format!(
                    "Non-Parasolid {} stream #{index} was classified but not transferred.",
                    stream.kind().label()
                )));
        }
    }
}

struct MetadataIr {
    ir: CadIr,
    annotations: cadmpeg_ir::Annotations,
    unknowns: Vec<UnknownRecord>,
    losses: Vec<LossNote>,
    history: History,
    given_up: Vec<GivenUpPart>,
}

fn build_metadata_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &Scan,
    dialects: &DialectLayers,
) -> Result<MetadataIr, CodecError> {
    let mut given_up = Vec::new();
    let mut history = History::default();
    let mut unknowns = Vec::new();
    let mut ir = CadIr::decoded(source_meta(scan, dialects, None)?);
    ir.tolerances = cadmpeg_parasolid::precision::part_tolerances([]);
    let mut annotations = AnnotationBuilder::new();
    let mut losses = Vec::new();
    let source_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    for (si, stream) in scan.streams.iter().enumerate() {
        if stream.kind().is_parasolid() {
            let unknown = unknown_stream(ctx, si, stream)?;
            annotations.note(
                unknown.id(),
                &source_stream,
                cadmpeg_core::decode::u64_from_index(stream.file_offset),
                Some(stream.kind().label()),
            );
            annotations.exactness(unknown.id(), Exactness::Derived);
            unknowns.push(unknown.with_untyped([ArenaClass::Model]));
        }
    }
    if ctx.container_only() {
        crate::native::attach_container_layer(
            ctx,
            &mut ir,
            scan,
            &mut annotations,
            &mut unknowns,
            &mut losses,
            TypedNative::ContainerOnly,
        )?;
    } else {
        let xt_streams = parasolid::xt_streams(&scan.streams);
        let mut parsed = cadmpeg_parasolid::xt::graph::ParsedStreams::parse(
            &xt_streams,
            &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
        )?;
        losses.extend(parsed.primary_facts().iter().map(crate::loss::xt_loss));
        let part_streams = metadata_part_streams(&xt_streams)?;
        let mut stream_parts = cadmpeg_parasolid::xt::give_up::PendingParts::new("nx");
        cadmpeg_parasolid::xt::give_up::give_up_unread(
            &parsed,
            &xt_streams,
            &part_streams,
            &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
            &mut stream_parts,
        )?;
        losses.extend(stream_parts.give_up(
            ctx,
            |si| xt_streams.get(si).map(|stream| stream.bytes),
            crate::loss::xt_loss,
            |_| false,
            &mut given_up,
        )?);
        let model = crate::native::model::NativeModel::extract(
            ctx,
            &scan.container,
            &scan.streams,
            &mut parsed,
            None,
        )?;
        let (attached, refused) = crate::native::attach_annotations(
            ctx,
            token,
            &mut ir,
            (&model, scan),
            &mut annotations,
            &mut unknowns,
            &mut losses,
        )?;
        history = attached;
        given_up.extend(refused);
        if let Some(found) = materials::part_materials(&scan.container, &scan.streams)? {
            materials::attach_materials(ctx, &mut ir, &mut annotations, &found, &mut losses)?;
        }
    }
    Ok(MetadataIr {
        ir,
        annotations: annotations.build(),
        unknowns,
        losses,
        history,
        given_up,
    })
}

fn metadata_part_streams(
    streams: &[cadmpeg_parasolid::xt::XtStream<'_>],
) -> Result<Vec<cadmpeg_parasolid::xt::give_up::PartStream>, CodecError> {
    use cadmpeg_parasolid::xt::identity::{XtIdentityKind, XtScopeRole};
    let identity = xt_host::NX_PROFILES.identity;
    let container = identity.scope(XtScopeRole::Container)?;
    streams
        .iter()
        .enumerate()
        .filter(|(_, stream)| stream.kind != cadmpeg_parasolid::xt::XtKind::Preview)
        .map(|(index, stream)| {
            let name = identity
                .stream_handle(index, stream.kind.label())?
                .name()
                .clone();
            Ok(cadmpeg_parasolid::xt::give_up::PartStream {
                index,
                ordinal: index,
                name: name.clone(),
                part_name: name,
                holder: container
                    .id_from_display_kind(identity.kind(XtIdentityKind::RetainedStream), index)?,
            })
        })
        .collect()
}

/// What a file without an inline Parasolid stream holds, or `None` for a file
/// that has such a stream. External references that cannot be read count as
/// those of an assembly.
pub(crate) fn bodyless_content(scan: &Scan<'_>) -> Option<BodylessContent> {
    if scan.has_parasolid() {
        return None;
    }
    let container = &scan.container;
    Some(if !container.has_external_references() {
        BodylessContent::Unstated
    } else if container.names_another_part() != Some(false) {
        BodylessContent::Assembly
    } else if selection::part_states_no_body(container) {
        BodylessContent::Part
    } else {
        BodylessContent::Unstated
    })
}

fn build_container_body(
    scan: &Scan,
    dialect_losses: Vec<LossNote>,
    notes: Vec<String>,
) -> cadmpeg_ir::codec::DecodeBody {
    let content = bodyless_content(scan);
    let loss = match content {
        Some(BodylessContent::Assembly) => NxLossCode::AssemblyComponentsExternal.note(
            "No inline Parasolid geometry: this is an assembly .prt. Component geometry \
             lives in external child .prt files named in EXTREFSTREAM.",
        ),
        Some(BodylessContent::Part) => NxLossCode::PartBodyless.note(
            "The part has no body: its segment index has no body segment, its model section has \
             no body record, and its external references name no other part.",
        ),
        Some(BodylessContent::Unstated) | None => NxLossCode::GeometryNotTransferred.note(
            "No B-rep geometry was transferred: no gate-passing analytic carrier was found \
                      in the embedded Parasolid streams (they may hold only B-spline/procedural \
                      geometry this codec does not yet type). The streams are preserved verbatim as \
                      unknown passthrough records.",
        ),
    };

    let mut body = {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            content == Some(BodylessContent::Part),
        ));
        body.notes = notes;
        body
    };
    body.losses.push(loss);
    body.losses.extend(dialect_losses);
    body
}

#[cfg(test)]
mod tests;
