// SPDX-License-Identifier: Apache-2.0
//! Decode of an Alibre part: the ACIS body of `SAB_DATA`.

use std::collections::BTreeMap;

use cadmpeg_asm::brep::transfer::{transfer_into_ir, AsmTransferRemainder};
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::{KernelHeader, RefWidth};
use cadmpeg_asm::{acis_header, sab};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::DecodeParts;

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
    decode_part_with_datums(ctx, token, root, container, None)
}

pub(crate) fn decode_part_with_datums<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &AlibreContainer<'a>,
    mut datums: Option<(
        &mut crate::assembly::Datums,
        &mut std::collections::BTreeSet<String>,
    )>,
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
            if let Some((values, _)) = &mut datums {
                **values = crate::assembly::datums(&part);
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
        Err(error @ CodecError::ResourceLimit(_)) if datums.is_some() => return Err(error),
        Err(_) => None,
    };
    let face_source = datums.is_some().then(|| autograph.clone()).flatten();
    let mut decoded = from_kernel(
        ctx,
        token,
        classification,
        (&kernel, brep),
        losses,
        digest,
        history.as_ref().map(|history| (history, autograph)),
    )?;
    if let (Some((values, split)), Some(source)) = (datums, face_source) {
        let (faces, pieces) = crate::faces::datums(&decoded.ir, &source);
        values.extend(faces);
        *split = pieces;
    }
    let parameters_carried = container
        .stream(ctx, PARAMETER_STREAM)
        .ok()
        .is_some_and(|stream| is_carried(stream, &decoded.ir.design.parameters));
    if let Some(note) = container.undecoded_streams_loss(ctx, parameters_carried) {
        decoded.body.losses.insert(undecoded_at, note);
    }
    for part in withheld {
        let note = part.commit(ctx, &mut decoded.ir, &mut decoded.source_fidelity)?;
        decoded.body.losses.push(note);
    }
    Ok(decoded)
}

pub(crate) fn decode_kernel_stream(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    kernel: &KernelStream,
) -> Result<(AsmBrep, sab::ExtendedBaseRemoval), CodecError> {
    let header = &kernel.header;
    let limit = acis_header::solved_record_limit_with_header(bytes, header);
    let framed = sab::frame_for_header(
        ctx,
        bytes,
        kernel.records_at,
        limit.unwrap_or(bytes.len()),
        RefWidth::Four,
        &header.metadata,
        limit.is_none(),
    );
    let mut records = framed.map_err(|failure| {
        failure.into_codec_error(ctx, |error| {
            CodecError::malformed(format_args!("ACIS SAB framing failed: {error}"))
        })
    })?;
    let removed = sab::normalize_extended_base(&mut records, header.metadata.save_format_version);
    let brep = decode_with_header(
        ctx,
        &records,
        bytes,
        Some(&header.metadata),
        SAB_STREAM,
        cadmpeg_asm::asm_format!("alibre"),
        DecodePurpose::Model,
    )?;
    Ok((brep, removed))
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
    for record in &brep.unknowns {
        if let Some(note) = unknown_record_loss(record.id().as_str()) {
            losses.push(note);
        }
    }
    let (
        _,
        AsmTransferRemainder {
            unknowns,
            stats,
            annotation_records,
            unbounded_faces,
            withheld: _,
            undecoded_procedural_curve_edges: _,
            approximated_procedural_curve_edges: _,
        },
    ) = transfer_into_ir(ctx, &mut ir, token, brep)?;
    for face in &unbounded_faces {
        losses.push(AlibreLossCode::TopologyFaceBoundaryUnstated.note(format!(
            "face record {} states no loop on a {}, which no face covers whole: face {} is stated partial",
            face.record_index,
            face.surface_kind,
            face.face.as_str()
        )));
    }
    let geometry_transferred = !(ir.geometry.surfaces.is_empty()
        && ir.geometry.points.is_empty()
        && ir.geometry.faces.is_empty());
    if !geometry_transferred {
        losses.push(
            AlibreLossCode::GeometryFramedWithoutCarriers
                .note("the stream framed but its records decoded no surfaces, points, or faces"),
        );
    }
    if stats.unknown_surface_faces() > 0 {
        losses.push(
            AlibreLossCode::GeometryProceduralSurfaceUntyped.note(format!(
                "{} face(s) rest on procedural surface constructions without a decoded carrier",
                stats.unknown_surface_faces()
            )),
        );
    }
    if let Some(count) = stats
        .other_record_kinds
        .get("cached-procedural-surface-untyped")
    {
        losses.push(
            AlibreLossCode::GeometryProceduralSurfaceUntyped.note(format!(
            "{count} surface construction(s) are untyped; solved caches and source records retained"
        )),
        );
    }
    if let Some(count) = stats
        .other_record_kinds
        .get("procedural-surface-fields-unprojected")
    {
        losses.push(
            AlibreLossCode::GeometryProceduralSurfaceFieldsUnprojected.note(format!(
                "{count} blend construction(s) decode without their native fields: the revision-0 integer and double, calibrated enum, side support kinds, locations and bounds, subtype bounds, fit tolerances, discontinuity arrays, and trailing curve slot and Booleans"
            )),
        );
    }
    if stats.undecoded_pcurve_refs() > 0 {
        let kinds = stats
            .undecoded_pcurve_kinds
            .iter()
            .map(|(kind, count)| format!("{kind}={count}"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(AlibreLossCode::GeometryPcurveUndecoded.note(format!(
            "{} coedge(s) name a pcurve record with no decodable 2D carrier; those coedges carry no pcurve. Source kinds: {kinds}",
            stats.undecoded_pcurve_refs()
        )));
    }
    if stats.helix_axes_assumed > 0 {
        losses.push(AlibreLossCode::GeometryHelixAxisAssumed.note(format!(
            "{} helix curve record(s) store the zero vector as the axis; stored center, major, minor and pitch vectors, apex factor and interval retained; axis stated as the unit vector of the stored major x minor",
            stats.helix_axes_assumed
        )));
    }
    let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
    coverage.record(crate::coverage::UNKNOWN_RECORDS, unknowns.len());
    coverage.record(
        crate::coverage::UNKNOWN_SURFACE_FACES,
        stats.unknown_surface_faces(),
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
    let mut streams = BTreeMap::new();
    for record in annotation_records {
        let stream = streams.entry(record.stream).or_insert_with_key(|name| {
            StreamHandle::new(cadmpeg_ir::stream_name!("alibre:").with_suffix(name))
        });
        annotations.note(&record.id, stream, record.offset, Some(record.tag.as_str()));
        for field in record.derived_fields {
            annotations
                .derived(&record.id, field)
                .map_err(CodecError::from)?;
        }
    }
    let untyped = unknowns
        .iter()
        .filter(|record| {
            let id = record.id().as_str();
            !id.contains(":brep:tvertex#") && !id.contains(":brep:tedge#")
        })
        .map(|record| record.id().clone())
        .collect::<Vec<_>>();
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations.build(), digest);
    source_fidelity.attach_native_unknown_records(&mut ir, FORMAT, unknowns, ctx)?;
    for id in untyped {
        source_fidelity.mark_untyped(id.as_str(), [ArenaClass::Model])?;
    }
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
            Ok(()) => {}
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

/// The loss a retained source record states, by the class of the record the
/// shared decoder could not project.
fn unknown_record_loss(id: &str) -> Option<LossNote> {
    let (code, message) = if id.contains(":brep:tvertex#") {
        (AlibreLossCode::VertexToleranceUnresolved,
            "evaluated vertex tolerance is not positive and finite; tolerance left unset; source record retained")
    } else if id.contains(":brep:tedge#") {
        (AlibreLossCode::EdgeToleranceUnresolved,
            "edge tolerance is not positive and finite; tolerance left unset; source record retained")
    } else if id.contains(":brep:shell#") {
        (AlibreLossCode::TopologyShellUnprojected,
            "shell has no admissible members or owner; shell omitted from region references; source record retained")
    } else if id.contains(":brep:face#") {
        (AlibreLossCode::TopologyFaceOwnerUnprojected,
            "standalone source face has no shell owner required by the IR; face omitted; source record retained")
    } else if id.contains(":brep:untyped-record#") {
        (AlibreLossCode::SourceRecordNameUnresolved,
            "record name has no leading component; identity uses its record-table index; source record retained")
    } else {
        return None;
    };
    Some(code.note(message))
}

fn unresolved_tolerance(name: &str, value: f64) -> LossNote {
    AlibreLossCode::HeaderToleranceUnresolved.note(format!(
        "header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        classify, decode_kernel_stream, from_kernel, kernel_stream, unknown_record_loss,
        AlibreContainer, DecodeContext, Sha256Digest, SAB_STREAM,
    };
    use crate::loss::AlibreLossCode;

    /// Each retained-record class the shared decoder reports maps to its own
    /// code, and any other record states no loss.
    #[test]
    fn retained_records_map_to_their_loss_codes() {
        for (id, code) in [
            (
                "alibre:brep:tvertex#4",
                AlibreLossCode::VertexToleranceUnresolved,
            ),
            (
                "alibre:brep:tedge#7",
                AlibreLossCode::EdgeToleranceUnresolved,
            ),
            (
                "alibre:brep:shell#3",
                AlibreLossCode::TopologyShellUnprojected,
            ),
            (
                "alibre:brep:face#9",
                AlibreLossCode::TopologyFaceOwnerUnprojected,
            ),
            (
                "alibre:brep:untyped-record#12",
                AlibreLossCode::SourceRecordNameUnresolved,
            ),
        ] {
            let note = unknown_record_loss(id).expect(id);
            assert_eq!(note.code, code.kind(), "{id}");
            assert_eq!(note.severity, code.note("").severity, "{id}");
        }
        assert!(unknown_record_loss("alibre:brep:lump#2").is_none());
    }

    /// The decode charges one note for the helix axes the shared decoder
    /// states, and none when it states none.
    #[test]
    fn assumed_helix_axes_are_charged() {
        use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
        let bytes: &[u8] = include_bytes!("../../../corpus/alibre/box.AD_PRT");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let sab = container.stream(&ctx, SAB_STREAM).unwrap();
        let kernel = kernel_stream(sab.window()).unwrap();
        for (assumed, reported) in [(0, false), (3, true)] {
            let (mut brep, _) = decode_kernel_stream(&ctx, sab.window(), &kernel).unwrap();
            brep.stats.helix_axes_assumed = assumed;
            let decoded = from_kernel(
                &ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::AlibreCodec),
                classify(Some(&kernel)),
                (&kernel, brep),
                Vec::new(),
                Sha256Digest::digest(bytes),
                None,
            )
            .unwrap();
            assert_eq!(
                decoded.body.losses.iter().any(|loss| loss.code
                    == AlibreLossCode::GeometryHelixAxisAssumed.kind()
                    && loss.message.starts_with("3 helix curve record(s) ")),
                reported
            );
        }
    }
}
