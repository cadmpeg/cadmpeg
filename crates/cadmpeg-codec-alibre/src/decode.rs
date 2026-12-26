// SPDX-License-Identifier: Apache-2.0
//! Decode of an Alibre part: the ACIS body of `SAB_DATA`.

use std::collections::BTreeMap;

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::loss::{retain_records, settle_losses, SettledLoss};
use cadmpeg_asm::brep::transfer::transfer_into_ir;
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_asm::sab;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::projection::project_layer;
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{DecodeParts, GivenUpPart};

use crate::autograph::Autograph;
use crate::container::{
    AlibreContainer, DocumentKind, AUTOGRAPH_STREAM, HOLE_STREAM, LIGHT_CONFIGURATION_STREAM,
    PARAMETER_STREAM, PROPERTIES_STREAM, SAB_STREAM, STEP_STREAM, VERSION_STREAM,
};
use crate::dialect::registry_ids::FORMAT;
use crate::dialect::{classify, kernel_stream, Classification, KernelStream};
use crate::history::History;
use crate::loss::AlibreLossCode;
use crate::parameter_stream::is_carried;
use crate::presentation::Settings;
use crate::properties::StepDocumentProperties;

/// Millimetres per ASM model-space length unit: the shared binary reader
/// reads every length in centimetres, and an Alibre header states that unit
/// as its scale (`alibre.md` §2.1).
use cadmpeg_asm::nurbs::reader::LEN_TO_MM as HEADER_SCALE_TO_MM;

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
    losses.extend(
        removed
            .loss_text()
            .map(|text| AlibreLossCode::SourceRecordExtensionsUnprojected.note(text)),
    );
    let undecoded_at = losses.len();
    let step = container.stream(ctx, STEP_STREAM)?;
    let parsed_part = match crate::part21::parse(ctx, step.window()) {
        Ok(part) => {
            if let Some(message) = part.unread.message() {
                losses.push(AlibreLossCode::HistoryRecordUnread.note(message));
            }
            facts.configurations = crate::configurations::stated(&part);
            if facts.wants_elements {
                facts.elements.datums = crate::assembly::datums(&part);
            }
            Some(part)
        }
        Err(CodecError::Malformed(reason)) => {
            losses.push(AlibreLossCode::HistoryStreamUnread.note(format!(
                "the STEP_DATA stream is not read as a feature history: {reason}"
            )));
            None
        }
        Err(error) => return Err(error),
    };
    let history = match parsed_part.as_ref() {
        Some(part) => match crate::history::read(part) {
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
        },
        None => None,
    };
    let own_version = match container.stream(ctx, VERSION_STREAM) {
        Ok(stream) => crate::references::version(stream),
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => None,
    };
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
    let prop_meta = match (
        parsed_part.as_ref(),
        container.stream(ctx, PROPERTIES_STREAM),
    ) {
        (Some(part), Ok(stream)) => {
            crate::properties::read_and_verify(stream, part, DocumentKind::Part)
        }
        (_, Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
        _ => None,
    };
    let light_config_carried = match (
        parsed_part.as_ref(),
        container.stream(ctx, LIGHT_CONFIGURATION_STREAM),
    ) {
        (Some(part), Ok(stream)) => {
            crate::light_config::is_carried(stream, part, DocumentKind::Part)
        }
        (_, Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
        _ => false,
    };
    let hole_carried = match (history.as_ref(), container.stream(ctx, HOLE_STREAM)) {
        (Some(history), Ok(stream)) => crate::hole_stream::is_carried(stream, history),
        (_, Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
        _ => false,
    };
    let step_props = parsed_part
        .as_ref()
        .map(crate::properties::step_document_properties)
        .unwrap_or_default();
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
    let parameters_carried = container
        .stream(ctx, PARAMETER_STREAM)
        .ok()
        .is_some_and(|stream| is_carried(stream, &decoded.ir.design.parameters));
    let mut carried = Vec::new();
    if parameters_carried {
        carried.push(PARAMETER_STREAM);
    }
    if prop_meta.is_some() {
        carried.push(PROPERTIES_STREAM);
    }
    if version_carried {
        carried.push(VERSION_STREAM);
    }
    if light_config_carried {
        carried.push(LIGHT_CONFIGURATION_STREAM);
    }
    if hole_carried {
        carried.push(HOLE_STREAM);
    }
    if let Some(note) = container.undecoded_streams_loss(ctx, &carried) {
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

fn from_kernel(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    classification: Classification,
    (kernel, brep): (&KernelStream, AsmBrep),
    mut losses: Vec<LossNote>,
    digest: Sha256Digest,
    (history, doc_meta): (Option<(&History, Option<Autograph>)>, PartDocumentMeta),
) -> Result<Decoded, CodecError> {
    let header = &kernel.header.metadata;
    losses.extend(classification.kernel_loss());
    let mut ir = new_ir_with_attributes(classification, Some(kernel), doc_meta.attributes)?;
    if let Some(scale) = header.scale {
        if (scale - HEADER_SCALE_TO_MM).abs() > HEADER_SCALE_TOLERANCE {
            losses.push(AlibreLossCode::HeaderScaleUnverified.note(format!(
                "the SAB_DATA header scale is {scale}, not the {HEADER_SCALE_TO_MM} millimetres per unit the decoder reads every length in; lengths may be off by the ratio"
            )));
        }
    }
    let diagnostics = header.apply_to(&mut ir.tolerances);
    for field in diagnostics.unreadable_fields {
        losses.push(AlibreLossCode::HeaderMetadataUnresolved.note(format!(
            "SAB_DATA binary header {field} is unreadable; independent records retained"
        )));
    }
    for (name, value) in diagnostics.invalid_tolerances {
        losses.push(AlibreLossCode::HeaderToleranceUnresolved.note(format!(
            "header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
        )));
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

fn kernel_loss(loss: SettledLoss<'_>) -> LossNote {
    let code = match loss {
        SettledLoss::VertexToleranceUnresolved => AlibreLossCode::VertexToleranceUnresolved,
        SettledLoss::EdgeToleranceUnresolved => AlibreLossCode::EdgeToleranceUnresolved,
        SettledLoss::ShellUnprojected => AlibreLossCode::TopologyShellUnprojected,
        SettledLoss::RecordNameUnresolved => AlibreLossCode::SourceRecordNameUnresolved,
        SettledLoss::FaceBoundaryUnstated(_) => AlibreLossCode::TopologyFaceBoundaryUnstated,
        SettledLoss::FacesWithoutSurface { .. } => AlibreLossCode::TopologyFacesNotEmitted,
        SettledLoss::SurfaceUndecoded { .. }
        | SettledLoss::SurfaceDelegatedToMesh { .. }
        | SettledLoss::SurfaceCacheUntyped { .. } => {
            AlibreLossCode::GeometryProceduralSurfaceUntyped
        }
        SettledLoss::SurfaceFieldsUnprojected { .. } => {
            AlibreLossCode::GeometryProceduralSurfaceFieldsUnprojected
        }
        SettledLoss::CurveUndecoded { .. } => AlibreLossCode::GeometryProceduralCurveUndecoded,
        SettledLoss::CurveApproximated(_) => AlibreLossCode::GeometryProceduralCurveApproximated,
        SettledLoss::PcurveUndecoded { .. } => AlibreLossCode::GeometryPcurveUndecoded,
        SettledLoss::UseCurveIntervalInvalid { .. } => {
            AlibreLossCode::GeometryUseCurveIntervalInvalid
        }
        SettledLoss::BlendSupportPartial { .. } => AlibreLossCode::GeometryBlendSupportPartial,
        SettledLoss::HelixAxisAssumed { .. } => AlibreLossCode::GeometryHelixAxisAssumed,
        SettledLoss::TolerantCoedgeExtensionUnsettled { .. } => {
            AlibreLossCode::GeometryTolerantCoedgeExtensionUnsettled
        }
        SettledLoss::TolerantCoedgeExtensionTailUnread { .. } => {
            AlibreLossCode::GeometryTolerantCoedgeExtensionTailUnread
        }
        SettledLoss::RecordsUnread { .. } => AlibreLossCode::KernelRecordsUnread,
        SettledLoss::UnmappedSupportChart { .. } => AlibreLossCode::GeometrySupportChartUnresolved,
    };
    code.note(loss.to_string())
}
