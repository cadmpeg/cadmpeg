// SPDX-License-Identifier: Apache-2.0
//! Decode of an Alibre part: the ACIS body of `SAB_DATA`.

use std::collections::BTreeMap;

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::loss::{retain_records, AsmLoss, RetainedKind};
use cadmpeg_asm::brep::transfer::transfer_into_ir;
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_asm::sab;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{DecodeParts, GivenUpPart};

use crate::autograph::Autograph;
use crate::container::{
    AlibreContainer, DocumentKind, AUTOGRAPH_STREAM, PARAMETER_STREAM, SAB_STREAM, STEP_STREAM,
};
use crate::dialect::registry_ids::FORMAT;
use crate::dialect::{classify, kernel_stream, Classification, KernelStream};
use crate::history::History;
use crate::loss::AlibreLossCode;
use crate::parameter_stream::is_carried;

/// Millimetres per ASM model-space length unit: the shared binary reader
/// reads every length in centimetres, and an Alibre header states that unit
/// as its scale (`alibre.md` §2.1).
use cadmpeg_asm::nurbs::reader::LEN_TO_MM as HEADER_SCALE_TO_MM;

/// How far a stored header scale may differ from the centimetre before it is
/// charged: the scale is written as an exact double, so only a real
/// difference passes this bound.
const HEADER_SCALE_TOLERANCE: f64 = 1e-9;

pub(crate) fn decode<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
) -> Result<Decoded, CodecError> {
    let container = AlibreContainer::open(ctx, root)?;
    match container.kind() {
        DocumentKind::Part => decode_part(ctx, token, root, &container),
        DocumentKind::Assembly => crate::expand::decode_assembly(
            ctx,
            token,
            root,
            &container,
            None,
            &mut crate::expand::Expansion::default(),
        ),
    }
}

/// Decodes a part: the ACIS body of `SAB_DATA`.
pub(crate) fn decode_part<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &AlibreContainer<'a>,
) -> Result<Decoded, CodecError> {
    decode_part_with_facts(
        ctx,
        token,
        root,
        container,
        &mut crate::nested::Facts::default(),
    )
}

pub(crate) fn decode_part_with_facts<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &AlibreContainer<'a>,
    facts: &mut crate::nested::Facts,
) -> Result<Decoded, CodecError> {
    let digest = Sha256Digest::digest(root.window());
    let sab = container.stream(ctx, SAB_STREAM)?;
    let bytes = sab.window();
    let kernel = kernel_stream(bytes);
    let classification = classify(kernel.as_ref());
    let mut losses = container.deviation_losses();

    if ctx.container_only() {
        losses.extend(classification.kernel_loss());
        let ir = new_ir(classification, kernel.as_ref())?;
        return Ok(Decoded {
            ir,
            body: {
                let mut body =
                    DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {});
                body.losses = losses;
                body
            },
            source_fidelity: cadmpeg_ir::SourceFidelity::new(digest),
        });
    }

    let Some(kernel) = kernel else {
        let message = "the SAB_DATA stream is not an ACIS binary stream with a record stream";
        return Err(CodecError::UnsupportedDialect {
            dialects: Box::new(classification.layers()?),
            message: message.into(),
        });
    };
    let (mut brep, removed) = decode_kernel_stream(ctx, bytes, &kernel)?;
    let stream = cadmpeg_ir::stream_name!("alibre:").with_suffix(SAB_STREAM);
    let withheld = std::mem::take(&mut brep.withheld)
        .iter()
        .map(|record| {
            let part = record.part(FORMAT).in_stream(stream.clone());
            ctx.give_up_part(part, record.cause, record.error())
        })
        .collect::<Result<Vec<_>, _>>()?;
    losses.extend(extensions_loss(removed));
    let undecoded_at = losses.len();
    let step = container.stream(ctx, STEP_STREAM)?;
    let history =
        match crate::part21::parse(ctx, step.window()).and_then(|part| {
            if let Some(message) = part.unread.message() {
                losses.push(AlibreLossCode::HistoryRecordUnread.note(message));
            }
            facts.configurations = crate::configurations::stated(&part);
            if facts.wants_elements {
                facts.elements.datums = crate::assembly::datums(&part);
            }
            crate::history::read(&part)
        }) {
            Ok(Some(history)) => Some(history),
            Ok(None) => {
                losses.push(AlibreLossCode::HistoryStreamUnread.note(
                    "the STEP_DATA stream names another schema or holds no part state context",
                ));
                None
            }
            Err(CodecError::Malformed(reason)) => {
                losses.push(AlibreLossCode::HistoryStreamUnread.note(format!(
                    "the STEP_DATA stream is not read as a feature history: {reason}"
                )));
                None
            }
            Err(error) => return Err(error),
        };
    let autograph = match container.stream(ctx, AUTOGRAPH_STREAM) {
        Ok(stream) => Autograph::parse(stream),
        Err(error @ CodecError::ResourceLimit(_)) if facts.wants_elements => return Err(error),
        Err(_) => None,
    };
    let face_source = facts.wants_elements.then(|| autograph.clone()).flatten();
    let mut decoded = from_kernel(
        ctx,
        token,
        classification,
        (&kernel, brep),
        losses,
        digest,
        history.as_ref().map(|history| (history, autograph)),
    )?;
    if let Some(source) = face_source {
        let faces = crate::faces::elements(&decoded.ir, &source);
        facts.elements.datums.extend(faces.datums);
        facts.elements.refused = faces.refused;
    }
    let parameters_carried = container
        .stream(ctx, PARAMETER_STREAM)
        .ok()
        .is_some_and(|stream| is_carried(stream, &decoded.ir.design.parameters));
    if let Some(note) = container.undecoded_streams_loss(ctx, parameters_carried) {
        decoded.body.losses.insert(undecoded_at, note);
    }
    decoded.body.losses.extend(GivenUpPart::commit_all(
        withheld,
        ctx,
        &mut decoded.ir,
        &mut decoded.source_fidelity,
    )?);
    Ok(decoded)
}

pub(crate) fn decode_kernel_stream(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    kernel: &KernelStream,
) -> Result<(AsmBrep, sab::ExtendedBaseRemoval), CodecError> {
    let header = &kernel.header;
    let solved = sab::frame_solved(ctx, bytes, kernel.records_at, header)
        .and_then(|solved| Ok(solved.refuse_trailing(bytes, header.width)?))
        .map_err(|failure| {
            failure.into_codec_error(ctx, |error| {
                CodecError::malformed(format_args!("ACIS SAB framing failed: {error}"))
            })
        })?;
    let brep = decode_with_header(
        ctx,
        &solved.records,
        bytes,
        Some(&header.metadata),
        SAB_STREAM,
        cadmpeg_asm::asm_format!("alibre"),
        DecodePurpose::Model,
    )?;
    Ok((brep, solved.removed))
}

/// The one note of a stream whose extended entity base stores an integer other
/// than the constant of its position. The decoder reads the shared entity
/// fields and drops the integers the base adds; a constant integer loses
/// nothing.
fn extensions_loss(removed: sab::ExtendedBaseRemoval) -> Option<LossNote> {
    removed.deviates().then(|| {
        AlibreLossCode::SourceRecordExtensionsUnprojected.note(format!(
            "the extended entity base stores an integer other than {} in {} record(s), and a body record stores one other than {} in {}; the source states neither, and the decoder drops them",
            sab::EXTENDED_BASE_INTEGER,
            removed.base_deviations,
            sab::EXTENDED_BODY_INTEGER,
            removed.body_deviations
        ))
    })
}

fn header_attributes(header: &KernelHeader) -> BTreeMap<String, String> {
    let mut attributes = BTreeMap::new();
    for (key, value) in [
        (
            "acis_save_format_version",
            header.save_format_version.map(|value| value.to_string()),
        ),
        ("product_family", header.product_family.clone()),
        ("product_version", header.product_version.clone()),
        ("kernel_family", Some("acis".to_owned())),
    ] {
        if let Some(value) = value {
            attributes.insert(key.to_owned(), value);
        }
    }
    attributes
}

fn new_ir(
    classification: Classification,
    kernel: Option<&KernelStream>,
) -> Result<CadIr, CodecError> {
    let attributes = kernel
        .map(|kernel| header_attributes(&kernel.header.metadata))
        .unwrap_or_default();
    Ok(CadIr::decoded(SourceMeta::classified(
        classification.layers()?,
        cadmpeg_core::text::named_entries("the acis header", attributes)?,
    )))
}

fn from_kernel(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    classification: Classification,
    (kernel, brep): (&KernelStream, AsmBrep),
    mut losses: Vec<LossNote>,
    digest: Sha256Digest,
    history: Option<(&History, Option<Autograph>)>,
) -> Result<Decoded, CodecError> {
    let header = &kernel.header.metadata;
    losses.extend(classification.kernel_loss());
    let mut ir = new_ir(classification, Some(kernel))?;
    if let Some(scale) = header.scale {
        if (scale - HEADER_SCALE_TO_MM).abs() > HEADER_SCALE_TOLERANCE {
            losses.push(AlibreLossCode::HeaderScaleUnverified.note(format!(
                "the SAB_DATA header scale is {scale}, not the {HEADER_SCALE_TO_MM} millimetres per unit the decoder reads every length in; lengths may be off by the ratio"
            )));
        }
    }
    if let Some(value) = header.linear {
        let linear_mm = value * HEADER_SCALE_TO_MM;
        match cadmpeg_ir::scalar::PositiveLength::new(linear_mm) {
            Some(linear) => ir.tolerances.linear = linear,
            None => losses.push(unresolved_tolerance("linear", value)),
        }
    }
    if let Some(value) = header.angular {
        match cadmpeg_ir::scalar::PositiveAngle::new(value) {
            Some(angular) => ir.tolerances.angular = angular,
            None => losses.push(unresolved_tolerance("angular", value)),
        }
    }
    let (_, remainder) = transfer_into_ir(ctx, &mut ir, token, brep)?;
    let geometry_transferred = !(ir.geometry.surfaces.is_empty()
        && ir.geometry.points.is_empty()
        && ir.geometry.faces.is_empty());
    if !geometry_transferred {
        losses.push(
            AlibreLossCode::GeometryFramedWithoutCarriers
                .note("the stream framed but its records decoded no surfaces, points, or faces"),
        );
    }
    losses.extend(remainder.losses().iter().filter_map(kernel_loss));
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    coverage.record(crate::coverage::UNKNOWN_RECORDS, remainder.unknowns.len());
    coverage.record(
        crate::coverage::UNKNOWN_SURFACE_FACES,
        remainder.stats.unknown_surface_faces(),
    );
    let mut body = {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            geometry_transferred,
        ));
        body.coverage = coverage;
        body.losses = losses;
        body
    };
    let mut annotations = AnnotationBuilder::new();
    annotate(&mut annotations, &remainder.annotation_records, |stream| {
        cadmpeg_ir::stream_name!("alibre:").with_suffix(stream)
    })?;
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations.build(), digest);
    retain_records(
        ctx,
        &mut ir,
        &mut source_fidelity,
        FORMAT,
        remainder.unknowns,
    )?;
    let root = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    ir.state_root_definition(
        ctx,
        root.clone(),
        cadmpeg_ir::products::ExternalDocument::default(),
    )?;
    if let Some((history, autograph)) = history {
        match crate::design::project(ctx, &mut ir, history, autograph, &root, &mut body.losses) {
            Ok(derived) => {
                let annotations = std::mem::take(&mut source_fidelity.annotations);
                let mut annotations = AnnotationBuilder::resume(annotations);
                for (feature, field) in derived {
                    annotations.derived_field(&feature, field);
                }
                source_fidelity.annotations = annotations.build();
            }
            Err(CodecError::Malformed(reason)) => {
                let message =
                    format!("the feature history is not projected into the design layer: {reason}");
                body.losses
                    .push(AlibreLossCode::HistoryStreamUnread.note(message));
            }
            Err(error) => return Err(error),
        }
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
        AsmLoss::RecordRetained(kind) => match kind {
            RetainedKind::Vertex => AlibreLossCode::VertexToleranceUnresolved,
            RetainedKind::Edge => AlibreLossCode::EdgeToleranceUnresolved,
            RetainedKind::Shell => AlibreLossCode::TopologyShellUnprojected,
            RetainedKind::Unnamed => AlibreLossCode::SourceRecordNameUnresolved,
            // The loss of a carrier names the faces, edges, or coedges that
            // rest on it.
            RetainedKind::Carrier => return None,
        },
        AsmLoss::FaceBoundaryUnstated(_) => AlibreLossCode::TopologyFaceBoundaryUnstated,
        AsmLoss::FacesWithoutSurface { .. } => AlibreLossCode::TopologyFacesNotEmitted,
        AsmLoss::SurfaceUndecoded { .. }
        | AsmLoss::SurfaceDelegatedToMesh { .. }
        | AsmLoss::SurfaceCacheUntyped { .. } => AlibreLossCode::GeometryProceduralSurfaceUntyped,
        AsmLoss::SurfaceFieldsUnprojected { .. } => {
            AlibreLossCode::GeometryProceduralSurfaceFieldsUnprojected
        }
        AsmLoss::CurveUndecoded { .. } => AlibreLossCode::GeometryProceduralCurveUndecoded,
        AsmLoss::CurveApproximated(_) => AlibreLossCode::GeometryProceduralCurveApproximated,
        AsmLoss::PcurveUndecoded { .. } => AlibreLossCode::GeometryPcurveUndecoded,
        AsmLoss::UseCurveIntervalInvalid { .. } => AlibreLossCode::GeometryUseCurveIntervalInvalid,
        AsmLoss::HelixAxisAssumed { .. } => AlibreLossCode::GeometryHelixAxisAssumed,
        // The solved surface of each blend and the interval of each coedge are
        // in the document. No code of this format counts unread record kinds.
        AsmLoss::BlendSupportPartial { .. }
        | AsmLoss::TolerantCoedgeExtensionUnsettled { .. }
        | AsmLoss::TolerantCoedgeExtensionTailUnread { .. }
        | AsmLoss::RecordsUnread { .. } => return None,
    };
    Some(code.note(loss.to_string()))
}

fn unresolved_tolerance(name: &str, value: f64) -> LossNote {
    AlibreLossCode::HeaderToleranceUnresolved.note(format!(
        "header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        classify, decode_kernel_stream, from_kernel, kernel_loss, kernel_stream, AlibreContainer,
        AsmBrep, AsmLoss, DecodeContext, LossNote, RetainedKind, Sha256Digest, SAB_STREAM,
    };
    use crate::loss::AlibreLossCode;

    /// Each retained-record class the shared decoder reports maps to its own
    /// code, and any other record states no loss.
    #[test]
    fn retained_records_map_to_their_loss_codes() {
        for (kind, code) in [
            (
                RetainedKind::Vertex,
                AlibreLossCode::VertexToleranceUnresolved,
            ),
            (RetainedKind::Edge, AlibreLossCode::EdgeToleranceUnresolved),
            (
                RetainedKind::Shell,
                AlibreLossCode::TopologyShellUnprojected,
            ),
            (
                RetainedKind::Unnamed,
                AlibreLossCode::SourceRecordNameUnresolved,
            ),
        ] {
            let note = kernel_loss(&AsmLoss::RecordRetained(kind)).expect("code");
            assert_eq!(note.code, code.kind(), "{kind:?}");
            assert_eq!(note.severity, code.note("").severity, "{kind:?}");
        }
        assert!(kernel_loss(&AsmLoss::RecordRetained(RetainedKind::Carrier)).is_none());
    }

    /// The losses of the box fixture, whose decoded kernel graph `change`
    /// edits.
    fn box_losses(change: impl FnOnce(&mut AsmBrep)) -> Vec<LossNote> {
        use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
        let bytes: &[u8] = include_bytes!("../../../corpus/alibre/box.AD_PRT");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let sab = container.stream(&ctx, SAB_STREAM).unwrap();
        let kernel = kernel_stream(sab.window()).unwrap();
        let (mut brep, _) = decode_kernel_stream(&ctx, sab.window(), &kernel).unwrap();
        change(&mut brep);
        from_kernel(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::AlibreCodec),
            classify(Some(&kernel)),
            (&kernel, brep),
            Vec::new(),
            Sha256Digest::digest(bytes),
            None,
        )
        .unwrap()
        .body
        .losses
    }

    /// The decode charges one note for the helix axes the shared decoder
    /// states, and none when it states none.
    #[test]
    fn assumed_helix_axes_are_charged() {
        for (assumed, reported) in [(0, false), (3, true)] {
            assert_eq!(
                box_losses(|brep| brep.stats.helix_axes_assumed = assumed)
                    .iter()
                    .any(
                        |loss| loss.code == AlibreLossCode::GeometryHelixAxisAssumed.kind()
                            && loss.message.starts_with("3 helix curve record(s) ")
                    ),
                reported
            );
        }
    }

    #[test]
    fn curves_that_the_document_lacks_are_charged() {
        let losses = box_losses(|brep| {
            brep.approximated_procedural_curve_edges.push(
                cadmpeg_asm::brep::ApproximatedProceduralCurveEdge {
                    edge: cadmpeg_ir::ids::EdgeId::try_from("alibre:brep:edge#7").unwrap(),
                    record_index: 7,
                    max_residual: 2.5e-4,
                },
            );
            let stats = &mut brep.stats;
            stats.undecoded_pcurve_kinds.insert("pcurve".into(), 4);
            stats.procedural_curve_kinds.insert("intcurve".into(), 2);
            stats
                .other_record_kinds
                .insert("tcoedge-use-curve-invalid-interval".into(), 5);
        });
        for (code, start) in [
            (
                AlibreLossCode::GeometryProceduralCurveUndecoded,
                "2 edge(s) ",
            ),
            (
                AlibreLossCode::GeometryProceduralCurveApproximated,
                "1 cacheless procedural intcurve edge(s) ",
            ),
            (AlibreLossCode::GeometryPcurveUndecoded, "4 coedge(s) "),
            (
                AlibreLossCode::GeometryUseCurveIntervalInvalid,
                "5 tolerant-coedge use curve(s) ",
            ),
        ] {
            assert!(losses
                .iter()
                .any(|loss| loss.code == code.kind() && loss.message.starts_with(start)));
        }
    }
}
