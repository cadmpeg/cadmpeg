// SPDX-License-Identifier: Apache-2.0
//! Binds DXF `ACDSDATA` `ASM_Data` records to ACIS entities and lowers inline
//! SAT and external binary SAB streams through `cadmpeg-asm` into `CadIr`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::HashMap;

use cadmpeg_asm::brep::identity_rewrite::Qualifier;
use cadmpeg_asm::brep::transfer::{transfer_typed, AsmTransferRemainder};
use cadmpeg_asm::brep::{decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelHeader};
use cadmpeg_asm::sat::TextUnits;
use cadmpeg_asm::{sab, sat};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;

use crate::acis;
use crate::acis_scale::{scale_asm_brep, ScaleOutcome};
use crate::loss::DxfLossCode;
use crate::model::{AcdsRecord, AcisEntityKind};

/// Drawing unit context used when converting ACIS/ASM coordinates to mm.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DrawingScale {
    pub(crate) mm_per_unit: f64,
    pub(crate) units_unstated: bool,
}

/// Deterministic handle binder over parsed `ACDSDATA` -> `ACDSRECORD` entries.
pub(crate) struct AcdsBinder<'a> {
    records: &'a [AcdsRecord],
    by_handle: HashMap<u64, Vec<usize>>,
    used: Vec<bool>,
    non_empty_indices: Vec<usize>,
    external_entity_count: usize,
}

impl<'a> AcdsBinder<'a> {
    pub(crate) fn new(records: &'a [AcdsRecord], external_entity_count: usize) -> Self {
        let mut by_handle: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut non_empty_indices = Vec::new();
        for (idx, rec) in records.iter().enumerate() {
            if !rec.asm_data.is_empty() {
                non_empty_indices.push(idx);
                if let Some(h) = rec
                    .entity_handle
                    .as_deref()
                    .and_then(acis::parse_hex_handle)
                {
                    by_handle.entry(h).or_default().push(idx);
                }
            }
        }
        Self {
            records,
            by_handle,
            used: {
                let mut used = Vec::new();
                for _ in 0..records.len() {
                    used.push(false);
                }
                used
            },
            non_empty_indices,
            external_entity_count,
        }
    }

    /// Binds one ACIS entity without inline SAT to its `ACDSRECORD` `ASM_Data`
    /// stream by `entity_handle` (`5` == `320`), then `history_handle` (`350`),
    /// and finally falls back ONLY when there is a single unambiguous external
    /// entity and a single unused non-empty payload without conflicting handles.
    pub(crate) fn bind(
        &mut self,
        entity_handle: Option<&str>,
        history_handle: Option<&str>,
    ) -> Option<&'a [u8]> {
        let ent_h = entity_handle.and_then(acis::parse_hex_handle);
        if let Some(h) = ent_h {
            if let Some(idx) = self.take_matching_handle(h) {
                return self.records.get(idx).map(|rec| rec.asm_data.as_slice());
            }
        }
        let hist_h = history_handle.and_then(acis::parse_hex_handle);
        if let Some(h) = hist_h {
            if let Some(idx) = self.take_matching_handle(h) {
                return self.records.get(idx).map(|rec| rec.asm_data.as_slice());
            }
        }
        if self.external_entity_count == 1 {
            let mut unused = self
                .non_empty_indices
                .iter()
                .copied()
                .filter(|&i| !self.used.get(i).copied().unwrap_or(true));
            if let (Some(idx), None) = (unused.next(), unused.next()) {
                let rec = self.records.get(idx)?;
                let rec_h = rec
                    .entity_handle
                    .as_deref()
                    .and_then(acis::parse_hex_handle);
                let handles_conflict = ent_h.is_some() && rec_h.is_some();
                if !handles_conflict {
                    if let Some(slot) = self.used.get_mut(idx) {
                        *slot = true;
                    }
                    return Some(rec.asm_data.as_slice());
                }
            }
        }
        None
    }

    /// Reports any `ACDSRECORD` `ASM_Data` streams that were never bound to an
    /// ACIS entity in `BLOCKS` or `ENTITIES`.
    pub(crate) fn report_unmatched(&self, losses: &mut Vec<LossNote>) {
        let mut unmatched = 0_usize;
        for &idx in &self.non_empty_indices {
            if !self.used.get(idx).copied().unwrap_or(true) {
                unmatched = unmatched.checked_add(1).unwrap_or(unmatched);
            }
        }
        if unmatched > 0 {
            losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
                "{unmatched} ACDSDATA ASM_Data record(s) did not match any ACIS entity handle"
            )));
        }
    }

    fn take_matching_handle(&mut self, handle: u64) -> Option<usize> {
        let indices = self.by_handle.get(&handle)?;
        for &idx in indices {
            if let Some(slot) = self.used.get_mut(idx) {
                if !*slot {
                    *slot = true;
                    return Some(idx);
                }
            }
        }
        None
    }
}

/// Inputs for decoding one inline SAT or external binary SAB stream.
pub(crate) struct AcisStreamSpec<'a> {
    pub(crate) kind: AcisEntityKind,
    pub(crate) label: &'a str,
    pub(crate) seq: usize,
    pub(crate) bytes: &'a [u8],
    pub(crate) is_binary: bool,
    pub(crate) drawing_scale: DrawingScale,
}

/// Decodes one inline SAT or external binary SAB stream via `cadmpeg-asm`,
/// rescales into canonical millimetres without double-scaling, qualifies IDs
/// per entity, and transfers resulting bodies into `ir`.
pub(crate) fn decode_acis_stream(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    spec: &AcisStreamSpec<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<BodyId>, CodecError> {
    let AcisStreamSpec {
        kind,
        label,
        seq,
        bytes,
        is_binary,
        drawing_scale,
    } = *spec;
    if bytes.is_empty() {
        losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
            "{} {label} carries an empty ACIS payload",
            kind.label()
        )));
        return Ok(Vec::new());
    }

    let mut part_losses = Vec::new();
    let outcome = ctx.run_part(|| {
        if is_binary {
            decode_sab_bytes(ctx, kind, label, bytes, drawing_scale, &mut part_losses)
        } else {
            decode_sat_bytes(ctx, kind, label, bytes, drawing_scale, &mut part_losses)
        }
    })?;
    losses.extend(part_losses);
    let (mut brep, scale_factor) = match outcome {
        Ok(pair) => pair,
        Err(err) => {
            losses.push(
                DxfLossCode::AcisDecodeFailed
                    .note(format!("{} {label} failed to decode: {err}", kind.label())),
            );
            return Ok(Vec::new());
        }
    };

    let Some(mut brep) = brep.take() else {
        return Ok(Vec::new());
    };

    if brep.bodies.is_empty() {
        losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
            "{} {label} decoded zero B-rep bodies",
            kind.label()
        )));
        return Ok(Vec::new());
    }

    match scale_asm_brep(ctx, &mut brep, scale_factor)? {
        ScaleOutcome::Identity | ScaleOutcome::Scaled => {}
        ScaleOutcome::Partial => {
            losses.push(DxfLossCode::AcisDecodePartial.note(format!(
                "{} {label} had chart-dependent pcurves or procedural definitions not rescaled by {scale_factor}",
                kind.label()
            )));
        }
        ScaleOutcome::Refused => {
            losses.push(DxfLossCode::AcisDecodePartial.note(format!(
                "{} {label} refused invalid unit scale factor {scale_factor}",
                kind.label()
            )));
        }
    }

    if kind.is_region() {
        let non_sheet = brep
            .bodies
            .iter()
            .filter(|b| b.kind != BodyKind::Sheet)
            .count();
        if non_sheet > 0 {
            losses.push(DxfLossCode::AcisDecodePartial.note(format!(
                "REGION {label} classified {non_sheet} body(s) as non-sheet"
            )));
        }
    }

    let ns = format!("s{seq}");
    let qualifier = Qualifier::new(cadmpeg_asm::asm_format!("dxf"), &ns);
    let qualified = qualifier.qualify(ctx, brep)?;
    let body_ids: Vec<BodyId> = qualified.bodies.iter().map(|b| b.id.clone()).collect();

    let (_native, remainder) = transfer_typed(ctx, ir, qualified)?;
    report_remainder(kind, label, &remainder, losses);

    Ok(body_ids)
}

fn decode_sat_bytes(
    ctx: &DecodeContext<'_>,
    kind: AcisEntityKind,
    label: &str,
    bytes: &[u8],
    drawing_scale: DrawingScale,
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
            losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
                "{} {label} SAT framing failed: {failure}",
                kind.label()
            )));
            return Ok((None, 1.0));
        }
    };
    for diagnostic in &stream.framing {
        losses.push(DxfLossCode::AcisDecodePartial.note(format!(
            "{} {label} SAT byte {}: {}",
            kind.label(),
            diagnostic.error.offset,
            diagnostic.error.reason
        )));
    }
    // `cadmpeg-asm::sat::parse` converts declared units to cm, and B-rep emission
    // multiplies by 10 -> mm. Unitless SAT stays in raw drawing units.
    let scale_factor = match stream.header.units() {
        TextUnits::Declared(_) => 1.0,
        TextUnits::Unspecified => {
            if !drawing_scale.units_unstated
                && drawing_scale.mm_per_unit > 0.0
                && drawing_scale.mm_per_unit.is_finite()
            {
                drawing_scale.mm_per_unit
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
        cadmpeg_asm::asm_format!("dxf"),
        DecodePurpose::Neutral,
    ) {
        Ok(b) => b,
        Err(err) => {
            if err.is_fatal() {
                return Err(err);
            }
            losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
                "{} {label} SAT B-rep decode failed: {err}",
                kind.label()
            )));
            return Ok((None, scale_factor));
        }
    };
    Ok((Some(brep), scale_factor))
}

fn decode_sab_bytes(
    ctx: &DecodeContext<'_>,
    kind: AcisEntityKind,
    label: &str,
    bytes: &[u8],
    drawing_scale: DrawingScale,
    losses: &mut Vec<LossNote>,
) -> Result<(Option<AsmBrep>, f64), CodecError> {
    let Some(header) = BinaryHeader::parse(bytes) else {
        losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
            "{} {label} SAB binary header is invalid",
            kind.label()
        )));
        return Ok((None, 1.0));
    };
    let Some(stream_start) = header.record_stream_start(bytes) else {
        losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
            "{} {label} SAB binary header has no record stream",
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
            losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
                "{} {label} SAB framing failed: {failure}",
                kind.label()
            )));
            return Ok((None, 1.0));
        }
    };
    if let Some(text) = solved.unread_tail_loss() {
        losses
            .push(DxfLossCode::AcisDecodePartial.note(format!("{} {label}: {text}", kind.label())));
    }
    // DXF SAB streams store raw drawing units and record mm/unit in `header.metadata.scale`.
    // `cadmpeg-asm` multiplies binary SAB lengths by 10 (assuming cm), so rescale by mm_per_unit / 10.
    let mm_per_unit = header
        .metadata
        .scale
        .filter(|s| *s > 0.0 && s.is_finite())
        .or_else(|| {
            (!drawing_scale.units_unstated
                && drawing_scale.mm_per_unit > 0.0
                && drawing_scale.mm_per_unit.is_finite())
            .then_some(drawing_scale.mm_per_unit)
        })
        .unwrap_or(1.0);
    let scale_factor = mm_per_unit / 10.0;

    let brep = match decode_with_header(
        ctx,
        &solved.records,
        bytes,
        Some(&header.metadata),
        "stream",
        cadmpeg_asm::asm_format!("dxf"),
        DecodePurpose::Neutral,
    ) {
        Ok(b) => b,
        Err(err) => {
            if err.is_fatal() {
                return Err(err);
            }
            losses.push(DxfLossCode::AcisDecodeFailed.note(format!(
                "{} {label} SAB B-rep decode failed: {err}",
                kind.label()
            )));
            return Ok((None, scale_factor));
        }
    };
    Ok((Some(brep), scale_factor))
}

fn report_remainder(
    kind: AcisEntityKind,
    label: &str,
    rem: &AsmTransferRemainder,
    losses: &mut Vec<LossNote>,
) {
    if !rem.unbounded_faces.is_empty() {
        losses.push(DxfLossCode::AcisDecodePartial.note(format!(
            "{} {label} has {} unbounded face(s) without loops",
            kind.label(),
            rem.unbounded_faces.len()
        )));
    }
    if !rem.undecoded_procedural_curve_edges.is_empty() {
        losses.push(DxfLossCode::AcisDecodePartial.note(format!(
            "{} {label} has {} edge(s) with undecoded procedural curves",
            kind.label(),
            rem.undecoded_procedural_curve_edges.len()
        )));
    }
    if !rem.approximated_procedural_curve_edges.is_empty() {
        losses.push(DxfLossCode::AcisDecodePartial.note(format!(
            "{} {label} approximated {} procedural curve edge(s)",
            kind.label(),
            rem.approximated_procedural_curve_edges.len()
        )));
    }
    if !rem.withheld.is_empty() {
        losses.push(DxfLossCode::AcisDecodePartial.note(format!(
            "{} {label} withheld {} unsupported ASM record(s)",
            kind.label(),
            rem.withheld.len()
        )));
    }
    if !rem.stats.missing_face_surface_kinds.is_empty() {
        losses.push(DxfLossCode::AcisDecodePartial.note(format!(
            "{} {label} has faces missing surface carriers",
            kind.label()
        )));
    }
}
