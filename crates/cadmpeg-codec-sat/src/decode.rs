// SPDX-License-Identifier: Apache-2.0
//! Text and binary decode paths for bare ASM streams.

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::given_up::WithheldRecord;
use cadmpeg_asm::brep::loss::{retain_records, AsmLoss, RetainedKind};
use cadmpeg_asm::brep::transfer::{transfer_into_ir, transfer_typed};
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily, KernelHeader};
use cadmpeg_asm::{sab, sat};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth};
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::detect::{classify, header_attributes, StreamKind};
use crate::dialect::{dialect_loss, layers, RecordStreamStart, StreamEvidence, TextEvidence};
use crate::loss::SatLossCode;
use crate::registry_ids::FORMAT;

/// The part kind of a text stream's bytes from the point where reading
/// stops to the end of the source.
pub(crate) const UNREAD_PART: &str = "stream-remainder";

const GEOMETRY_NATIVE_NOTE: &str =
    "a geometry-depth decode omits the sat native record arenas; the source stream holds their records";

/// What the ASM decode materializes: at `Geometry` depth, the neutral model
/// without the native records that only the design-depth document holds.
fn purpose(ctx: &DecodeContext<'_>) -> DecodePurpose {
    if ctx.depth() == DecodeDepth::Geometry {
        DecodePurpose::Neutral
    } else {
        DecodePurpose::Model
    }
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    bytes: &[u8],
) -> Result<Decoded, CodecError> {
    match classify(bytes) {
        Some(StreamKind::Binary(header)) => decode_binary(ctx, token, bytes, &header),
        Some(StreamKind::Text) => decode_text(ctx, token, bytes),
        None => Err(CodecError::WrongFormat(
            "not an ASM stream: no binary magic and no text header lines".to_string(),
        )),
    }
}

/// The solved records of a binary stream, without the integers that its
/// extended entity base adds.
fn frame_binary(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    stream: RecordStreamStart,
    header: &BinaryHeader,
) -> Result<sab::SolvedPartition, CodecError> {
    sab::frame_solved(ctx, bytes, stream.offset(), header)
        .and_then(|solved| Ok(solved.refuse_trailing(bytes, header.width)?))
        .map_err(|failure| {
            failure.into_codec_error(ctx, |error| match header.family {
                KernelFamily::Asm => {
                    CodecError::malformed(format_args!("SAB framing failed: {error}"))
                }
                KernelFamily::Acis => {
                    CodecError::malformed(format_args!("ACIS SAB framing failed: {error}"))
                }
            })
        })
}

/// Decode one binary stream.
fn decode_binary(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    bytes: &[u8],
    header: &BinaryHeader,
) -> Result<Decoded, CodecError> {
    let Some(stream) = RecordStreamStart::find(bytes, header) else {
        return Err(unsupported_unframed(
            &StreamEvidence::Binary {
                header,
                stream: None,
            },
            format!(
                "{} binary header has no record stream",
                header.family.name()
            ),
        ));
    };
    let mut extensions = false;
    let (payload, face_children) = if ctx.container_only() {
        (None, BTreeMap::new())
    } else {
        let solved = frame_binary(ctx, bytes, stream, header)?;
        extensions = !solved.removed.is_empty();
        let brep = decode_with_header(
            ctx,
            &solved.records,
            bytes,
            Some(&header.metadata),
            "stream",
            cadmpeg_asm::asm_format!("sat"),
            purpose(ctx),
        )?;
        (Some(brep), standalone_face_children(&solved.records))
    };
    let mut attributes = BTreeMap::new();
    source_header_attributes(&header.metadata, header.family, &mut attributes);
    // Every band frames and decodes the same way. Classification states
    // whether the grammar applied is the one the framed stream declares; it
    // gates nothing. Build the admitted evidence only after framing succeeds.
    let evidence = StreamEvidence::Binary {
        header,
        stream: Some(stream),
    };
    let mut result = build_result(
        ctx,
        token,
        Sha256Digest::digest(bytes),
        payload.map(|brep| {
            (
                brep,
                Unprojected {
                    whole_stream: false,
                    face_children,
                },
            )
        }),
        (&header.metadata, attributes),
        None,
        layers(&evidence),
    )?;
    if extensions {
        result.body.losses.push(SatLossCode::SourceRecordExtensionsUnprojected.note(
            "ACIS base extension integers have no neutral projection; shared entity fields decoded; complete stream retained"));
    }
    let header_span = header
        .metadata
        .unreadable_product_fields()
        .next()
        .is_some()
        .then_some(("sat:source:header#0", 0..stream.offset()));
    let extension_span = extensions.then_some(("sat:source:record-extensions#0", 0..bytes.len()));
    if header_span.is_some() || extension_span.is_some() {
        retain_source(
            ctx,
            &mut result,
            bytes,
            header_span.into_iter().chain(extension_span),
        )?;
    }
    Ok(result)
}

fn decode_text(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    bytes: &[u8],
) -> Result<Decoded, CodecError> {
    let (text_header, branch, records, framing, unread, concatenated_streams, unread_stream_layout) =
        if ctx.container_only() {
            let (header, branch) = sat::parse_container(bytes).map_err(|failure| {
                failure.into_codec_error(ctx, |error| {
                    unsupported_unframed(
                        &StreamEvidence::Text(None),
                        format!("text container does not frame: {error}"),
                    )
                })
            })?;
            (header, branch, None, Vec::new(), None, false, false)
        } else {
            let stream = sat::parse(ctx, bytes).map_err(|failure| {
                failure.into_codec_error(ctx, |error| {
                    unsupported_unframed(
                        &StreamEvidence::Text(None),
                        format!("text stream does not frame: {error}"),
                    )
                })
            })?;
            (
                stream.header,
                stream.terminator,
                Some(stream.records),
                stream.framing,
                stream.unread,
                stream.concatenated_streams,
                stream.unread_stream_layout,
            )
        };
    let header = text_header.as_kernel_header();
    let mut attributes = BTreeMap::new();
    source_header_attributes(&header, branch, &mut attributes);
    if let sat::TextUnits::Declared(scale) = text_header.units() {
        attributes.insert("scale".to_owned(), scale.get().to_string());
    }
    // The ACIS branch carries the same save-format band as the ACIS binary
    // stream, so it takes the same admission — literally the same code path,
    // through `classify`. Neither branch gates the record decode on it.
    let evidence = StreamEvidence::Text(Some(TextEvidence {
        branch,
        header: &header,
    }));
    let (matched, kernel) = layers(&evidence);
    let mut body_wire = false;
    let mut standalone_faces = false;
    let record_list = records.as_deref().unwrap_or_default();
    for record in record_list {
        standalone_faces |= record.head() == "face" && record.ref_at(5).is_none();
        if record.head() == "wire"
            && record
                .ref_at(5)
                .and_then(|owner| usize::try_from(owner).ok())
                .and_then(|owner| record_list.get(owner))
                .is_some_and(|owner| owner.head() == "body")
        {
            body_wire = true;
        }
    }
    let mut legacy_context = false;
    if text_header.save_format_version < 700 {
        for record in records.as_deref().unwrap_or_default() {
            if !matches!(record.head(), "spline" | "intcurve") {
                continue;
            }
            legacy_context |= record.tokens.windows(2).enumerate().any(|(index, tokens)| {
                let [sab::Token::SubtypeOpen, sab::Token::Ident(name)] = tokens else {
                    return false;
                };
                if !matches!(name.as_str(), "exactcur" | "surfintcur" | "exactsur") {
                    return false;
                }
                let block = match record.tokens.get(index + 2) {
                    Some(sab::Token::Enum(0)) => record.tokens.get(index + 3),
                    block => block,
                };
                matches!(block, Some(sab::Token::Ident(name)) if matches!(name.as_str(), "nubs" | "nurbs"))
            });
        }
    }
    let face_children = standalone_face_children(record_list);
    let payload = match records {
        Some(records) => Some(decode_with_header(
            ctx,
            &records,
            bytes,
            Some(&header),
            "stream",
            cadmpeg_asm::asm_format!("sat"),
            purpose(ctx),
        )?),
        None => None,
    };
    let extensions = !ctx.container_only() && header.has_extended_records();
    // A record that holds the whole stream already keeps each part's bytes.
    let whole_stream =
        extensions || concatenated_streams || legacy_context || body_wire || standalone_faces;
    let mut result = build_result(
        ctx,
        token,
        Sha256Digest::digest(bytes),
        payload.map(|brep| {
            (
                brep,
                Unprojected {
                    whole_stream,
                    face_children,
                },
            )
        }),
        (&header, attributes),
        Some(branch),
        (matched, kernel),
    )?;
    crate::loss::text_stream_losses(
        text_header.diagnostics.iter().chain(
            framing
                .iter()
                .filter(|diagnostic| diagnostic.kind != sat::StreamDiagnosticKind::Unread),
        ),
        None,
        &mut result.body.losses,
    );
    if extensions {
        result.body.losses.push(SatLossCode::SourceRecordExtensionsUnprojected.note(
            "ACIS base extension integers and class-specific tails have no neutral projection; shared entity fields decoded; complete stream retained"));
    }
    if concatenated_streams {
        result.body.losses.push(SatLossCode::SourceConcatenatedStreamsRecovered.note(
            "independently headed SAT streams use separate entity and subtype tables; references rebased; complete source retained"));
    }
    let concatenated_span =
        concatenated_streams.then_some(("sat:source:concatenated-streams#0", 0..bytes.len()));
    let extension_span = extensions.then_some(("sat:source:record-extensions#0", 0..bytes.len()));
    if legacy_context {
        result.body.losses.push(SatLossCode::SourceRecordExtensionsUnprojected.note(
            "Legacy spline construction context has no complete native projection; solved B-spline blocks decoded; complete stream retained"));
    }
    let legacy_span = legacy_context.then_some(("sat:source:legacy-context#0", 0..bytes.len()));
    if body_wire {
        result
            .body
            .losses
            .push(SatLossCode::TopologyWireOwnerUnprojected.note(
            "Body-owned wires have no neutral ownership representation; complete stream retained",
        ));
    }
    let wire_span = body_wire.then_some(("sat:source:body-wire#0", 0..bytes.len()));
    // A dropped standalone face can own loops, trims and carriers that no
    // emitted topology reaches. Retain their complete source with the face.
    let standalone_span = (standalone_faces
        && !(extensions || concatenated_streams || legacy_context || body_wire))
        .then_some(("sat:source:standalone-faces#0", 0..bytes.len()));
    let header_span = (!text_header.diagnostics.is_empty())
        .then_some(("sat:source:header#0", text_header.source_span));
    retain_source(
        ctx,
        &mut result,
        bytes,
        header_span
            .into_iter()
            .chain(extension_span)
            .chain(legacy_span)
            .chain(wire_span)
            .chain(standalone_span)
            .chain(concatenated_span),
    )?;
    if let Some(span) = unread {
        let (cause, code) = if unread_stream_layout {
            (Cause::Undecoded, SatLossCode::SourceStreamLayoutUnprojected)
        } else {
            (Cause::Unreadable, SatLossCode::FramingRecordsUnread)
        };
        let reason = framing
            .iter()
            .find(|diagnostic| diagnostic.kind == sat::StreamDiagnosticKind::Unread)
            .map_or("the bytes are not read as records", |diagnostic| {
                diagnostic.error.reason.as_str()
            });
        let mut part = Part::at(
            FORMAT,
            UNREAD_PART,
            cadmpeg_core::decode::u64_from_index(span.start),
            &bytes[span],
            [ArenaClass::Model],
        );
        if whole_stream {
            part = part.digest_only();
        }
        let loss = ctx
            .give_up_part(
                part,
                cause,
                CodecError::malformed(format_args!("{}: {reason}", code.kind())),
            )?
            .commit(ctx, &mut result.ir, &mut result.source_fidelity)?;
        result.body.losses.push(loss);
    }
    Ok(result)
}

/// Retain recovered source extents that no framed record carries.
fn retain_source<'a>(
    ctx: &DecodeContext<'_>,
    result: &mut Decoded,
    bytes: &[u8],
    extents: impl IntoIterator<Item = (&'a str, std::ops::Range<usize>)>,
) -> Result<(), CodecError> {
    let mut retained = Vec::new();
    let mut untyped = Vec::new();
    for (id, span) in extents {
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(span.len()),
            "SAT recovered source bytes",
        )?;
        if !matches!(
            id,
            "sat:source:header#0" | "sat:source:concatenated-streams#0"
        ) {
            untyped.push(id);
        }
        retained.push(cadmpeg_ir::UnknownRecord::retained(
            cadmpeg_ir::ids::UnknownId::mint(id.to_owned()).map_err(CodecError::malformed)?,
            cadmpeg_core::decode::u64_from_index(span.start),
            bytes[span].to_vec(),
            Vec::new(),
        ));
    }
    if retained.is_empty() {
        return Ok(());
    }
    result
        .source_fidelity
        .attach_native_unknown_records(&mut result.ir, FORMAT, retained, ctx)?;
    for id in untyped {
        result
            .source_fidelity
            .mark_untyped(id, [ArenaClass::Model])?;
    }
    Ok(())
}

/// Refusal for bytes whose SAT discriminant matched but whose stream did not
/// frame. Inspection reports the same primary match.
fn unsupported_unframed(evidence: &StreamEvidence<'_>, message: impl Into<String>) -> CodecError {
    let (matched, kernel) = layers(evidence);
    let dialects = match DialectLayers::of(matched).with(kernel) {
        Ok(dialects) => dialects,
        Err(duplicate) => return duplicate.into(),
    };
    CodecError::UnsupportedDialect {
        dialects: Box::new(dialects),
        message: message.into(),
    }
}

fn build_result(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    decode_digest: Sha256Digest,
    payload: Option<(AsmBrep, Unprojected)>,
    (header, attributes): (&KernelHeader, BTreeMap<String, String>),
    text_dialect: Option<KernelFamily>,
    (matched, kernel): (DialectMatch, DialectMatch),
) -> Result<Decoded, CodecError> {
    let mut ir = CadIr::decoded(SourceMeta::classified(
        DialectLayers::of(matched).with(kernel.clone())?,
        cadmpeg_core::text::named_entries("the acis header", attributes)?,
    ));
    let mut losses = Vec::new();
    if text_dialect.is_none() {
        crate::loss::binary_header_losses(header, &mut losses);
    }
    let mut unresolved_tolerance = |name: &str, value: f64| {
        losses.push(SatLossCode::HeaderToleranceUnresolved.note(format!(
            "header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
        )));
    };
    if let Some(value) = header.linear {
        let linear_mm = value * 10.0;
        match cadmpeg_ir::scalar::PositiveLength::new(linear_mm) {
            Some(linear) => ir.tolerances.linear = linear,
            None => unresolved_tolerance("linear", value),
        }
    }
    if let Some(value) = header.angular {
        match cadmpeg_ir::scalar::PositiveAngle::new(value) {
            Some(angular) => ir.tolerances.angular = angular,
            None => unresolved_tolerance("angular", value),
        }
    }

    let Some((brep, unprojected)) = payload else {
        return Ok(Decoded {
            ir,
            body: {
                let mut body =
                    DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {});
                body.losses = losses;
                body
            },
            source_fidelity: cadmpeg_ir::SourceFidelity::new(decode_digest),
        });
    };

    let geometry_only = ctx.depth() == DecodeDepth::Geometry;
    let mut remainder = if geometry_only {
        transfer_typed(ctx, &mut ir, brep)?.1
    } else {
        transfer_into_ir(ctx, &mut ir, token, brep)?.1
    };
    let mut given_up = Vec::new();
    let mut kept = Vec::with_capacity(remainder.unknowns.len());
    for record in std::mem::take(&mut remainder.unknowns) {
        let (kind, why) = match RetainedKind::of(&record) {
            RetainedKind::Shell => (
                "shell",
                "shell has no admissible members or owner; shell omitted from region references",
            ),
            RetainedKind::Face => (
                "face",
                "standalone source face has no shell owner required by the IR; face omitted",
            ),
            RetainedKind::Vertex
            | RetainedKind::Edge
            | RetainedKind::Unnamed
            | RetainedKind::Carrier => {
                kept.push(record);
                continue;
            }
        };
        given_up.push(unprojected.give_up(ctx, &record, kind, why)?);
    }
    remainder.unknowns = kept;
    for record in &remainder.withheld {
        given_up.push(unprojected.give_up_withheld(ctx, record)?);
    }

    let geometry_transferred = !(ir.geometry.surfaces.is_empty()
        && ir.geometry.points.is_empty()
        && ir.geometry.faces.is_empty());
    losses.extend(dialect_loss(&kernel));
    if !geometry_transferred {
        let branch = text_dialect.map_or(String::new(), |dialect| {
            format!(" The stream ends with `{}`.", dialect.end_record())
        });
        losses.push(SatLossCode::GeometryFramedWithoutCarriers.note(format!(
            "the stream framed but its records decoded no surfaces, points, or faces; its \
             version or branch is outside the ASM decoders' coverage.{branch}"
        )));
    }
    losses.extend(remainder.losses().iter().filter_map(kernel_loss));
    losses.extend(unmapped_support_chart_losses(&ir));
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    coverage.record(crate::coverage::UNKNOWN_RECORDS, remainder.unknowns.len());
    coverage.record(
        crate::coverage::UNKNOWN_SURFACE_FACES,
        remainder.stats.unknown_surface_faces(),
    );
    let mut body = {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            if geometry_only {
                DecodeDepth::Geometry
            } else {
                DecodeDepth::Design
            },
            geometry_transferred,
        ));
        body.coverage = coverage;
        body.losses = losses;
        if geometry_only {
            body.notes.push(GEOMETRY_NATIVE_NOTE.to_owned());
        }
        body
    };

    let mut annotations = AnnotationBuilder::new();
    annotate(&mut annotations, &remainder.annotation_records, |stream| {
        cadmpeg_ir::stream_name!("sat:").with_suffix(stream)
    })?;
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations.build(), decode_digest);
    retain_records(
        ctx,
        &mut ir,
        &mut source_fidelity,
        FORMAT,
        remainder.unknowns,
    )?;
    for part in given_up {
        body.losses
            .push(part.commit(ctx, &mut ir, &mut source_fidelity)?);
    }
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

/// The loss that the report states for `loss`, if the format has a code for
/// it.
fn kernel_loss(loss: &AsmLoss<'_>) -> Option<LossNote> {
    let code = match loss {
        AsmLoss::RecordRetained(RetainedKind::Vertex) => SatLossCode::VertexToleranceUnresolved,
        AsmLoss::RecordRetained(RetainedKind::Edge) => SatLossCode::EdgeToleranceUnresolved,
        AsmLoss::RecordRetained(RetainedKind::Unnamed) => SatLossCode::SourceRecordNameUnresolved,
        AsmLoss::FaceBoundaryUnstated(_) => SatLossCode::TopologyFaceBoundaryUnstated,
        AsmLoss::SurfaceUndecoded { .. }
        | AsmLoss::SurfaceDelegatedToMesh { .. }
        | AsmLoss::SurfaceCacheUntyped { .. } => SatLossCode::GeometryProceduralSurfaceUntyped,
        AsmLoss::CurveUndecoded { .. } => SatLossCode::GeometryProceduralCurveUndecoded,
        AsmLoss::CurveApproximated(_) => SatLossCode::GeometryProceduralCurveApproximated,
        AsmLoss::PcurveUndecoded { .. } => SatLossCode::GeometryPcurveUndecoded,
        AsmLoss::UseCurveIntervalInvalid { .. } => SatLossCode::GeometryUseCurveIntervalInvalid,
        AsmLoss::HelixAxisAssumed { .. } => SatLossCode::GeometryHelixAxisAssumed,
        // Each shell and face is given up as a part, and the loss of a carrier
        // names the faces, edges, or coedges that rest on it.
        AsmLoss::RecordRetained(
            RetainedKind::Shell | RetainedKind::Face | RetainedKind::Carrier,
        ) => return None,
        // The solved surface of each blend and the interval of each coedge are
        // in the document. No code of this format counts unread record kinds.
        AsmLoss::SurfaceFieldsUnprojected { .. }
        | AsmLoss::BlendSupportPartial { .. }
        | AsmLoss::TolerantCoedgeExtensionUnsettled { .. }
        | AsmLoss::TolerantCoedgeExtensionTailUnread { .. }
        | AsmLoss::RecordsUnread { .. } => return None,
    };
    Some(code.note(loss.to_string()))
}

/// How a decode gives up the source records that no neutral topology holds.
struct Unprojected {
    /// Whether a retained record holds the whole stream.
    whole_stream: bool,
    /// The loops and coedges of each standalone face, by the face's offset.
    face_children: BTreeMap<u64, Vec<Identity>>,
}

impl Unprojected {
    /// Gives up `record`, a source record of `kind` that no neutral topology
    /// holds, as a part over its bytes. The record conforms to the format,
    /// and the IR has no place for it.
    fn give_up(
        &self,
        ctx: &DecodeContext<'_>,
        record: &cadmpeg_ir::unknown::UnknownRecord,
        kind: &'static str,
        why: &str,
    ) -> Result<GivenUpPart, CodecError> {
        let mut part = Part::at(
            FORMAT,
            kind,
            record.offset(),
            record.data().unwrap_or_default(),
            [ArenaClass::Model],
        )
        .dropping(
            self.face_children
                .get(&record.offset())
                .into_iter()
                .flatten()
                .cloned(),
        );
        if self.whole_stream {
            part = part.digest_only();
        }
        ctx.give_up_part(part, Cause::Undecoded, CodecError::malformed(why))
    }

    /// Gives up `record`, a topology record the shared decode read and left
    /// out, as a part over its bytes.
    fn give_up_withheld(
        &self,
        ctx: &DecodeContext<'_>,
        record: &WithheldRecord,
    ) -> Result<GivenUpPart, CodecError> {
        let mut part = record.part(FORMAT);
        if self.whole_stream {
            part = part.digest_only();
        }
        ctx.give_up_part(part, record.cause, record.error())
    }
}

/// The loops and coedges of each standalone face of `records`, by the
/// face's offset. No neutral topology holds them once the face is dropped.
fn standalone_face_children(records: &[sab::Record]) -> BTreeMap<u64, Vec<Identity>> {
    let mut children = BTreeMap::new();
    let standalone = |record: &&sab::Record| record.head() == "face" && record.ref_at(5).is_none();
    if !records.iter().any(|record| standalone(&record)) {
        return children;
    }
    let by_index = records
        .iter()
        .filter_map(|record| Some((i64::try_from(record.index).ok()?, record)))
        .collect::<HashMap<_, _>>();
    let owned = |index: i64, heads: &[&str], slot: usize, owner: i64| {
        by_index
            .get(&index)
            .copied()
            .filter(|record| heads.contains(&record.head()) && record.ref_at(slot) == Some(owner))
    };
    let id = |index| cadmpeg_asm::brep::id(cadmpeg_asm::asm_format!("sat"), index);
    for face in records.iter().filter(standalone) {
        let Ok(face_index) = i64::try_from(face.index) else {
            continue;
        };
        let mut dropped = Vec::new();
        let mut seen = HashSet::new();
        let mut next_loop = face.ref_at(4);
        while let Some(loop_index) = next_loop {
            let Some(lp) = owned(loop_index, &["loop"], 5, face_index) else {
                break;
            };
            if !seen.insert(loop_index) {
                break;
            }
            dropped.push(id(loop_index));
            let mut next_coedge = lp.ref_at(4);
            while let Some(coedge_index) = next_coedge {
                let Some(coedge) = owned(coedge_index, &["coedge", "tcoedge"], 8, loop_index)
                else {
                    break;
                };
                if !seen.insert(coedge_index) {
                    break;
                }
                dropped.push(id(coedge_index));
                next_coedge = coedge.ref_at(3);
            }
            next_loop = lp.ref_at(3);
        }
        children.insert(cadmpeg_core::decode::u64_from_index(face.offset), dropped);
    }
    children
}

fn unmapped_support_chart_losses(ir: &CadIr) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for curve in &ir.geometry.procedural_curves {
        for side in curve.unmapped_support_sides() {
            losses.push(SatLossCode::GeometrySupportChartUnresolved.note(format!(
                "Curve {} support side {side} retains its native pcurve without a neutral surface chart",
                curve.id
            )));
        }
    }
    losses
}

/// The kernel header facts a decoded document keeps; the declared entity
/// count is a count of source records.
fn source_header_attributes(
    header: &KernelHeader,
    family: KernelFamily,
    attributes: &mut BTreeMap<String, String>,
) {
    header_attributes(header, family, attributes);
    attributes.remove("kernel_entity_count");
}

#[cfg(test)]
mod tests;
