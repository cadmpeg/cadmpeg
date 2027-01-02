// SPDX-License-Identifier: Apache-2.0
//! Decode of an Alibre part: the ACIS body of `SAB_DATA`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::loss::{retain_records, settle_losses, AsmLoss, RetainedKind};
use cadmpeg_asm::brep::transfer::transfer_into_ir;
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_asm::sab;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;

use crate::autograph::Autograph;
use crate::container::{
    readable_part, AlibreContainer, DocumentKind, AUTOGRAPH_STREAM, HOLE_STREAM,
    LIGHT_CONFIGURATION_STREAM, PARAMETER_STREAM, PROPERTIES_STREAM, SAB_STREAM, STEP_STREAM,
    VERSION_STREAM,
};
use crate::dialect::registry_ids::FORMAT;
use crate::dialect::{
    classify, classify_part_unopened, kernel_stream, Classification, KernelStream,
};
use crate::history::History;
use crate::loss::AlibreLossCode;
use crate::parameter_stream::is_carried;
use crate::presentation::Settings;
use crate::properties::StepDocumentProperties;

/// Millimetres per ASM model-space length unit: the shared binary reader
/// reads every length in centimetres, and an Alibre header states that unit
/// as its scale (`alibre.md` §2.1).
use cadmpeg_asm::units::LEN_TO_MM as HEADER_SCALE_TO_MM;

const HEADER_SCALE_TOLERANCE: f64 = 1e-9;

fn error_reason(error: &CodecError) -> String {
    match error {
        CodecError::Malformed(reason) => reason.clone(),
        other => other.to_string(),
    }
}

fn give_up_sab_stream(
    ctx: &DecodeContext<'_>,
    sab_stream: &cadmpeg_ir::StreamName,
    bytes: &[u8],
    error: CodecError,
) -> Result<GivenUpPart, CodecError> {
    let part = Part::at(FORMAT, "sab-stream", 0, bytes, [ArenaClass::Model])
        .in_stream(sab_stream.clone())
        .digest_only()
        .costing("part B-rep geometry is not decoded");
    let cause = Cause::Unreadable.of(&error);
    ctx.give_up_part(part, cause, error)
}

fn give_up_step_stream(
    ctx: &DecodeContext<'_>,
    step_stream: &cadmpeg_ir::StreamName,
    bytes: &[u8],
    error: CodecError,
) -> Result<GivenUpPart, CodecError> {
    let part = Part::at(FORMAT, "step-stream", 0, bytes, [ArenaClass::Design])
        .in_stream(step_stream.clone())
        .digest_only()
        .costing("feature history and STEP document metadata are not decoded");
    let cause = Cause::Unreadable.of(&error);
    ctx.give_up_part(part, cause, error)
}

pub(crate) fn decode_part<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &AlibreContainer<'a>,
    facts: &mut crate::nested::Facts,
) -> Result<Decoded, CodecError> {
    let digest = Sha256Digest::digest(root.window());
    let mut losses = container.deviation_losses();
    let mut given_up = Vec::new();
    let sab_stream = cadmpeg_ir::stream_name!("alibre:").with_suffix(SAB_STREAM);
    let step_stream = cadmpeg_ir::stream_name!("alibre:").with_suffix(STEP_STREAM);

    let sab = match ctx.run_part(|| container.stream(ctx, SAB_STREAM))? {
        Ok(sab) => Some(sab),
        Err(error) => {
            if ctx.container_only() {
                return Err(error);
            }
            given_up.push(give_up_sab_stream(ctx, &sab_stream, &[], error)?);
            None
        }
    };
    let kernel = sab.as_ref().and_then(|sab| kernel_stream(sab.window()));
    let classification = match sab {
        Some(sab) => classify(sab.window(), kernel.as_ref()),
        None => classify_part_unopened(),
    };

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

    let brep =
        match (&sab, &kernel) {
            (Some(sab), None) if !cadmpeg_asm::acis_header::has_acis_magic(sab.window()) => {
                let message = "the SAB_DATA stream is not an ACIS binary stream";
                return Err(CodecError::UnsupportedDialect {
                    dialects: Box::new(classification.layers()?),
                    message: message.into(),
                });
            }
            (Some(sab), None) => {
                let error = CodecError::malformed(
                    "the SAB_DATA header does not give the start of the record stream",
                );
                given_up.push(give_up_sab_stream(ctx, &sab_stream, sab.window(), error)?);
                None
            }
            (Some(sab), Some(kernel)) => {
                let bytes = sab.window();
                match ctx.run_part(|| decode_kernel_stream(ctx, bytes, kernel))? {
                    Ok((mut brep, removed, unread_tail)) => {
                        for record in std::mem::take(&mut brep.withheld) {
                            let part = record.part(FORMAT).in_stream(sab_stream.clone());
                            given_up.push(ctx.give_up_part(part, record.cause, record.error())?);
                        }
                        losses.extend(removed.loss_text().map(|text| {
                            AlibreLossCode::SourceRecordExtensionsUnprojected.note(text)
                        }));
                        losses.extend(
                            unread_tail.map(|text| AlibreLossCode::SourceRecordsUnread.note(text)),
                        );
                        Some(brep)
                    }
                    Err(error) => {
                        given_up.push(give_up_sab_stream(ctx, &sab_stream, bytes, error)?);
                        None
                    }
                }
            }
            (None, _) => None,
        };
    let undecoded_at = losses.len();
    let step = match ctx.run_part(|| container.stream(ctx, STEP_STREAM))? {
        Ok(step) => Some(step),
        Err(error) => {
            let reason = error_reason(&error);
            losses.push(AlibreLossCode::HistoryStreamUnread.note(format!(
                "the STEP_DATA stream is not read as a feature history: {reason}"
            )));
            given_up.push(give_up_step_stream(ctx, &step_stream, &[], error)?);
            None
        }
    };
    let parsed_part = match step.as_ref() {
        Some(step) => match ctx.run_part(|| crate::part21::parse(ctx, step.window()))? {
            Ok(part) => {
                if let Some(message) = part.unread.message() {
                    losses.push(AlibreLossCode::HistoryRecordUnread.note(message));
                }
                if let Some(message) = part.rounded_message() {
                    losses.push(AlibreLossCode::HistoryIntegerRounded.note(message));
                }
                facts.configurations = crate::configurations::stated(&part);
                if facts.wants_elements {
                    facts.elements.datums = crate::assembly::datums(&part);
                }
                Some(part)
            }
            Err(error) => {
                let reason = error_reason(&error);
                losses.push(AlibreLossCode::HistoryStreamUnread.note(format!(
                    "the STEP_DATA stream is not read as a feature history: {reason}"
                )));
                given_up.push(give_up_step_stream(
                    ctx,
                    &step_stream,
                    step.window(),
                    error,
                )?);
                None
            }
        },
        None => None,
    };
    let history = match (step.as_ref(), parsed_part.as_ref()) {
        (Some(step), Some(part)) => match ctx.run_part(|| crate::history::read(part))? {
            Ok(Some(history)) => Some(history),
            Ok(None) => {
                losses.push(AlibreLossCode::HistoryStreamUnread.note(
                    "the STEP_DATA stream names another schema or holds no part state context",
                ));
                None
            }
            Err(error) => {
                let reason = error_reason(&error);
                losses.push(AlibreLossCode::HistoryStreamUnread.note(format!(
                    "the STEP_DATA stream is not read as a feature history: {reason}"
                )));
                given_up.push(give_up_step_stream(
                    ctx,
                    &step_stream,
                    step.window(),
                    error,
                )?);
                None
            }
        },
        _ => None,
    };
    let own_version = readable_part(ctx, || container.stream(ctx, VERSION_STREAM))?
        .and_then(crate::references::version);
    let expected_version_kind = if history
        .as_ref()
        .is_some_and(|h| h.parameters.iter().any(|p| p.name == "AD_Thickness"))
    {
        7
    } else {
        1
    };
    let version_carried = own_version
        .as_ref()
        .is_some_and(|record| record.is_carried_version(expected_version_kind));
    let prop_meta = parsed_part
        .as_ref()
        .zip(readable_part(ctx, || {
            container.stream(ctx, PROPERTIES_STREAM)
        })?)
        .and_then(|(part, stream)| crate::properties::read_and_verify(stream, part, true));
    let light_config_carried = parsed_part
        .as_ref()
        .zip(readable_part(ctx, || {
            container.stream(ctx, LIGHT_CONFIGURATION_STREAM)
        })?)
        .is_some_and(|(part, stream)| {
            crate::light_config::is_carried(stream, part, DocumentKind::Part)
        });
    let hole_carried = history
        .as_ref()
        .zip(readable_part(ctx, || container.stream(ctx, HOLE_STREAM))?)
        .is_some_and(|(history, stream)| crate::hole_stream::is_carried(stream, history));
    let step_props = parsed_part
        .as_ref()
        .map(crate::properties::step_document_properties)
        .unwrap_or_default();
    losses.extend(crate::properties::disagreement_loss(
        &step_props.disagreeing,
    ));
    let doc_meta = PartDocumentMeta {
        attributes: prop_meta
            .as_ref()
            .map(|meta| meta.attributes.clone())
            .unwrap_or_default(),
        root_document: own_version
            .as_ref()
            .map_or_else(ExternalDocument::default, |record| {
                ExternalDocument::document_id(record.document_id())
            }),
        step_props,
        settings: parsed_part
            .as_ref()
            .filter(|part| part.is_alibre())
            .map(crate::presentation::read)
            .unwrap_or_default(),
    };
    let autograph =
        readable_part(ctx, || container.stream(ctx, AUTOGRAPH_STREAM))?.and_then(Autograph::parse);
    let autograph_read = autograph.as_ref().is_some_and(|read| read.complete);
    let face_source = facts.wants_elements.then(|| autograph.clone()).flatten();
    let mut decoded = from_kernel(
        ctx,
        token,
        classification,
        KernelInput {
            kernel: kernel.as_ref(),
            brep,
            sab_bytes: sab.as_ref().map(|view| view.window()),
            sab_stream: &sab_stream,
            given_up: &mut given_up,
        },
        losses,
        digest,
        (
            history.as_ref().map(|history| (history, autograph)),
            doc_meta,
        ),
    )?;
    if let Some(source) = face_source {
        let faces = crate::faces::elements(&decoded.ir, &source);
        facts.elements.datums.extend(faces.datums);
        facts.elements.refused = faces.refused;
    }
    let parameters_carried = readable_part(ctx, || container.stream(ctx, PARAMETER_STREAM))?
        .is_some_and(|stream| is_carried(stream, &decoded.ir.design.parameters));
    let carried: Vec<&str> = [
        (AUTOGRAPH_STREAM, autograph_read),
        (PARAMETER_STREAM, parameters_carried),
        (PROPERTIES_STREAM, prop_meta.is_some()),
        (VERSION_STREAM, version_carried),
        (LIGHT_CONFIGURATION_STREAM, light_config_carried),
        (HOLE_STREAM, hole_carried),
    ]
    .into_iter()
    .filter_map(|(stream, carried)| carried.then_some(stream))
    .collect();
    if let Some(note) = container.undecoded_streams_loss(ctx, &carried)? {
        decoded.body.losses.insert(undecoded_at, note);
    }
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut decoded.ir,
        &mut decoded.source_fidelity,
        &mut decoded.body.losses,
    )?;
    Ok(decoded)
}

pub(crate) fn decode_kernel_stream(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    kernel: &KernelStream,
) -> Result<(AsmBrep, sab::ExtendedBaseRemoval, Option<String>), CodecError> {
    let header = &kernel.header;
    let solved = sab::frame_solved(ctx, bytes, kernel.records_at, header)
        .and_then(|solved| Ok(solved.refuse_trailing(bytes, header.width)?))
        .map_err(|failure| {
            failure.into_codec_error(ctx, |error| {
                CodecError::malformed(format_args!("ACIS SAB framing failed: {error}"))
            })
        })?;
    let unread_tail = solved.unread_tail_loss();
    let brep = decode_with_header(
        ctx,
        &solved.records,
        bytes,
        Some(&header.metadata),
        SAB_STREAM,
        cadmpeg_asm::asm_format!("alibre"),
        DecodePurpose::Model,
    )?;
    Ok((brep, solved.removed, unread_tail))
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
    new_ir_with_attributes(classification, kernel, BTreeMap::new())
}

fn new_ir_with_attributes(
    classification: Classification,
    kernel: Option<&KernelStream>,
    mut extra: BTreeMap<String, String>,
) -> Result<CadIr, CodecError> {
    let mut attributes = kernel
        .map(|kernel| header_attributes(&kernel.header.metadata))
        .unwrap_or_default();
    for (key, value) in std::mem::take(&mut extra) {
        attributes.entry(key).or_insert(value);
    }
    Ok(CadIr::decoded(SourceMeta::classified(
        classification.layers()?,
        cadmpeg_core::text::named_entries("the acis header", attributes)?,
    )))
}

struct PartDocumentMeta {
    attributes: BTreeMap<String, String>,
    root_document: ExternalDocument,
    step_props: StepDocumentProperties,
    settings: Settings,
}

struct KernelInput<'a> {
    kernel: Option<&'a KernelStream>,
    brep: Option<AsmBrep>,
    sab_bytes: Option<&'a [u8]>,
    sab_stream: &'a cadmpeg_ir::StreamName,
    given_up: &'a mut Vec<GivenUpPart>,
}

fn from_kernel(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    classification: Classification,
    KernelInput {
        kernel,
        brep,
        sab_bytes,
        sab_stream,
        given_up,
    }: KernelInput<'_>,
    mut losses: Vec<LossNote>,
    digest: Sha256Digest,
    (history, doc_meta): (Option<(&History, Option<Autograph>)>, PartDocumentMeta),
) -> Result<Decoded, CodecError> {
    losses.extend(classification.kernel_loss());
    let mut ir = new_ir_with_attributes(classification, kernel, doc_meta.attributes)?;
    if let Some(kernel) = kernel {
        let header = &kernel.header.metadata;
        if let Some(scale) = header.scale {
            if !cadmpeg_ir::design::units::UnitSymbol::Cm.matches_canonical_scale(
                scale,
                HEADER_SCALE_TOLERANCE,
                0.0,
            ) {
                losses.push(AlibreLossCode::HeaderScaleUnverified.note(format!(
                    "the SAB_DATA header scale is {scale}, not the {HEADER_SCALE_TO_MM} millimetres per unit the decoder reads every length in; lengths may be off by the ratio"
                )));
            }
        }
        header.state_tolerances(&mut ir.tolerances);
        for field in header.unreadable_product_fields() {
            losses.push(AlibreLossCode::HeaderMetadataUnresolved.note(format!(
                "SAB_DATA binary header {field} is unreadable; independent records retained"
            )));
        }
        for (name, value) in header.refused_tolerances() {
            losses.push(AlibreLossCode::HeaderToleranceUnresolved.note(format!(
                "header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
            )));
        }
    }
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    let mut annotations = AnnotationBuilder::new();
    let mut pending_unknowns = None;
    let geometry_transferred = match brep {
        Some(brep) => {
            let base_source = ir.source.clone();
            let base_tolerances = ir.tolerances;
            match ctx.run_part(|| transfer_into_ir(ctx, &mut ir, token, brep))? {
                Ok((_, remainder)) => {
                    let geometry_transferred = ir.has_transferred_geometry();
                    if !geometry_transferred {
                        losses.push(AlibreLossCode::GeometryFramedWithoutCarriers.note(
                            "the stream framed but its records decoded no geometry carriers",
                        ));
                    }
                    losses.extend(settle_losses(
                        remainder.losses(),
                        &ir.geometry.procedural_curves,
                        kernel_loss,
                    ));
                    coverage.record(crate::coverage::UNKNOWN_RECORDS, remainder.unknowns.len());
                    coverage.record(
                        crate::coverage::UNKNOWN_SURFACE_FACES,
                        remainder.stats.unknown_surface_faces(),
                    );
                    annotate(&mut annotations, &remainder.annotation_records, |stream| {
                        cadmpeg_ir::stream_name!("alibre:").with_suffix(stream)
                    })?;
                    pending_unknowns = Some((remainder.unknowns, remainder.retained_kinds));
                    geometry_transferred
                }
                Err(error) => {
                    ir = match base_source {
                        Some(source) => CadIr::decoded(source),
                        None => CadIr::empty(),
                    };
                    ir.tolerances = base_tolerances;
                    given_up.push(give_up_sab_stream(
                        ctx,
                        sab_stream,
                        sab_bytes.unwrap_or(&[]),
                        error,
                    )?);
                    false
                }
            }
        }
        None => false,
    };
    let mut body = {
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            geometry_transferred,
        ));
        body.coverage = coverage;
        body.losses = losses;
        body
    };
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations.build(), digest);
    if let Some((unknowns, retained_kinds)) = pending_unknowns {
        retain_records(
            ctx,
            &mut ir,
            &mut source_fidelity,
            FORMAT,
            unknowns,
            &retained_kinds,
        )?;
    }
    let root = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    if let Some(definition) = ir.state_root_definition(ctx, root.clone(), doc_meta.root_document)? {
        definition.source_name = doc_meta.step_props.source_name;
        definition.description = doc_meta.step_props.description;
        definition.part_number = doc_meta.step_props.part_number;
    }
    body.losses.extend(doc_meta.settings.note());
    doc_meta.settings.state(ctx, token, &mut ir, Some(&root))?;
    if let Some((history, autograph)) = history {
        let derived = project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("alibre"),
            &mut ir,
            &mut body.losses,
            |ir, losses| crate::design::project(ctx, ir, history, autograph, &root, losses),
        )?;
        let mut annotations =
            AnnotationBuilder::resume(std::mem::take(&mut source_fidelity.annotations));
        for (feature, field) in derived.into_iter().flatten() {
            annotations.derived_field(&feature, field);
        }
        source_fidelity.annotations = annotations.build();
    }
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn kernel_loss(loss: &AsmLoss<'_>) -> LossNote {
    let code = match loss {
        AsmLoss::RecordRetained(kind) => match kind {
            RetainedKind::Vertex => AlibreLossCode::VertexToleranceUnresolved,
            RetainedKind::Edge => AlibreLossCode::EdgeToleranceUnresolved,
            RetainedKind::Shell => AlibreLossCode::TopologyShellUnprojected,
            RetainedKind::Unnamed => AlibreLossCode::SourceRecordNameUnresolved,
        },
        AsmLoss::FaceBoundaryUnstated(_) => AlibreLossCode::TopologyFaceBoundaryUnstated,
        AsmLoss::FacesWithoutSurface { .. } => AlibreLossCode::TopologyFacesNotEmitted,
        AsmLoss::SurfaceUndecoded { .. }
        | AsmLoss::SurfaceDelegatedToMesh { .. }
        | AsmLoss::SurfaceCacheUntyped { .. } => AlibreLossCode::GeometryProceduralSurfaceUntyped,
        AsmLoss::SurfaceFieldsUnprojected { .. } | AsmLoss::BlendSupportPartial { .. } => {
            AlibreLossCode::GeometryProceduralSurfaceFieldsUnprojected
        }
        AsmLoss::CurveUndecoded { .. } => AlibreLossCode::GeometryProceduralCurveUndecoded,
        AsmLoss::CurveApproximated(_) => AlibreLossCode::GeometryProceduralCurveApproximated,
        AsmLoss::PcurveUndecoded { .. } => AlibreLossCode::GeometryPcurveUndecoded,
        AsmLoss::UseCurveIntervalInvalid { .. } => AlibreLossCode::GeometryUseCurveIntervalInvalid,
        AsmLoss::HelixAxisAssumed { .. } => AlibreLossCode::GeometryHelixAxisAssumed,
        AsmLoss::IntersectionWayAssumed { .. } => AlibreLossCode::GeometryIntersectionWayAssumed,
        AsmLoss::TolerantCoedgeExtensionUnsettled { .. }
        | AsmLoss::TolerantCoedgeExtensionTailUnread { .. } => {
            AlibreLossCode::SourceRecordExtensionsUnprojected
        }
        AsmLoss::RecordsUnread(_) | AsmLoss::DuplicateRecordIndices { .. } => {
            AlibreLossCode::SourceStreamsUndecoded
        }
        AsmLoss::PcurveTailFlagsDropped { .. } => AlibreLossCode::SourceRecordExtensionsUnprojected,
        AsmLoss::PcurveIntervalFallback { .. } => AlibreLossCode::GeometryPcurveUndecoded,
        AsmLoss::UnmappedSupportChart { .. } | AsmLoss::SupportPcurveDropped { .. } => {
            AlibreLossCode::GeometrySupportChartUnresolved
        }
    };
    code.note(loss.to_string())
}
