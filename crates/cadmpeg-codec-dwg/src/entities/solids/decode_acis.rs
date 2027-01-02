// SPDX-License-Identifier: Apache-2.0
//! Bridges extracted DWG ACIS/ASM streams into `cadmpeg-asm`, applies exact
//! unit rescaling, qualifies identities per entity handle, and transfers the
//! resulting B-rep into neutral [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_asm::brep::identity_rewrite::Qualifier;
use cadmpeg_asm::brep::transfer::transfer_typed;
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelHeader};
use cadmpeg_asm::sat::TextUnits;
use cadmpeg_asm::{sab, sat};
use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::ModelEvaluationPass;
use cadmpeg_ir::eval::carrier_ends::pcurve_image_comparisons;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::ids::{BodyId, PcurveId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::CadIr;

use crate::entities::solids::parser::{AcisPayload, SolidEntityKind};
use crate::entities::solids::scale::{scale_asm_brep, ScaleOutcome};
use crate::loss::DwgLossCode;

/// Summary of one decoded ACIS/ASM stream transferred into `CadIr`.
pub(crate) struct DecodedStreamSummary {
    pub(crate) body_ids: Vec<BodyId>,
    pub(crate) wire_body_count: usize,
    pub(crate) region_non_sheet: usize,
}

/// Drawing unit context used when resolving ACIS/ASM coordinates to millimetres.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DrawingScale {
    pub(crate) mm_per_unit: f64,
    pub(crate) units_unstated: bool,
}

/// Output sinks for decoding a single ACIS/ASM stream.
pub(crate) struct SolidSink<'a> {
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) given_up: &'a mut Vec<GivenUpPart>,
}

/// Decodes one SAT v1 or SAB v2 payload through `cadmpeg-asm` and transfers its
/// neutral topology and geometry into `ir`.
pub(crate) fn decode_acis_stream(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    handle: u64,
    kind: SolidEntityKind,
    payload: &AcisPayload,
    drawing_scale: DrawingScale,
    sink: SolidSink<'_>,
) -> Result<Option<DecodedStreamSummary>, CodecError> {
    let SolidSink { losses, given_up } = sink;
    let drawing_mm_per_unit = drawing_scale.mm_per_unit;
    let drawing_units_unstated = drawing_scale.units_unstated;
    let bytes = match payload {
        AcisPayload::Empty | AcisPayload::ExternalAcDs => return Ok(None),
        AcisPayload::SatV1(b) | AcisPayload::SabV2(b) => b.as_slice(),
    };
    if bytes.is_empty() {
        return Ok(None);
    }

    let prepared = ctx.run_part(|| {
        let (mut brep, scale_factor) = match payload {
            AcisPayload::SatV1(_) => decode_sat_bytes(
                ctx,
                handle,
                kind,
                bytes,
                drawing_mm_per_unit,
                drawing_units_unstated,
                losses,
            )?,
            AcisPayload::SabV2(_) => decode_sab_bytes(
                ctx,
                handle,
                kind,
                bytes,
                drawing_mm_per_unit,
                drawing_units_unstated,
                losses,
            )?,
            AcisPayload::Empty | AcisPayload::ExternalAcDs => return Ok(None),
        };

        let Some(mut brep) = brep.take() else {
            return Ok(None);
        };

        if brep.bodies.is_empty() {
            losses.push(DwgLossCode::SolidEmpty.note(format!(
                "{} handle 0x{handle:x} contains no B-rep bodies",
                kind.label()
            )));
            return Ok(None);
        }

        match scale_asm_brep(ctx, &mut brep, scale_factor)? {
            ScaleOutcome::Identity | ScaleOutcome::Scaled => {}
            ScaleOutcome::Partial => {
                losses.push(DwgLossCode::AcisScaleUnapplied.note(format!(
                    "{} handle 0x{handle:x} had chart-dependent pcurves or procedural definitions that were not rescaled by {scale_factor}",
                    kind.label()
                )));
            }
            ScaleOutcome::Refused => {
                losses.push(DwgLossCode::AcisScaleUnapplied.note(format!(
                    "{} handle 0x{handle:x} refused invalid unit scale factor {scale_factor}",
                    kind.label()
                )));
            }
        }

        let region_non_sheet = if kind.is_region() {
            brep.bodies
                .iter()
                .filter(|b| b.kind != BodyKind::Sheet)
                .count()
        } else {
            0
        };
        let wire_body_count = brep
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Wire)
            .count();

        let ns = format!("h{handle:x}");
        let qualifier = Qualifier::new(cadmpeg_asm::asm_format!("dwg"), &ns);
        let qualified = qualifier.qualify(ctx, brep)?;
        Ok(Some((qualified, wire_body_count, region_non_sheet)))
    })?;

    let (qualified, wire_body_count, region_non_sheet) = match prepared {
        Ok(Some(value)) => value,
        Ok(None) => return Ok(None),
        Err(error) => {
            let reason = error.to_string();
            let part = Part::at("dwg", "solid-entity", handle, bytes, [ArenaClass::Model])
                .named(format!("{}-0x{handle:x}", kind.label()))
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
                "{} handle 0x{handle:x} ACIS/ASM decode failed: {reason}",
                kind.label()
            )));
            return Ok(None);
        }
    };
    let body_ids: Vec<BodyId> = qualified.bodies.iter().map(|b| b.id.clone()).collect();

    let (_native, remainder) = transfer_typed(ctx, ir, qualified)?;
    report_remainder(handle, kind, &remainder, losses);

    Ok(Some(DecodedStreamSummary {
        body_ids,
        wire_body_count,
        region_non_sheet,
    }))
}

fn decode_sat_bytes(
    ctx: &DecodeContext<'_>,
    handle: u64,
    kind: SolidEntityKind,
    bytes: &[u8],
    drawing_mm_per_unit: f64,
    drawing_units_unstated: bool,
    losses: &mut Vec<LossNote>,
) -> Result<(Option<AsmBrep>, f64), CodecError> {
    let stream = match sat::parse(ctx, bytes) {
        Ok(s) => s,
        Err(failure) => {
            if matches!(
                failure,
                cadmpeg_asm::stream_error::StreamFailure::Resource(_)
                    | cadmpeg_asm::stream_error::StreamFailure::Operation(_)
            ) {
                return Err(failure.into_codec_error(ctx, CodecError::malformed));
            }
            losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
                "{} handle 0x{handle:x} SAT framing failed: {failure}",
                kind.label()
            )));
            return Ok((None, 1.0));
        }
    };
    for diagnostic in &stream.framing {
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} SAT byte {}: {}",
            kind.label(),
            diagnostic.error.offset,
            diagnostic.error.reason
        )));
    }
    // `cadmpeg-asm::sat::parse` converts declared units to cm, and B-rep emission multiplies by 10 -> mm.
    // Unitless SAT (save format < 200 or -1) stays in raw drawing units.
    let scale_factor = match stream.header.units() {
        TextUnits::Declared(_) => 1.0,
        TextUnits::Unspecified => {
            if !drawing_units_unstated
                && drawing_mm_per_unit > 0.0
                && drawing_mm_per_unit.is_finite()
            {
                drawing_mm_per_unit
            } else {
                1.0
            }
        }
    };
    let header: KernelHeader = stream.header.as_kernel_header();
    let brep = match decode_with_header(
        ctx,
        &stream.records,
        bytes,
        Some(&header),
        "stream",
        cadmpeg_asm::asm_format!("dwg"),
        DecodePurpose::Neutral,
    ) {
        Ok(b) => b,
        Err(err) => {
            if err.is_fatal() {
                return Err(err);
            }
            losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
                "{} handle 0x{handle:x} SAT B-rep decode failed: {err}",
                kind.label()
            )));
            return Ok((None, scale_factor));
        }
    };
    Ok((Some(brep), scale_factor))
}

fn decode_sab_bytes(
    ctx: &DecodeContext<'_>,
    handle: u64,
    kind: SolidEntityKind,
    bytes: &[u8],
    drawing_mm_per_unit: f64,
    drawing_units_unstated: bool,
    losses: &mut Vec<LossNote>,
) -> Result<(Option<AsmBrep>, f64), CodecError> {
    let Some(header) = BinaryHeader::parse(bytes) else {
        losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
            "{} handle 0x{handle:x} SAB binary header is invalid",
            kind.label()
        )));
        return Ok((None, 1.0));
    };
    let Some(stream_start) = header.record_stream_start(bytes) else {
        losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
            "{} handle 0x{handle:x} SAB binary header has no record stream",
            kind.label()
        )));
        return Ok((None, 1.0));
    };
    let solved = match sab::frame_solved(ctx, bytes, stream_start, &header) {
        Ok(s) => s,
        Err(failure) => {
            if matches!(
                failure,
                cadmpeg_asm::stream_error::StreamFailure::Resource(_)
                    | cadmpeg_asm::stream_error::StreamFailure::Operation(_)
            ) {
                return Err(failure.into_codec_error(ctx, CodecError::malformed));
            }
            losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
                "{} handle 0x{handle:x} SAB framing failed: {failure}",
                kind.label()
            )));
            return Ok((None, 1.0));
        }
    };
    if let Some(text) = solved.unread_tail_loss() {
        losses.push(
            DwgLossCode::AcisDecodePartial
                .note(format!("{} handle 0x{handle:x}: {text}", kind.label())),
        );
    }
    // DWG SAB streams store raw drawing units and record mm/unit in `header.metadata.scale`.
    // `cadmpeg-asm` multiplies binary SAB lengths by 10 (assuming cm), so rescale by mm_per_unit / 10.
    let mm_per_unit = header
        .metadata
        .scale
        .filter(|s| *s > 0.0 && s.is_finite())
        .or_else(|| {
            (!drawing_units_unstated
                && drawing_mm_per_unit > 0.0
                && drawing_mm_per_unit.is_finite())
            .then_some(drawing_mm_per_unit)
        })
        .unwrap_or(1.0);
    let scale_factor = mm_per_unit / 10.0;

    let brep = match decode_with_header(
        ctx,
        &solved.records,
        bytes,
        Some(&header.metadata),
        "stream",
        cadmpeg_asm::asm_format!("dwg"),
        DecodePurpose::Neutral,
    ) {
        Ok(b) => b,
        Err(err) => {
            if err.is_fatal() {
                return Err(err);
            }
            losses.push(DwgLossCode::AcisDecodeFailed.note(format!(
                "{} handle 0x{handle:x} SAB B-rep decode failed: {err}",
                kind.label()
            )));
            return Ok((None, scale_factor));
        }
    };
    Ok((Some(brep), scale_factor))
}

fn report_remainder(
    handle: u64,
    kind: SolidEntityKind,
    rem: &cadmpeg_asm::brep::transfer::AsmTransferRemainder,
    losses: &mut Vec<LossNote>,
) {
    if !rem.unbounded_faces.is_empty() {
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} has {} unbounded face(s) without loops",
            kind.label(),
            rem.unbounded_faces.len()
        )));
    }
    if !rem.undecoded_procedural_curve_edges.is_empty() {
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} has {} edge(s) with undecoded procedural curves",
            kind.label(),
            rem.undecoded_procedural_curve_edges.len()
        )));
    }
    if !rem.approximated_procedural_curve_edges.is_empty() {
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} approximated {} procedural curve edge(s)",
            kind.label(),
            rem.approximated_procedural_curve_edges.len()
        )));
    }
    if !rem.withheld.is_empty() {
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} withheld {} unsupported ASM record(s)",
            kind.label(),
            rem.withheld.len()
        )));
    }
    if !rem.stats.missing_face_surface_kinds.is_empty() {
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} has faces missing surface carriers",
            kind.label()
        )));
    }
}

#[derive(Default)]
struct DropSummary {
    uses: usize,
    carriers: usize,
    max_mismatch: f64,
    non_finite: bool,
}

/// Omits coedge parameter curves whose surface image misses the edge vertices
/// beyond the neutral coincidence allowance, using the shared `cadmpeg-ir`
/// comparison helper. Edges retain their 3D curves and vertices; only
/// unreferenced parameter-curve carriers are dropped.
pub(crate) fn omit_inconsistent_pcurves(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sources: &[(String, SolidEntityKind, u64)],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.geometry.pcurves.is_empty() || sources.is_empty() {
        return Ok(());
    }

    let source_for = |id: &str| -> Option<usize> {
        sources
            .iter()
            .position(|(prefix, _, _)| id.starts_with(prefix.as_str()))
    };

    let mut failing: HashMap<String, (usize, f64)> = HashMap::new();
    {
        let index = ModelIndex::new_model_only(ir);
        let evaluations = ModelEvaluationPass::new();
        let widened = BTreeMap::new();
        pcurve_image_comparisons(
            ctx,
            &index,
            &evaluations,
            &widened,
            cadmpeg_core::parallelism(),
            |comparison| {
                if !comparison.agrees {
                    if let Some(src_idx) = source_for(comparison.subject) {
                        failing.insert(
                            comparison.subject.to_owned(),
                            (src_idx, comparison.mismatch),
                        );
                    }
                }
            },
        )?;
    }

    if failing.is_empty() {
        return Ok(());
    }

    let mut summaries: BTreeMap<usize, DropSummary> = BTreeMap::new();
    for coedge in &mut ir.geometry.coedges {
        if let Some((src_idx, mismatch)) = failing.get(coedge.id.as_str()) {
            let entry = summaries.entry(*src_idx).or_default();
            entry.uses = entry
                .uses
                .checked_add(coedge.pcurves.len())
                .ok_or_else(|| {
                    CodecError::Malformed("omitted pcurve use count overflow".to_owned())
                })?;
            if mismatch.is_finite() {
                entry.max_mismatch = entry.max_mismatch.max(*mismatch);
            } else {
                entry.non_finite = true;
            }
            coedge.pcurves.clear();
        }
    }

    let mut referenced: HashSet<PcurveId> = HashSet::new();
    for coedge in &ir.geometry.coedges {
        for use_ in &coedge.pcurves {
            referenced.insert(use_.pcurve.clone());
        }
    }
    for loop_ in &ir.geometry.loops {
        for use_ in loop_.vertex_pcurves() {
            referenced.insert(use_.pcurve.clone());
        }
    }
    for surface in &ir.geometry.procedural_surfaces {
        if let ProceduralSurfaceDefinition::CurveBounded {
            boundary_pcurves, ..
        } = surface.definition()
        {
            for id in boundary_pcurves {
                referenced.insert(id.clone());
            }
        }
    }

    let mut carrier_overflow = false;
    ir.geometry.pcurves.retain(|pcurve| {
        if referenced.contains(&pcurve.id) {
            return true;
        }
        if let Some(src_idx) = source_for(pcurve.id.as_str()) {
            let entry = summaries.entry(src_idx).or_default();
            if let Some(next) = entry.carriers.checked_add(1) {
                entry.carriers = next;
            } else {
                carrier_overflow = true;
            }
            false
        } else {
            true
        }
    });
    if carrier_overflow {
        return Err(CodecError::Malformed(
            "omitted pcurve carrier count overflow".to_owned(),
        ));
    }

    for (src_idx, summary) in summaries {
        if summary.uses == 0 && summary.carriers == 0 {
            continue;
        }
        let Some((_, kind, handle)) = sources.get(src_idx) else {
            continue;
        };
        let mismatch_text = if summary.non_finite {
            "non-finite".to_owned()
        } else {
            format!("{:.6} mm", summary.max_mismatch)
        };
        losses.push(DwgLossCode::AcisDecodePartial.note(format!(
            "{} handle 0x{handle:x} omitted {} coedge pcurve use(s) ({} pcurve carrier(s)) \
             whose surface image misses the edge vertices (max mismatch {mismatch_text})",
            kind.label(),
            summary.uses,
            summary.carriers
        )));
    }

    Ok(())
}
