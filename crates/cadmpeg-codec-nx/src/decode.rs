// SPDX-License-Identifier: Apache-2.0
//! Build IR and diagnostics from an NX native container.
//!
//! [`scan`] parses the container and inflates its embedded streams. [`decode`]
//! converts supported analytic and NURBS carriers to millimetres, resolves
//! supported topology, preserves each Parasolid stream as an unknown record, and
//! returns a decode body describing incomplete transfer; the sealed wrapper stamps
//! the classification onto the report. Partition and deltas streams are both
//! decoded; callers must use the report to account for unresolved active-face
//! selection and other loss.

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::cell::RefCell;
use std::collections::BTreeSet;

use crate::container::{self, Container, EntryContent};
use crate::loss::NxLossCode;
use crate::native::operation::History;
use crate::native::TypedNative;
use crate::parasolid::{self, Stream, StreamKind};

mod build;
pub(crate) mod design_v11;
pub(crate) mod emit;
pub(crate) mod ids;
pub(crate) mod jpeg;
pub(crate) mod procedural_owners;
pub(crate) mod report;
mod selection;
mod xt_host;

use build::try_decode_geometry;
use cadmpeg_parasolid::xt::project::retain_live_annotations;
use emit::{source_meta, unknown_stream};

/// Parsed container data shared by inspection and entity decoding.
pub(crate) struct Scan<'a> {
    /// Parsed SPLMSSTR container.
    pub(crate) container: Container<'a>,
    /// Located and inflated Parasolid or preview streams.
    pub(crate) streams: Vec<Stream>,
    /// Records kept without decoding, with the arena classes their bytes can
    /// hold, noted where each is retained.
    pub(crate) untyped: RefCell<Vec<(UnknownId, BTreeSet<ArenaClass>)>>,
}

impl Scan<'_> {
    /// Notes that the record `id` is retained without decoding.
    pub(crate) fn note_untyped(
        &self,
        id: &UnknownId,
        classes: impl IntoIterator<Item = ArenaClass>,
    ) {
        self.untyped
            .borrow_mut()
            .push((id.clone(), classes.into_iter().collect()));
    }

    /// Count streams with the requested classification.
    pub(super) fn count(&self, kind: StreamKind) -> usize {
        self.streams.iter().filter(|s| s.kind() == kind).count()
    }

    /// Return whether the file contains an inline Parasolid stream.
    ///
    /// NX assemblies may contain only references to external child parts.
    pub(super) fn has_parasolid(&self) -> bool {
        self.streams.iter().any(|s| s.kind().is_parasolid())
    }
}

/// Parse the SPLMSSTR container and inflate streams in its canonical part entry.
pub(crate) fn scan<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Scan<'a>, CodecError> {
    let (container, streams) = if container::looks_like_nx(root.window()) {
        let container = container::scan_bytes(root.window())?;
        let streams = parasolid::extract_streams(ctx, root, &container)?;
        (container, streams)
    } else {
        let (container, part) = container::scan_legacy(ctx, root)?;
        let streams = parasolid::extract_legacy_streams(ctx, part)?;
        (container, streams)
    };
    Ok(Scan {
        container,
        streams,
        untyped: RefCell::default(),
    })
}

/// Decode an NX `.prt` into IR and a loss report.
///
/// When [`DecodeContext::container_only`] is set, the returned IR contains source
/// metadata and preserved streams but no typed entities. Otherwise the decoder
/// emits supported geometry and resolvable topology. A valid container can
/// decode successfully with no geometry, including an assembly whose geometry
/// resides in external child parts.
pub(crate) fn decode<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
) -> Result<Decoded, CodecError> {
    let decode_digest = Sha256Digest::digest(root.window());
    let scan = scan(ctx, root)?;
    let mut decoded = decode_scan(ctx, token, &scan, decode_digest)?;
    give_up_bounded_om_entries(ctx, &scan, &mut decoded)?;
    // A record an attachment rolled back is not retained, and its note goes
    // with it.
    for (id, classes) in scan.untyped.take() {
        if decoded
            .source_fidelity
            .retained_record(id.as_str())
            .is_some()
        {
            decoded.source_fidelity.mark_untyped(id.as_str(), classes)?;
        }
    }
    Ok(decoded)
}

fn decode_scan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &Scan<'_>,
    decode_digest: Sha256Digest,
) -> Result<Decoded, CodecError> {
    let (classification, notes) = crate::scan_notes::summarize(scan)?;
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
        let mut decoded = decoded(
            ctx,
            token,
            decode_digest,
            Read {
                ir,
                body,
                annotations,
                unknowns,
                history,
            },
            &mut admitted_entities,
        )?;
        commit_given_up(ctx, &mut decoded, given_up)?;
        return Ok(decoded);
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
            let mut decoded = decoded(
                ctx,
                token,
                decode_digest,
                Read {
                    ir,
                    body,
                    annotations,
                    unknowns,
                    history,
                },
                &mut admitted_entities,
            )?;
            commit_given_up(ctx, &mut decoded, given_up)?;
            return Ok(decoded);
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
    let mut decoded = decoded(
        ctx,
        token,
        decode_digest,
        Read {
            ir,
            body,
            annotations,
            unknowns,
            history,
        },
        &mut admitted_entities,
    )?;
    commit_given_up(ctx, &mut decoded, given_up)?;
    Ok(decoded)
}

/// What the decoder reads of a file before it states the design.
struct Read {
    ir: CadIr,
    body: DecodeBody,
    annotations: cadmpeg_ir::Annotations,
    unknowns: Vec<UnknownRecord>,
    history: History,
}

fn decoded(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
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
    } = read;
    let mut annotations = if ctx.depth() >= DecodeDepth::Geometry {
        let (definition, minted) = design_v11::root_definition(&mut ir)?;
        let mut builder = AnnotationBuilder::resume(annotations);
        if ctx.depth() >= DecodeDepth::Design {
            design_v11::project(ctx, token, &mut ir, &definition, &history, &mut body.losses)?;
            design_v11::exactness(&ir, &history, &mut builder)?;
            design_v11::states::charge(ctx, token, &ir, &mut body.losses)?;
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
        cadmpeg_ir::products::ExternalDocument::default(),
    )? {
        let root = root.id.clone();
        ir.display_unresolved_meshes(&root);
    }
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations, decode_digest);
    source_fidelity.attach_native_unknown_records(&mut ir, "nx", unknowns, ctx)?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

/// Commits each given-up part once: a record that two refusals name is one
/// part.
fn commit_given_up(
    ctx: &DecodeContext<'_>,
    decoded: &mut Decoded,
    given_up: Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let mut committed = BTreeSet::new();
    for part in given_up {
        if committed.insert(part.id().clone()) {
            let loss = part.commit(ctx, &mut decoded.ir, &mut decoded.source_fidelity)?;
            decoded.body.losses.push(loss);
        }
    }
    Ok(())
}

/// Gives up each container entry whose indexed object-model section search
/// reached its work bound as an `om-entry` part.
fn give_up_bounded_om_entries(
    ctx: &DecodeContext<'_>,
    scan: &Scan<'_>,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    for entry in scan.container.bounded_indexed_om_entries() {
        let why = format!(
            "The indexed object-model section search in {} reached its work bound of {}; \
             its remaining sections were skipped.",
            entry.name,
            crate::om::MAX_INDEXED_SECTION_REGISTRY_WORK,
        );
        let payload = entry.file_span().and_then(|(offset, length)| {
            let start = usize::try_from(offset).ok()?;
            let end = start.checked_add(usize::try_from(length).ok()?)?;
            Some((offset, scan.container.data.get(start..end)?))
        });
        let Some((offset, bytes)) = payload else {
            decoded
                .body
                .losses
                .push(NxLossCode::SourceScanBounded.note(why));
            continue;
        };
        let part = Part::at(
            "nx",
            "om-entry",
            offset,
            bytes,
            [ArenaClass::Model, ArenaClass::Design],
        )
        .named(entry.name.clone())
        .in_stream(cadmpeg_ir::stream_name!("nx:container"));
        let part = ctx.give_up_part(
            within_retained_ceiling(ctx, part, bytes.len()),
            Cause::Undecoded,
            CodecError::NotImplemented(why),
        )?;
        let loss = part.commit(ctx, &mut decoded.ir, &mut decoded.source_fidelity)?;
        decoded.body.losses.push(loss);
    }
    Ok(())
}

/// `part`, whose bytes are `length` long, whole where the session's
/// retained-byte ceiling leaves room for them, and as their length and digest
/// otherwise.
pub(crate) fn within_retained_ceiling<'a>(
    ctx: &DecodeContext<'_>,
    part: Part<'a>,
    length: usize,
) -> Part<'a> {
    let length = cadmpeg_core::decode::u64_from_index(length);
    let available = ctx.retained_bytes_available();
    if length <= available {
        return part;
    }
    part.digest_only().costing(format!(
        "the session's retained-byte ceiling, with the caller's max_retained_bytes of {}, \
         leaves {available} bytes for its {length} bytes, so the part keeps their length and \
         digest",
        ctx.policy().limits.max_retained_bytes
    ))
}

fn report_untransferred_streams(scan: &Scan, body: &mut DecodeBody, typed_native: TypedNative) {
    let (control_count, classified_control_count) = offset_store_control_counts(&scan.container);
    if classified_control_count != control_count {
        body.losses.push(NxLossCode::OffsetStoreControlUntyped.note(format!(
                "{} of {control_count} bounded offset-store control block(s) have no admitted complete grammar.",
                control_count - classified_control_count
            )));
    }
    for entry in &scan.container.entries {
        let content = entry.content();
        if content.retains_opaque_payload_at(typed_native == TypedNative::ContainerOnly)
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

pub(super) fn offset_store_control_counts(container: &Container) -> (usize, usize) {
    let mut total = 0;
    let mut classified = 0;
    for (_, section) in container.indexed_om_sections() {
        let Some((control, _, records)) = section.as_offset_only() else {
            continue;
        };
        total += 1;
        if crate::om::offset_store_control_form(
            control.bytes,
            records.first().map(|record| record.bytes),
        )
        .is_some()
        {
            classified += 1;
        }
    }
    (total, classified)
}

/// The document of a decode that has no geometry, with the records and parts
/// that its native model leaves out.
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
            scan.note_untyped(unknown.id(), [ArenaClass::Model]);
            unknowns.push(unknown);
        }
    }
    if ctx.container_only() {
        crate::native::attach_container_layer(
            ctx,
            &mut ir,
            scan,
            &mut annotations,
            &mut unknowns,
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

/// Each Parasolid stream of a metadata decode as its given-up parts name it.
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

fn build_container_body(
    scan: &Scan,
    dialect_losses: Vec<LossNote>,
    notes: Vec<String>,
) -> cadmpeg_ir::codec::DecodeBody {
    let assembly = scan.container.has_external_references() && !scan.has_parasolid();

    let loss = if assembly {
        NxLossCode::AssemblyComponentsExternal.note(
            "No inline Parasolid geometry: this is an assembly .prt. Component geometry \
             lives in external child .prt files named in EXTREFSTREAM.",
        )
    } else {
        NxLossCode::GeometryNotTransferred.note(
            "No B-rep geometry was transferred: no gate-passing analytic carrier was found \
                      in the embedded Parasolid streams (they may hold only B-spline/procedural \
                      geometry this codec does not yet type). The streams are preserved verbatim as \
                      unknown passthrough records.",
        )
    };

    let mut body = {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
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
