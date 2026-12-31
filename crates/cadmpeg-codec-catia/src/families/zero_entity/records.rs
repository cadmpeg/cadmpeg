// SPDX-License-Identifier: Apache-2.0
//!
//! Decodes analytic (plane, cylinder, cone, torus) and inline non-rational
//! NURBS surface carriers from a zero-entity record stream.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Zero-entity `a9 03` stream surface decoders.
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::decode::{DecodeContext, View};

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal, PositiveReal};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::ops::Range;

use crate::layout::a9_03_frame as a9_03;
use crate::layout::zero_entity_edge_stride_5e1a as edge_5e1a;
use crate::layout::zero_entity_pcurve_2171 as pcurve_2171;
use crate::layout::zero_entity_vertex_owner_5d06 as vertex_5d06;
use crate::wire::bytes::{f64_le, f64_point, f64_vector};

/// The element at one-based `ordinal` in `records`.
pub(crate) fn by_ordinal<T>(records: &[T], ordinal: u32) -> Option<&T> {
    records.get(usize::try_from(ordinal.checked_sub(1)?).ok()?)
}

/// A directly decoded analytic carrier in the zero-entity `a9 03` stream.
#[derive(Debug, Clone)]
pub(in crate::families::zero_entity) struct ZeroEntitySurface {
    pub(super) pos: usize,
    pub(super) geometry: SurfaceGeometry,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ZeroEntitySupportOccurrence {
    pub(crate) pos: usize,
    pub(crate) record_ordinal: u32,
    pub(crate) tag: [u8; 2],
    /// Face-local support slot stored by the framed token at record offset 12.
    pub(crate) face_local_slot: u32,
    pub(crate) uv_endpoints: Option<[[FiniteReal; 2]; 2]>,
    pub(crate) pcurve: Option<PcurveGeometry>,
    pub(crate) model_curve: Option<CurveGeometry>,
    pub(crate) model_curve_construction: Option<ProceduralCurveDefinition>,
    pub(crate) model_parameters: Option<[FiniteReal; 2]>,
    pub(crate) model_midpoint: Option<FinitePoint3>,
    pub(crate) model_endpoints: Option<[FinitePoint3; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ZeroEntitySupportRun {
    pub(crate) carrier_pos: usize,
    pub(crate) carrier_record_ordinal: u32,
    pub(crate) face: Option<ZeroEntityFace>,
    pub(crate) supports: Vec<ZeroEntitySupportOccurrence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZeroEntityFaceControl {
    /// Negative face-to-surface orientation, stored as `0x03`.
    Control03,
    /// Positive face-to-surface orientation, stored as `0x05`.
    Control05,
}

impl ZeroEntityFaceControl {
    fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x03 => Some(Self::Control03),
            0x05 => Some(Self::Control05),
            _ => None,
        }
    }

    pub(crate) fn as_byte(self) -> u8 {
        match self {
            Self::Control03 => 0x03,
            Self::Control05 => 0x05,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ZeroEntityFace {
    pub(crate) pos: usize,
    pub(crate) record_ordinal: u32,
    pub(crate) tag: [u8; 2],
    pub(crate) allocations: Vec<u32>,
    pub(crate) loops: Option<Vec<ZeroEntityLoop>>,
    pub(crate) terminal_control: ZeroEntityFaceControl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityLoopMembers {
    terminal_id: u32,
    gap: u32,
    member_count: NonZeroUsize,
}

impl ZeroEntityLoopMembers {
    /// Admit a nonempty run with a positive gap and no identifier underflow.
    pub(super) fn try_new(terminal_id: u32, gap: u32, member_count: NonZeroUsize) -> Option<Self> {
        if gap == 0 {
            return None;
        }
        terminal_id
            .checked_sub(gap)?
            .checked_sub(u32::try_from(member_count.get().checked_sub(1_usize)?).ok()?)?;
        Some(Self {
            terminal_id,
            gap,
            member_count,
        })
    }

    pub(crate) const fn terminal_id(&self) -> u32 {
        self.terminal_id
    }

    pub(crate) const fn gap(&self) -> u32 {
        self.gap
    }

    pub(crate) fn member_ids(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(self.terminal_id.checked_sub(self.gap), |id| {
            id.checked_sub(1)
        })
        .take(self.member_count.get())
    }

    fn support_slots(&self) -> impl Iterator<Item = u32> + '_ {
        (self.gap..=self.terminal_id).take(self.member_count.get())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, cadmpeg_derive::WireCode)]
#[repr(u8)]
#[wire(repr = u8, method = as_byte, error = "invalid zero-entity loop class")]
pub(crate) enum ZeroEntityLoopClass {
    Outer41 = 0x41,
    Bound50 = 0x50,
    ReversedC1 = 0xc1,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ZeroEntityLoop {
    pub(crate) pos: usize,
    pub(crate) record_ordinal: u32,
    pub(crate) tag: [u8; 2],
    pub(crate) members: ZeroEntityLoopMembers,
    pub(crate) edge_stride_distances: Vec<u32>,
    pub(crate) support_record_ordinals: Vec<u32>,
    pub(crate) loop_class: ZeroEntityLoopClass,
    pub(crate) forward_senses: Vec<bool>,
    pub(crate) oriented_model_endpoints: Vec<[FinitePoint3; 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityEdgeStride {
    pub(crate) pos: usize,
    pub(crate) record_ordinal: u32,
    pub(crate) allocations: [u32; 5],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityOrientedUse {
    pub(crate) pos: usize,
    pub(crate) record_ordinal: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZeroEntityUseSlot {
    First,
    Second,
}

impl ZeroEntityUseSlot {
    pub(crate) const fn side(self) -> u32 {
        match self {
            Self::First => 1,
            Self::Second => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityOrientedUsePair {
    pub(crate) header_pos: usize,
    pub(crate) header_record_ordinal: u32,
    base_columns: [u32; 2],
    side_allocations: [[u32; 2]; 2],
    pub(crate) uses: [ZeroEntityOrientedUse; 2],
}

impl ZeroEntityOrientedUsePair {
    pub(crate) const fn base_columns(&self) -> [u32; 2] {
        self.base_columns
    }

    pub(crate) const fn allocations(&self, slot: ZeroEntityUseSlot) -> [u32; 2] {
        match slot {
            ZeroEntityUseSlot::First => self.side_allocations[0],
            ZeroEntityUseSlot::Second => self.side_allocations[1],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ZeroEntityVertexAllocations {
    /// Tag `050b`: two allocations.
    Two([u32; 2]),
    /// Tag `0510`: three allocations.
    Three([u32; 3]),
    /// Tag `0515`: four allocations.
    Four([u32; 4]),
}

impl ZeroEntityVertexAllocations {
    fn tag(&self) -> [u8; 2] {
        match self {
            Self::Two(_) => [0x05, 0x0b],
            Self::Three(_) => [0x05, 0x10],
            Self::Four(_) => [0x05, 0x15],
        }
    }

    pub(crate) fn as_slice(&self) -> &[u32] {
        match self {
            Self::Two(allocations) => allocations,
            Self::Three(allocations) => allocations,
            Self::Four(allocations) => allocations,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityVertexIncidence {
    pub(crate) pos: usize,
    pub(crate) record_ordinal: u32,
    pub(crate) allocations: ZeroEntityVertexAllocations,
}

impl ZeroEntityVertexIncidence {
    pub(crate) fn tag(&self) -> [u8; 2] {
        self.allocations.tag()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityOwnershipRoot {
    pub(crate) face_roster_pos: usize,
    pub(crate) face_roster_record_ordinal: u32,
    pub(crate) face_slots: Vec<u32>,
    pub(crate) shell_pos: usize,
    pub(crate) body_pos: usize,
}

impl ZeroEntityOwnershipRoot {
    pub(crate) fn shell_record_ordinal(&self) -> Result<u32, CodecError> {
        self.face_roster_record_ordinal
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("CATIA zero-entity shell ordinal overflows"))
    }

    pub(crate) fn body_record_ordinal(&self) -> Result<u32, CodecError> {
        self.face_roster_record_ordinal
            .checked_add(2)
            .ok_or_else(|| CodecError::malformed("CATIA zero-entity body ordinal overflows"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZeroEntityRecordIdentity {
    pub(crate) pos: usize,
    pub(crate) end: usize,
    pub(crate) tag: [u8; 2],
    pub(crate) record_ordinal: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ZeroEntityRecord {
    pos: usize,
    end: usize,
    tag: [u8; 2],
    ordinal: u32,
}

struct ZeroEntityNurbsLayout {
    u_distinct: Vec<FiniteReal>,
    u_mults: Vec<u32>,
    u_degree: u32,
    u_count: u32,
    v_distinct: Vec<FiniteReal>,
    v_mults: Vec<u32>,
    v_degree: u32,
    v_count: u32,
    grid: usize,
    end: usize,
}

struct ZeroEntityNurbsKnotLane {
    distinct: Vec<FiniteReal>,
    multiplicities: Vec<u32>,
    degree: u32,
    control_count: u32,
}

fn zero_entity_fixed_logical_length(tag: [u8; 2]) -> Option<usize> {
    match tag {
        [0x21, 0x45] => Some(337),
        [0x21, 0x72] => Some(382),
        [0x21, 0x9f] => Some(427),
        _ => None,
    }
}

fn zero_entity_2118_logical_end(data: &[u8], record: usize) -> Option<usize> {
    let end = record.checked_add(292)?;
    if end > data.len() || data.get(record.checked_add(12)?) != Some(&0x10) {
        return None;
    }
    let knots = [67usize, 75, 83, 91, 99].map(|offset| f64_le(data, record.checked_add(offset)?));
    let [Some(first), Some(second), Some(third), Some(fourth), Some(fifth)] = knots else {
        return None;
    };
    let knots = [first, second, third, fourth, fifth];
    if !knots.windows(2).all(|pair| pair[0] < pair[1]) {
        return None;
    }
    for (index, multiplicity) in [4u32, 2, 2, 2, 4].into_iter().enumerate() {
        if tagged_u32(
            data,
            record.checked_add(107usize.checked_add(index.checked_mul(5)?)?)?,
        )? != multiplicity
        {
            return None;
        }
    }
    for index in 0usize..10 {
        let pole = record.checked_add(132usize.checked_add(index.checked_mul(16)?)?)?;
        if f64_le(data, pole).is_none() || f64_le(data, pole.checked_add(8)?).is_none() {
            return None;
        }
    }
    Some(end)
}

fn zero_entity_face_roster_logical_end(data: &[u8], record: usize) -> Option<usize> {
    if tagged_u32(data, record.checked_add(7)?)? != 1 {
        return None;
    }
    let count = data.get(record.checked_add(12)?)?.checked_sub(0x80)?;
    if count == 0 {
        return None;
    }
    let count = usize::from(count);
    let values = record.checked_add(13)?;
    for index in 0..count {
        let value = tagged_u32(data, values.checked_add(index.checked_mul(5)?)?)?;
        if value != u32::try_from(count.checked_sub(index)?).ok()? {
            return None;
        }
    }
    let trailer = values.checked_add(count.checked_mul(5)?)?;
    let end = trailer.checked_add(11)?;
    (data.get(trailer..end)? == [0x00, 0x01, 0xc0, 0xff, 0xff, 0x3f, 0, 0, 0, 0, 0x03])
        .then_some(end)
}

pub(crate) fn zero_entity_records_in_range(
    data: &[u8],
    range: Range<usize>,
) -> Vec<ZeroEntityRecord> {
    zero_entity_records_in_range_checked(data, range).0
}

pub(crate) fn zero_entity_records_in_range_checked(
    data: &[u8],
    range: Range<usize>,
) -> (Vec<ZeroEntityRecord>, Option<usize>) {
    if data.get(range.clone()).is_none() {
        return (Vec::new(), None);
    }
    let mut records = Vec::new();
    let mut position = range.start;
    let mut truncated_at = None;
    while let Some(skipped) = position
        .checked_add(a9_03::FAMILY)
        .and_then(|start| data.get(start..range.end))
        .and_then(|rest| memchr::memmem::find(rest, &[0xa9, 0x03]))
    {
        let Some(next_position) = position.checked_add(skipped) else {
            truncated_at = Some(position);
            break;
        };
        position = next_position;
        if position
            .checked_add(a9_03::LEN)
            .is_none_or(|end| end > range.end)
        {
            truncated_at = Some(position);
            break;
        }
        let (Some(&tag_hi), Some(&tag_lo)) = (
            position
                .checked_add(a9_03::TAG_HI)
                .and_then(|at| data.get(at)),
            position
                .checked_add(a9_03::TAG_LO_LENGTH_DRIVER)
                .and_then(|at| data.get(at)),
        ) else {
            truncated_at = Some(position);
            break;
        };
        let tag = [tag_hi, tag_lo];
        let nominal_end = usize::from(tag_lo)
            .checked_add(12_usize)
            .and_then(|len| position.checked_add(len));
        let Some(nominal_end) = nominal_end else {
            truncated_at = Some(position);
            break;
        };
        let end = if tag == [0x21, 0x18] {
            if position.checked_add(12_usize).and_then(|at| data.get(at)) == Some(&0x10) {
                let Some(end) = zero_entity_2118_logical_end(data, position) else {
                    truncated_at = Some(position);
                    break;
                };
                end
            } else {
                nominal_end
            }
        } else if tag == [0x61, 0x42] {
            let Some(end) = zero_entity_face_roster_logical_end(data, position) else {
                truncated_at = Some(position);
                break;
            };
            end
        } else if matches!(tag, [0x34, 0xc8 | 0x5e]) {
            let Some(end) = zero_entity_nurbs_logical_end(data, position) else {
                truncated_at = Some(position);
                break;
            };
            end
        } else if let Some(length) = zero_entity_fixed_logical_length(tag) {
            let Some(end) = position.checked_add(length) else {
                truncated_at = Some(position);
                break;
            };
            end
        } else {
            nominal_end
        };
        if end > range.end {
            truncated_at = Some(position);
            break;
        }
        let Some(one_based_ordinal) = records.len().checked_add(1) else {
            truncated_at = Some(position);
            break;
        };
        let Ok(ordinal) = u32::try_from(one_based_ordinal) else {
            truncated_at = Some(position);
            break;
        };
        records.push(ZeroEntityRecord {
            pos: position,
            end,
            tag,
            ordinal,
        });
        position = end;
    }
    (records, truncated_at)
}

#[cfg(test)]
fn zero_entity_records(data: &[u8]) -> Vec<ZeroEntityRecord> {
    zero_entity_records_in_range(data, 0..data.len())
}

fn zero_entity_nurbs_logical_end(data: &[u8], record: usize) -> Option<usize> {
    zero_entity_nurbs_layout(data, record).map(|layout| layout.end)
}

fn zero_entity_nurbs_layout(data: &[u8], record: usize) -> Option<ZeroEntityNurbsLayout> {
    let tag = [
        *data.get(record.checked_add(a9_03::TAG_HI)?)?,
        *data.get(record.checked_add(a9_03::TAG_LO_LENGTH_DRIVER)?)?,
    ];
    let (grid_offset, expected_u_count, expected_v_count) = zero_entity_nurbs_shape(tag)?;
    let knot_start = record.checked_add(23)?;
    let grid = record.checked_add(grid_offset)?;
    let pole_count = crate::nurbs_surface_control_count(expected_u_count, expected_v_count)?;
    let pole_bytes = pole_count.checked_mul(24)?;
    let end = grid.checked_add(pole_bytes)?;
    data.get(grid..end)?;

    let pole_marker_start = grid.checked_sub(3)?;
    let available = pole_marker_start.checked_sub(knot_start)?;
    let minimum_after_u = 2usize
        .checked_mul(5)?
        .checked_add(1)?
        .checked_add(2_usize.checked_mul(13)?)?;
    let max_u_distinct = available.checked_sub(minimum_after_u)?.checked_div(13)?;
    if max_u_distinct < 2 {
        return None;
    }
    let mut candidate = None;
    for u_distinct_count in 2..=max_u_distinct {
        let u_after = knot_start.checked_add(u_distinct_count.checked_mul(13)?)?;
        let Some(u_lane) =
            zero_entity_nurbs_knot_lane(data, knot_start, u_distinct_count, expected_u_count)
        else {
            continue;
        };
        let Some((_, after_dimensions)) = u32_tokens(data, u_after, 2) else {
            continue;
        };
        let v_start = after_dimensions.checked_add(1)?;
        if v_start > pole_marker_start {
            continue;
        }
        let v_bytes = pole_marker_start.checked_sub(v_start)?;
        if v_bytes % 13 != 0 {
            continue;
        }
        let v_distinct_count = v_bytes / 13;
        if v_distinct_count < 2 {
            continue;
        }
        let Some(v_lane) =
            zero_entity_nurbs_knot_lane(data, v_start, v_distinct_count, expected_v_count)
        else {
            continue;
        };
        if candidate.is_some() {
            return None;
        }
        candidate = Some((u_lane, v_lane));
    }
    let (u_lane, v_lane) = candidate?;
    Some(ZeroEntityNurbsLayout {
        u_distinct: u_lane.distinct,
        u_mults: u_lane.multiplicities,
        u_degree: u_lane.degree,
        u_count: u_lane.control_count,
        v_distinct: v_lane.distinct,
        v_mults: v_lane.multiplicities,
        v_degree: v_lane.degree,
        v_count: v_lane.control_count,
        grid,
        end,
    })
}

fn zero_entity_nurbs_knot_lane(
    data: &[u8],
    start: usize,
    distinct_count: usize,
    expected_control_count: usize,
) -> Option<ZeroEntityNurbsKnotLane> {
    let distinct_end = start.checked_add(distinct_count.checked_mul(8)?)?;
    let mut distinct = Vec::new();
    for index in 0..distinct_count {
        let value = f64_le(data, start.checked_add(index.checked_mul(8)?)?)?;
        if distinct.last().is_some_and(|last| value <= *last) {
            return None;
        }
        distinct.push(value);
    }
    let (mults, end) = u32_tokens(data, distinct_end, distinct_count)?;
    let degree = mults.first().copied()?.checked_sub(1)?;
    let control_count = mults
        .iter()
        .try_fold(0u32, |sum, value| sum.checked_add(*value))?
        .checked_sub(degree.checked_add(1_u32)?)?;
    if !(1..=9).contains(&degree)
        || usize::try_from(control_count).ok()? != expected_control_count
        || end != distinct_end.checked_add(distinct_count.checked_mul(5)?)?
    {
        return None;
    }
    Some(ZeroEntityNurbsKnotLane {
        distinct,
        multiplicities: mults,
        degree,
        control_count,
    })
}

pub(crate) fn zero_entity_record_inventory(data: &[u8]) -> Vec<ZeroEntityRecordIdentity> {
    zero_entity_record_inventory_from_records(&zero_entity_records_in_range(data, 0..data.len()))
}

pub(crate) fn zero_entity_record_inventory_from_records(
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityRecordIdentity> {
    let mut output = Vec::new();

    for &record in records {
        output.push(ZeroEntityRecordIdentity {
            pos: record.pos,
            end: record.end,
            tag: record.tag,
            record_ordinal: record.ordinal,
        });
    }
    output
}

pub(super) fn zero_entity_ownership_root_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Option<ZeroEntityOwnershipRoot> {
    let roots = zero_entity_ownership_roots_from_records(data, records);
    (roots.len() == 1)
        .then(|| roots.into_iter().next())
        .flatten()
}

pub(crate) fn zero_entity_ownership_roots_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityOwnershipRoot> {
    let mut roots = Vec::new();
    for window in records.windows(3) {
        let candidate = (|| {
            let [face_roster, shell, body] = window else {
                return None;
            };
            let body_trailer = body.pos.checked_add(18)?;
            if face_roster.tag != [0x61, 0x42]
                || shell.tag != [0x60, 0x06]
                || body.tag != [0x65, 0x08]
                || face_roster.end != shell.pos
                || shell.end != body.pos
                || tagged_u32(data, shell.pos.checked_add(7)?)? != 1
                || data.get(shell.pos.checked_add(12)?) != Some(&0x81)
                || tagged_u32(data, shell.pos.checked_add(13)?)? != 1
                || tagged_u32(data, body.pos.checked_add(7)?)? != 1
                || data.get(body.pos.checked_add(12)?) != Some(&0x81)
                || tagged_u32(data, body.pos.checked_add(13)?)? != 1
                || data.get(body_trailer..body.end)? != [0x05, 0x0d]
            {
                return None;
            }
            let count = usize::from(
                data.get(face_roster.pos.checked_add(12)?)?
                    .checked_sub(0x80)?,
            );
            Some((*face_roster, *shell, *body, count))
        })();
        let Some((face_roster, shell, body, count)) = candidate else {
            continue;
        };
        let mut face_slots = Vec::new();

        let mut valid = true;
        for index in 0..count {
            let Some(offset) = index
                .checked_mul(5_usize)
                .and_then(|at| 13_usize.checked_add(at))
                .and_then(|at| face_roster.pos.checked_add(at))
            else {
                valid = false;
                break;
            };
            let Some(value) = tagged_u32(data, offset) else {
                valid = false;
                break;
            };
            face_slots.push(value);
        }
        if !valid {
            continue;
        }
        roots.push(ZeroEntityOwnershipRoot {
            face_roster_pos: face_roster.pos,
            face_roster_record_ordinal: face_roster.ordinal,
            face_slots,
            shell_pos: shell.pos,
            body_pos: body.pos,
        });
    }
    roots
}

/// Decode analytic surface carriers in a zero-entity `a9 03` stream.  The
/// record's second tag byte is also its length code (`length = tag + 12`), so
/// the decoder walks framed records.
#[cfg(test)]
fn zero_entity_surfaces(data: &[u8]) -> Vec<ZeroEntitySurface> {
    crate::test_support::with_service_context(|ctx| {
        zero_entity_surfaces_from_records(
            ctx,
            data,
            &zero_entity_records(data),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("zero-entity surfaces within service budget")
}

pub(super) fn zero_entity_surfaces_from_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    records: &[ZeroEntityRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<ZeroEntitySurface>, CodecError> {
    let mut surfaces = Vec::new();
    for &record in records {
        if let Some(geometry) = zero_entity_surface_at(ctx, data, record.pos, refusal)? {
            surfaces.push(ZeroEntitySurface {
                pos: record.pos,
                geometry,
            });
        }
    }
    Ok(surfaces)
}

#[cfg(test)]
#[must_use]
fn zero_entity_support_runs(data: &[u8]) -> Vec<ZeroEntitySupportRun> {
    crate::test_support::with_service_context(|ctx| {
        zero_entity_support_runs_from_records(
            ctx,
            data,
            &zero_entity_records(data),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("compute the zero entity support runs in range")
}

pub(crate) fn zero_entity_support_runs_from_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    records: &[ZeroEntityRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<ZeroEntitySupportRun>, CodecError> {
    let mut runs = Vec::new();
    let mut index = 0usize;
    while index
        .checked_add(1_usize)
        .is_some_and(|n| n < records.len())
    {
        let carrier_record = records[index];
        let Some(carrier_geometry) =
            zero_entity_surface_at(ctx, data, carrier_record.pos, refusal)?
        else {
            index = index.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("zero-entity support record index overflow")
            })?;
            continue;
        };
        let Some(next_index) = index.checked_add(1_usize) else {
            break;
        };
        if records[next_index].tag[0] != 0x21 {
            index = next_index;
            continue;
        }
        let mut supports = Vec::new();
        let mut next = next_index;
        while records
            .get(next)
            .is_some_and(|record| record.tag[0] == 0x21)
        {
            let record = records[next];
            if let Some(support) = zero_entity_support_occurrence(data, record, refusal) {
                let mut support = support;
                let model_curve = if let (Some(pcurve), Some(uv_endpoints)) =
                    (support.pcurve.as_ref(), support.uv_endpoints)
                {
                    zero_entity_model_curve(
                        ctx,
                        &carrier_geometry,
                        pcurve,
                        uv_endpoints.map(|uv| uv.map(FiniteReal::get)),
                        &format_args!("zero-entity support record at byte {}", record.pos),
                        refusal,
                    )?
                } else {
                    None
                };
                if let Some((curve, parameters)) = model_curve {
                    support.model_curve = Some(curve);
                    support.model_parameters = Some(parameters);
                }
                support.model_curve_construction = support.pcurve.as_ref().and_then(|pcurve| {
                    zero_entity_model_curve_construction(&carrier_geometry, pcurve)
                });
                if support.model_curve_construction.is_some() {
                    support.model_parameters = support
                        .uv_endpoints
                        .map(|endpoints| endpoints.map(|uv| uv[0]));
                }
                let midpoint_input = support.pcurve.as_ref().and_then(|pcurve| {
                    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
                        return None;
                    };
                    let start = *nurbs.knots().get(usize::try_from(nurbs.degree()).ok()?)?;
                    let end = *nurbs.knots().get(nurbs.pole_rows().count())?;
                    if start >= end {
                        return None;
                    }
                    Some((pcurve, start.midpoint(end)))
                });
                if let Some((pcurve, parameter)) = midpoint_input {
                    if let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(
                        cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
                        )?,
                    )? {
                        support.model_midpoint =
                            zero_entity_surface_point(ctx, &carrier_geometry, [uv.u, uv.v])?;
                    }
                }
                if let Some(endpoints) = support.uv_endpoints {
                    let [first, second] = endpoints.map(|uv| {
                        zero_entity_surface_point(ctx, &carrier_geometry, uv.map(FiniteReal::get))
                    });
                    support.model_endpoints =
                        first?.zip(second?).map(|(first, second)| [first, second]);
                }
                supports.push(support);
            } else {
                supports.clear();
                break;
            }
            next = next
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("zero-entity support run index overflow"))?;
        }
        if !supports.is_empty() {
            runs.push(ZeroEntitySupportRun {
                carrier_pos: carrier_record.pos,
                carrier_record_ordinal: carrier_record.ordinal,
                face: None,
                supports,
            });
        }
        index = next.max(next_index);
    }
    let mut faces = zero_entity_faces_from_records(data, records);
    let loops = zero_entity_loops_from_records(data, records);
    let mut flattened_terminals = Vec::new();
    let mut face_terminals = Vec::new();

    for face in &faces {
        let mut terminals = Vec::new();
        if let Some(&first) = face.allocations.first() {
            for allocation in &face.allocations[1..] {
                if let Some(terminal) = first.checked_sub(*allocation) {
                    terminals.push(terminal);
                    flattened_terminals.push(terminal);
                }
            }
        }
        face_terminals.push(terminals);
    }
    let mut loop_terminals = Vec::new();

    for loop_record in &loops {
        loop_terminals.push(loop_record.members.terminal_id());
    }
    let mut loop_roster_is_valid = flattened_terminals == loop_terminals;
    if loop_roster_is_valid {
        let mut loop_index = 0_usize;
        for (face, terminals) in faces.iter().zip(&face_terminals) {
            let Some(loop_end) = loop_index.checked_add(terminals.len()) else {
                loop_roster_is_valid = false;
                break;
            };
            let Some(face_loops) = loops.get(loop_index..loop_end) else {
                loop_roster_is_valid = false;
                break;
            };
            loop_index = loop_end;
            if !face_loops.first().is_some_and(|outer| {
                matches!(
                    (face.terminal_control, outer.loop_class),
                    (
                        ZeroEntityFaceControl::Control05,
                        ZeroEntityLoopClass::Outer41
                    ) | (
                        ZeroEntityFaceControl::Control03,
                        ZeroEntityLoopClass::ReversedC1
                    )
                ) && face_loops[1..]
                    .iter()
                    .all(|inner| inner.loop_class == ZeroEntityLoopClass::Bound50)
            }) {
                loop_roster_is_valid = false;
                break;
            }
        }
    }
    if loop_roster_is_valid {
        let mut remaining_loops = loops.into_iter();
        for (face, terminals) in faces.iter_mut().zip(&face_terminals) {
            let mut face_loops = Vec::new();

            face_loops.extend(remaining_loops.by_ref().take(terminals.len()));
            face.loops = Some(face_loops);
        }
    }
    let face_population = records
        .iter()
        .filter(|record| record.tag[0] == 0x5f)
        .count();
    let surface_population = records
        .iter()
        .filter(|record| zero_entity_surface_carrier_tag(record.tag))
        .count();
    let rosters_are_complete = faces.len() == face_population
        && runs.len() == surface_population
        && faces.len() == runs.len();
    if rosters_are_complete {
        for (run, mut face) in runs.iter_mut().zip(faces) {
            bind_face_support_occurrences(&mut face, &run.supports);
            run.face = Some(face);
        }
    }
    Ok(runs)
}

pub(crate) fn drop_supports_with_refused_carriers(
    data: &[u8],
    records: &[ZeroEntityRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    ids: impl Fn(&ZeroEntitySupportOccurrence) -> Result<Vec<cadmpeg_ir::ids::Identity>, CodecError>,
) -> Result<(), CodecError> {
    for (index, carrier) in records.iter().enumerate() {
        if !refusal.holds(ZERO_ENTITY_NURBS_SURFACE_PART, carrier.pos) {
            continue;
        }
        let mut scratch = crate::nurbs::LaneRefusals::new();
        let Some(supports) = index
            .checked_add(1_usize)
            .and_then(|start| records.get(start..))
            .and_then(|rest| {
                rest.iter()
                    .take_while(|record| record.tag[0] == 0x21)
                    .map(|record| zero_entity_support_occurrence(data, *record, &mut scratch))
                    .collect::<Option<Vec<_>>>()
            })
        else {
            continue;
        };
        let mut dropped = Vec::new();
        for support in &supports {
            dropped.extend(ids(support)?);
        }
        refusal.drop_with(ZERO_ENTITY_NURBS_SURFACE_PART, carrier.pos, dropped);
    }
    Ok(())
}

fn bind_face_support_occurrences(
    face: &mut ZeroEntityFace,
    supports: &[ZeroEntitySupportOccurrence],
) {
    let Some(face_loops) = face.loops.as_mut() else {
        return;
    };
    let supports_by_slot = cadmpeg_core::decode::unique_index(
        supports
            .iter()
            .map(|support| (support.face_local_slot, support.record_ordinal)),
    );
    let mut bindings = Vec::new();

    for loop_record in face_loops.iter() {
        let mut row = Vec::new();

        for slot in loop_record.members.support_slots() {
            let Some(ordinal) = supports_by_slot.get(&slot).copied().flatten() else {
                return;
            };
            row.push(ordinal);
        }
        bindings.push(row);
    }
    if bindings.iter().map(Vec::len).sum::<usize>() != supports.len() {
        return;
    }
    let mut bound = HashSet::new();
    for ordinal in bindings.iter().flatten().copied() {
        bound.insert(ordinal);
    }
    if bound.len() != supports.len() {
        return;
    }
    for (loop_record, support_record_ordinals) in face_loops.iter_mut().zip(bindings) {
        loop_record.support_record_ordinals = support_record_ordinals;
    }
    let mut supports_by_ordinal = HashMap::new();

    for support in supports {
        supports_by_ordinal.insert(support.record_ordinal, support);
    }
    for loop_record in face_loops {
        let mut endpoints = Vec::new();

        for ordinal in &loop_record.support_record_ordinals {
            endpoints.push(
                supports_by_ordinal
                    .get(ordinal)
                    .and_then(|support| support.model_endpoints),
            );
        }
        if let Some(oriented) =
            oriented_closed_model_endpoints(&endpoints, &loop_record.forward_senses)
        {
            loop_record.oriented_model_endpoints = oriented;
        }
    }
}

pub(crate) fn oriented_closed_model_endpoints(
    endpoints: &[Option<[FinitePoint3; 2]>],
    forward_senses: &[bool],
) -> Option<Vec<[FinitePoint3; 2]>> {
    const CLOSURE_TOLERANCE: f64 = 2e-3;

    if endpoints.is_empty() || endpoints.len() != forward_senses.len() {
        return None;
    }
    let mut oriented = Vec::new();

    let mut missing = None;
    for (index, (endpoints, forward)) in endpoints.iter().zip(forward_senses).enumerate() {
        let pair = endpoints.map(|[start, end]| if *forward { [start, end] } else { [end, start] });
        if pair.is_none() && missing.replace(index).is_some() {
            return None;
        }
        oriented.push(pair);
    }
    if let Some(index) = missing {
        if oriented.len() <= 1 {
            return None;
        }
        let previous = index
            .checked_add(oriented.len())?
            .checked_sub(1_usize)?
            .checked_rem(oriented.len())?;
        let next = index.checked_add(1_usize)?.checked_rem(oriented.len())?;
        let (Some(previous), Some(next)) = (oriented[previous], oriented[next]) else {
            return None;
        };
        oriented[index] = Some([previous[1], next[0]]);
    }
    let mut complete = Vec::new();

    for pair in oriented {
        let pair = pair?;
        complete.push(pair);
    }
    complete
        .iter()
        .enumerate()
        .all(|(index, endpoints)| {
            index
                .checked_add(1_usize)
                .and_then(|next| next.checked_rem(complete.len()))
                .and_then(|next| complete.get(next))
                .is_some_and(|next_endpoints| {
                    endpoints[1].distance(next_endpoints[0].get()) <= CLOSURE_TOLERANCE
                })
        })
        .then_some(complete)
}

pub(crate) fn zero_entity_face_ordinals_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<u32> {
    zero_entity_faces_from_records(data, records)
        .iter()
        .map(|face| face.record_ordinal)
        .collect()
}

fn zero_entity_faces_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityFace> {
    let mut faces = Vec::new();
    for record in records {
        let face = (|| -> Option<ZeroEntityFace> {
            if record.tag[0] != 0x5f
                || tagged_u32(data, record.pos.checked_add(7_usize)?) != Some(1)
            {
                return None;
            }
            let count = data
                .get(record.pos.checked_add(12_usize)?)
                .and_then(|value| value.checked_sub(0x80))?;
            let count = usize::from(count);
            let expected_len = count.checked_mul(5_usize)?.checked_add(14_usize)?;
            if count < 2 || record.pos.checked_add(expected_len) != Some(record.end) {
                return None;
            }
            let mut allocations = Vec::new();

            for index in 0..count {
                let offset = record
                    .pos
                    .checked_add(13_usize)?
                    .checked_add(index.checked_mul(5_usize)?)?;
                let value = tagged_u32(data, offset)?;
                allocations.push(value);
            }
            if allocations.contains(&0) {
                return None;
            }
            let first = allocations[0];
            let mut loop_terminals = Vec::new();

            for allocation in &allocations[1..] {
                let terminal = first.checked_sub(*allocation)?;
                loop_terminals.push(terminal);
            }
            if loop_terminals.contains(&0)
                || !loop_terminals[1..].windows(2).all(|pair| pair[0] < pair[1])
            {
                return None;
            }
            let terminal_control = data
                .get(record.end.checked_sub(1_usize)?)
                .and_then(|value| ZeroEntityFaceControl::from_byte(*value))?;
            Some(ZeroEntityFace {
                pos: record.pos,
                record_ordinal: record.ordinal,
                tag: record.tag,
                allocations,
                loops: None,
                terminal_control,
            })
        })();
        if let Some(face) = face {
            faces.push(face);
        }
    }
    faces
}

fn zero_entity_loops_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityLoop> {
    let mut loops = Vec::new();
    for record in records {
        let loop_record = (|| -> Option<ZeroEntityLoop> {
            if record.tag[0] != 0x62 {
                return None;
            }
            let reference_count = data
                .get(record.pos.checked_add(12_usize)?)
                .and_then(|value| value.checked_sub(0x80))?;
            let reference_count = usize::from(reference_count);
            if reference_count < 3 || reference_count % 2 == 0 {
                return None;
            }
            let last_ref = reference_count.checked_sub(1_usize)?;
            let edge_count = last_ref / 2;
            let mut references = Vec::new();

            for index in 0..reference_count {
                let offset = record
                    .pos
                    .checked_add(13_usize)?
                    .checked_add(index.checked_mul(5_usize)?)?;
                let value = tagged_u32(data, offset)?;
                references.push(value);
            }
            let mut edge_stride_distances = Vec::new();
            edge_stride_distances.extend(references[1..last_ref].iter().step_by(2).copied());
            if edge_stride_distances.contains(&0) {
                return None;
            }
            let terminal_id = references[last_ref];
            let gap = terminal_id.checked_sub(references[0])?;
            let member_count = NonZeroUsize::new(edge_count)?;
            let members = ZeroEntityLoopMembers::try_new(terminal_id, gap, member_count)?;
            if !members
                .member_ids()
                .eq(references[..last_ref].iter().step_by(2).copied())
            {
                return None;
            }
            let trailer = record
                .pos
                .checked_add(13_usize)?
                .checked_add(reference_count.checked_mul(5_usize)?)?;
            let loop_class = data
                .get(trailer.checked_add(1_usize)?)
                .and_then(|value| ZeroEntityLoopClass::try_from(*value).ok())?;
            let Ok(edge_count_byte) = u8::try_from(edge_count) else {
                return None;
            };
            if data.get(trailer) != Some(&0x80_u8.checked_add(edge_count_byte)?) {
                return None;
            }
            let packed_length = edge_count.checked_mul(3_usize)?.div_ceil(8);
            let packed_start = trailer.checked_add(2_usize)?;
            let packed_end = packed_start.checked_add(packed_length)?;
            if packed_end.checked_add(1_usize) != Some(record.end)
                || data.get(packed_end) != Some(&0x01)
            {
                return None;
            }
            let packed = data.get(packed_start..packed_end)?;
            let mut forward_senses = Vec::new();

            for index in 0..edge_count {
                let bit = index.checked_mul(3_usize)?;
                let mut code = 0_u8;
                for offset in 0_usize..3_usize {
                    let pos = bit.checked_add(offset)?;
                    let byte = *packed.get(pos / 8_usize)?;
                    let shift_right = u32::try_from(pos % 8_usize).ok()?;
                    let shift_left = u32::try_from(offset).ok()?;
                    code |= (byte.checked_shr(shift_right)? & 1_u8).checked_shl(shift_left)?;
                }
                match code {
                    2 => forward_senses.push(false),
                    7 => forward_senses.push(true),
                    _ => return None,
                }
            }
            Some(ZeroEntityLoop {
                pos: record.pos,
                record_ordinal: record.ordinal,
                tag: record.tag,
                members,
                edge_stride_distances,
                support_record_ordinals: Vec::new(),
                loop_class,
                forward_senses,
                oriented_model_endpoints: Vec::new(),
            })
        })();
        if let Some(loop_record) = loop_record {
            loops.push(loop_record);
        }
    }
    loops
}

fn zero_entity_support_occurrence(
    data: &[u8],
    record: ZeroEntityRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<ZeroEntitySupportOccurrence> {
    if data.get(record.pos.checked_add(12_usize)?) != Some(&0x10) {
        return None;
    }
    let face_local_slot = View::u32_le_at(data, record.pos.checked_add(13_usize)?)?;
    if face_local_slot == 0 {
        return None;
    }
    let uv_offsets = match record.tag {
        [0x21, 0x18] => Some([132, 276]),
        [0x21, 0x45] => Some([145, 321]),
        [0x21, 0x71] => Some([pcurve_2171::POLES, pcurve_2171::POLES + 16]),
        [0x21, 0x72] => Some([158, 366]),
        [0x21, 0x91] => Some([93, 141]),
        [0x21, 0x99] => Some([93, 125]),
        [0x21, 0x9f] => Some([171, 411]),
        [0x21, 0xd6] => Some([106, 170]),
        [0x21, 0xe8] => Some([132, 228]),
        _ => None,
    };
    let uv_endpoints = if let Some(offsets) = uv_offsets {
        let mut values = [[FiniteReal::ZERO; 2]; 2];
        for (index, offset) in offsets.into_iter().enumerate() {
            let absolute = record.pos.checked_add(offset)?;
            if absolute.checked_add(16)? > record.end {
                return None;
            }
            values[index] = [
                f64_le(data, absolute)?,
                f64_le(data, absolute.checked_add(8)?)?,
            ];
        }
        Some(values)
    } else {
        None
    };
    let pcurve = zero_entity_support_pcurve(data, record, refusal);
    if matches!(
        record.tag,
        [
            0x21,
            0x18 | 0x45 | 0x71 | 0x72 | 0x91 | 0x99 | 0x9f | 0xd6 | 0xe8
        ]
    ) && pcurve.is_none()
    {
        return None;
    }
    Some(ZeroEntitySupportOccurrence {
        pos: record.pos,
        record_ordinal: record.ordinal,
        tag: record.tag,
        face_local_slot,
        uv_endpoints,
        pcurve,
        model_curve: None,
        model_curve_construction: None,
        model_parameters: None,
        model_midpoint: None,
        model_endpoints: None,
    })
}

fn zero_entity_support_pcurve(
    data: &[u8],
    record: ZeroEntityRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<PcurveGeometry> {
    let (
        knot_offsets,
        multiplicity_start,
        expected_multiplicities,
        pole_start,
        control_count,
        weight_start,
        required_end,
    ) = match record.tag {
        [0x21, 0x18] => (
            &[67, 75, 83, 91, 99][..],
            107,
            &[4, 2, 2, 2, 4][..],
            132,
            10,
            None,
            292,
        ),
        [0x21, 0x45] => (
            &[67, 75, 83, 91, 99, 107][..],
            115,
            &[4, 2, 2, 2, 2, 4][..],
            145,
            12,
            None,
            337,
        ),
        [0x21, 0x71] => (
            &[pcurve_2171::KNOTS, pcurve_2171::KNOTS + 8][..],
            pcurve_2171::MULTIPLICITIES,
            &[2, 2][..],
            pcurve_2171::POLES,
            2,
            None,
            pcurve_2171::LEN,
        ),
        [0x21, 0x72] => (
            &[67, 75, 83, 91, 99, 107, 115][..],
            123,
            &[4, 2, 2, 2, 2, 2, 4][..],
            158,
            14,
            None,
            382,
        ),
        [0x21, 0x91] => (&[67, 75][..], 83, &[4, 4][..], 93, 4, None, 157),
        [0x21, 0x99] => (&[67, 75][..], 83, &[3, 3][..], 93, 3, Some(141), 165),
        [0x21, 0x9f] => (
            &[67, 75, 83, 91, 99, 107, 115, 123][..],
            131,
            &[4, 2, 2, 2, 2, 2, 2, 4][..],
            171,
            16,
            None,
            427,
        ),
        [0x21, 0xd6] => (
            &[67, 75, 83][..],
            91,
            &[3, 2, 3][..],
            106,
            5,
            Some(186),
            226,
        ),
        [0x21, 0xe8] => (
            &[67, 75, 83, 91, 99][..],
            107,
            &[4, 1, 1, 1, 4][..],
            132,
            7,
            None,
            244,
        ),
        _ => return None,
    };
    if record.pos.checked_add(required_end)? > record.end {
        return None;
    }
    let mut distinct_knots = Vec::new();
    for offset in knot_offsets {
        distinct_knots.push(f64_le(data, record.pos.checked_add(*offset)?)?.get());
    }
    if !distinct_knots.windows(2).all(|pair| pair[0] < pair[1]) {
        return None;
    }
    let mut multiplicities = Vec::new();
    for index in 0..distinct_knots.len() {
        multiplicities.push(tagged_u32(
            data,
            record
                .pos
                .checked_add(multiplicity_start.checked_add(index.checked_mul(5_usize)?)?)?,
        )?);
    }
    if multiplicities != expected_multiplicities {
        return None;
    }
    let degree = multiplicities.first().copied()?.checked_sub(1)?;
    let derived_control_count = multiplicities
        .iter()
        .try_fold(0u32, |sum, multiplicity| sum.checked_add(*multiplicity))?
        .checked_sub(degree.checked_add(1)?)?;
    if derived_control_count != u32::try_from(control_count).ok()? {
        return None;
    }
    let knots = zero_entity_expand_knots(distinct_knots.iter().copied(), &multiplicities);
    let mut control_points = Vec::new();
    for index in 0usize..control_count {
        let at = record
            .pos
            .checked_add(pole_start.checked_add(index.checked_mul(16_usize)?)?)?;
        control_points.push(FinitePoint2::from_coordinates(
            f64_le(data, at)?,
            f64_le(data, at.checked_add(8)?)?,
        ));
    }
    let weights = if let Some(weight_start) = weight_start {
        let weight_start: usize = weight_start;
        let mut weights = Vec::new();
        for index in 0usize..control_count {
            let weight = f64_le(
                data,
                record
                    .pos
                    .checked_add(weight_start.checked_add(index.checked_mul(8_usize)?)?)?,
            )?;
            weights.push(PositiveReal::new(weight.get()).map(NonZeroReal::from)?);
        }
        Some(weights)
    } else {
        None
    };
    let nurbs = crate::nurbs::note_refusal(
        PcurveNurbs::from_checked_lanes(degree, knots, control_points, weights, false),
        refusal,
        format_args!("zero-entity NURBS pcurve record at byte {}", record.pos),
    )?;
    Some(PcurveGeometry::Nurbs { nurbs })
}

fn zero_entity_chart_scale(surface: &SurfaceGeometry) -> Option<[f64; 2]> {
    let SurfaceGeometry::Solved(surface) = surface else {
        return None;
    };
    let scale = match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => [cylinder.radius().get().recip(), 1.0],
        SolvedSurfaceGeometry::Cone(cone) => [1.0, cone.half_angle().get().cos()],
        SolvedSurfaceGeometry::Torus(torus) => [
            torus.major_radius().get().recip(),
            torus.minor_radius().get().recip(),
        ],
        SolvedSurfaceGeometry::Plane(_) | SolvedSurfaceGeometry::Nurbs(_) => [1.0, 1.0],
        _ => return None,
    };
    scale
        .iter()
        .all(|factor| factor.is_finite() && *factor != 0.0)
        .then_some(scale)
}

pub(super) fn zero_entity_neutral_pcurve(
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<PcurveGeometry> {
    let [u_scale, v_scale] = zero_entity_chart_scale(surface)?;
    let map = crate::analytic::ChartMap {
        factor: [u_scale, v_scale],
        ..crate::analytic::ChartMap::IDENTITY
    };
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return None;
    };
    let mut control_points = Vec::new();

    match nurbs.pole_rows() {
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { points } => {
            for point in points {
                let point = point.get();
                let scaled = FinitePoint2::new(map.point([point.u, point.v]).into())?;
                control_points.push(scaled);
            }
        }
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational { points } => {
            for pole in points {
                let point = pole.point.get();
                let scaled = FinitePoint2::new(map.point([point.u, point.v]).into())?;
                control_points.push(scaled);
            }
        }
    }
    let weights = match nurbs.pole_rows() {
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { .. } => None,
        cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Rational { points } => {
            let mut weights = Vec::new();

            weights.extend(points.iter().map(|pole| pole.weight));
            Some(weights)
        }
    };
    let knots = nurbs.knots().clone();
    crate::nurbs::note_refusal(
        PcurveNurbs::from_checked_lanes(
            nurbs.degree(),
            knots,
            control_points,
            weights,
            nurbs.periodic(),
        ),
        refusal,
        format_args!("zero-entity pcurve scaled onto its surface parameters: {record}"),
    )
    .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
}

fn zero_entity_model_curve(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    uv_endpoints: [[f64; 2]; 2],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(CurveGeometry, [FiniteReal; 2])>, CodecError> {
    let (
        Some([u_scale, v_scale]),
        SurfaceGeometry::Solved(solved),
        PcurveGeometry::Nurbs { nurbs },
    ) = (zero_entity_chart_scale(surface), surface, pcurve)
    else {
        return Ok(None);
    };
    if nurbs.periodic() {
        return Ok(None);
    }
    if let SolvedSurfaceGeometry::Plane(plane) = solved {
        return Ok((|| {
            let degree = usize::try_from(nurbs.degree()).ok()?;
            let knots = nurbs.knots();
            let last = knots.len().checked_sub(degree.checked_add(1)?)?;
            let parameters = [
                FiniteReal::new(*knots.get(degree)?)?,
                FiniteReal::new(*knots.get(last)?)?,
            ];
            let lifted = crate::nurbs::note_refusal(
                nurbs.lift(|uv| plane.point(uv)),
                refusal,
                format_args!("zero-entity planar edge curve lifted from its pcurve: {record}"),
            )?;
            Some((
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(lifted)),
                parameters,
            ))
        })());
    }
    let poles = nurbs.pole_rows();
    let constant = |coordinate: fn(Point2) -> f64| {
        let value = coordinate(poles.point_at(0)?.get());
        (1..poles.count())
            .all(|index| {
                poles
                    .point_at(index)
                    .is_some_and(|pole| coordinate(pole.get()) == value)
            })
            .then_some(value)
    };
    let (fixed, at, varying) = if let Some(u) = constant(|uv| uv.u) {
        (
            SurfaceParameterAxis::U,
            u * u_scale,
            uv_endpoints.map(|uv| uv[1] * v_scale),
        )
    } else if let Some(v) = constant(|uv| uv.v) {
        (
            SurfaceParameterAxis::V,
            v * v_scale,
            uv_endpoints.map(|uv| uv[0] * u_scale),
        )
    } else {
        return Ok(None);
    };
    let Some(curve) = cadmpeg_ir::eval::surface_isocurve(ctx, solved, fixed, at, 0.0)? else {
        return Ok(None);
    };
    let [start, end] = varying.map(|t| FiniteReal::new(curve.parameter(t)));
    Ok(start
        .zip(end)
        .map(|(start, end)| (CurveGeometry::Solved(curve.geometry), [start, end])))
}

fn zero_entity_model_curve_construction(
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
) -> Option<ProceduralCurveDefinition> {
    let PcurveGeometry::Nurbs { nurbs } = pcurve else {
        return None;
    };
    let (origin, frame, radius, half_angle) = match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) if cone.ratio().get() == 1.0 => {
            (
                cone.origin().get(),
                cone.frame(),
                cone.radius().get(),
                cone.half_angle().get(),
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)) => {
            (cyl.origin().get(), cyl.frame(), cyl.radius().get(), 0.0)
        }
        _ => return None,
    };
    let axis = frame.axis().as_raw();
    let ref_direction = frame.reference().as_raw();
    if nurbs.degree() != 1 || nurbs.periodic() {
        return None;
    }
    let cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows()
    else {
        return None;
    };
    let [first, second] = points.as_slice() else {
        return None;
    };
    let largest_radius = [first, second]
        .map(|end| (radius + end.v * half_angle.sin()).abs())
        .into_iter()
        .fold(0.0, f64::max);
    if !crate::math::is_helical(largest_radius, second.u - first.u, second.v - first.v) {
        return None;
    }
    let [start, end] = if first.u < second.u {
        [first, second]
    } else {
        [second, first]
    };
    let slope = (end.v - start.v) / (end.u - start.u);
    let zero_angle_v = start.v - slope * start.u;
    let zero_angle_radius = radius + zero_angle_v * half_angle.sin();
    if !slope.is_finite() || !zero_angle_radius.is_finite() || zero_angle_radius == 0.0 {
        return None;
    }
    let transverse = axis.cross(*ref_direction);
    let major = cadmpeg_ir::math::Vector3::new(
        zero_angle_radius * ref_direction.x,
        zero_angle_radius * ref_direction.y,
        zero_angle_radius * ref_direction.z,
    );
    let minor = cadmpeg_ir::math::Vector3::new(
        zero_angle_radius * transverse.x,
        zero_angle_radius * transverse.y,
        zero_angle_radius * transverse.z,
    );
    Some(ProceduralCurveDefinition::Helix(
        cadmpeg_ir::geometry::helix::HelixCurveConstruction::try_new(
            [start.u, end.u],
            cadmpeg_ir::geometry::helix::HelixFrame {
                center: Point3::new(
                    origin.x + zero_angle_v * half_angle.cos() * axis.x,
                    origin.y + zero_angle_v * half_angle.cos() * axis.y,
                    origin.z + zero_angle_v * half_angle.cos() * axis.z,
                ),
                major,
                minor,
                pitch: cadmpeg_ir::math::Vector3::new(
                    std::f64::consts::TAU * slope * half_angle.cos() * axis.x,
                    std::f64::consts::TAU * slope * half_angle.cos() * axis.y,
                    std::f64::consts::TAU * slope * half_angle.cos() * axis.z,
                ),
                axis: *axis,
            },
            std::f64::consts::TAU * slope * half_angle.sin() / zero_angle_radius,
            None,
        )
        .ok()?,
    ))
}

fn zero_entity_surface_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &SurfaceGeometry,
    [u, v]: [f64; 2],
) -> Result<Option<FinitePoint3>, cadmpeg_core::decode::ResourceLimit> {
    let Some([u_scale, v_scale]) = zero_entity_chart_scale(geometry) else {
        return Ok(None);
    };
    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::surface_point(
        ctx,
        geometry,
        u * u_scale,
        v * v_scale,
    ))
}

pub(crate) fn zero_entity_edge_strides_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityEdgeStride> {
    let mut output = Vec::new();
    for &record in records {
        let parsed = (|| {
            if record.tag != [0x5e, 0x1a]
                || tagged_u32(data, record.pos.checked_add(edge_5e1a::TAGGED_ONE_PREFIX)?)
                    != Some(1)
                || data.get(record.pos.checked_add(edge_5e1a::TERMINAL)?) != Some(&0x21)
            {
                return None;
            }
            let mut allocations = [0; 5];
            for (index, allocation) in allocations.iter_mut().enumerate() {
                let offset = edge_5e1a::ALLOCATIONS.checked_add(index.checked_mul(5_usize)?)?;
                *allocation = tagged_u32(data, record.pos.checked_add(offset)?)?;
            }
            if allocations.contains(&0) {
                return None;
            }
            if allocations[0].checked_sub(1) != Some(allocations[3])
                || allocations[0].checked_sub(2) != Some(allocations[4])
            {
                return None;
            }
            Some(ZeroEntityEdgeStride {
                pos: record.pos,
                record_ordinal: record.ordinal,
                allocations,
            })
        })();
        if let Some(record) = parsed {
            output.push(record);
        }
    }
    output
}

pub(crate) fn zero_entity_oriented_use_pairs_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityOrientedUsePair> {
    let mut output = Vec::new();
    for records in records.windows(3) {
        let parsed = (|| {
            let [header, side_one, side_two] = records else {
                return None;
            };
            if header.tag != [0x25, 0x69]
                || side_one.tag != [0x06, 0x38]
                || side_two.tag != [0x06, 0x38]
                || tagged_u32(data, header.pos.checked_add(7_usize)?) != Some(1)
                || data.get(header.pos.checked_add(12_usize)?) != Some(&0x82)
            {
                return None;
            }
            let base_columns = [
                tagged_u32(data, header.pos.checked_add(13_usize)?)?,
                tagged_u32(data, header.pos.checked_add(18_usize)?)?,
            ];
            let parse_use = |record: ZeroEntityRecord, expected_side: u32| {
                if tagged_u32(data, record.pos.checked_add(7_usize)?) != Some(1)
                    || data.get(record.pos.checked_add(12_usize)?) != Some(&0x83)
                    || tagged_u32(data, record.pos.checked_add(13_usize)?) != Some(expected_side)
                {
                    return None;
                }
                let allocations = [
                    tagged_u32(data, record.pos.checked_add(18_usize)?)?,
                    tagged_u32(data, record.pos.checked_add(23_usize)?)?,
                ];
                let expected_allocations = [
                    base_columns[0].checked_add(expected_side)?,
                    base_columns[1].checked_add(expected_side)?,
                ];
                if allocations != expected_allocations {
                    return None;
                }
                Some((
                    ZeroEntityOrientedUse {
                        pos: record.pos,
                        record_ordinal: record.ordinal,
                    },
                    expected_allocations,
                ))
            };
            let (first_use, first_allocations) = parse_use(*side_one, 1)?;
            let (second_use, second_allocations) = parse_use(*side_two, 2)?;
            Some(ZeroEntityOrientedUsePair {
                header_pos: header.pos,
                header_record_ordinal: header.ordinal,
                base_columns,
                side_allocations: [first_allocations, second_allocations],
                uses: [first_use, second_use],
            })
        })();
        if let Some(pair) = parsed {
            output.push(pair);
        }
    }
    output
}

pub(crate) fn zero_entity_vertex_incidences_from_records(
    data: &[u8],
    records: &[ZeroEntityRecord],
) -> Vec<ZeroEntityVertexIncidence> {
    let mut output = Vec::new();
    for records in records.windows(2) {
        let parsed = (|| {
            let [record, owner] = records else {
                return None;
            };
            let count: u8 = match record.tag {
                [0x05, 0x0b] => 2,
                [0x05, 0x10] => 3,
                [0x05, 0x15] => 4,
                _ => return None,
            };
            if tagged_u32(data, record.pos.checked_add(7_usize)?) != Some(1)
                || data.get(record.pos.checked_add(12_usize)?) != Some(&0x80_u8.checked_add(count)?)
                || record.end != owner.pos
                || !zero_entity_vertex_owner(data, *owner)
            {
                return None;
            }
            let slot = |index: usize| {
                let offset = record
                    .pos
                    .checked_add(13_usize)?
                    .checked_add(index.checked_mul(5_usize)?)?;
                tagged_u32(data, offset)
            };
            let allocations = match record.tag {
                [0x05, 0x0b] => ZeroEntityVertexAllocations::Two([slot(0)?, slot(1)?]),
                [0x05, 0x10] => ZeroEntityVertexAllocations::Three([slot(0)?, slot(1)?, slot(2)?]),
                [0x05, 0x15] => {
                    ZeroEntityVertexAllocations::Four([slot(0)?, slot(1)?, slot(2)?, slot(3)?])
                }
                _ => return None,
            };
            if allocations.as_slice().contains(&0) {
                return None;
            }
            Some(ZeroEntityVertexIncidence {
                pos: record.pos,
                record_ordinal: record.ordinal,
                allocations,
            })
        })();
        if let Some(incidence) = parsed {
            output.push(incidence);
        }
    }
    output
}

fn zero_entity_vertex_owner(data: &[u8], record: ZeroEntityRecord) -> bool {
    let Some(expected_end) = record.pos.checked_add(vertex_5d06::LEN) else {
        return false;
    };
    let Some(first_token) = record.pos.checked_add(vertex_5d06::TAGGED_ONE_A) else {
        return false;
    };
    let Some(second_token) = record.pos.checked_add(vertex_5d06::TAGGED_ONE_B) else {
        return false;
    };
    let Some(terminal) = record.pos.checked_add(vertex_5d06::TERMINAL) else {
        return false;
    };
    record.tag == [0x5d, 0x06]
        && record.end == expected_end
        && tagged_u32(data, first_token) == Some(1)
        && tagged_u32(data, second_token) == Some(1)
        && data.get(terminal) == Some(&0)
}

fn tagged_u32(data: &[u8], at: usize) -> Option<u32> {
    (data.get(at) == Some(&0x10)).then(|| View::u32_le_at(data, at.checked_add(1_usize)?))?
}

fn zero_entity_surface_at(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<SurfaceGeometry>, CodecError> {
    let Some((tag, payload)) = (|| {
        let tag_lo = *data.get(record.checked_add(a9_03::TAG_LO_LENGTH_DRIVER)?)?;
        let tag = [*data.get(record.checked_add(a9_03::TAG_HI)?)?, tag_lo];
        if !zero_entity_surface_carrier_tag(tag) {
            return None;
        }
        let payload_end = record.checked_add(usize::from(tag_lo).checked_add(12_usize)?)?;
        let payload = data.get(record.checked_add(a9_03::LEN)?..payload_end)?;
        Some((tag, payload))
    })() else {
        return Ok(None);
    };
    if matches!(tag, [0x34, 0xc8 | 0x5e]) {
        return zero_entity_nurbs_surface(ctx, data, record, refusal);
    }
    Ok(match tag {
        [0x27, 0x6a] => zero_entity_plane(payload),
        [0x28, 0x8a] => zero_entity_cylinder(payload),
        [0x29, 0xb8] => zero_entity_cone(payload),
        [0x2b, 0xc8] => zero_entity_torus(payload),
        _ => None,
    })
}

fn zero_entity_surface_carrier_tag(tag: [u8; 2]) -> bool {
    matches!(
        tag,
        [0x27, 0x6a] | [0x28, 0x8a] | [0x29, 0xb8] | [0x2b | 0x34, 0xc8] | [0x34, 0x5e]
    )
}

fn zero_entity_nurbs_shape(tag: [u8; 2]) -> Option<(usize, usize, usize)> {
    match tag {
        [0x34, 0xc8] => Some((167, 7, 7)),
        [0x34, 0x5e] => Some((141, 5, 7)),
        _ => None,
    }
}

/// The part a refused zero-entity NURBS surface record is given up as
/// (`catia.md`, Partial decode). The part runs from the record start to the
/// end of its pole grid.
const ZERO_ENTITY_NURBS_SURFACE_PART: &str = "zero-entity-nurbs-surface";

fn zero_entity_nurbs_surface(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<SurfaceGeometry>, CodecError> {
    let Some(layout) = zero_entity_nurbs_layout(data, record) else {
        return Ok(None);
    };
    let Some(pole_count) = crate::nurbs_surface_control_count(
        index_from_u32(layout.u_count),
        index_from_u32(layout.v_count),
    ) else {
        return Ok(None);
    };
    let Some(pole_end) = pole_count
        .checked_mul(24)
        .and_then(|bytes| layout.grid.checked_add(bytes))
    else {
        return Ok(None);
    };
    let Some(mut pole_view) = View::over_retained(data).child(layout.grid, pole_end) else {
        return Ok(None);
    };
    let Some(control_points) = crate::nurbs::read_surface_poles(
        ctx,
        &mut pole_view,
        pole_count,
        "catia_zero_entity_nurbs_poles",
    )?
    else {
        return Ok(None);
    };
    let Some(bytes) = data.get(record..layout.end) else {
        return Ok(None);
    };
    let u_knots = zero_entity_expand_knots(
        layout.u_distinct.iter().map(|knot| knot.get()),
        &layout.u_mults,
    );
    let v_knots = zero_entity_expand_knots(
        layout.v_distinct.iter().map(|knot| knot.get()),
        &layout.v_mults,
    );
    let v_count = index_from_u32(layout.v_count);
    Ok(crate::nurbs::assemble_nurbs_surface(
        [
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(layout.u_degree, u_knots, false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(layout.v_degree, v_knots, false),
        ],
        v_count,
        (control_points, None),
        "zero-entity surface",
        refusal,
        &format_args!("zero-entity NURBS surface record at byte {record}"),
        Some(crate::nurbs::SourceFrame {
            kind: ZERO_ENTITY_NURBS_SURFACE_PART,
            offset: record,
            bytes,
        }),
    )?
    .map(|surface| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))))
}

fn zero_entity_expand_knots(
    distinct: impl Iterator<Item = f64>,
    multiplicities: &[u32],
) -> Vec<f64> {
    let mut knots = Vec::new();
    for (knot, &multiplicity) in distinct.zip(multiplicities) {
        knots.extend(std::iter::repeat_with(|| knot).take(index_from_u32(multiplicity)));
    }
    knots
}

fn zero_entity_plane(payload: &[u8]) -> Option<SurfaceGeometry> {
    let origin = f64_point(payload, 10)?;
    let row0 = f64_vector(payload, 34)?.get();
    let row1 = f64_vector(payload, 58)?.get();
    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::new(
            origin,
            cadmpeg_ir::scalar::OrthonormalFrame3::from_units(
                cadmpeg_ir::scalar::UnitVector3::normalized(row0.cross(row1))?,
                cadmpeg_ir::scalar::UnitVector3::normalized(row0)?,
            )?,
        ),
    )))
}

fn zero_entity_cylinder(payload: &[u8]) -> Option<SurfaceGeometry> {
    // The origin sits at offset 8; a one-byte gap separates it from the
    // contiguous frame-row block at offset 33.
    let mut c = crate::wire::cursor::Cursor::new_at(payload, 8)?;
    let origin = c.point3()?;
    c.skip(1)?;
    crate::analytic::cylinder_uvr(&mut c, origin).map(|(geometry, _)| geometry)
}

fn zero_entity_cone(payload: &[u8]) -> Option<SurfaceGeometry> {
    let mut c = crate::wire::cursor::Cursor::new_at(payload, 8)?;
    crate::analytic::cone_ozra(&mut c).map(|(geometry, _, _)| geometry)
}

fn zero_entity_torus(payload: &[u8]) -> Option<SurfaceGeometry> {
    let mut c = crate::wire::cursor::Cursor::new_at(payload, 8)?;
    let (geometry, _, _) = crate::analytic::torus_ozrr(&mut c)?;
    Some(geometry)
}

fn u32_tokens(bytes: &[u8], at: usize, count: usize) -> Option<(Vec<u32>, usize)> {
    let mut view = View::over_retained(bytes);
    view.seek(at)?;
    let mut values = Vec::new();

    for _ in 0..count {
        if view.u8() != Some(0x10) {
            return None;
        }
        let value = view.u32_le()?;
        if value == 0 {
            return None;
        }
        values.push(value);
    }
    Some((values, view.position()))
}

#[cfg(test)]
mod tests {
    use super::{
        oriented_closed_model_endpoints, zero_entity_fixed_logical_length,
        zero_entity_model_curve as model_curve_with_context, zero_entity_model_curve_construction,
        zero_entity_neutral_pcurve, zero_entity_nurbs_layout, zero_entity_record_inventory,
        zero_entity_records, zero_entity_support_occurrence, zero_entity_support_runs,
        zero_entity_surface_point, zero_entity_surfaces, ZeroEntityLoopMembers,
    };
    use crate::test_support::test_geometry::{cone_surface, cylinder_surface, torus_surface};
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::FiniteReal;
    use std::num::NonZeroUsize;

    fn zero_entity_model_curve(
        surface: &SurfaceGeometry,
        pcurve: &PcurveGeometry,
        uv_endpoints: [[f64; 2]; 2],
        record: &dyn std::fmt::Display,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Option<(CurveGeometry, [FiniteReal; 2])> {
        crate::test_support::with_service_context(|ctx| {
            model_curve_with_context(ctx, surface, pcurve, uv_endpoints, record, refusal)
        })
        .expect("compute the model curve")
    }

    #[test]
    fn loop_member_run_bounds_preserve_zero_members_and_terminal_slots() {
        let count = NonZeroUsize::new(3).expect("nonzero loop member count");
        let members =
            ZeroEntityLoopMembers::try_new(4, 2, count).expect("admitted loop member run");
        assert_eq!(members.member_ids().collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(members.support_slots().collect::<Vec<_>>(), [2, 3, 4]);
        assert!(ZeroEntityLoopMembers::try_new(4, 0, count).is_none());
        assert!(ZeroEntityLoopMembers::try_new(4, 3, count).is_none());
        let singleton = ZeroEntityLoopMembers::try_new(u32::MAX, u32::MAX, NonZeroUsize::MIN)
            .expect("admitted loop member run");
        assert_eq!(singleton.member_ids().collect::<Vec<_>>(), [0]);
        assert_eq!(singleton.support_slots().collect::<Vec<_>>(), [u32::MAX]);
    }

    use crate::test_support::test_zero_entity::zero_entity_support_stream;

    fn test_pcurve(points: Vec<Point2>) -> PcurveGeometry {
        PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], points, None, false)
                .unwrap(),
        }
    }

    fn write_tagged_u32(record: &mut [u8], at: usize, value: u32) {
        record[at] = 0x10;
        record[at + 1..at + 5].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn nurbs_layout_requires_the_declared_pole_grid_before_allocation() {
        let mut bytes = vec![0u8; 79];
        bytes[23..31].copy_from_slice(&0.0f64.to_le_bytes());
        bytes[31..39].copy_from_slice(&1.0f64.to_le_bytes());
        write_tagged_u32(&mut bytes, 39, 2);
        write_tagged_u32(&mut bytes, 44, 1000);
        bytes[50..58].copy_from_slice(&0.0f64.to_le_bytes());
        bytes[58..66].copy_from_slice(&1.0f64.to_le_bytes());
        write_tagged_u32(&mut bytes, 66, 2);
        write_tagged_u32(&mut bytes, 71, 1000);

        assert!(zero_entity_nurbs_layout(&bytes, 0).is_none());
    }

    #[test]
    fn nurbs_surface_control_count_has_one_codec_wide_ceiling() {
        assert_eq!(
            crate::nurbs_surface_control_count(1000, 1000),
            Some(1_000_000)
        );
        assert_eq!(crate::nurbs_surface_control_count(1001, 1000), None);
        assert_eq!(crate::nurbs_surface_control_count(usize::MAX, 2), None);
    }

    fn support_pcurve_record(tag: u8) -> Vec<u8> {
        let logical_len = if tag == 0x18 {
            292
        } else {
            zero_entity_fixed_logical_length([0x21, tag]).unwrap_or(usize::from(tag) + 12)
        };
        let mut record = vec![0u8; logical_len];
        record[..4].copy_from_slice(&[0xa9, 0x03, 0x21, tag]);
        write_tagged_u32(&mut record, 12, 1);
        let (knots, multiplicities, control_count, rational): (&[_], &[_], usize, bool) = match tag
        {
            0x18 => (&[0.0, 0.25, 0.5, 0.75, 1.0], &[4, 2, 2, 2, 4], 10, false),
            0x45 => (
                &[0.0, 0.2, 0.4, 0.6, 0.8, 1.0],
                &[4, 2, 2, 2, 2, 4],
                12,
                false,
            ),
            0x71 => (&[0.0, 1.0], &[2, 2], 2, false),
            0x72 => (
                &[0.0, 1.0 / 6.0, 2.0 / 6.0, 0.5, 4.0 / 6.0, 5.0 / 6.0, 1.0],
                &[4, 2, 2, 2, 2, 2, 4],
                14,
                false,
            ),
            0x91 => (&[0.0, 1.0], &[4, 4], 4, false),
            0x99 => (&[0.0, 1.0], &[3, 3], 3, true),
            0x9f => (
                &[
                    0.0,
                    1.0 / 7.0,
                    2.0 / 7.0,
                    3.0 / 7.0,
                    4.0 / 7.0,
                    5.0 / 7.0,
                    6.0 / 7.0,
                    1.0,
                ],
                &[4, 2, 2, 2, 2, 2, 2, 4],
                16,
                false,
            ),
            0xd6 => (&[0.0, 0.5, 1.0], &[3, 2, 3], 5, true),
            0xe8 => (&[0.0, 0.25, 0.5, 0.75, 1.0], &[4, 1, 1, 1, 4], 7, false),
            _ => panic!("unexpected branch"),
        };
        let knot_start = 67;
        for (index, knot) in knots.iter().enumerate() {
            record[knot_start + index * 8..knot_start + (index + 1) * 8]
                .copy_from_slice(&f64::to_le_bytes(*knot));
        }
        let multiplicity_start = knot_start + knots.len() * 8;
        for (index, multiplicity) in multiplicities.iter().copied().enumerate() {
            write_tagged_u32(&mut record, multiplicity_start + index * 5, multiplicity);
        }
        let pole_start = multiplicity_start + multiplicities.len() * 5;
        let points = (0..control_count)
            .map(|index| {
                let parameter = cadmpeg_core::convert::f64_from_index(index)
                    .expect("fixture index is exactly representable")
                    / cadmpeg_core::convert::f64_from_index(control_count - 1)
                        .expect("fixture index is exactly representable");
                [parameter, parameter * (1.0 - parameter)]
            })
            .collect::<Vec<_>>();
        for (index, point) in points.iter().enumerate() {
            let at = pole_start + index * 16;
            record[at..at + 8].copy_from_slice(&f64::to_le_bytes(point[0]));
            record[at + 8..at + 16].copy_from_slice(&f64::to_le_bytes(point[1]));
        }
        if rational {
            let weight_start = pole_start + points.len() * 16;
            for (index, weight) in (0..control_count)
                .map(|index| if index == control_count / 2 { 0.5 } else { 1.0 })
                .enumerate()
            {
                let at = weight_start + index * 8;
                record[at..at + 8].copy_from_slice(&f64::to_le_bytes(weight));
            }
        }
        record
    }

    #[test]
    fn support_run_lifts_midpoint_across_a_wide_finite_pcurve_domain() {
        let mut stream = zero_entity_support_stream();
        let support_start = 0x6a + 12;
        stream[support_start + 67..support_start + 75].copy_from_slice(&(-f64::MAX).to_le_bytes());
        stream[support_start + 75..support_start + 83].copy_from_slice(&f64::MAX.to_le_bytes());
        let runs = zero_entity_support_runs(&stream);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].supports.len(), 1);
        assert_eq!(
            runs[0].supports[0].model_midpoint.map(FinitePoint3::get),
            Some(Point3::new(3.0, 8.0, 3.0))
        );
    }

    #[test]
    fn a_support_arc_of_two_spans_keeps_its_radius() {
        let mut bytes = support_pcurve_record(0xd6);
        let doubles = |bytes: &mut [u8], at: usize, values: &[f64]| {
            for (slot, value) in bytes[at..].chunks_exact_mut(8).zip(values) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        };
        let corner = std::f64::consts::FRAC_1_SQRT_2;
        let poles = [2.0, 0.0, 2.0, 2.0, 0.0, 2.0, -2.0, 2.0, -2.0, 0.0];
        doubles(&mut bytes, 106, &poles);
        doubles(&mut bytes, 186, &[1.0, corner, 1.0, corner, 1.0]);
        let records = zero_entity_records(&bytes);
        let [record] = records.as_slice() else {
            panic!("one support record")
        };
        let support =
            zero_entity_support_occurrence(&bytes, *record, &mut crate::nurbs::LaneRefusals::new())
                .expect("a support");
        let pcurve = support.pcurve.expect("a pcurve");
        for step in 0..=8 {
            let point = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve,
                f64::from(step) / 8.0,
            )
            .expect("a point")
            .get();
            assert!((point.u.hypot(point.v) - 2.0).abs() < 1.0e-12, "{point:?}");
        }
    }

    #[test]
    fn affine_cone_pcurve_lifts_to_an_exact_conical_helix() {
        use cadmpeg_ir::math::Vector3;

        let half_angle = 0.25;
        let surface = cone_surface(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            half_angle,
        );
        let pcurve = test_pcurve(vec![Point2::new(0.0, 1.0), Point2::new(0.5, 2.0)]);
        let Some(ProceduralCurveDefinition::Helix(helix_payload)) =
            zero_entity_model_curve_construction(&surface, &pcurve)
        else {
            panic!("conical helix")
        };
        let angle_range = *helix_payload.angle_range();
        let center = *helix_payload.center().as_raw();
        let major = *helix_payload.major();
        let minor = *helix_payload.minor();
        let pitch = *helix_payload.pitch();
        let apex_factor = helix_payload.apex_factor();
        let axis = *helix_payload.axis();

        let slope = 2.0;
        let start_radius = 2.0 + half_angle.sin();
        assert_eq!(angle_range.get(), [0.0, 0.5]);
        assert_eq!(center, Point3::new(1.0, 2.0, 3.0 + half_angle.cos()));
        assert_eq!(major, Vector3::new(start_radius, 0.0, 0.0));
        assert_eq!(minor, Vector3::new(0.0, start_radius, 0.0));
        assert_eq!(
            pitch,
            Vector3::new(0.0, 0.0, std::f64::consts::TAU * slope * half_angle.cos())
        );
        assert_eq!(
            apex_factor.get(),
            std::f64::consts::TAU * slope * half_angle.sin() / start_radius
        );
        assert_eq!(axis, Vector3::new(0.0, 0.0, 1.0));

        let revolution_fraction = angle_range[1] / std::f64::consts::TAU;
        let end_radius = start_radius * (1.0 + apex_factor.get() * revolution_fraction);
        assert!((end_radius - (2.0 + 2.0 * half_angle.sin())).abs() < 1.0e-12);
        assert!(
            (center.z + pitch.z * revolution_fraction - (3.0 + 2.0 * half_angle.cos())).abs()
                < 1.0e-12
        );
        for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let angle = angle_range[0] + fraction * (angle_range[1] - angle_range[0]);
            let revolution_fraction = (angle - angle_range[0]) / std::f64::consts::TAU;
            let radial_scale = 1.0 + apex_factor.get() * revolution_fraction;
            let construction_point = Point3::new(
                center.x
                    + radial_scale * (major.x * angle.cos() + minor.x * angle.sin())
                    + pitch.x * revolution_fraction,
                center.y
                    + radial_scale * (major.y * angle.cos() + minor.y * angle.sin())
                    + pitch.y * revolution_fraction,
                center.z
                    + radial_scale * (major.z * angle.cos() + minor.z * angle.sin())
                    + pitch.z * revolution_fraction,
            );
            let surface_point = crate::test_support::with_service_context(|ctx| {
                zero_entity_surface_point(ctx, &surface, [angle, 1.0 + fraction])
            })
            .expect("evaluator allocation succeeds")
            .expect("finite cone point");
            assert!((construction_point.x - surface_point.x).abs() < 1.0e-12);
            assert!((construction_point.y - surface_point.y).abs() < 1.0e-12);
            assert!((construction_point.z - surface_point.z).abs() < 1.0e-12);
        }
    }

    #[test]
    fn negative_cone_latitude_radius_flips_the_circle_reference_direction() {
        use cadmpeg_ir::math::Vector3;

        let surface = cone_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        );
        let endpoints = [[0.0, -2.0], [1.0, -2.0]];
        let pcurve = test_pcurve(
            endpoints
                .map(|[u, v]| Point2::new(u, v))
                .into_iter()
                .collect(),
        );
        let (curve, parameters) = zero_entity_model_curve(
            &surface,
            &pcurve,
            endpoints,
            &"test support record",
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("cone latitude");
        for index in 0..2 {
            let curve_point = cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &curve,
                parameters[index].get(),
            )
            .expect("circle point");
            let surface_point = crate::test_support::with_service_context(|ctx| {
                zero_entity_surface_point(ctx, &surface, endpoints[index])
            })
            .expect("evaluator allocation succeeds")
            .expect("cone point");
            assert!((curve_point.x - surface_point.x).abs() < 1.0e-12);
            assert!((curve_point.y - surface_point.y).abs() < 1.0e-12);
            assert!((curve_point.z - surface_point.z).abs() < 1.0e-12);
        }
    }

    #[test]
    fn zero_entity_model_curve_refuses_unrepresentable_circle_parameters() {
        use cadmpeg_ir::math::Vector3;

        let surface = cylinder_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            f64::from_bits(1),
        );
        let endpoints = [[0.0, 0.0], [1.0, 0.0]];
        let pcurve = test_pcurve(vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)]);
        assert!(zero_entity_model_curve(
            &surface,
            &pcurve,
            endpoints,
            &"test support record",
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .is_none());
    }

    #[test]
    fn analytic_support_endpoints_use_native_surface_charts() {
        use cadmpeg_ir::math::Vector3;

        let origin = Point3::new(0.0, 0.0, 0.0);
        let x = Vector3::new(1.0, 0.0, 0.0);
        let z = Vector3::new(0.0, 0.0, 1.0);
        let cylinder = cylinder_surface(origin, z, x, 2.0);
        let cone = cone_surface(origin, z, x, 2.0, 1.0, std::f64::consts::FRAC_PI_4);
        let torus = torus_surface(origin, z, x, 4.0, 2.0);

        let cylinder_point = crate::test_support::with_service_context(|ctx| {
            zero_entity_surface_point(ctx, &cylinder, [std::f64::consts::PI, 3.0])
        })
        .expect("evaluator allocation succeeds")
        .expect("cylinder");
        let cone_point = crate::test_support::with_service_context(|ctx| {
            zero_entity_surface_point(ctx, &cone, [std::f64::consts::FRAC_PI_2, 3.0])
        })
        .expect("evaluator allocation succeeds")
        .expect("cone");
        let torus_point = crate::test_support::with_service_context(|ctx| {
            zero_entity_surface_point(
                ctx,
                &torus,
                [2.0 * std::f64::consts::PI, std::f64::consts::PI],
            )
        })
        .expect("evaluator allocation succeeds")
        .expect("torus");

        assert!(cylinder_point.x.abs() < 1.0e-12);
        assert!((cylinder_point.y - 2.0).abs() < 1.0e-12);
        assert_eq!(cylinder_point.z, 3.0);
        assert!(cone_point.x.abs() < 1.0e-12);
        assert!((cone_point.y - (2.0 + 3.0 / 2.0_f64.sqrt())).abs() < 1.0e-12);
        assert!((cone_point.z - 3.0 / 2.0_f64.sqrt()).abs() < 1.0e-12);
        assert!(torus_point.x.abs() < 1.0e-12);
        assert!((torus_point.y - 4.0).abs() < 1.0e-12);
        assert_eq!(torus_point.z, 2.0);
    }

    #[test]
    fn support_pcurve_conversion_uses_the_neutral_surface_chart() {
        use cadmpeg_ir::math::Vector3;

        let pcurve = test_pcurve(vec![Point2::new(2.0, 3.0), Point2::new(4.0, 5.0)]);
        let cylinder = cylinder_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        );
        assert_eq!(
            zero_entity_neutral_pcurve(
                &cylinder,
                &pcurve,
                &"test support record",
                &mut crate::nurbs::LaneRefusals::new()
            ),
            Some(test_pcurve(vec![
                Point2::new(1.0, 3.0),
                Point2::new(2.0, 5.0),
            ]))
        );

        let cone = cone_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            0.25,
        );
        let Some(PcurveGeometry::Nurbs { nurbs }) = zero_entity_neutral_pcurve(
            &cone,
            &pcurve,
            &"test support record",
            &mut crate::nurbs::LaneRefusals::new(),
        ) else {
            panic!("neutral cone pcurve")
        };
        assert_eq!(nurbs.control_points()[0].u, 2.0);
        assert_eq!(nurbs.control_points()[0].v, 3.0 * 0.25_f64.cos());

        let torus = torus_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            2.0,
        );
        let Some(PcurveGeometry::Nurbs { nurbs }) = zero_entity_neutral_pcurve(
            &torus,
            &pcurve,
            &"test support record",
            &mut crate::nurbs::LaneRefusals::new(),
        ) else {
            panic!("neutral torus pcurve")
        };
        assert_eq!(nurbs.control_points()[1], Point2::new(1.0, 2.5));
    }

    #[test]
    fn oriented_endpoint_tape_closes_one_missing_occurrence() {
        let finite = |point| FinitePoint3::new(point).expect("finite test endpoint");
        let first = finite(Point3::new(1.0, 0.0, 0.0));
        let second = finite(Point3::new(0.0, 1.0, 0.0));
        let third = finite(Point3::new(0.0, 0.0, 1.0));
        let endpoints = [Some([first, second]), Some([third, second]), None];

        assert_eq!(
            oriented_closed_model_endpoints(&endpoints, &[true, false, true]),
            Some(vec![[first, second], [second, third], [third, first],])
        );
        assert!(oriented_closed_model_endpoints(&[endpoints[0], None, None], &[true; 3]).is_none());
        assert!(oriented_closed_model_endpoints(
            &[
                Some([first, second]),
                Some([finite(Point3::new(1.0, 1.0, 0.0)), first]),
            ],
            &[true; 2],
        )
        .is_none());
    }

    #[test]
    fn record_walk_skips_complete_logical_support_continuations() {
        let fixture = zero_entity_support_stream();
        let plane = &fixture[..0x6a + 12];
        let mut support = support_pcurve_record(0x45);
        support[13..17].copy_from_slice(&42u32.to_le_bytes());
        support[200..204].copy_from_slice(&[0xa9, 0x03, 0x27, 0x6a]);

        let mut stream = plane.to_vec();
        stream.extend(support);
        stream.extend(plane);

        assert_eq!(zero_entity_surfaces(&stream).len(), 2);
        let runs = zero_entity_support_runs(&stream);
        let [run] = runs.as_slice() else {
            panic!("one support run")
        };
        assert_eq!(run.supports.len(), 1);
        assert_eq!(run.supports[0].tag, [0x21, 0x45]);
    }

    #[test]
    fn malformed_extended_carrier_stops_before_its_unbounded_continuation() {
        let fixture = zero_entity_support_stream();
        let plane = &fixture[..0x6a + 12];
        let mut stream = vec![0u8; 0xc8 + 12];
        stream[..4].copy_from_slice(&[0xa9, 0x03, 0x34, 0xc8]);
        stream[80..80 + plane.len()].copy_from_slice(plane);
        stream.extend(plane);

        assert!(zero_entity_record_inventory(&stream).is_empty());
        assert!(zero_entity_surfaces(&stream).is_empty());
    }

    #[test]
    fn damaged_long_2118_record_stops_the_walk_instead_of_scanning_payload() {
        let fixture = zero_entity_support_stream();
        let plane = &fixture[..0x6a + 12];
        let mut stream = vec![0u8; 292];
        stream[..4].copy_from_slice(&[0xa9, 0x03, 0x21, 0x18]);
        stream[12] = 0x10;
        stream[132..140].copy_from_slice(&f64::NAN.to_le_bytes());
        stream[150..154].copy_from_slice(&[0xa9, 0x03, 0x27, 0x6a]);
        stream.extend(plane);

        assert!(zero_entity_records(&stream).is_empty());
    }

    #[test]
    fn malformed_face_roster_reports_truncation_offset() {
        let fixture = zero_entity_support_stream();
        let plane = &fixture[..0x6a + 12];
        let mut stream = vec![0xa9, 0x03, 0x61, 0x42, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        stream.extend(plane);
        let (records, truncated_at) =
            super::zero_entity_records_in_range_checked(&stream, 0..stream.len());
        assert!(records.is_empty());
        assert_eq!(truncated_at, Some(0));
    }

    #[test]
    fn a_ruling_or_a_circle_up_to_rounding_is_no_helix() {
        let cylinder =
            SurfaceGeometry::Solved(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    0.2,
                )
                .expect("cylinder"),
            ));
        for end in [[1.5_f64.next_up(), 9.0], [2.5, 5.0_f64.next_up()]] {
            let nurbs = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![cadmpeg_ir::math::Point2::new(1.5, 5.0), end.into()],
                None,
                false,
            )
            .expect("pcurve");
            let construction =
                zero_entity_model_curve_construction(&cylinder, &PcurveGeometry::Nurbs { nurbs });
            assert!(construction.is_none(), "{construction:?}");
        }
    }

    #[test]
    fn sloped_degree_one_pcurve_on_cylinder_builds_helix_construction() {
        let cylinder =
            SurfaceGeometry::Solved(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                    5.0,
                )
                .expect("cylinder"),
            ));
        let nurbs = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(std::f64::consts::FRAC_PI_2, 5.0),
            ],
            None,
            false,
        )
        .expect("pcurve");
        let construction =
            zero_entity_model_curve_construction(&cylinder, &PcurveGeometry::Nurbs { nurbs });
        assert!(matches!(
            construction,
            Some(ProceduralCurveDefinition::Helix(_))
        ));
    }

    #[test]
    fn loop_record_decodes_max_u8_reference_count_and_packed_senses() {
        // 127 references = 63 edges (the largest valid `0x80 + reference_count` u8 header).
        let edge_count = 63_usize;
        let reference_count = edge_count * 2 + 1;
        let packed_length = (edge_count * 3).div_ceil(8);
        let mut data = vec![0xa9, 0x03, 0x62, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
        data.push(0x80_u8 + u8::try_from(reference_count).expect("fits u8"));
        for edge in 0..edge_count {
            let member = u32::try_from(200 - edge).expect("fits u32");
            data.push(0x10);
            data.extend_from_slice(&member.to_le_bytes());
            data.push(0x10);
            data.extend_from_slice(&1_u32.to_le_bytes());
        }
        data.push(0x10);
        data.extend_from_slice(&201_u32.to_le_bytes());
        data.push(0x80_u8 + u8::try_from(edge_count).expect("fits u8"));
        data.push(0x41);
        let mut packed = vec![0_u8; packed_length];
        for edge in 0..edge_count {
            let code = if edge % 2 == 0 { 7_u8 } else { 2_u8 };
            let bit = edge * 3;
            for offset in 0..3 {
                if (code >> offset) & 1 != 0 {
                    packed[(bit + offset) / 8] |= 1_u8 << ((bit + offset) % 8);
                }
            }
        }
        data.extend_from_slice(&packed);
        data.push(0x01);
        let record = super::ZeroEntityRecord {
            pos: 0,
            end: data.len(),
            ordinal: 202,
            tag: [0x62, 0x00],
        };
        let loops = super::zero_entity_loops_from_records(&data, &[record]);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].forward_senses.len(), edge_count);
        for (edge, &forward) in loops[0].forward_senses.iter().enumerate() {
            assert_eq!(forward, edge % 2 == 0);
        }
    }
}
