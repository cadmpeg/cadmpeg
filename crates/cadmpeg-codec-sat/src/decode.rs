// SPDX-License-Identifier: Apache-2.0
//! Text and binary decode paths for bare ASM streams.

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::loss::{retain_records, settle_losses, AsmLoss, RetainedKind};
use cadmpeg_asm::brep::transfer::{transfer_into_ir, transfer_typed};
use cadmpeg_asm::brep::{decode_with_header_workers, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily, KernelHeader};
use cadmpeg_asm::{sab, sat};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth};
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::SourceMeta;
use std::collections::BTreeMap;

use crate::detect::{classify, header_attributes, StreamKind};
use crate::dialect::{dialect_loss, layers, RecordStreamStart, StreamEvidence, TextEvidence};
use crate::loss::SatLossCode;
use crate::registry_ids::FORMAT;

pub(crate) const UNREAD_PART: &str = "stream-remainder";

const HEADER: &str = "header";
const RECORD_EXTENSIONS: &str = "record-extensions";
const CONCATENATED_STREAMS: &str = "concatenated-streams";
const STREAM_RECORDS: &str = "stream-records";

const GEOMETRY_NATIVE_NOTE: &str =
    "a geometry-depth decode omits the sat native record arenas; the source stream holds their records";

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
    let mut extensions = None;
    let mut unread_tail = None;
    let mut unmarked_end = false;
    let mut body_failure: Option<(usize, CodecError)> = None;
    let payload = if ctx.container_only() {
        None
    } else {
        match ctx.run_part(|| {
            let solved = frame_binary(ctx, bytes, stream, header)?;
            let ext = solved.removed.loss_text();
            let unmarked = solved.end == sab::PartitionEnd::Unmarked;
            let tail = solved.unread_tail_loss();
            let brep = decode_with_header_workers(
                ctx,
                &solved.records,
                bytes,
                Some(&header.metadata),
                "stream",
                cadmpeg_asm::asm_format!("sat"),
                (purpose(ctx), cadmpeg_core::parallelism::parallelism()),
            )?;
            Ok((brep, ext, unmarked, tail))
        })? {
            Ok((brep, ext, unmarked, tail)) => {
                extensions = ext;
                unmarked_end = unmarked;
                unread_tail = tail;
                Some(brep)
            }
            Err(error) => {
                body_failure = Some((stream.offset(), error));
                None
            }
        }
    };
    let mut attributes = BTreeMap::new();
    source_header_attributes(&header.metadata, header.family, &mut attributes);
    let evidence = StreamEvidence::Binary {
        header,
        stream: Some(stream),
    };
    let mut result = build_result(
        ctx,
        token,
        Sha256Digest::digest(bytes),
        (payload.map(|brep| (brep, false)), body_failure.is_some()),
        (&header.metadata, attributes),
        None,
        layers(&evidence),
    )?;
    let body_failed = body_failure.is_some();
    if let Some((offset, error)) = body_failure {
        let mut part = Part::at(
            FORMAT,
            STREAM_RECORDS,
            cadmpeg_core::decode::u64_from_index(offset),
            bytes.get(offset..).unwrap_or(&[]),
            [ArenaClass::Model],
        );
        part = part.digest_only();
        let cause = Cause::Unreadable.of(&error);
        let loss = ctx.give_up_part(part, cause, error)?.commit(
            ctx,
            &mut result.ir,
            &mut result.source_fidelity,
        )?;
        result.body.losses.push(loss);
    }
    let whole = if extensions.is_some() {
        Some(RECORD_EXTENSIONS)
    } else if unread_tail.is_some() {
        Some(UNREAD_PART)
    } else {
        body_failed.then_some(STREAM_RECORDS)
    };
    if let Some(text) = extensions {
        result.body.losses.push(
            SatLossCode::SourceRecordExtensionsUnprojected
                .note(format!("{text}; complete stream retained")),
        );
    }
    if let Some(text) = unread_tail {
        let code = if unmarked_end {
            SatLossCode::FramingTerminatorMissing
        } else {
            SatLossCode::FramingRecordsUnread
        };
        let retained_clause = if whole.is_some() {
            "complete stream retained"
        } else {
            "independent records retained"
        };
        result
            .body
            .losses
            .push(code.note(format!("{text}; {retained_clause}")));
    }
    let header_span = header
        .metadata
        .unreadable_product_fields()
        .next()
        .map(|_| 0..stream.offset());
    retain_source(ctx, &mut result, bytes, whole, header_span)?;
    Ok(result)
}

fn decode_text(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    bytes: &[u8],
) -> Result<Decoded, CodecError> {
    let mut body_failure: Option<(usize, CodecError)> = None;
    let (
        text_header,
        branch,
        records,
        framing,
        unread,
        concatenated_streams,
        unread_stream_layout,
        legacy_context,
        removed_extensions,
    ) = if ctx.container_only() {
        let (header, branch) = sat::parse_container(bytes).map_err(|failure| {
            failure.into_codec_error(ctx, |error| {
                unsupported_unframed(
                    &StreamEvidence::Text(None),
                    format!("text container does not frame: {error}"),
                )
            })
        })?;
        (
            header,
            branch,
            None,
            Vec::new(),
            None,
            false,
            false,
            false,
            None,
        )
    } else {
        match ctx.run_part(|| {
            sat::parse(ctx, bytes).map_err(|failure| {
                failure.into_codec_error(ctx, |error| {
                    unsupported_unframed(
                        &StreamEvidence::Text(None),
                        format!("text stream does not frame: {error}"),
                    )
                })
            })
        })? {
            Ok(stream) => (
                stream.header,
                stream.terminator,
                Some(stream.records),
                stream.framing,
                stream.unread,
                stream.concatenated_streams,
                stream.unread_stream_layout,
                stream.legacy_cache_tail_records > 0,
                stream.removed.loss_text(),
            ),
            Err(error @ CodecError::ResourceLimit(_)) => {
                let (header, branch) = sat::parse_container(bytes).map_err(|failure| {
                    failure.into_codec_error(ctx, |err| {
                        unsupported_unframed(
                            &StreamEvidence::Text(None),
                            format!("text container does not frame: {err}"),
                        )
                    })
                })?;
                body_failure = Some((0, error));
                (
                    header,
                    branch,
                    None,
                    Vec::new(),
                    None,
                    false,
                    false,
                    false,
                    None,
                )
            }
            Err(error) => return Err(error),
        }
    };
    let header = text_header.as_kernel_header();
    let mut attributes = BTreeMap::new();
    source_header_attributes(&header, branch, &mut attributes);
    if let sat::TextUnits::Declared(scale) = text_header.units() {
        attributes.insert("scale".to_owned(), scale.get().to_string());
    }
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
    let payload = match records {
        Some(records) => match ctx.run_part(|| {
            decode_with_header_workers(
                ctx,
                &records,
                bytes,
                Some(&header),
                "stream",
                cadmpeg_asm::asm_format!("sat"),
                (purpose(ctx), cadmpeg_core::parallelism::parallelism()),
            )
        })? {
            Ok(brep) => Some(brep),
            Err(error) => {
                body_failure = Some((0, error));
                None
            }
        },
        None => None,
    };
    let extensions = !ctx.container_only() && header.has_extended_records();
    let whole = [
        (extensions, RECORD_EXTENSIONS),
        (legacy_context, "legacy-context"),
        (body_wire, "body-wire"),
        (standalone_faces, "standalone-faces"),
        (concatenated_streams, CONCATENATED_STREAMS),
        (body_failure.is_some(), STREAM_RECORDS),
    ]
    .into_iter()
    .find_map(|(holds, reason)| holds.then_some(reason));
    let mut result = build_result(
        ctx,
        token,
        Sha256Digest::digest(bytes),
        (
            payload.map(|brep| (brep, whole.is_some())),
            body_failure.is_some(),
        ),
        (&header, attributes),
        Some(branch),
        (matched, kernel),
    )?;
    if let Some((offset, error)) = body_failure {
        let part = Part::at(
            FORMAT,
            STREAM_RECORDS,
            cadmpeg_core::decode::u64_from_index(offset),
            bytes.get(offset..).unwrap_or(&[]),
            [ArenaClass::Model],
        )
        .digest_only();
        let cause = Cause::Unreadable.of(&error);
        let loss = ctx.give_up_part(part, cause, error)?.commit(
            ctx,
            &mut result.ir,
            &mut result.source_fidelity,
        )?;
        result.body.losses.push(loss);
    }
    crate::loss::text_stream_losses(
        text_header.diagnostics.iter().chain(
            framing
                .iter()
                .filter(|diagnostic| diagnostic.kind != sat::StreamDiagnosticKind::Unread),
        ),
        None,
        &mut result.body.losses,
    );
    if let Some(text) = removed_extensions {
        result.body.losses.push(
            SatLossCode::SourceRecordExtensionsUnprojected
                .note(format!("{text}; complete stream retained")),
        );
    } else if extensions {
        result.body.losses.push(SatLossCode::SourceRecordExtensionsUnprojected.note(
            "ACIS base extension integers and class-specific tails have no neutral projection; shared entity fields decoded; complete stream retained"));
    }
    if concatenated_streams {
        result.body.losses.push(SatLossCode::SourceConcatenatedStreamsRecovered.note(
            "independently headed SAT streams use separate entity and subtype tables; references rebased; complete source retained"));
    }
    if legacy_context {
        result.body.losses.push(SatLossCode::SourceRecordExtensionsUnprojected.note(
            "Legacy spline construction context has no complete native projection; solved B-spline blocks decoded; complete stream retained"));
    }
    if body_wire {
        result
            .body
            .losses
            .push(SatLossCode::TopologyWireOwnerUnprojected.note(
            "Body-owned wires have no neutral ownership representation; complete stream retained",
        ));
    }
    let header_span = (!text_header.diagnostics.is_empty()).then_some(text_header.source_span);
    retain_source(ctx, &mut result, bytes, whole, header_span)?;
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
        if whole.is_some() {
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

/// Keeps one record of source bytes: the whole stream under the reason that
/// asks for it, or else the header.
fn retain_source(
    ctx: &DecodeContext<'_>,
    result: &mut Decoded,
    bytes: &[u8],
    whole: Option<&str>,
    header: Option<std::ops::Range<usize>>,
) -> Result<(), CodecError> {
    let (name, span) = match (whole, header) {
        (Some(reason), _) => (reason, 0..bytes.len()),
        (None, Some(span)) => (HEADER, span),
        (None, None) => return Ok(()),
    };
    let mut record = cadmpeg_ir::UnknownRecord::retained(
        cadmpeg_ir::ids::UnknownId::mint(format!("sat:source:{name}#0"))
            .map_err(CodecError::malformed)?,
        cadmpeg_core::decode::u64_from_index(span.start),
        ctx.retained_copy(&bytes[span], "SAT recovered source bytes")?,
        Vec::new(),
    );
    if !matches!(name, HEADER | CONCATENATED_STREAMS) {
        record = record.with_untyped([ArenaClass::Model]);
    }
    result
        .source_fidelity
        .attach_native_unknown_records(&mut result.ir, FORMAT, vec![record], ctx)
}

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
    (payload, body_failed): (Option<(AsmBrep, bool)>, bool),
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
    header.state_tolerances(&mut ir.tolerances);
    for (name, value) in header.refused_tolerances() {
        losses.push(SatLossCode::HeaderToleranceUnresolved.note(format!(
            "header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
        )));
    }

    let geometry_only = ctx.depth() == DecodeDepth::Geometry;
    let Some((brep, whole_stream)) = payload else {
        let transfer = if body_failed {
            cadmpeg_ir::report::decode::DecodeTransfer::at(
                if geometry_only {
                    DecodeDepth::Geometry
                } else {
                    DecodeDepth::Design
                },
                false,
            )
        } else {
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {}
        };
        return Ok(Decoded {
            ir,
            body: {
                let mut body = DecodeBody::new(transfer);
                body.losses = losses;
                body
            },
            source_fidelity: cadmpeg_ir::SourceFidelity::new(decode_digest),
        });
    };

    let base_source = ir.source.clone();
    let base_tolerances = ir.tolerances;
    let transfer = ctx.run_part(|| {
        if geometry_only {
            transfer_typed(ctx, &mut ir, brep).map(|(_, remainder)| remainder)
        } else {
            transfer_into_ir(ctx, &mut ir, token, brep).map(|(_, remainder)| remainder)
        }
    })?;
    let mut remainder = match transfer {
        Ok(remainder) => remainder,
        Err(error) => {
            ir = match base_source {
                Some(source) => CadIr::decoded(source),
                None => CadIr::empty(),
            };
            ir.tolerances = base_tolerances;
            let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                if geometry_only {
                    DecodeDepth::Geometry
                } else {
                    DecodeDepth::Design
                },
                false,
            ));
            body.losses = losses;
            let mut source_fidelity = cadmpeg_ir::SourceFidelity::new(decode_digest);
            let cause = Cause::Unreadable.of(&error);
            let part = Part::at(FORMAT, STREAM_RECORDS, 0, &[], [ArenaClass::Model]).digest_only();
            let loss =
                ctx.give_up_part(part, cause, error)?
                    .commit(ctx, &mut ir, &mut source_fidelity)?;
            body.losses.push(loss);
            return Ok(Decoded {
                ir,
                body,
                source_fidelity,
            });
        }
    };
    let mut given_up = Vec::new();
    let mut kept = Vec::with_capacity(remainder.unknowns.len());
    for record in std::mem::take(&mut remainder.unknowns) {
        if remainder.retained_kinds.get(record.id()).copied() != Some(RetainedKind::Shell) {
            kept.push(record);
            continue;
        }
        let part = Part::at(
            FORMAT,
            "shell",
            record.offset(),
            record.data().unwrap_or_default(),
            [ArenaClass::Model],
        );
        given_up.push(give_up_record(
            ctx,
            part,
            whole_stream,
            Cause::Undecoded,
            CodecError::malformed(
                "shell has no admissible members or owner; shell omitted from region references",
            ),
        )?);
    }
    remainder.unknowns = kept;
    for record in &remainder.withheld {
        given_up.push(give_up_record(
            ctx,
            record.part(FORMAT),
            whole_stream,
            record.cause,
            record.error(),
        )?);
    }

    let geometry_transferred = ir.has_transferred_geometry();
    losses.extend(dialect_loss(&kernel));
    if !geometry_transferred {
        let branch = text_dialect.map_or(String::new(), |dialect| {
            format!(" The stream ends with `{}`.", dialect.end_record())
        });
        losses.push(SatLossCode::GeometryFramedWithoutCarriers.note(format!(
            "the stream framed but its records decoded no geometry carriers; its \
             version or branch is outside the ASM decoders' coverage.{branch}"
        )));
    }
    losses.extend(settle_losses(
        remainder.losses(),
        &ir.geometry.procedural_curves,
        kernel_loss,
    ));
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
        &remainder.retained_kinds,
    )?;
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

fn kernel_loss(loss: &AsmLoss<'_>) -> LossNote {
    let code = match loss {
        AsmLoss::RecordRetained(RetainedKind::Vertex) => SatLossCode::VertexToleranceUnresolved,
        AsmLoss::RecordRetained(RetainedKind::Edge) => SatLossCode::EdgeToleranceUnresolved,
        AsmLoss::RecordRetained(RetainedKind::Unnamed) => SatLossCode::SourceRecordNameUnresolved,
        AsmLoss::FaceBoundaryUnstated(_) => SatLossCode::TopologyFaceBoundaryUnstated,
        AsmLoss::RecordRetained(RetainedKind::Shell) | AsmLoss::FacesWithoutSurface { .. } => {
            SatLossCode::TopologyFacesNotEmitted
        }
        AsmLoss::SurfaceUndecoded { .. }
        | AsmLoss::SurfaceDelegatedToMesh { .. }
        | AsmLoss::SurfaceCacheUntyped { .. } => SatLossCode::GeometryProceduralSurfaceUntyped,
        AsmLoss::SurfaceFieldsUnprojected { .. } | AsmLoss::BlendSupportPartial { .. } => {
            SatLossCode::GeometryProceduralSurfaceFieldsUnprojected
        }
        AsmLoss::CurveUndecoded { .. } => SatLossCode::GeometryProceduralCurveUndecoded,
        AsmLoss::CurveApproximated(_) => SatLossCode::GeometryProceduralCurveApproximated,
        AsmLoss::PcurveUndecoded { .. } => SatLossCode::GeometryPcurveUndecoded,
        AsmLoss::UseCurveIntervalInvalid { .. } => SatLossCode::GeometryUseCurveIntervalInvalid,
        AsmLoss::HelixAxisAssumed { .. } => SatLossCode::GeometryHelixAxisAssumed,
        AsmLoss::IntersectionWayAssumed { .. } => SatLossCode::GeometryIntersectionWayAssumed,
        AsmLoss::TolerantCoedgeExtensionUnsettled { .. }
        | AsmLoss::TolerantCoedgeExtensionTailUnread { .. } => {
            SatLossCode::SourceRecordExtensionsUnprojected
        }
        AsmLoss::RecordsUnread(_) | AsmLoss::DuplicateRecordIndices { .. } => {
            SatLossCode::FramingRecordsUnread
        }
        AsmLoss::PcurveTailFlagsDropped { .. } => SatLossCode::SourceRecordExtensionsUnprojected,
        AsmLoss::PcurveIntervalFallback { .. } => SatLossCode::GeometryPcurveUndecoded,
        AsmLoss::UnmappedSupportChart { .. } | AsmLoss::SupportPcurveDropped { .. } => {
            SatLossCode::GeometrySupportChartUnresolved
        }
    };
    code.note(loss.to_string())
}

fn give_up_record(
    ctx: &DecodeContext<'_>,
    part: Part<'_>,
    whole_stream: bool,
    cause: Cause,
    error: CodecError,
) -> Result<GivenUpPart, CodecError> {
    let part = if whole_stream {
        part.digest_only()
    } else {
        part
    };
    ctx.give_up_part(part, cause, error)
}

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
