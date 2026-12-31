// SPDX-License-Identifier: Apache-2.0
//! PSB scalar forms with context-independent IEEE-754 mappings.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod sheet_frames;
pub(crate) mod sweep;

pub(crate) mod revolution_frames;

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::bytes::{assemble_f32_be, assemble_f64_be};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteVector;

use crate::axis::Axis;
use crate::psb::{compact_int, short_form_float};

pub(crate) const EPS_SUPPORT_FRAME_AGREEMENT: f64 = 1.0e-9;

/// The widest fixed positional slot table the format defines: the twelve-slot
/// positional `local_sys` of a surface prototype, whose slots 0 to 2 and 6 to 8
/// hold the two support directions and whose slots 9 to 11 hold the origin.
/// Read from `docs/formats/creo_prt.md`: "The body then contains exactly one
/// complete twelve-slot positional `local_sys`", and the ND-layout paragraph
/// that numbers those slots.
///
/// A scalar body states its slots with inherited and multi-slot encodings, so
/// far fewer bytes than slots can state a complete table. The shortest is two:
/// `e7 <count>` states the whole table, because `docs/formats/creo_prt.md:641`
/// reads "Within a named prototype `local_sys`, `e7 <count>` advances over
/// `count` inherited scalar slots", the count is one compact-integer byte for
/// every count this table can hold, and
/// `crate::surface::sequential_named_local_system_slots` requires that count to
/// be positive. `18 e5` states three slots in the same two bytes. No one-byte
/// token states a table: a bare terminal `18` states one slot.
/// A declared slot count at or below this width is therefore admitted whatever
/// the remaining byte count; the exact proof that the bytes carry the slots is
/// `decode_exact_scalars`, which requires the cursor to consume the body
/// exactly.
const POSITIONAL_SLOT_TABLE_WIDTH: usize = 12;

/// The remaining bytes of a scalar body whose declared slot count its own bytes
/// can carry, or `None` when the record states no such body.
///
/// The record states its slot count before its values. Three things make a
/// scalar body:
///
/// - `dimensions_end > 1 && values_start > dimensions_end`: both compact
///   integers advanced, so the record states a shape.
/// - `payload.get(values_start..)`: the values start inside the payload. A
///   `values_start` past the end states no bytes at all, and the record is
///   refused rather than read as "zero bytes remain".
/// - The slot count fits those bytes. One slot decodes at least one byte --
///   [`decode_in_lane`]'s shortest form consumes one -- and
///   `decode_exact_scalars` requires the cursor to consume the body exactly, so
///   a slot count above the remaining byte count states more slots than the
///   bytes can carry. That one byte per slot is the bound the decoder enforces;
///   nothing in the format states a denser one.
///
/// A slot count at or below [`POSITIONAL_SLOT_TABLE_WIDTH`] is admitted
/// whatever the remaining byte count, because the widest fixed positional table
/// the format defines is stated by a prototype body of any length and the exact
/// proof that the bytes carry the slots is the decode itself.
///
/// At the surface route this guard admits the body; it does not decode it.
/// `docs/formats/creo_prt.md` states that the bounded scalar body "encodes its
/// declared slots sequentially; no byte may be skipped between slot encodings",
/// and it gives a byte that no scalar encoding defines no width of its own.
/// `scalar_slots` (`crate::surface::scalar_slots`) therefore refuses a body
/// that states such a byte, and refuses a body that ends before its declared
/// count, because that line states no rule for either. The two refusals are the
/// decoder's, and they are the decode's own exact-consumption proof, not a
/// contradiction of the admission above.
pub(crate) fn admitted_scalar_body(
    payload: &[u8],
    values_start: usize,
    slot_count: usize,
) -> Option<&[u8]> {
    let remaining = payload.get(values_start..)?;
    (slot_count <= remaining.len() || slot_count <= POSITIONAL_SLOT_TABLE_WIDTH)
        .then_some(remaining)
}

/// The `f9 <dimensions> <count>` header of a dimensioned scalar body.
pub(crate) struct DimensionedScalarHeader {
    pub(crate) dimensions: u32,
    pub(crate) count: u32,
    pub(crate) slot_count: usize,
    pub(crate) values_start: usize,
}

pub(crate) fn dimensioned_scalar_header(body: &[u8]) -> Option<DimensionedScalarHeader> {
    (body.first() == Some(&crate::psb::token::SCALAR_BODY)).then_some(())?;
    let (dimensions, cursor) = crate::psb::compact_int(body, 1)?;
    let (count, values_start) = crate::psb::compact_int(body, cursor)?;
    let slot_count = usize::try_from(dimensions)
        .ok()?
        .checked_mul(usize::try_from(count).ok()?)?;
    Some(DimensionedScalarHeader {
        dimensions,
        count,
        slot_count,
        values_start,
    })
}

fn repeat_scalar_slots(values: &mut [f64], slot: &mut usize, token: u8) -> Option<()> {
    let (count, _) = crate::psb::repeat_run(std::slice::from_ref(&token), 0, |_, _| None)?;
    let previous = *values.get(slot.checked_sub(1)?)?;
    let end = slot.checked_add(count)?;
    values.get_mut(*slot..end)?.fill(previous);
    *slot = end;
    Some(())
}

const COMPACT_PLANE_ORIGIN_REFUSAL: &str =
    "compact plane rotation requires exactly twelve finite slots and no trailing bytes";

struct CompactRotation<const N: usize> {
    slots: [f64; N],
    filled: usize,
    u: [f64; 3],
    v: [f64; 3],
    normal: [f64; 3],
    right_handed: bool,
}

fn compact_rotation<const N: usize>(
    body: &[u8],
    view: &mut View<'_>,
    zero_run_ends_at: impl Fn(usize, usize) -> bool,
) -> Option<CompactRotation<N>> {
    let mut slots = [0.0; N];
    let mut filled = 0usize;
    let mut repeated = false;
    while filled < 9 {
        match view.u8()? {
            token @ 0xe4..=0xe6 => {
                repeat_scalar_slots(&mut slots, &mut filled, token)?;
                repeated = true;
            }
            0xe7 => {
                let head_at = view.read_len().checked_sub(1)?;
                let (count, end) =
                    crate::psb::repeat_run(body, head_at, crate::psb::reference_repeat_count)?;
                let previous = *slots.get(filled.checked_sub(1)?)?;
                let next = filled.checked_add(count)?;
                (previous == 0.0 && zero_run_ends_at(next, end)).then_some(())?;
                slots.get_mut(filled..next)?.fill(previous);
                filled = next;
                view.seek(end)?;
                repeated = true;
            }
            token @ (0x18 | 0x0f | 0x10) => {
                slots[filled] = match token {
                    0x0f => 1.0,
                    0x10 => -1.0,
                    _ => 0.0,
                };
                filled = filled.checked_add(1)?;
            }
            _ => return None,
        }
    }
    repeated.then_some(())?;
    let mut frame = [0.0; 12];
    frame[..9].copy_from_slice(&slots[..9]);
    let [u, v, normal, _] = crate::vecmath::local_system_columns(frame);
    if ![u, v, normal]
        .into_iter()
        .all(|axis| crate::vecmath::dot(axis, axis) == 1.0)
        || crate::vecmath::dot(u, v) != 0.0
        || crate::vecmath::dot(u, normal) != 0.0
        || crate::vecmath::dot(v, normal) != 0.0
    {
        return None;
    }
    Some(CompactRotation {
        slots,
        filled,
        u,
        v,
        normal,
        right_handed: crate::vecmath::cross(u, v) == normal,
    })
}

pub(crate) fn decode_compact_rotation_frame_prefix(
    body: &[u8],
) -> Option<(FiniteVector<12>, usize)> {
    let mut view = View::over_retained(body);
    let CompactRotation { u, v, normal, .. } =
        compact_rotation::<9>(body, &mut view, |slot, _| slot <= 9)
            .filter(|rotation| rotation.right_handed)?;
    let slots = FiniteVector::new([
        u[0], u[1], u[2], v[0], v[1], v[2], normal[0], normal[1], normal[2], 0.0, 0.0, 0.0,
    ])?;
    Some((slots, view.read_len()))
}

pub(crate) fn decode_compact_plane_rotation(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<FiniteVector<12>, &'static str>> {
    decode_compact_plane_rotation_impl(body, cache, true)
        .map(|result| result.map(|(values, _)| values))
}

pub(crate) fn decode_compact_plane_rotation_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    decode_compact_plane_rotation_impl(body, cache, false)?.ok()
}

fn decode_compact_plane_rotation_impl(
    body: &[u8],
    cache: &ScalarCache,
    require_full: bool,
) -> Option<Result<(FiniteVector<12>, usize), &'static str>> {
    if let Some(frame) = revolution_frames::prefix(body, cache) {
        return Some(frame.and_then(|(values, end)| {
            if require_full && end != body.len() {
                return Err(COMPACT_PLANE_ORIGIN_REFUSAL);
            }
            let supports =
                revolution_frames::supports(values).ok_or(COMPACT_PLANE_ORIGIN_REFUSAL)?;
            Ok((supports, end))
        }));
    }
    let mut view = View::over_retained(body);
    let CompactRotation {
        slots: mut values,
        filled: mut slot,
        u,
        v,
        normal,
        right_handed,
    } = compact_rotation::<12>(body, &mut view, |slot, end| {
        slot == 12 && (!require_full || end == body.len())
    })?;
    if !right_handed {
        return Some(Err(
            "compact plane rotation requires a right-handed signed basis",
        ));
    }
    let origin = (|| {
        let mut cursor = view.read_len();
        fill_scalar_runs(
            &mut values,
            &mut slot,
            &mut cursor,
            12,
            |offset, previous| {
                decode_stateful_scalar_run(body, offset, previous, cache, StatefulScalarKind::Plane)
            },
        )?;
        view.seek(cursor)?;
        (!require_full || view.is_empty()).then_some(())?;
        let [.., origin] = crate::vecmath::local_system_lanes(values);
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            origin.into(),
            normal.into(),
            u.into(),
        )
        .ok()?;
        Some((
            FiniteVector::new([
                u[0], u[1], u[2], 0.0, 0.0, 0.0, v[0], v[1], v[2], origin[0], origin[1], origin[2],
            ])?,
            view.read_len(),
        ))
    })();
    Some(origin.ok_or(COMPACT_PLANE_ORIGIN_REFUSAL))
}

pub(crate) const fn be_f64(bytes: [u8; 8]) -> f64 {
    assemble_f64_be(bytes)
}

pub(crate) const fn be_f32(bytes: [u8; 4]) -> f32 {
    assemble_f32_be(bytes)
}

/// Section-local dictionary formed by distinct raw `0x46` token images.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScalarCache {
    entries: Vec<f64>,
    paired_byte_1_by_tail: BTreeMap<[u8; 6], Option<u8>>,
}

impl ScalarCache {
    /// Build the dictionary in first-appearance order from every complete
    /// eight-byte sequence beginning with `0x46` in one section.
    pub(crate) fn from_section(section: &[u8]) -> Self {
        let mut entries = Vec::<f64>::new();
        let mut seen = HashSet::<[u8; 8]>::new();
        let mut paired_byte_1_by_tail = BTreeMap::new();
        for offset in 0..section.len() {
            if section[offset] != 0x46 {
                continue;
            }
            let Some(end) = offset.checked_add(8) else {
                continue;
            };
            let Some(&[byte_0, byte_1, byte_2, byte_3, byte_4, byte_5, byte_6, byte_7]) =
                section.get(offset..end)
            else {
                continue;
            };
            let raw = [
                byte_0, byte_1, byte_2, byte_3, byte_4, byte_5, byte_6, byte_7,
            ];
            if !seen.insert(raw) {
                continue;
            }
            let mut ieee = raw;
            ieee[0] = 0x40;
            let tail = [raw[2], raw[3], raw[4], raw[5], raw[6], raw[7]];
            match paired_byte_1_by_tail.entry(tail) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some(raw[1]));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if (*entry.get()).is_some_and(|existing| existing != raw[1]) {
                        *entry.get_mut() = None;
                    }
                }
            }
            // endian-exception: reconstructed-scalar
            entries.push(f64::from_be_bytes(ieee));
        }
        Self {
            entries,
            paired_byte_1_by_tail,
        }
    }

    fn value(&self, index: u32) -> Option<f64> {
        self.entries.get(usize::try_from(index).ok()?).copied()
    }

    fn paired_byte_1(&self, tail: &[u8]) -> Option<u8> {
        self.paired_byte_1_by_tail
            .get(<&[u8; 6]>::try_from(tail).ok()?)
            .copied()
            .flatten()
    }
}

const GENERIC_LANE_OPENERS: &[u8] = &[
    0x0d, 0x0f, 0x18, 0x29, 0x2a, 0x2d, 0x2e, 0x2f, 0x41, 0x42, 0x43, 0x46, 0x47, 0x48, 0x4b, 0x5e,
    0x66, 0x67, 0x68, 0x6a, 0x71, 0x76, 0x77, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a,
    0x8b, 0x8c, 0x8d, 0x8e, 0x8f, 0x9e, 0xa3, 0xaf, 0xb0, 0xb1, 0xb3, 0xb9, 0xbf, 0xd1, 0xd3, 0xde,
    0xdf, 0xe4, 0xe6, 0xe8,
];

/// The index at `offset` of a section-cache reference, and the offset after it.
///
/// A control byte opens no compact integer. After `18` it is the index itself,
/// unless the lane defines it as the start of a scalar form.
pub(crate) fn cache_index(data: &[u8], offset: usize) -> Option<(u32, usize)> {
    match *data.get(offset)? {
        index @ 0xc0..=0xff => Some((u32::from(index), offset.checked_add(1)?)),
        _ => compact_int(data, offset),
    }
}

pub(crate) fn decode_in_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match *data.get(offset)? {
        0x18 => {
            let next_offset = offset.checked_add(1)?;
            if crate::psb::zero_prefix(data, offset, |at| {
                data.get(at).is_some_and(|next| {
                    GENERIC_LANE_OPENERS.contains(next)
                        || matches!(next, 0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf7 | 0xf8)
                })
            })
            .is_some()
            {
                return Some((0.0, next_offset));
            }
            let (index, end) = cache_index(data, next_offset)?;
            Some((cache.value(index)?, end))
        }
        0x9e | 0xa3 => {
            let tail = data.get(offset.checked_add(1)?..offset.checked_add(7)?)?;
            let first = if data[offset] == 0x9e { 0x40 } else { 0xc0 };
            ieee7_with_prefix(data, offset, first, cache.paired_byte_1(tail)?)
        }
        head @ (0x76 | 0xb3) => ieee7_dict(data, offset, dict_head(head)?),
        0xe8 if offset.checked_add(1).and_then(|next| data.get(next)) == Some(&0) => {
            Some((1.0, offset.checked_add(2)?))
        }
        _ => decode(data, offset),
    }
}

/// Decode one scalar in a positional surface or curve row lane.
///
/// Positional rows store `0x71` as a seven-byte sub-one IEEE form with an
/// implicit zero low byte. Named scalar fields use the eight-byte `0x71`
/// form handled by [`decode_in_lane`].
pub(crate) fn decode_in_row_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    let next = offset.checked_add(1)?;
    if crate::psb::zero_prefix(data, offset, |next| data.get(next) == Some(&0x0e)).is_some() {
        return Some((0.0, next));
    }
    if data.get(offset) == Some(&0x0e) {
        return Some((-0.5, next));
    }
    if data.get(offset) == Some(&0x71) {
        return ieee7(data, offset, 0x3f);
    }
    decode_in_lane(data, offset, cache)
}

pub(crate) fn decode_in_pcurve_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    decode_in_row_lane(data, offset, cache).or_else(|| decode_positive_dict(data, offset))
}

pub(crate) fn decode_in_surface_row_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    let next = offset.checked_add(1)?;
    if crate::psb::zero_prefix(data, offset, |next| {
        matches!(data.get(next), Some(0x73 | 0x92 | 0xa0 | 0xbb | 0xda))
    })
    .is_some()
    {
        return Some((0.0, next));
    }
    if data.get(offset) == Some(&0xa0) {
        return ieee7_dict(data, offset, 0xc015);
    }
    if matches!(data.get(offset), Some(0x92 | 0xda)) {
        let payload = data.get(next..)?.first_chunk::<6>()?;
        // endian-exception: reconstructed-scalar
        let signed = i64::from_be_bytes([
            if payload[0] & 0x80 == 0 { 0 } else { 0xff },
            if payload[0] & 0x80 == 0 { 0 } else { 0xff },
            payload[0],
            payload[1],
            payload[2],
            payload[3],
            payload[4],
            payload[5],
        ]);
        return Some((
            cadmpeg_core::convert::f64_from_i64(signed)?,
            offset.checked_add(7)?,
        ));
    }
    if let Some(&head @ (0x73 | 0xa7 | 0xbb)) = data.get(offset) {
        return ieee7_dict(data, offset, dict_head(head)?);
    }
    if let Some(high) = match data.get(offset) {
        Some(0xd1) => Some(0x3fff),
        Some(0xd3) => Some(0x4001),
        Some(0xde) => Some(0x4010),
        Some(0xdf) => Some(0x4011),
        _ => None,
    } {
        return ieee7_dict(data, offset, high);
    }
    decode_in_row_lane(data, offset, cache)
}

/// Decode one scalar in a positional torus-or-sphere surface-row lane.
///
/// This lane stores structurally delimited negative model coordinates beginning
/// with `0x2d` in a seven-byte form. The token supplies IEEE bytes one through
/// six after the fixed `0xc0` high byte; the low byte is zero. Unframed `0x2d`
/// tokens retain the generic row lane's eight-byte form.
pub(crate) fn decode_in_torus_row_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x2d) {
        let end = offset.checked_add(7)?;
        if data.get(end).is_none()
            || matches!(data.get(end), Some(0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf6..=0xf8))
        {
            return ieee7(data, offset, 0xc0);
        }
    }
    decode_in_surface_row_lane(data, offset, cache)
}

pub(crate) fn decode_tabulated_cylinder_first_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    if head == 0x28 {
        return ieee8(data, offset, 0x3f);
    }
    if head == 0x2d {
        return ieee8(data, offset, 0x40);
    }
    if head == 0x31 {
        return ieee7(data, offset, 0x40);
    }
    if head == 0x41 {
        return ieee8(data, offset, 0x3f);
    }
    if matches!(head, 0x2c | 0x4e..=0x4f | 0x52 | 0x54 | 0x58..=0x5a) {
        return ieee7(data, offset, 0x3f);
    }
    if head == 0x45 {
        return ieee7(data, offset, 0xbf);
    }
    if data.get(offset) == Some(&0x46) {
        return ieee8(data, offset, 0xc0);
    }
    if data.get(offset) == Some(&0x4a) {
        return ieee7(data, offset, 0xc0);
    }
    if let Some(dict) = dict_head(head) {
        return ieee7_dict(data, offset, dict);
    }
    decode_in_surface_row_lane(data, offset, cache)
}

pub(crate) fn positive_dict_head(prefix: u8) -> Option<u16> {
    let p = u16::from(prefix);
    match prefix {
        0x4b => Some(0x3fb0),
        0x4c => Some(0x3fb1),
        0x4d => Some(0x3fb5),
        0x4e..=0x53 => 0x3f72_u16.checked_add(p),
        0x54..=0x57 => 0x3f73_u16.checked_add(p),
        0x58..=0x59 => 0x3f74_u16.checked_add(p),
        0x5a..=0xa3 => 0x3f75_u16.checked_add(p),
        _ => None,
    }
}

pub(crate) fn decode_positive_dict_head_or_continuation(
    body: &[u8],
    offset: usize,
) -> Option<(f64, usize)> {
    let prefix = *body.get(offset)?;
    if let Some(head) = positive_dict_head(prefix) {
        return ieee7_dict(body, offset, head);
    }
    // wrapping-exception: DICT prefix remapping reconstructs the low IEEE byte modulo 256
    let byte_1 = prefix.wrapping_sub(0x8b);
    ieee7_with_prefix(
        body,
        offset,
        if byte_1 >= 0x80 { 0x3f } else { 0x40 },
        byte_1,
    )
}

pub(crate) const DICT_A4_HEAD: u16 = 0xbfc0;

pub(crate) fn dict_head(prefix: u8) -> Option<u16> {
    if let Some(head) = positive_dict_head(prefix) {
        return Some(head);
    }
    let base: u16 = match prefix {
        0xa5..=0xa6 => 0xbf2b,
        0xa7..=0xb2 => 0xbf2c,
        0xb3..=0xcf => 0xbf2d,
        0xd0..=0xdc => 0xbf2e,
        0xdd => 0xbf2f,
        0xde..=0xdf => 0xbf32,
        _ => return None,
    };
    base.checked_add(u16::from(prefix))
}

/// Decode one scalar in a type-24 round-edge envelope.
///
/// Round-edge envelopes use the tabulated-cylinder first-coordinate lane for
/// their two edge parameters and six endpoint coordinates. Their positive
/// DICT lattice starts at `0x4b`, rather than at the narrower range used by the
/// general tabulated-cylinder parser. The enclosing envelope grammar supplies
/// the field boundaries, so this function does not classify a prefix outside
/// that lane by itself.
pub(crate) fn decode_round_edge_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if let Some(head) = positive_dict_head(*data.get(offset)?) {
        return ieee7_dict(data, offset, head);
    }
    decode_tabulated_cylinder_first_coordinate(data, offset, cache)
}

/// Decode the second coordinate of a tabulated-cylinder directrix control point.
///
/// Positive DICT tokens encode the first two IEEE bytes as `0x3f75 + prefix`;
/// their six-byte payload supplies the remaining bytes.
pub(crate) fn decode_tabulated_cylinder_second_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    decode_second_coordinate_lane(data, offset, cache)
}

/// Decode the first coordinate of one chart in a bounded two-chart curve body.
///
/// Two-chart samples use the pcurve/model-coordinate lane. This curve lane
/// adds the eight-byte negative sub-unit `0x32` form. The same prefix opens a
/// model reference in positional surface-row bodies; the enclosing two-chart
/// sample grammar distinguishes the two uses.
pub(crate) fn decode_two_chart_first_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x32) {
        return grouped_lattice_literal(data, offset);
    }
    decode_tabulated_cylinder_first_coordinate(data, offset, cache)
}

/// Decode a `4f`, `50`, or `57` second coordinate of a legacy two-chart
/// sample: the prefix selects the IEEE high bytes `3f c1`, `3f c2`, or `3f ca`
/// above six stored bytes.
pub(crate) fn decode_two_chart_second_coordinate(
    data: &[u8],
    offset: usize,
) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    matches!(head, 0x4f | 0x50 | 0x57).then_some(())?;
    ieee7_dict(data, offset, dict_head(head)?)
}

fn decode_second_coordinate_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    if matches!(head, 0x28 | 0x41) {
        return ieee8(data, offset, 0x3f);
    }
    if head == 0x45 {
        return ieee7(data, offset, 0xbf);
    }
    if matches!(head, 0x2c | 0x4c..=0x4d | 0x50 | 0x54) {
        return ieee7(data, offset, 0x3f);
    }
    if head == 0xa4 {
        return ieee7_dict(data, offset, 0xbf2b_u16.checked_add(u16::from(head))?);
    }
    if matches!(head, 0x5c | 0x5e..=0xa3 | 0xa5..=0xdf) {
        return ieee7_dict(data, offset, dict_head(head)?);
    }
    decode_in_surface_row_lane(data, offset, cache)
}

pub(crate) fn is_tabulated_cylinder_second_coordinate_opener(byte: u8) -> bool {
    matches!(
        byte,
        0x28
            | 0x2c
            | 0x41
            | 0x45
            | 0x4c..=0x4d
            | 0x50
            | 0x54
            | 0x5c
            | 0x5e..=0xdf
    )
}

/// Decode one coordinate in a named surface-prototype `local_sys` body.
///
/// Compact `0x0e` is positive one half in this lane. Positional surface rows
/// assign the negative value to the same byte.
pub(crate) fn decode_named_local_system_coordinate(
    data: &[u8],
    offset: usize,
    slot: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x0e) {
        return Some((0.5, offset.checked_add(1)?));
    }
    if slot == 6 && data.get(offset) == Some(&0x41) {
        return ieee8(data, offset, 0xbf);
    }
    if data.get(offset) == Some(&0x52) {
        return ieee7_dict(data, offset, positive_dict_head(0x52)?);
    }
    if data.get(offset) == Some(&0x5d) {
        return ieee7_dict(data, offset, 0xbfd2);
    }
    decode_tabulated_cylinder_second_coordinate(data, offset, cache)
}

/// Decode one scalar in a named analytic surface-radius field.
///
/// Prefix `0x28` supplies IEEE bytes one through seven after an implicit
/// positive subunit high byte. DICT prefixes `0x5b..=0xa3` encode the first
/// two IEEE bytes as `0x3f75 + prefix`; their six-byte payload supplies the
/// remaining bytes. Prefix `0x0f` is the frame-slot unit literal `1.0`, and
/// lattice prefixes `0x19..=0x4a` that no generic form assigns take the
/// frame-slot lattice image of §9.1, as the inline radius suffix does.
pub(crate) fn decode_named_surface_radius(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x04) {
        return Some((named_constant(0x04)?, offset.checked_add(1)?));
    }
    if data.get(offset) == Some(&0x28) {
        return ieee8(data, offset, 0x3f);
    }
    if data.get(offset) == Some(&0x2d) {
        return ieee8(data, offset, 0x40);
    }
    if data.get(offset) == Some(&0x0f) {
        return Some((1.0, offset.checked_add(1)?));
    }
    let head = *data.get(offset)?;
    if head == 0x71
        && data
            .len()
            .checked_sub(offset)
            .is_some_and(|remaining| remaining >= 8)
    {
        return ieee8(data, offset, 0x3f);
    }
    if matches!(head, 0x5b..=0xa3) {
        return ieee7_dict(data, offset, positive_dict_head(head)?);
    }
    if head == 0xb7 {
        return decode_positive_dict(data, offset);
    }
    if GENERIC_LANE_OPENERS.contains(&head) {
        return decode_in_lane(data, offset, cache);
    }
    if (0x19..=0x4a).contains(&head) {
        let mut view = View::over_retained(data);
        view.seek(offset)?;
        let value = frame_scalar(view.u8()?, &mut view)?;
        return value.is_finite().then_some((value, view.read_len()));
    }
    decode_in_lane(data, offset, cache)
}

/// Decode one scalar in a named field using the positive DICT lane.
///
/// Positive-DICT forms take precedence over generic forms when a prefix has
/// an alternate width or IEEE mapping. Prefixes `0x5b..=0xa3` encode the first
/// two IEEE bytes as `0x3f75 + prefix`; their six-byte payload supplies the
/// remaining bytes.
pub(crate) fn decode_named_positive_dict_scalar(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    if matches!(head, 0x5b..=0xa3) {
        return ieee7_dict(data, offset, positive_dict_head(head)?);
    }
    if matches!(head, 0x71 | 0x74 | 0x76 | 0x81 | 0x90 | 0x91 | 0xb7) {
        return decode_positive_dict(data, offset);
    }
    decode_in_lane(data, offset, cache)
}

pub(crate) fn is_named_local_system_coordinate_opener(byte: u8) -> bool {
    matches!(
        byte,
        0x0e | 0x28 | 0x2c | 0x41 | 0x45 | 0x4c..=0x4d | 0x50 | 0x52 | 0x54 | 0x5c..=0xdf
    )
}

pub(crate) fn decode_section_full_width_scalar(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    use crate::layout::section_full_width_scalar;
    let end = offset.checked_add(section_full_width_scalar::LEN)?;
    let image = data.get(offset..end)?;
    (image.get(..section_full_width_scalar::OPENER_VALUE.len())
        == Some(&section_full_width_scalar::OPENER_VALUE))
    .then_some(())?;
    Some((
        View::f64_be_at(image, section_full_width_scalar::PAYLOAD)?,
        end,
    ))
}

/// Decode one coordinate in a model-reference entity row.
///
/// The `0xed` form stores a complete big-endian IEEE-754 value in the eight
/// bytes following the opener. Other coordinates use the signed DICT lane
/// shared with tabulated-cylinder control points.
pub(crate) fn decode_model_reference_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if matches!(data.get(offset), Some(0x19 | 0x32)) {
        return ieee8(data, offset, 0x3f);
    }
    if data.get(offset) == Some(&0xed) {
        return Some((
            View::f64_be_at(data, offset.checked_add(1)?)?,
            offset.checked_add(9)?,
        ));
    }
    decode_tabulated_cylinder_second_coordinate(data, offset, cache)
}

pub(crate) fn decode_explicit_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::Explicit)
}

pub(crate) fn decode_feature_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::Feature)
}

pub(crate) fn decode_saved_conic_local_system_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(cadmpeg_ir::scalar::FiniteVector<12>, usize)> {
    body.starts_with(&crate::psb::token::LOCAL_SYSTEM_PREFIX)
        .then_some(())?;
    let mut cursor = crate::psb::token::LOCAL_SYSTEM_PREFIX.len();

    let mut values = [0.0; 12];
    for (slot, value) in values.iter_mut().enumerate().take(5) {
        let (decoded, next) = decode_named_local_system_coordinate(body, cursor, slot, cache)?;
        *value = decoded;
        cursor = next;
    }
    (cadmpeg_core::bytes::take_at(body, &mut cursor, 3)? == [0x18, 0xe5, 0x0f]).then_some(())?;
    values[5..9].copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
    for value in values.iter_mut().skip(9) {
        let (decoded, next) = decode_tabulated_cylinder_first_frame_coordinate(body, cursor, cache)
            .or_else(|| decode_in_row_lane(body, cursor, cache))?;
        *value = decoded;
        cursor = next;
    }
    Some((cadmpeg_ir::scalar::FiniteVector::new(values)?, cursor))
}

pub(crate) fn decode_positional_plane_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::PositionalPlane)
}

pub(crate) fn decode_positional_cylinder_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::PositionalCylinder)
}

pub(crate) fn decode_positional_torus_local_system_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    let prefix = decode_positional_torus_local_system_slots(body, cache)?;
    Some((finite_local_system_slots(prefix.values)?, prefix.cursor))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct InlineLocalSystemFrame {
    pub(crate) values: FiniteVector<12>,
    pub(crate) cursor: usize,
}

/// The readings of one inline non-plane local system.
pub(crate) struct InlineLocalSystems {
    /// A compact direction image, whose origin follows its cursor.
    pub(crate) compact: Option<InlineLocalSystemFrame>,
    /// Frames that store all twelve slots.
    pub(crate) explicit: Vec<InlineLocalSystemFrame>,
    /// The search stopped at its bound, so `explicit` may miss readings.
    pub(crate) capped: bool,
}

// resource-cap: MAX_INLINE_EXPLICIT_FRAME_CANDIDATES = 4
const MAX_INLINE_EXPLICIT_FRAME_CANDIDATES: usize = 16;
// resource-cap: MAX_INLINE_ORIGIN_CANDIDATES = 4
const MAX_INLINE_ORIGIN_CANDIDATES: usize = 8;

pub(crate) fn decode_inline_non_plane_local_system_prefix(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
) -> Result<InlineLocalSystems, CodecError> {
    let compact = decode_inline_compact_image(body)
        .and_then(|(axes, reference_sign, axis_sign, cursor)| {
            let values = FiniteVector::new(compact_inline_frame(axes, reference_sign, axis_sign))?;
            Some((values, cursor))
        })
        .or_else(|| decode_compact_rotation_frame_prefix(body))
        .map(|(values, cursor)| InlineLocalSystemFrame { values, cursor });
    let mut found = InlineLocalSystems {
        compact,
        explicit: Vec::new(),
        capped: false,
    };
    walk_inline_explicit_local_system(ctx, body, cache, (0, 0), &mut [0.0; 12], &mut found)?;
    Ok(found)
}

/// The readings of the three origin slots of one inline local system, each with
/// the offset after it.
#[derive(Default)]
pub(crate) struct InlineOrigins {
    pub(crate) readings: Vec<([f64; 3], usize)>,
    /// The search stopped at its bound, so `readings` may miss some.
    pub(crate) capped: bool,
}

pub(crate) fn decode_inline_non_plane_origin_prefix(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cursor: usize,
    carried: f64,
    cache: &ScalarCache,
) -> Result<InlineOrigins, CodecError> {
    let mut found = InlineOrigins::default();
    walk_inline_origin(
        ctx,
        body,
        cache,
        (0, cursor, carried),
        &mut [0.0; 3],
        &mut found,
    )?;
    Ok(found)
}

/// Decode one inline family suffix scalar. The suffix has its own compact
/// unit and half-unit tokens; `0x0f` is one here, not the row-lane zero token.
pub(crate) fn decode_inline_surface_suffix_scalar(
    body: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match body.get(offset)? {
        0x0e => Some((0.5, offset.checked_add(1)?)),
        0x0f => Some((1.0, offset.checked_add(1)?)),
        0x18 => Some((0.0, offset.checked_add(1)?)),
        _ => decode_positive_dict(body, offset)
            .or_else(|| decode_in_surface_row_lane(body, offset, cache)),
    }
}

pub(crate) fn decode_type26_radius_slot(
    body: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match body.get(offset)? {
        0x0d => Some((named_constant(0x0d)?, offset.checked_add(1)?)),
        0x2d => ieee8(body, offset, 0x40),
        _ => decode_inline_surface_suffix_scalar(body, offset, cache),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompactFrameAxes {
    XY,
    XZ,
    YX,
    YZ,
    ZX,
    ZY,
}

impl CompactFrameAxes {
    const fn axes(self) -> (Axis, Axis) {
        match self {
            Self::XY => (Axis::X, Axis::Y),
            Self::XZ => (Axis::X, Axis::Z),
            Self::YX => (Axis::Y, Axis::X),
            Self::YZ => (Axis::Y, Axis::Z),
            Self::ZX => (Axis::Z, Axis::X),
            Self::ZY => (Axis::Z, Axis::Y),
        }
    }
}

const X_POSITIVE_Y_PLANE_IMAGE: [u8; 8] = [0x18, 0x0f, 0x18, 0xe5, 0x0f, 0xe4, 0x18, 0xe4];

fn support_compact_xz_signs(body: &[u8]) -> Option<(f64, f64)> {
    let &[0x18, 0xe4, axis, 0x18, 0x0f, 0x18, reference, 0x18, 0xe4] = body.get(..9)? else {
        return None;
    };
    let axis_sign = signed_unit_token(axis)?;
    let reference_sign = signed_unit_token(reference)?;
    (axis_sign == -reference_sign).then_some((axis_sign, reference_sign))
}

fn decode_inline_compact_image(body: &[u8]) -> Option<(CompactFrameAxes, f64, f64, usize)> {
    if body.len() >= 7 {
        if body[1] == 0x18 && body[2] == 0xe5 && body[4] == 0x18 && body[5] == 0xe5 {
            let reference_sign = signed_unit_token(body[0])?;
            signed_unit_token(body[3])?;
            let axis_sign = signed_unit_token(body[6])?;
            return Some((CompactFrameAxes::ZX, reference_sign, axis_sign, 7));
        }
        if body[0] == 0x18 && body[2] == 0x18 && body[4] == 0x18 && body[5] == 0xe6 {
            signed_unit_token(body[1])?;
            let reference_sign = signed_unit_token(body[3])?;
            let axis_sign = signed_unit_token(body[6])?;
            return Some((CompactFrameAxes::ZY, reference_sign, axis_sign, 7));
        }
        if body[1] == 0x18 && body[2] == 0xe6 && body[4] == 0x18 && body[6] == 0x18 {
            let reference_sign = signed_unit_token(body[0])?;
            let axis_sign = signed_unit_token(body[3])?;
            signed_unit_token(body[5])?;
            return Some((CompactFrameAxes::YX, reference_sign, axis_sign, 7));
        }
    }

    if let [0x18, first, 0x18, 0xe5, axis, reference, 0x18, 0xe4, ..] = body {
        if let (Some(first), Some(axis_sign), Some(reference_sign)) = (
            signed_unit_token(*first),
            signed_unit_token(*axis),
            signed_unit_token(*reference),
        ) {
            return (axis_sign == first * reference_sign).then_some((
                CompactFrameAxes::YZ,
                reference_sign,
                axis_sign,
                8,
            ));
        }
    }
    if let Some((axis_sign, reference_sign)) = support_compact_xz_signs(body) {
        return Some((CompactFrameAxes::XZ, reference_sign, axis_sign, 9));
    }
    body.starts_with(&X_POSITIVE_Y_PLANE_IMAGE).then_some((
        CompactFrameAxes::XY,
        1.0,
        1.0,
        X_POSITIVE_Y_PLANE_IMAGE.len(),
    ))
}

fn compact_inline_frame(axes: CompactFrameAxes, reference_sign: f64, axis_sign: f64) -> [f64; 12] {
    let (axis, reference) = axes.axes();
    let axis = axis.index();
    let reference = reference.index();
    let mut axis_direction = [0.0; 3];
    axis_direction[axis] = axis_sign;
    let mut reference_direction = [0.0; 3];
    reference_direction[reference] = reference_sign;
    let mut values = [0.0; 12];
    values[..3].copy_from_slice(&reference_direction);
    values[3..6].copy_from_slice(&crate::vecmath::cross(axis_direction, reference_direction));
    values[6..9][axis] = axis_sign;
    values
}

fn walk_inline_explicit_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    position: (usize, usize),
    values: &mut [f64; 12],
    found: &mut InlineLocalSystems,
) -> Result<(), CodecError> {
    let (slot, cursor) = position;

    let _depth = ctx.enter_nested("creo inline explicit frame depth")?;
    if found.explicit.len() >= MAX_INLINE_EXPLICIT_FRAME_CANDIDATES {
        found.capped = true;
        return Ok(());
    }
    if slot == 12 {
        if let Some(values) = finite_local_system_slots(*values) {
            found
                .explicit
                .push(InlineLocalSystemFrame { values, cursor });
        }
        return Ok(());
    }

    if slot == 5 {
        if let (Some(slot_end), Some(cursor_end)) = (slot.checked_add(4), cursor.checked_add(3)) {
            if body.get(cursor..cursor_end) == Some(&[0x18, 0xe5, 0x0f]) {
                values[slot..slot_end].copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
                walk_inline_explicit_local_system(
                    ctx,
                    body,
                    cache,
                    (slot_end, cursor_end),
                    values,
                    found,
                )?;
            }
            if body.get(cursor..cursor_end) == Some(&[0x18, 0xe5, 0x10]) {
                values[slot..slot_end].copy_from_slice(&[0.0, 0.0, 0.0, -1.0]);
                walk_inline_explicit_local_system(
                    ctx,
                    body,
                    cache,
                    (slot_end, cursor_end),
                    values,
                    found,
                )?;
            }
        }
    }
    if slot <= 9 {
        if let (Some(slot_end), Some(cursor_end)) = (slot.checked_add(3), cursor.checked_add(2)) {
            if body.get(cursor..cursor_end) == Some(&[0x18, 0xe5]) {
                values[slot..slot_end].copy_from_slice(&[0.0, 1.0, 0.0]);
                walk_inline_explicit_local_system(
                    ctx,
                    body,
                    cache,
                    (slot_end, cursor_end),
                    values,
                    found,
                )?;
            }
        }
    }

    let Some(next_slot) = slot.checked_add(1) else {
        return Ok(());
    };
    for (value, next) in decode_inline_local_system_coordinates(body, cursor, slot, cache) {
        values[slot] = value;
        walk_inline_explicit_local_system(ctx, body, cache, (next_slot, next), values, found)?;
    }
    Ok(())
}

fn walk_inline_origin(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    position: (usize, usize, f64),
    values: &mut [f64; 3],
    found: &mut InlineOrigins,
) -> Result<(), CodecError> {
    let (slot, cursor, previous) = position;

    let _depth = ctx.enter_nested("creo inline origin depth")?;
    if found.readings.len() >= MAX_INLINE_ORIGIN_CANDIDATES {
        found.capped = true;
        return Ok(());
    }
    if slot == 3 {
        found.readings.push((*values, cursor));
        return Ok(());
    }
    if matches!(body.get(cursor), Some(0xe4..=0xe6)) {
        let Some((count, end)) = crate::psb::repeat_run(body, cursor, |_, _| None) else {
            return Ok(());
        };
        if let Some(next_slot) = slot.checked_add(count) {
            if let Some(repeated) = values.get_mut(slot..next_slot) {
                repeated.fill(previous);
                walk_inline_origin(ctx, body, cache, (next_slot, end, previous), values, found)?;
            }
        }
        return Ok(());
    }
    let signed = match body.get(cursor) {
        Some(0x2d | 0x46) => decode_tabulated_cylinder_first_coordinate(body, cursor, cache),
        Some(0x1b | 0x34) => three_byte_tiny_scalar(body, cursor),
        _ => None,
    };
    let lanes = signed
        .is_none()
        .then(|| slot.checked_add(9))
        .flatten()
        .map(|origin_slot| decode_inline_local_system_coordinates(body, cursor, origin_slot, cache))
        .into_iter()
        .flatten();
    let Some(next_slot) = slot.checked_add(1) else {
        return Ok(());
    };
    for (value, next) in signed.into_iter().chain(lanes) {
        values[slot] = value;
        walk_inline_origin(ctx, body, cache, (next_slot, next, value), values, found)?;
    }
    Ok(())
}

fn three_byte_tiny_scalar(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    matches!(body.get(cursor), Some(0x1b | 0x34))
        .then(|| grouped_lattice_literal(body, cursor))
        .flatten()
}

fn push_candidate(
    candidates: &mut [Option<(f64, usize)>; 7],
    count: &mut usize,
    candidate: (f64, usize),
) {
    if let (Some(entry), Some(next_count)) = (candidates.get_mut(*count), count.checked_add(1)) {
        *entry = Some(candidate);
        *count = next_count;
    }
}

fn decode_inline_local_system_coordinates(
    body: &[u8],
    cursor: usize,
    slot: usize,
    cache: &ScalarCache,
) -> impl Iterator<Item = (f64, usize)> {
    let mut candidates = [None; 7];
    let mut count = 0_usize;
    // The inline local-system lane assigns the signed IEEE form to `0x28`.
    // The same byte is positive in the generic directrix lanes, so this
    // interpretation must be selected before those lane decoders run.
    if body.get(cursor) == Some(&0x28) {
        if let Some((value, next)) = ieee8(body, cursor, 0xbf) {
            push_candidate(&mut candidates, &mut count, (value, next));
        }
    }
    // Named local-system records use the reflected sign for this third-frame
    // coordinate. Keep the same slot-specific rule for positional frames.
    if slot == 6 && body.get(cursor) == Some(&0x41) {
        if let Some((value, next)) = ieee8(body, cursor, 0xbf) {
            push_candidate(&mut candidates, &mut count, (value, next));
        }
    }
    if matches!(body.get(cursor), Some(0x0f | 0x10 | 0xe6)) {
        if let Some(next_cursor) = cursor.checked_add(1) {
            push_candidate(&mut candidates, &mut count, (0.0, next_cursor));
        }
    }
    if body.get(cursor) == Some(&0x18) {
        if let Some(next_cursor) = cursor.checked_add(1) {
            push_candidate(&mut candidates, &mut count, (0.0, next_cursor));
        }
    }
    // Keep the candidate set within the slot's coordinate lane. A prefix can
    // still be ambiguous with the generic positional row lane (for example,
    // `0x46` is signed in the first-coordinate lane and positive in the row
    // lane), but accepting both tabulated coordinate lanes turns one scalar
    // into an unrelated second frame interpretation.
    let decoded = match slot.checked_rem(3) {
        Some(0) => decode_tabulated_cylinder_first_coordinate(body, cursor, cache),
        Some(1) => decode_tabulated_cylinder_second_coordinate(body, cursor, cache),
        _ => decode_in_surface_row_lane(body, cursor, cache),
    }
    .into_iter()
    .chain(decode_positive_dict(body, cursor))
    .chain(decode_in_row_lane(body, cursor, cache))
    .chain(surface_row_tiny_literal(body, cursor));
    for candidate in decoded {
        if candidate.0.is_finite()
            && !candidates[..count].iter().flatten().any(|existing| {
                existing.1 == candidate.1 && existing.0.to_bits() == candidate.0.to_bits()
            })
        {
            push_candidate(&mut candidates, &mut count, candidate);
        }
    }
    candidates.into_iter().flatten()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaneSupportFrameLayout {
    CompactRotation,
    SupportTriples,
    DirectNormalTriples,
    MatrixColumns,
    RotationColumns,
}

const EPS_PLANE_LAYOUT_NONZERO: f64 = 1.0e-6;
const EPS_PLANE_LAYOUT_RELATIVE: f64 = 1.0e-9;

pub(crate) fn valid_equal_scale_orthogonal_directions(first: [f64; 3], second: [f64; 3]) -> bool {
    let first_magnitude = crate::vecmath::dot(first, first).sqrt();
    let second_magnitude = crate::vecmath::dot(second, second).sqrt();
    let scale = first_magnitude.max(second_magnitude).max(1.0);
    first_magnitude.is_finite()
        && second_magnitude.is_finite()
        && first_magnitude > EPS_PLANE_LAYOUT_NONZERO
        && second_magnitude > EPS_PLANE_LAYOUT_NONZERO
        && (first_magnitude - second_magnitude).abs() <= EPS_PLANE_LAYOUT_RELATIVE * scale
        && crate::vecmath::dot(first, second).abs()
            <= EPS_PLANE_LAYOUT_RELATIVE * first_magnitude * second_magnitude
}

fn plane_support_layout(values: &[f64; 12], saw_zero_slot_prefix: bool) -> PlaneSupportFrameLayout {
    let [first, second, third, _] = crate::vecmath::local_system_lanes(*values);
    let direct_zero_rank = second.iter().all(|value| *value == 0.0);
    let direct_frame = direct_zero_rank && valid_equal_scale_orthogonal_directions(first, third);
    if direct_frame {
        return PlaneSupportFrameLayout::DirectNormalTriples;
    }

    let [first, second, third, _] = crate::vecmath::local_system_columns(*values);
    let matrix_zero_rank = second.into_iter().all(|value| value == 0.0);
    let matrix_frame = matrix_zero_rank && valid_equal_scale_orthogonal_directions(first, third);
    if saw_zero_slot_prefix && matrix_frame {
        PlaneSupportFrameLayout::MatrixColumns
    } else {
        PlaneSupportFrameLayout::SupportTriples
    }
}

fn plane_support_variants_capped_loss(
    cap: PlaneSupportLaneCap,
) -> cadmpeg_ir::report::loss::LossNote {
    let (bound, value) = match cap {
        PlaneSupportLaneCap::Variants => (
            "MAX_PLANE_SUPPORT_LANE_VARIANTS",
            MAX_PLANE_SUPPORT_LANE_VARIANTS,
        ),
        PlaneSupportLaneCap::Visits => (
            "MAX_PLANE_SUPPORT_LANE_VISITS",
            MAX_PLANE_SUPPORT_LANE_VISITS,
        ),
    };
    crate::loss::CreoLossCode::PlaneSupportVariantsCapped.note(format!(
        "plane-support lane search stopped at {bound} ({value}); later variants were not considered"
    ))
}

pub(crate) fn decode_plane_support_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<(FiniteVector<12>, PlaneSupportFrameLayout)>, CodecError> {
    if let Some(frame) = decode_support_frame_productions(ctx, body, cache, losses)? {
        return Ok(Some(frame));
    }
    Ok(match sheet_frames::plane(body, cache) {
        Some(Ok(slots)) => Some((slots, PlaneSupportFrameLayout::RotationColumns)),
        _ => None,
    })
}

fn decode_support_frame_productions(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<(FiniteVector<12>, PlaneSupportFrameLayout)>, CodecError> {
    let mut incomplete_image = false;
    if let Some((values, cursor)) = decode_direct_compact_plane_support(body, cache) {
        if cursor == body.len() {
            return Ok(Some((
                match finite_local_system_slots(values) {
                    Some(value) => value,
                    None => return Ok(None),
                },
                PlaneSupportFrameLayout::DirectNormalTriples,
            )));
        }
        incomplete_image = true;
    }
    if let Some((directions, cursor)) = rotation_plane_prefix(body, cache) {
        let Some((values, end)) = plane_support_with_origin(
            body,
            cursor,
            cache,
            PlaneOriginLane::Rotation(directions[8]),
            directions,
        ) else {
            return Ok(None);
        };
        if end != body.len() || rotation_plane_axes(&values).is_none() {
            return Ok(None);
        }
        return Ok(finite_local_system_slots(values)
            .map(|slots| (slots, PlaneSupportFrameLayout::RotationColumns)));
    }
    if decode_orthogonal_plane_support(body, cache, true)
        .or_else(|| decode_orthogonal_plane_support(body, cache, false))
        .is_some_and(|(_, cursor)| cursor == body.len())
    {
        if let Some(Ok(slots)) = sheet_frames::plane(body, cache) {
            return Ok(Some((slots, PlaneSupportFrameLayout::RotationColumns)));
        }
    }
    if let Some((values, cursor)) = decode_plane_support_special_prefix(body, cache) {
        if cursor == body.len() {
            return Ok(Some((
                match finite_local_system_slots(values) {
                    Some(value) => value,
                    None => return Ok(None),
                },
                PlaneSupportFrameLayout::SupportTriples,
            )));
        }
        incomplete_image = true;
    }
    if let Some((frame, cursor)) =
        decode_stateful_scalar_frame_prefix::<12>(body, cache, StatefulScalarKind::Plane)
    {
        if axis_unit_matrix_prefix(body, &frame) && has_orthonormal_columns(&frame.values) {
            if cursor != body.len() || rotation_plane_axes(&frame.values).is_none() {
                return Ok(None);
            }
            return Ok(finite_local_system_slots(frame.values)
                .map(|slots| (slots, PlaneSupportFrameLayout::RotationColumns)));
        }
    }
    if incomplete_image {
        return Ok(None);
    }
    let primary = decode_local_system_slot_prefix(body, cache, LocalSystemVariant::PlaneSupport)
        .map(|prefix| {
            let layout = plane_support_layout(&prefix.values, prefix.saw_zero_slot_prefix);
            let layout = if matches!(body.first(), Some(0x0e | 0x0f | 0x10 | 0x18))
                && layout != PlaneSupportFrameLayout::MatrixColumns
            {
                // Compact support prefixes use the same numeric shape as a
                // direct frame. Their field grammar, not the values alone,
                // identifies the two in-plane support directions.
                PlaneSupportFrameLayout::SupportTriples
            } else {
                layout
            };
            (prefix.values, prefix.cursor, layout)
        });
    let Some((values, cursor, layout)) = primary else {
        return Ok(None);
    };
    let primary_frame = finite_local_system_slots(values)
        .filter(|frame| plane_support_values_have_valid_frame(frame.as_raw(), layout));
    if let Some(frame) = primary_frame {
        return Ok((cursor == body.len()).then_some((frame, layout)));
    }
    if matches!(body.first(), Some(0x0e | 0x0f | 0x10 | 0x18)) {
        return Ok(None);
    }
    let (variants, capped) = decode_plane_support_lane_variants(ctx, body, cache)?;
    if let Some(cap) = capped {
        let loss = plane_support_variants_capped_loss(cap);
        if !losses.contains(&loss) {
            losses.push(loss);
        }
        return Ok(None);
    }
    Ok(cadmpeg_core::decode::exactly_one(variants.into_iter()))
}

// resource-cap: MAX_PLANE_SUPPORT_LANE_VARIANTS = 4
const MAX_PLANE_SUPPORT_LANE_VARIANTS: usize = 64;

// resource-cap: MAX_PLANE_SUPPORT_LANE_VISITS = 4
const MAX_PLANE_SUPPORT_LANE_VISITS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaneSupportLaneCap {
    Variants,
    Visits,
}

#[derive(Default)]
struct PlaneSupportLaneSearch {
    variants: usize,
    visits: usize,
    capped: Option<PlaneSupportLaneCap>,
}

fn admit_plane_support_lane_visit(search: &mut PlaneSupportLaneSearch, capacity: usize) -> bool {
    if search.variants >= capacity {
        search.capped.get_or_insert(PlaneSupportLaneCap::Variants);
        return false;
    }
    if search.visits >= MAX_PLANE_SUPPORT_LANE_VISITS {
        search.capped.get_or_insert(PlaneSupportLaneCap::Visits);
        return false;
    }
    let Some(next_visits) = search.visits.checked_add(1) else {
        search.capped.get_or_insert(PlaneSupportLaneCap::Visits);
        return false;
    };
    search.visits = next_visits;
    true
}

fn plane_support_values_have_valid_frame(
    values: &[f64; 12],
    layout: PlaneSupportFrameLayout,
) -> bool {
    if matches!(layout, PlaneSupportFrameLayout::MatrixColumns) {
        let [first, _, third, _] = crate::vecmath::local_system_columns(*values);
        return valid_equal_scale_orthogonal_directions(first, third);
    }
    let [first, second, third, _] = crate::vecmath::local_system_lanes(*values);
    let supports = [first, second, third];
    [(0, 1), (0, 2), (1, 2)]
        .into_iter()
        .filter(|(first, second)| {
            valid_equal_scale_orthogonal_directions(supports[*first], supports[*second])
        })
        .count()
        == 1
}

fn plane_support_coordinate_variants(
    body: &[u8],
    offset: usize,
    slot: usize,
    cache: &ScalarCache,
) -> [Option<(f64, usize)>; 2] {
    if slot == 6 && body.get(offset) == Some(&0x4e) {
        return [
            decode_plane_support_coordinate(body, offset, slot, cache),
            None,
        ];
    }
    if slot == 8 && body.get(offset) == Some(&0x50) {
        return [
            decode_plane_support_coordinate(body, offset, slot, cache),
            None,
        ];
    }
    let mut candidates: [Option<(f64, usize)>; 2] = [None; 2];
    for candidate in [
        decode_tabulated_cylinder_first_coordinate(body, offset, cache),
        decode_tabulated_cylinder_second_coordinate(body, offset, cache),
    ]
    .into_iter()
    .flatten()
    {
        if candidate.0.is_finite()
            && !candidates
                .iter()
                .flatten()
                .any(|known| known.1 == candidate.1 && known.0.to_bits() == candidate.0.to_bits())
        {
            if let Some(slot) = candidates.iter_mut().find(|slot| slot.is_none()) {
                *slot = Some(candidate);
            }
        }
    }
    candidates
}

type PlaneSupportFrame = (FiniteVector<12>, PlaneSupportFrameLayout);

fn decode_plane_support_lane_variants(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
) -> Result<(Vec<PlaneSupportFrame>, Option<PlaneSupportLaneCap>), CodecError> {
    fn walk(
        ctx: &DecodeContext<'_>,
        body: &[u8],
        cache: &ScalarCache,
        values: &mut [f64; 12],
        position: (usize, usize, bool),
        results: &mut [Option<PlaneSupportFrame>; MAX_PLANE_SUPPORT_LANE_VARIANTS],
        progress: &mut PlaneSupportLaneSearch,
    ) -> Result<(), CodecError> {
        let (slot, cursor, saw_zero_slot_prefix) = position;

        let _depth = ctx.enter_nested("creo plane support variants depth")?;
        if !admit_plane_support_lane_visit(progress, results.len()) {
            return Ok(());
        }
        if slot == values.len() {
            if cursor != body.len() {
                return Ok(());
            }
            let Some(frame) = finite_local_system_slots(*values) else {
                return Ok(());
            };
            let layout = plane_support_layout(values, saw_zero_slot_prefix);
            if matches!(layout, PlaneSupportFrameLayout::DirectNormalTriples)
                && plane_support_values_have_valid_frame(values, layout)
                && !results[..progress.variants]
                    .iter()
                    .flatten()
                    .any(|(known, known_layout)| {
                        *known_layout == layout
                            && known
                                .as_raw()
                                .iter()
                                .zip(*values)
                                .all(|(known, value)| known.to_bits() == value.to_bits())
                    })
            {
                if let (Some(slot_ref), Some(next_variants)) = (
                    results.get_mut(progress.variants),
                    progress.variants.checked_add(1),
                ) {
                    *slot_ref = Some((frame, layout));
                    progress.variants = next_variants;
                }
            }
            return Ok(());
        }

        if let (Some(slot_end), Some(cursor_end)) = (slot.checked_add(3), cursor.checked_add(2)) {
            if slot_end <= 12 && body.get(cursor..cursor_end) == Some(&[0x18, 0xe5]) {
                values[slot..slot_end].copy_from_slice(&[0.0, 1.0, 0.0]);
                walk(
                    ctx,
                    body,
                    cache,
                    values,
                    (slot_end, cursor_end, saw_zero_slot_prefix),
                    results,
                    progress,
                )?;
            }
        }
        let (Some(next_slot), Some(next_cursor)) = (slot.checked_add(1), cursor.checked_add(1))
        else {
            return Ok(());
        };
        if crate::psb::zero_prefix(body, cursor, |next| {
            matches!(body.get(next), Some(0x10 | 0xe4 | 0xe6))
        })
        .is_some()
        {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (next_slot, next_cursor, true),
                results,
                progress,
            )?;
        }
        if slot < 11
            && crate::psb::zero_prefix(body, cursor, |next| {
                plane_support_coordinate_variants(body, next, next_slot, cache)
                    .iter()
                    .any(Option::is_some)
            })
            .is_some()
        {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (next_slot, next_cursor, true),
                results,
                progress,
            )?;
        }
        if body.get(cursor) == Some(&0x10) {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (next_slot, next_cursor, saw_zero_slot_prefix),
                results,
                progress,
            )?;
        }
        if crate::psb::zero_prefix(body, cursor, |next| next == body.len()).is_some() {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (next_slot, next_cursor, true),
                results,
                progress,
            )?;
        }

        let candidates = if slot < 9 {
            plane_support_coordinate_variants(body, cursor, slot, cache)
        } else if body.get(cursor) == Some(&0x0e) {
            [Some((0.5, next_cursor)), None]
        } else if matches!(body.get(cursor), Some(0x0f | 0x10 | 0x18 | 0xe6)) {
            [Some((0.0, next_cursor)), None]
        } else if slot == 9 {
            [
                decode_in_row_lane(body, cursor, cache)
                    .or_else(|| decode_tabulated_cylinder_first_coordinate(body, cursor, cache)),
                None,
            ]
        } else {
            [
                decode_in_row_lane(body, cursor, cache)
                    .or_else(|| decode_tabulated_cylinder_second_coordinate(body, cursor, cache)),
                None,
            ]
        };
        for (value, next) in candidates.into_iter().flatten() {
            values[slot] = value;
            walk(
                ctx,
                body,
                cache,
                values,
                (next_slot, next, saw_zero_slot_prefix),
                results,
                progress,
            )?;
        }
        Ok(())
    }

    let mut values = [0.0; 12];
    let mut results = [None; MAX_PLANE_SUPPORT_LANE_VARIANTS];
    let mut progress = PlaneSupportLaneSearch::default();
    walk(
        ctx,
        body,
        cache,
        &mut values,
        (0, 0, false),
        &mut results,
        &mut progress,
    )?;
    Ok((results.into_iter().flatten().collect(), progress.capped))
}

#[derive(Clone, Copy)]
enum LocalSystemVariant {
    Explicit,
    Feature,
    PositionalPlane,
    PositionalCylinder,
    PlaneSupport,
}

fn decode_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
    variant: LocalSystemVariant,
) -> Option<FiniteVector<12>> {
    let prefix = decode_local_system_slot_prefix(body, cache, variant)?;
    (prefix.cursor == body.len()).then(|| finite_local_system_slots(prefix.values))?
}

fn finite_local_system_slots(values: [f64; 12]) -> Option<FiniteVector<12>> {
    FiniteVector::new(values)
}

struct LocalSystemSlotPrefix {
    values: [f64; 12],
    cursor: usize,
    saw_zero_slot_prefix: bool,
}

fn decode_positional_torus_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<LocalSystemSlotPrefix> {
    let mut values = [0.0; 12];
    let mut count = 0usize;
    let mut cursor = 0usize;
    let mut previous: Option<f64> = None;
    let mut saw_zero_slot_prefix = false;
    while cursor < body.len() && count < values.len() {
        let token = *body.get(cursor)?;
        if matches!(token, 0xe4..=0xe6) {
            let (repeat, end) = crate::psb::repeat_run(body, cursor, |_, _| None)?;
            let value = previous?;
            let next = count.checked_add(repeat)?;
            values.get_mut(count..next)?.fill(value);
            count = next;
            cursor = end;
            continue;
        }
        let next_cursor = cursor.checked_add(1)?;
        let (value, next) = if crate::psb::zero_prefix(body, cursor, |next| {
            next == body.len()
                || body.get(next).is_some_and(|byte| {
                    matches!(
                        byte,
                        0x0e | 0x0f | 0x10 | 0x18 | 0x19 | 0x32 | 0x41 | 0xe4..=0xe7
                    ) || positive_dict_head(*byte).is_some()
                })
                || decode_tabulated_cylinder_first_coordinate(body, next, cache).is_some()
                || surface_row_tiny_literal(body, next).is_some()
        })
        .is_some()
        {
            saw_zero_slot_prefix = true;
            (0.0, next_cursor)
        } else if token == 0x0e {
            (0.5, next_cursor)
        } else if token == 0x0f {
            (1.0, next_cursor)
        } else if token == 0x10 {
            (-1.0, next_cursor)
        } else if matches!(token, 0x19 | 0x32) {
            grouped_lattice_literal(body, cursor)?
        } else if token == 0x41 {
            ieee8(body, cursor, 0xbf)?
        } else if let Some(head) = positive_dict_head(token) {
            ieee7_dict(body, cursor, head)?
        } else {
            surface_row_tiny_literal(body, cursor)
                .or_else(|| decode_tabulated_cylinder_first_coordinate(body, cursor, cache))?
        };
        (value.is_finite() && next > cursor && next <= body.len()).then_some(())?;
        values[count] = value;
        previous = Some(value);
        count = count.checked_add(1)?;
        cursor = next;
    }
    (count == values.len()).then_some(LocalSystemSlotPrefix {
        values,
        cursor,
        saw_zero_slot_prefix,
    })
}

/// Result of [`decode_shared_local_system_token`].
pub(crate) enum SharedLocalSystemToken {
    Matched(&'static [f64], usize),
    /// A truncated `[0x18, 0xe5]` with fewer than three remaining slots must
    /// refuse the whole `local_sys` prefix instead of falling through.
    Refuse,
    NoMatch,
}

/// Shared special-token dispatch for sequential 12-slot `local_sys` prefixes:
/// trailing `0x18 -> 0`, `[0x18, 0xe5] -> [0, 1, 0]`, `0x18` before
/// `0x10 | 0xe4 | 0xe6` (or `0xe7` in named bodies) or a valid coordinate
/// opener -> `0`, and `0x10 -> 0`.
pub(crate) fn decode_shared_local_system_token(
    body: &[u8],
    cursor: usize,
    allow_inherited_lookahead: bool,
    allow_trailing_zero: bool,
    remaining_slots: usize,
    next_is_valid_coordinate: impl FnOnce() -> bool,
) -> SharedLocalSystemToken {
    let Some(&head) = body.get(cursor) else {
        return SharedLocalSystemToken::NoMatch;
    };
    let Some(next_cursor) = cursor.checked_add(1) else {
        return SharedLocalSystemToken::NoMatch;
    };
    if allow_trailing_zero
        && crate::psb::zero_prefix(body, cursor, |next| next == body.len()).is_some()
    {
        return SharedLocalSystemToken::Matched(&[0.0], next_cursor);
    }
    if let Some(pair_end) = cursor.checked_add(2) {
        if body.get(cursor..pair_end) == Some(&[0x18, 0xe5]) {
            return if remaining_slots >= 3 {
                SharedLocalSystemToken::Matched(&[0.0, 1.0, 0.0], pair_end)
            } else {
                SharedLocalSystemToken::Refuse
            };
        }
    }
    if crate::psb::zero_prefix(body, cursor, |next| {
        body.get(next).is_some_and(|byte| {
            matches!(byte, 0x10 | 0xe4 | 0xe6) || (allow_inherited_lookahead && *byte == 0xe7)
        }) || next_is_valid_coordinate()
    })
    .is_some()
    {
        return SharedLocalSystemToken::Matched(&[0.0], next_cursor);
    }
    if head == 0x10 {
        return SharedLocalSystemToken::Matched(&[0.0], next_cursor);
    }
    SharedLocalSystemToken::NoMatch
}

const CONSTANT_LOCAL_SYSTEM_IMAGE: [u8; 9] = [0x18, 0xe4, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x18, 0xe6];
const CONSTANT_LOCAL_SYSTEM_SLOTS: [f64; 12] =
    [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];

fn decode_local_system_slot_prefix(
    body: &[u8],
    cache: &ScalarCache,
    variant: LocalSystemVariant,
) -> Option<LocalSystemSlotPrefix> {
    if matches!(variant, LocalSystemVariant::PlaneSupport) {
        if let Some(frame) = decode_plane_support_special_prefix(body, cache) {
            return Some(LocalSystemSlotPrefix {
                values: frame.0,
                cursor: frame.1,
                saw_zero_slot_prefix: false,
            });
        }
    }
    if matches!(variant, LocalSystemVariant::PositionalCylinder) {
        if let Some(frame) = decode_reflected_xy_cylinder_local_system(body, cache) {
            return Some(LocalSystemSlotPrefix {
                values: frame.0,
                cursor: frame.1,
                saw_zero_slot_prefix: false,
            });
        }
    }
    if body == CONSTANT_LOCAL_SYSTEM_IMAGE {
        return Some(LocalSystemSlotPrefix {
            values: CONSTANT_LOCAL_SYSTEM_SLOTS,
            cursor: body.len(),
            saw_zero_slot_prefix: false,
        });
    }
    let mut values = [0.0; 12];
    let mut count = 0;
    let mut cursor = 0;
    let mut saw_zero_slot_prefix = false;
    while cursor < body.len() && count < values.len() {
        if matches!(variant, LocalSystemVariant::Feature) && count == 4 {
            if let (Some(count_end), Some(cursor_end)) =
                (count.checked_add(5), cursor.checked_add(2))
            {
                if body.get(cursor..cursor_end) == Some(&[0x18, 0xe5]) {
                    values
                        .get_mut(count..count_end)?
                        .copy_from_slice(&[0.0, 0.0, 1.0, 0.0, 0.0]);
                    count = count_end;
                    cursor = cursor_end;
                    continue;
                }
            }
        }
        match decode_shared_local_system_token(
            body,
            cursor,
            false,
            !matches!(variant, LocalSystemVariant::Explicit),
            values.len().checked_sub(count)?,
            || {
                if count >= 11 {
                    return false;
                }
                let (Some(next_cursor), Some(next_count)) =
                    (cursor.checked_add(1), count.checked_add(1))
                else {
                    return false;
                };
                match variant {
                    LocalSystemVariant::PlaneSupport => {
                        decode_plane_support_coordinate(body, next_cursor, next_count, cache)
                            .is_some()
                            || surface_row_tiny_literal(body, next_cursor).is_some()
                    }
                    LocalSystemVariant::PositionalCylinder => {
                        decode_positional_cylinder_support_coordinate(
                            body,
                            next_cursor,
                            next_count,
                            cache,
                        )
                        .is_some()
                    }
                    _ => false,
                }
            },
        ) {
            SharedLocalSystemToken::Matched(token_values, next) => {
                if body[cursor] == 0x18 && token_values.len() == 1 {
                    saw_zero_slot_prefix = true;
                }
                let count_end = count.checked_add(token_values.len())?;
                values
                    .get_mut(count..count_end)?
                    .copy_from_slice(token_values);
                count = count_end;
                cursor = next;
                continue;
            }
            SharedLocalSystemToken::Refuse => return None,
            SharedLocalSystemToken::NoMatch => {}
        }
        let row = decode_in_row_lane(body, cursor, cache);
        let (value, next) = match (variant, count) {
            (LocalSystemVariant::PlaneSupport, 9..=11)
                if matches!(body.get(cursor), Some(0x00..=0x02)) =>
            {
                plane_constant_replacement(body, cursor)?
            }
            (LocalSystemVariant::PlaneSupport, 0..=8) => {
                decode_plane_support_coordinate(body, cursor, count, cache)
                    .or_else(|| surface_row_tiny_literal(body, cursor))?
            }
            (LocalSystemVariant::PlaneSupport, 9..=11) if body.get(cursor) == Some(&0x0e) => {
                (0.5, cursor.checked_add(1)?)
            }
            (LocalSystemVariant::PositionalPlane | LocalSystemVariant::PlaneSupport, 9) => {
                row.or_else(|| decode_tabulated_cylinder_first_coordinate(body, cursor, cache))?
            }
            (LocalSystemVariant::PositionalPlane | LocalSystemVariant::PlaneSupport, 10 | 11) => {
                row.or_else(|| decode_tabulated_cylinder_second_coordinate(body, cursor, cache))?
            }
            (LocalSystemVariant::PositionalCylinder, 0..=8) => {
                decode_positional_cylinder_support_coordinate(body, cursor, count, cache)?
            }
            (LocalSystemVariant::PositionalCylinder, 9..=11) => {
                decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
                    .or(row)
                    .or_else(|| surface_row_tiny_literal(body, cursor))?
            }
            _ => row?,
        };
        values[count] = value;
        count = count.checked_add(1)?;
        cursor = next;
    }
    if count != values.len() {
        return None;
    }
    Some(LocalSystemSlotPrefix {
        values,
        cursor,
        saw_zero_slot_prefix,
    })
}

fn decode_plane_support_special_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    if body == CONSTANT_LOCAL_SYSTEM_IMAGE {
        return Some((CONSTANT_LOCAL_SYSTEM_SLOTS, body.len()));
    }
    decode_support_compact_plane_support(body, cache)
        .or_else(|| decode_orthogonal_plane_support(body, cache, true))
        .or_else(|| decode_orthogonal_plane_support(body, cache, false))
        .or_else(|| decode_reflected_component_plane_support(body, cache))
        .or_else(|| decode_trailing_rank_reflected_plane_support(body, cache))
}

fn axis_unit_matrix_prefix(body: &[u8], frame: &StatefulScalarFrame<12>) -> bool {
    let mut slots = 0usize;
    let mut repeated = false;
    for token in frame.tokens.iter().flatten() {
        if !matches!(
            body.get(token.offset),
            Some(0x0f | 0x10 | 0x18 | 0xe4..=0xe6)
        ) {
            return false;
        }
        repeated |= matches!(body.get(token.offset), Some(0xe4..=0xe6));
        let Some(next) = slots.checked_add(token.repeat) else {
            return false;
        };
        slots = next;
        if slots >= 9 {
            return repeated;
        }
    }
    false
}

pub(crate) fn axis_unit_matrix_body(body: &[u8], cache: &ScalarCache) -> bool {
    decode_compact_plane_rotation(body.strip_suffix(&[0xe1]).unwrap_or(body), cache).is_some()
}

/// Pack a 12-slot support frame (`u = [0..3]`, `v = [6..9]`, `origin = [9..12]`)
/// with `n = u × v` into either column-major (`row_major = false`) or row-major
/// (`row_major = true`) order.
pub(crate) fn support_slots_frame(
    slots: FiniteVector<12>,
    row_major: bool,
) -> Option<FiniteVector<12>> {
    let [u, _, v, [ox, oy, oz]] = crate::vecmath::local_system_lanes(slots.get());
    let n = crate::vecmath::cross(u, v);
    let packed = if row_major {
        [
            u[0], u[1], u[2], v[0], v[1], v[2], n[0], n[1], n[2], ox, oy, oz,
        ]
    } else {
        [
            u[0], v[0], n[0], u[1], v[1], n[1], u[2], v[2], n[2], ox, oy, oz,
        ]
    };
    FiniteVector::new(packed)
}

pub(crate) fn axis_unit_matrix_slots(body: &[u8], cache: &ScalarCache) -> Option<FiniteVector<12>> {
    let slots = match decode_compact_plane_rotation(body, cache) {
        Some(Ok(values)) => values,
        _ => decode_compact_plane_rotation(body.strip_suffix(&[0xe1])?, cache)?.ok()?,
    };
    support_slots_frame(slots, false)
}

pub(crate) fn axis_unit_matrix_slots_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    let (slots, end) = decode_compact_plane_rotation_impl(body, cache, false)?.ok()?;
    Some((support_slots_frame(slots, false)?, end))
}

fn has_orthonormal_columns(values: &[f64; 12]) -> bool {
    crate::vecmath::local_system_transform(*values)
        .is_some_and(|frame| frame.rigid_deviation() <= EPS_SUPPORT_FRAME_AGREEMENT)
}

/// The unit x and z columns of a right-handed `local_sys`.
pub(crate) fn rotation_plane_axes(values: &[f64; 12]) -> Option<([f64; 3], [f64; 3])> {
    let frame = crate::vecmath::local_system_transform(*values)?;
    (frame.rigid_mirrored(EPS_SUPPORT_FRAME_AGREEMENT) == Some(false)).then_some(())?;
    let [reference, _, axis, _] = crate::vecmath::local_system_columns(*values);
    Some((
        crate::vecmath::normalize(reference)?,
        crate::vecmath::normalize(axis)?,
    ))
}

fn plane_rotation_direction(
    body: &[u8],
    offset: usize,
    slot: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match *body.get(offset)? {
        0x41 | 0x45 | 0x71 | 0xb9 => decode_plane_support_coordinate(body, offset, slot, cache),
        0xa4 => ieee7_dict(body, offset, DICT_A4_HEAD),
        head => {
            let dict = dict_head(head)?;
            ieee7_dict(body, offset, dict)
        }
    }
}

fn rotation_plane_prefix(body: &[u8], cache: &ScalarCache) -> Option<([f64; 9], usize)> {
    let (a, cursor) = plane_rotation_direction(body, 0, 0, cache)?;
    (body.get(cursor) == Some(&0x18)).then_some(())?;
    let (b, cursor) = plane_rotation_direction(body, cursor.checked_add(1)?, 2, cache)?;
    let mid_end = cursor.checked_add(3)?;
    let middle = match body.get(cursor..mid_end)? {
        [0x18, 0x0f, 0x18] => 1.0,
        [0x18, 0x10, 0x18] => -1.0,
        _ => return None,
    };
    let (c, cursor) = plane_rotation_direction(body, mid_end, 6, cache)?;
    (body.get(cursor) == Some(&0x18)).then_some(())?;
    let (d, cursor) = plane_rotation_direction(body, cursor.checked_add(1)?, 8, cache)?;
    [a, b, c, d]
        .into_iter()
        .all(|value| value != 0.0)
        .then_some(())?;
    let directions = [a, 0.0, b, 0.0, middle, 0.0, c, 0.0, d];
    let mut values = [0.0; 12];
    values[..9].copy_from_slice(&directions);
    has_orthonormal_columns(&values).then_some(())?;
    Some((directions, cursor))
}

fn signed_unit_token(token: u8) -> Option<f64> {
    match token {
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        _ => None,
    }
}

fn plane_support_with_origin(
    body: &[u8],
    prefix_end: usize,
    cache: &ScalarCache,
    lane: PlaneOriginLane,
    directions: [f64; 9],
) -> Option<([f64; 12], usize)> {
    let (origin, cursor) = decode_plane_support_origin(body, prefix_end, cache, lane)?;
    let mut values = [0.0; 12];
    values[..9].copy_from_slice(&directions);
    values[9..].copy_from_slice(&origin);
    Some((values, cursor))
}

fn plane_support_run<const N: usize>(
    body: &[u8],
    cursor: &mut usize,
    first_slot: usize,
    cache: &ScalarCache,
) -> Option<[f64; N]> {
    let mut values = [0.0; N];
    for (slot, value) in (first_slot..).zip(&mut values) {
        (*value, *cursor) = decode_zero_or_plane_support_coordinate(body, *cursor, slot, cache)?;
    }
    Some(values)
}

fn unit_support_scale(first: f64, second: f64, stored: &[f64]) -> Option<f64> {
    [first, second]
        .iter()
        .chain(stored)
        .all(|value| value.is_finite())
        .then_some(())?;
    let scale = first.abs().max(second.abs()).max(1.0);
    ((first.mul_add(first, second * second) - 1.0).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(scale)
}

fn reflected_xz_plane_support(
    body: &[u8],
    cursor: usize,
    cache: &ScalarCache,
    first_x: f64,
    first_z: f64,
) -> Option<([f64; 12], usize)> {
    plane_support_with_origin(
        body,
        cursor,
        cache,
        PlaneOriginLane::Support,
        [first_x, 0.0, first_z, 0.0, 0.0, 0.0, first_z, 0.0, -first_x],
    )
}

fn ranked_xz_plane_support(
    body: &[u8],
    cursor: usize,
    cache: &ScalarCache,
    first_x: f64,
    first_z: f64,
    stored_first_x_magnitude: f64,
) -> Option<([f64; 12], usize)> {
    let scale = unit_support_scale(first_x, first_z, &[stored_first_x_magnitude])?;
    ((stored_first_x_magnitude.abs() - first_x.abs()).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;
    reflected_xz_plane_support(body, cursor, cache, first_x, first_z)
}

fn decode_direct_compact_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let (lane, matrix) = match *body.get(..7)? {
        [a, 0x18, 0xe6, b, 0x18, c, 0x18] => {
            let parameter = signed_unit_token(a)?;
            let normal = signed_unit_token(b)?;
            (normal == -parameter * signed_unit_token(c)?).then_some(())?;
            (
                PlaneOriginLane::Compact(0.0),
                [parameter, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, normal, 0.0],
            )
        }
        [a, 0x18, 0xe5, b, 0x18, 0xe5, c] => {
            let parameter_sign = signed_unit_token(a)?;
            let middle_sign = signed_unit_token(b)?;
            let normal_sign = signed_unit_token(c)?;
            (middle_sign == parameter_sign * normal_sign).then_some(())?;
            (
                PlaneOriginLane::Compact(normal_sign),
                [
                    parameter_sign,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    normal_sign,
                ],
            )
        }
        _ => return None,
    };
    plane_support_with_origin(body, 7, cache, lane, matrix)
}

fn decode_support_compact_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let (prefix_len, lane, matrix) =
        if let Some((_, parameter_sign)) = support_compact_xz_signs(body) {
            (
                9,
                PlaneOriginLane::Compact(0.0),
                [0.0, 0.0, parameter_sign, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            )
        } else if let Some(&[0x18, 0xe4, a, b, 0x18, 0xe5, c, 0x18]) = body.get(..8) {
            let (first_y, second_z) = match (a, b, c) {
                (0x0f, 0xe4, 0x0f) => (1.0, 1.0),
                (0x10, 0xe4, 0x0f) => (-1.0, 1.0),
                (0x10, 0x0f, 0x10) => (1.0, -1.0),
                (0x0f, 0x10, 0x10) => (-1.0, -1.0),
                _ => return None,
            };
            (
                8,
                PlaneOriginLane::Compact(0.0),
                [0.0, first_y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, second_z],
            )
        } else if body.starts_with(&X_POSITIVE_Y_PLANE_IMAGE) {
            (
                X_POSITIVE_Y_PLANE_IMAGE.len(),
                PlaneOriginLane::Support,
                [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0],
            )
        } else {
            return None;
        };
    plane_support_with_origin(body, prefix_len, cache, lane, matrix)
}

fn decode_reflected_xy_cylinder_local_system(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let (first_x, cursor) = decode_positional_cylinder_support_coordinate(body, 0, 0, cache)?;
    let (first_y, cursor) = decode_positional_cylinder_support_coordinate(body, cursor, 1, cache)?;
    (body.get(cursor) == Some(&0x18)).then_some(())?;
    let (stored_first_y, cursor) =
        decode_positional_cylinder_support_coordinate(body, cursor.checked_add(1)?, 3, cache)?;
    let (stored_first_x, cursor) =
        decode_positional_cylinder_support_coordinate(body, cursor, 4, cache)?;
    let marker_end = cursor.checked_add(3)?;
    (body.get(cursor..marker_end) == Some(&[0x18, 0xe5, 0x0f])).then_some(())?;
    let mut cursor = marker_end;

    let scale = unit_support_scale(first_x, first_y, &[stored_first_y, stored_first_x])?;
    ((stored_first_y - first_y).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;
    ((stored_first_x - first_x).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;

    let mut origin = [0.0; 3];
    for value in &mut origin {
        let (decoded, next) = decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
            .or_else(|| decode_in_row_lane(body, cursor, cache))?;
        decoded.is_finite().then_some(())?;
        *value = decoded;
        cursor = next;
    }
    Some((
        [
            first_x, first_y, 0.0, first_y, -first_x, 0.0, 1.0, 0.0, 0.0, origin[0], origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_positional_cylinder_support_coordinate(
    body: &[u8],
    cursor: usize,
    slot: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if slot.is_multiple_of(3) {
        decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
    } else {
        decode_tabulated_cylinder_second_coordinate(body, cursor, cache)
    }
    .or_else(|| decode_in_row_lane(body, cursor, cache))
    .or_else(|| surface_row_tiny_literal(body, cursor))
}

fn decode_orthogonal_plane_support(
    body: &[u8],
    cache: &ScalarCache,
    leading_zeros: bool,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    if leading_zeros {
        (plane_support_run(body, &mut cursor, 0, cache)? == [0.0; 3]).then_some(())?;
    }
    let first_slot = if leading_zeros { 3 } else { 0 };
    let [first_x, first_y, first_z] = plane_support_run(body, &mut cursor, first_slot, cache)?;
    (first_y == 0.0 && body.get(cursor) == Some(&0xe4)).then_some(())?;
    cursor = cursor.checked_add(1)?;
    let [second_y, stored_first_x_magnitude] =
        plane_support_run(body, &mut cursor, first_slot.checked_add(4)?, cache)?;
    (second_y == 0.0).then_some(())?;
    if !leading_zeros {
        (plane_support_run(body, &mut cursor, 6, cache)? == [0.0; 3]).then_some(())?;
    }
    ranked_xz_plane_support(
        body,
        cursor,
        cache,
        first_x,
        first_z,
        stored_first_x_magnitude,
    )
}

fn decode_reflected_component_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    let [first_x, first_y, first_z] = plane_support_run(body, &mut cursor, 0, cache)?;
    (first_y == 0.0).then_some(())?;
    (plane_support_run(body, &mut cursor, 3, cache)? == [0.0; 3]).then_some(())?;
    let [second_x, second_y, stored_first_x] = plane_support_run(body, &mut cursor, 6, cache)?;
    (second_y == 0.0).then_some(())?;

    let scale = unit_support_scale(first_x, first_z, &[second_x, stored_first_x])?;
    ((second_x - first_z).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;
    ((stored_first_x - first_x).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;
    reflected_xz_plane_support(body, cursor, cache, first_x, first_z)
}

fn decode_trailing_rank_reflected_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    let [first_x, first_y, first_z] = plane_support_run(body, &mut cursor, 0, cache)?;
    let [stored_second_x, stored_second_y, stored_first_y] =
        plane_support_run(body, &mut cursor, 3, cache)?;
    (first_x == 0.0 && stored_second_x == 0.0).then_some(())?;
    (plane_support_run(body, &mut cursor, 6, cache)? == [0.0; 2]).then_some(())?;
    (body.get(cursor) == Some(&0xe4)).then_some(())?;
    cursor = cursor.checked_add(1)?;

    let scale = unit_support_scale(first_y, first_z, &[stored_second_y, stored_first_y])?;
    ((stored_second_y - first_z).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;
    ((stored_first_y - first_y).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;

    plane_support_with_origin(
        body,
        cursor,
        cache,
        PlaneOriginLane::Support,
        [0.0, first_y, first_z, 0.0, 0.0, 0.0, 0.0, first_z, -first_y],
    )
}

fn decode_zero_or_plane_support_coordinate(
    body: &[u8],
    offset: usize,
    slot: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if matches!(body.get(offset), Some(0x0f | 0x10 | 0x18 | 0xe6)) {
        Some((0.0, offset.checked_add(1)?))
    } else {
        decode_plane_support_coordinate(body, offset, slot, cache)
    }
}

pub(crate) const HELD_PCURVE_OPEN: &[u8] = &[0xd7, 0xe8, 0x03];

#[derive(Debug, Clone, Copy)]
pub(crate) struct StatefulScalarToken {
    pub(crate) value: f64,
    pub(crate) offset: usize,
    pub(crate) end: usize,
    pub(crate) repeat: usize,
}

pub(crate) struct StatefulScalarFrame<const N: usize> {
    pub(crate) values: [f64; N],
    pub(crate) tokens: [Option<StatefulScalarToken>; N],
    pub(crate) token_count: usize,
}

pub(crate) type PcurveScalarFrame = StatefulScalarFrame<8>;

pub(crate) fn decode_pcurve_scalar_frame(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<PcurveScalarFrame> {
    let (frame, end) = decode_pcurve_scalar_frame_prefix(body, cache)?;
    (end == body.len()).then_some(frame)
}

pub(crate) fn decode_pcurve_scalar_frame_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(PcurveScalarFrame, usize)> {
    let (frame, end) =
        decode_stateful_scalar_frame_prefix::<8>(body, cache, StatefulScalarKind::Pcurve).or_else(
            || {
                let (frame, end) = decode_stateful_scalar_frame_prefix::<8>(
                    body,
                    cache,
                    StatefulScalarKind::RevolutionEndpoint,
                )?;
                frame
                    .tokens
                    .iter()
                    .flatten()
                    .any(|token| body.get(token.offset) == Some(&0x19))
                    .then_some((frame, end))
            },
        )?;
    (!frame.tokens.iter().flatten().any(|token| {
        token
            .offset
            .checked_add(HELD_PCURVE_OPEN.len())
            .and_then(|end| body.get(token.offset..end))
            == Some(HELD_PCURVE_OPEN)
    }))
    .then_some((frame, end))
}

fn decode_stateful_scalar_frame_prefix<const N: usize>(
    body: &[u8],
    cache: &ScalarCache,
    kind: StatefulScalarKind,
) -> Option<(StatefulScalarFrame<N>, usize)> {
    let mut frame = StatefulScalarFrame {
        values: [0.0; N],
        tokens: [None; N],
        token_count: 0,
    };
    let mut cursor = 0;
    let mut count = 0usize;
    let mut previous = None;
    while cursor < body.len() && count < frame.values.len() {
        let start = cursor;
        let (value, repeat, next) = match pcurve_chart_coordinate(body, cursor).filter(|_| {
            matches!(
                kind,
                StatefulScalarKind::Pcurve | StatefulScalarKind::RevolutionEndpoint
            )
        }) {
            Some((value, end)) => (value, 1, end),
            None => decode_stateful_scalar_run(body, cursor, previous, cache, kind)?,
        };
        (value.is_finite() && next > cursor && next <= body.len()).then_some(())?;
        let end = count.checked_add(repeat)?;
        frame.values.get_mut(count..end)?.fill(value);
        *frame.tokens.get_mut(frame.token_count)? = Some(StatefulScalarToken {
            value,
            offset: start,
            end: next,
            repeat,
        });
        frame.token_count = frame.token_count.checked_add(1)?;
        count = end;
        cursor = next;
        previous = Some(value);
    }
    (count == frame.values.len()).then_some((frame, cursor))
}

#[derive(Clone, Copy)]
pub(crate) enum StatefulScalarKind {
    CylinderRotation,
    Plane,
    Pcurve,
    LegacyTwoChart,
    RevolutionEndpoint,
}

fn old_constant_bits(tag: u8) -> Option<u64> {
    match tag {
        0x03 => Some(0.125_f64.to_bits()),
        0x0b => Some(0.06_f64.to_bits()),
        0x0c => Some(0.1_f64.to_bits()),
        0x0d => Some(0.25_f64.to_bits()),
        0x0e => Some(0.5_f64.to_bits()),
        0x0f => Some(1.0_f64.to_bits()),
        0x10 => Some((-1.0_f64).to_bits()),
        0x11 => Some(std::f64::consts::PI.to_bits()),
        0x12 => Some(std::f64::consts::FRAC_PI_2.to_bits()),
        0x13 => Some(std::f64::consts::TAU.to_bits()),
        _ => None,
    }
}

/// Decode a `0x00 <constant_tag> <low_byte>` literal overriding the final IEEE-754 byte.
pub(crate) fn decode_old_constant_override(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    (view.u8()? == 0x00).then_some(())?;
    let mut raw = old_constant_bits(view.u8()?)?.to_be_bytes();
    raw[7] = view.u8()?;
    let value = be_f64(raw);
    value.is_finite().then_some((value, view.read_len()))
}

fn rotation_pcurve_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    if body.get(cursor) == Some(&0x00) {
        return decode_old_constant_override(body, cursor);
    }
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let value = match view.u8()? {
        head @ 0x01..=0x02 => replaced_constant(head, &mut view, |selector| {
            matches!(selector, 0x03..=0x04 | 0x0c..=0x16 | 0x18)
                .then(|| named_constant(selector))
                .flatten()
        })?,
        0x1b | 0x34 => return grouped_lattice_literal(body, cursor),
        tag @ (0x11 | 0x13) => named_constant(tag)?,
        _ => return None,
    };
    Some((value, view.read_len()))
}

pub(crate) fn grouped_lattice_literal(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(data).child(offset, data.len())?;
    let head = view.u8()?;
    let value = decode_grouped_ieee_f64(head, &mut view)?;
    value
        .is_finite()
        .then_some((value, offset.checked_add(view.read_len())?))
}

pub(crate) fn two_chart_constant_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let head = view.u8()?;
    if head > 0x02 {
        return None;
    }
    let value = replaced_constant(head, &mut view, |selector| {
        matches!(selector, 0x03..=0x04 | 0x0c..=0x18)
            .then(|| named_constant(selector))
            .flatten()
    })?;
    value.is_finite().then_some((value, view.read_len()))
}

pub(crate) fn decode_cylinder_rotation_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    let (frame, end) = decode_stateful_scalar_frame_prefix::<12>(
        body,
        cache,
        StatefulScalarKind::CylinderRotation,
    )?;
    rotation_plane_axes(&frame.values)?;
    let values = FiniteVector::new(frame.values)?;
    Some((values, end))
}

fn surface_row_tiny_literal(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    match *data.get(offset)? {
        0x1a | 0x1b | 0x1f | 0x20 | 0x33 | 0x34 | 0x36 | 0x38 | 0x39 => {
            grouped_lattice_literal(data, offset)
        }
        0x37 => ieee8(data, offset, 0x3c),
        0x00 => {
            let mut view = View::over_retained(data);
            view.seek(offset.checked_add(1)?)?;
            let value = replaced_constant(0x00, &mut view, |selector| {
                (selector == 0x04)
                    .then(|| named_constant(selector))
                    .flatten()
            })?;
            Some((value, view.read_len()))
        }
        _ => None,
    }
}

fn plane_tiny_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    if let Some(replaced) = plane_constant_replacement(body, cursor) {
        return Some(replaced);
    }
    if body.get(cursor) == Some(&0x04) {
        return Some((named_constant(0x04)?, cursor.checked_add(1)?));
    }
    if body.get(cursor) == Some(&0x3c) {
        return ieee8(body, cursor, 0xbe);
    }
    surface_row_tiny_literal(body, cursor)
}

fn plane_constant_replacement(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let head = view.u8()?;
    if head > 0x02 {
        return None;
    }
    if matches!(
        cursor.checked_add(3).and_then(|end| body.get(cursor..end)),
        Some([0x00, 0x0c, 0x98 | 0x9a])
    ) {
        return None;
    }
    let value = replaced_constant(head, &mut view, |selector| {
        matches!(selector, 0x04 | 0x0c | 0x0e..=0x10 | 0x18)
            .then(|| named_constant(selector))
            .flatten()
    })?;
    Some((value, view.read_len()))
}

pub(super) fn complete_frame_origins(
    mut values: [f64; 12],
    mut slot: usize,
    mut cursor: usize,
    run: impl FnMut(usize, Option<f64>) -> Option<(f64, usize, usize)>,
) -> Option<(FiniteVector<12>, usize)> {
    fill_scalar_runs(&mut values, &mut slot, &mut cursor, 12, run)?;
    Some((FiniteVector::new(values)?, cursor))
}

pub(crate) fn fill_scalar_runs(
    values: &mut [f64],
    slot: &mut usize,
    cursor: &mut usize,
    filled: usize,
    mut run: impl FnMut(usize, Option<f64>) -> Option<(f64, usize, usize)>,
) -> Option<()> {
    while *slot < filled {
        let previous = slot.checked_sub(1).map(|index| values[index]);
        let (value, count, end) = run(*cursor, previous)?;
        let next = slot.checked_add(count)?;
        values.get_mut(*slot..next)?.fill(value);
        *slot = next;
        *cursor = end;
    }
    Some(())
}

pub(crate) fn decode_stateful_scalar_run(
    body: &[u8],
    cursor: usize,
    previous: Option<f64>,
    cache: &ScalarCache,
    kind: StatefulScalarKind,
) -> Option<(f64, usize, usize)> {
    let token = *body.get(cursor)?;
    if matches!(
        kind,
        StatefulScalarKind::Pcurve
            | StatefulScalarKind::LegacyTwoChart
            | StatefulScalarKind::CylinderRotation
    ) && token == 0xed
    {
        let (value, end) = decode_section_full_width_scalar(body, cursor)?;
        return value.is_finite().then_some((value, 1, end));
    }
    if matches!(kind, StatefulScalarKind::CylinderRotation) && matches!(token, 0x19 | 0x32 | 0x41) {
        let (value, end) = grouped_lattice_literal(body, cursor)?;
        return Some((value, 1, end));
    }
    if matches!(kind, StatefulScalarKind::Plane | StatefulScalarKind::Pcurve) && token == 0xec {
        return framed_run(body, cursor);
    }
    if matches!(kind, StatefulScalarKind::Pcurve) && token == 0xa4 {
        let (value, end) = ieee7_dict(body, cursor, DICT_A4_HEAD)?;
        return value.is_finite().then_some((value, 1, end));
    }
    if matches!(kind, StatefulScalarKind::Pcurve) {
        if let Some(angle) = sweep::angle(token) {
            return Some((angle, 1, cursor.checked_add(1)?));
        }
        if token == 0x00 {
            if let Some(base) = cursor
                .checked_add(1)
                .and_then(|next| body.get(next))
                .copied()
                .and_then(sweep::angle)
            {
                let mut view = View::over_retained(body);
                view.seek(cursor.checked_add(2)?)?;
                let value = replace_constant_tail(base, &mut view, 1)?;
                return value
                    .is_finite()
                    .then_some((value, 1, cursor.checked_add(3)?));
            }
        }
    }
    if matches!(
        kind,
        StatefulScalarKind::Pcurve
            | StatefulScalarKind::LegacyTwoChart
            | StatefulScalarKind::CylinderRotation
    ) {
        if let Some((value, end)) = rotation_pcurve_literal(body, cursor) {
            return Some((value, 1, end));
        }
    }
    if matches!(kind, StatefulScalarKind::CylinderRotation) {
        if let Some((value, end)) = surface_row_tiny_literal(body, cursor) {
            return value.is_finite().then_some((value, 1, end));
        }
    }
    if matches!(
        kind,
        StatefulScalarKind::Pcurve | StatefulScalarKind::RevolutionEndpoint
    ) {
        if let Some((value, end)) = revolution_frames::parameter_literal(body, cursor) {
            return Some((value, 1, end));
        }
    }
    if matches!(
        kind,
        StatefulScalarKind::Pcurve
            | StatefulScalarKind::LegacyTwoChart
            | StatefulScalarKind::RevolutionEndpoint
    ) && token == 0x04
    {
        return Some((named_constant(0x04)?, 1, cursor.checked_add(1)?));
    }
    if matches!(kind, StatefulScalarKind::RevolutionEndpoint)
        && matches!(token, 0x19 | 0x32 | 0x1b | 0x34)
    {
        return revolution_frames::run(body, cursor, previous, cache, StatefulScalarKind::Plane);
    }
    if matches!(kind, StatefulScalarKind::Plane) {
        if let Some((value, end)) = plane_tiny_literal(body, cursor) {
            return value.is_finite().then_some((value, 1, end));
        }
    }
    if matches!(
        kind,
        StatefulScalarKind::Plane | StatefulScalarKind::CylinderRotation
    ) && token == 0x0d
    {
        return Some((named_constant(0x0d)?, 1, cursor.checked_add(1)?));
    }
    let run = match token {
        0xe4..=0xe6 => {
            let (count, end) = crate::psb::repeat_run(body, cursor, |_, _| None)?;
            (previous?, count, end)
        }
        0xe7 if matches!(
            kind,
            StatefulScalarKind::Pcurve
                | StatefulScalarKind::LegacyTwoChart
                | StatefulScalarKind::RevolutionEndpoint
        ) =>
        {
            let (count, end) =
                crate::psb::repeat_run(body, cursor, crate::psb::compact_repeat_count)?;
            (previous?, count, end)
        }
        0xea if matches!(
            kind,
            StatefulScalarKind::CylinderRotation
                | StatefulScalarKind::Pcurve
                | StatefulScalarKind::LegacyTwoChart
                | StatefulScalarKind::RevolutionEndpoint
        ) =>
        {
            framed_run(body, cursor)?
        }
        0xeb if matches!(
            kind,
            StatefulScalarKind::Pcurve | StatefulScalarKind::LegacyTwoChart
        ) =>
        {
            framed_run(body, cursor)?
        }
        0x12 if matches!(kind, StatefulScalarKind::LegacyTwoChart) => {
            (named_constant(0x12)?, 1, cursor.checked_add(1)?)
        }
        0x0e..=0x10 | 0x18 => (named_constant(token)?, 1, cursor.checked_add(1)?),
        _ => {
            let dict = matches!(
                kind,
                StatefulScalarKind::Pcurve | StatefulScalarKind::LegacyTwoChart
            )
            .then(|| {
                let head = dict_head(*body.get(cursor)?)?;
                ieee7_dict(body, cursor, head)
            })
            .flatten();
            if let Some((value, next)) = dict {
                (value, 1, next)
            } else {
                let (value, next) = decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
                    .or_else(|| grouped_lattice_literal(body, cursor))?;
                (value, 1, next)
            }
        }
    };
    (run.0.is_finite() && run.2 > cursor && run.2 <= body.len()).then_some(run)
}

/// The one scalar at `cursor` as [`frame_scalar`] reads it.
fn framed_run(body: &[u8], cursor: usize) -> Option<(f64, usize, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let head = view.u8()?;
    Some((frame_scalar(head, &mut view)?, 1, view.position()))
}

pub(crate) fn pcurve_chart_coordinate(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    match *body.get(cursor)? {
        0x41 => ieee8(body, cursor, 0xbf),
        head @ 0x58..=0x5a => ieee7_dict(body, cursor, dict_head(head)?),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum PlaneOriginLane {
    Compact(f64),
    Rotation(f64),
    Support,
}

fn decode_plane_support_origin(
    body: &[u8],
    mut cursor: usize,
    cache: &ScalarCache,
    lane: PlaneOriginLane,
) -> Option<([f64; 3], usize)> {
    let (mut previous, stateful) = match lane {
        PlaneOriginLane::Compact(previous) => (previous, true),
        PlaneOriginLane::Rotation(previous) => (previous, true),
        PlaneOriginLane::Support => (0.0, false),
    };
    let mut origin = [0.0; 3];
    let mut index = 0;
    while index < origin.len() {
        if stateful {
            let (value, repeat, next) = decode_stateful_scalar_run(
                body,
                cursor,
                Some(previous),
                cache,
                StatefulScalarKind::Plane,
            )?;
            let end = index.checked_add(repeat)?;
            origin.get_mut(index..end)?.fill(value);
            previous = value;
            index = end;
            cursor = next;
            continue;
        }
        let token = *body.get(cursor)?;
        let next_cursor = cursor.checked_add(1)?;
        let (decoded, next) = match token {
            0x18 => (0.0, next_cursor),
            0x0e => (0.5, next_cursor),
            0x0f | 0x10 | 0xe6 => (0.0, next_cursor),
            _ => {
                let row = decode_in_row_lane(body, cursor, cache);
                if index == 0 {
                    row.or_else(|| decode_tabulated_cylinder_first_coordinate(body, cursor, cache))?
                } else {
                    row.or_else(|| {
                        decode_tabulated_cylinder_second_coordinate(body, cursor, cache)
                    })?
                }
            }
        };
        decoded.is_finite().then_some(())?;
        origin[index] = decoded;
        previous = decoded;
        index = index.checked_add(1)?;
        cursor = next;
    }
    Some((origin, cursor))
}

fn decode_plane_support_coordinate(
    body: &[u8],
    offset: usize,
    slot: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if slot == 6 && body.get(offset) == Some(&0x4e) {
        return ieee7_with_prefix(body, offset, 0x3f, 0xcf);
    }
    if slot == 8 && body.get(offset) == Some(&0x50) {
        return ieee7_with_prefix(body, offset, 0xbf, 0xc2);
    }
    if slot.is_multiple_of(3) {
        decode_tabulated_cylinder_first_coordinate(body, offset, cache)
    } else {
        decode_tabulated_cylinder_second_coordinate(body, offset, cache)
    }
}

/// Decode one scalar in a replay-bound tabulated-cylinder envelope frame.
///
/// The frame otherwise uses the second-coordinate lane, but `0x4a` is a
/// seven-byte positive IEEE form with an implicit zero low byte.
pub(crate) fn decode_tabulated_cylinder_frame_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x4a) {
        return ieee7(data, offset, 0x40);
    }
    decode_tabulated_cylinder_second_coordinate(data, offset, cache)
}

/// Decode a first-directrix-coordinate slot in a replay-bound envelope frame.
///
/// These slots use the first-coordinate lane, except that frame-specific
/// `0x4a` retains its positive seven-byte form.
pub(crate) fn decode_tabulated_cylinder_first_frame_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x4a) {
        return ieee7(data, offset, 0x40);
    }
    decode_tabulated_cylinder_first_coordinate(data, offset, cache)
}

pub(crate) fn decode_positive_dict(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let prefix = *data.get(offset)?;
    let high = match prefix {
        0xb7 => 0x3fe4,
        0x5b..=0xa3 => positive_dict_head(prefix)?,
        _ => return None,
    };
    ieee7_dict(data, offset, high)
}

pub(crate) fn decode(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    match head {
        0x0d => Some((-1.0, offset.checked_add(1)?)),
        0x0f | 0xe6 => Some((0.0, offset.checked_add(1)?)),
        0xe4 => Some((1.0, offset.checked_add(1)?)),
        0x29 | 0x2a | 0x2e | 0x2f | 0x42 | 0x43 | 0x47 | 0x48 => short_form_float(data, offset),
        0x46 => ieee8(data, offset, 0x40),
        0x71 => ieee8(data, offset, 0x3f),
        0x2d => ieee8(data, offset, 0xc0),
        0x6a => ieee7(data, offset, 0x40),
        0x5e => ieee7_dict(data, offset, positive_dict_head(0x5e)?),
        0xa3 => ieee7(data, offset, 0xc0),
        0xb9 | 0xd1 | 0xd3 | 0xde | 0xdf | 0xaf | 0xb0 | 0xb1 | 0xbf => ieee7(data, offset, 0xbf),
        0x41 | 0x4b | 0x66 | 0x67 | 0x68 | 0x77 | 0x82..=0x8f => ieee7(data, offset, 0x3f),
        _ => None,
    }
}

fn ieee_prefixed<const TAIL: usize>(
    data: &[u8],
    offset: usize,
    prefix: &[u8],
) -> Option<(f64, usize)> {
    let start = offset.checked_add(1)?;
    let end = start.checked_add(TAIL)?;
    let tail = data.get(start..end)?;
    let mut raw = [0; 8];
    raw[..prefix.len()].copy_from_slice(prefix);
    cadmpeg_core::bytes::overwrite(&mut raw, prefix.len(), tail).ok()?;
    Some((be_f64(raw), end))
}

pub(crate) fn ieee8(data: &[u8], offset: usize, first: u8) -> Option<(f64, usize)> {
    ieee_prefixed::<7>(data, offset, &[first])
}

pub(crate) fn ieee7(data: &[u8], offset: usize, first: u8) -> Option<(f64, usize)> {
    ieee_prefixed::<6>(data, offset, &[first])
}

pub(crate) fn ieee7_with_prefix(
    data: &[u8],
    offset: usize,
    first: u8,
    second: u8,
) -> Option<(f64, usize)> {
    ieee_prefixed::<6>(data, offset, &[first, second])
}

pub(crate) fn ieee7_dict(data: &[u8], offset: usize, high: u16) -> Option<(f64, usize)> {
    let [first, second] = high.to_be_bytes();
    ieee7_with_prefix(data, offset, first, second)
}

const ONE_BELOW: u64 = 0x3fef_ffff_ffff_ffff;

/// Map a one-byte PSB constant selector to its IEEE-754 double.
///
/// Callers restrict the selector range to the constants their lane admits.
pub(crate) fn named_constant(selector: u8) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    Some(match selector {
        0x03 => 0.125,
        0x04 => f64::from_bits(ONE_BELOW),
        0x05 => -f64::from_bits(ONE_BELOW),
        0x07 => 0.001,
        0x08 => 0.003,
        0x09 => 0.005,
        0x0a => 0.01,
        0x0b => 0.06,
        0x0c => 0.1,
        0x0d => 0.25,
        0x0e => 0.5,
        0x0f => 1.0,
        0x10 => -1.0,
        0x11 => PI,
        0x12 => FRAC_PI_2,
        0x13 => TAU,
        0x14 => 3.0 * FRAC_PI_2,
        0x15 => -PI,
        0x16 => -FRAC_PI_2,
        0x17 => -TAU,
        0x18 => 0.0,
        _ => return None,
    })
}

/// Replace the trailing `tail_len` bytes of a named constant's big-endian image.
pub(crate) fn replace_constant_tail(
    base: f64,
    view: &mut View<'_>,
    tail_len: usize,
) -> Option<f64> {
    let mut raw = base.to_be_bytes();
    raw.get_mut(8usize.checked_sub(tail_len)?..)?
        .copy_from_slice(view.take(tail_len)?);
    Some(be_f64(raw))
}

/// The `00..02 <selector> <bytes>` form: the constant that `constant` gives for
/// the selector, with `head + 1` low bytes replaced.
pub(crate) fn replaced_constant(
    head: u8,
    view: &mut View<'_>,
    constant: impl FnOnce(u8) -> Option<f64>,
) -> Option<f64> {
    let base = constant(view.u8()?)?;
    replace_constant_tail(base, view, usize::from(head).checked_add(1)?)
}

pub(crate) fn constant_bits(selector: u8) -> Option<u64> {
    matches!(selector, 0x04 | 0x0c | 0x0f | 0x10)
        .then(|| named_constant(selector))
        .flatten()
        .map(f64::to_bits)
}

pub(crate) fn frame_scalar(head: u8, view: &mut View<'_>) -> Option<f64> {
    let mut raw = [0_u8; 8];
    match head {
        0x00..=0x02 => {
            return replaced_constant(head, view, |selector| {
                constant_bits(selector).map(f64::from_bits)
            })
            .filter(|value| value.is_finite());
        }
        0x04 | 0x0f | 0x10 => raw = constant_bits(head)?.to_be_bytes(),
        0x18 => {}
        0x19..=0x4a => decode_grouped_ieee(head, view, &mut raw)?,
        0xa4 => {
            raw[..2].copy_from_slice(&DICT_A4_HEAD.to_be_bytes());
            raw[2..].copy_from_slice(view.take(6)?);
        }
        0x4b..=0xdf => {
            raw[..2].copy_from_slice(&dict_head(head)?.to_be_bytes());
            raw[2..].copy_from_slice(view.take(6)?);
        }
        0xea => raw[..3].copy_from_slice(view.take(3)?),
        0xeb => raw[..4].copy_from_slice(view.take(4)?),
        0xec => raw[..7].copy_from_slice(view.take(7)?),
        0xed => raw.copy_from_slice(view.take(8)?),
        0xee => {
            let explicit = view.array::<3>()?;
            (explicit[2] == 0xff).then_some(())?;
            raw = [0xff; 8];
            raw[..3].copy_from_slice(&explicit);
        }
        _ => return None,
    }
    // endian-exception: reconstructed-scalar
    let value = f64::from_be_bytes(raw);
    value.is_finite().then_some(value)
}

/// The lattice `19..4a`: five forms for each leading IEEE byte `3c..40`
/// (`19..31`) and `bc..c0` (`32..4a`).
pub(crate) fn grouped_ieee_variant(head: u8) -> Option<(u8, u8)> {
    if !(0x19..=0x4a).contains(&head) {
        return None;
    }
    let (base, first_lead) = if head < 0x32 {
        (0x19_u8, 0x3c_u8)
    } else {
        (0x32_u8, 0xbc_u8)
    };
    let rank = head.checked_sub(base)?;
    Some((
        first_lead.checked_add(rank.checked_div(5)?)?,
        rank.checked_rem(5)?,
    ))
}

pub(crate) fn grouped_ieee_width(head: u8) -> Option<usize> {
    Some(match grouped_ieee_variant(head)?.1 {
        0 => 8,
        1 | 2 => 3,
        3 => 4,
        _ => 7,
    })
}

/// Whether `head` is variant 3 of the `19..4a` grouped lattice, which states no value.
pub(crate) fn grouped_ieee_is_unvalued(head: u8) -> bool {
    matches!(grouped_ieee_variant(head), Some((_, 3)))
}

pub(crate) fn decode_grouped_ieee(head: u8, view: &mut View<'_>, raw: &mut [u8; 8]) -> Option<()> {
    let (lead, variant) = grouped_ieee_variant(head)?;
    raw[0] = lead;
    match variant {
        0 => raw[1..].copy_from_slice(view.take(7)?),
        1 => {
            let [second, fill] = view.array::<2>()?;
            raw[1] = second;
            raw[2..].fill(fill);
        }
        2 => raw[1..3].copy_from_slice(view.take(2)?),
        3 => raw[1..4].copy_from_slice(view.take(3)?),
        4 => raw[1..7].copy_from_slice(view.take(6)?),
        _ => return None,
    }
    Some(())
}

pub(crate) fn decode_grouped_ieee_f64(head: u8, view: &mut View<'_>) -> Option<f64> {
    let mut raw = [0_u8; 8];
    decode_grouped_ieee(head, view, &mut raw)?;
    Some(be_f64(raw))
}

/// Decode `N` consecutive named-prototype scalar slots using the §9.1
/// `frame_scalar` lattice and `0xe4..=0xe6` repeat runs, requiring at least
/// one grouped-lattice token (`0x19..=0x4a`).
pub(crate) fn decode_grouped_frame_scalars_prefix<const N: usize>(
    body: &[u8],
) -> Option<(FiniteVector<N>, usize)> {
    let (slots, length, saw_grouped_lattice) = frame_scalar_slots(body)?;
    saw_grouped_lattice.then_some(())?;
    Some((FiniteVector::new(slots)?, length))
}

/// `N` consecutive scalar slots, the bytes that they occupy, and whether one
/// of them is a grouped-lattice token.
fn frame_scalar_slots<const N: usize>(body: &[u8]) -> Option<([f64; N], usize, bool)> {
    let mut view = View::over_retained(body);
    let mut slots = [0.0_f64; N];
    let mut filled = 0usize;
    let mut saw_grouped_lattice = false;
    while filled < N {
        let head = view.u8()?;
        match head {
            0xe4..=0xe6 => {
                repeat_scalar_slots(&mut slots, &mut filled, head)?;
            }
            _ => {
                saw_grouped_lattice |= matches!(head, 0x19..=0x4a);
                slots[filled] = frame_scalar(head, &mut view)?;
                filled = filled.checked_add(1)?;
            }
        }
    }
    Some((slots, view.read_len(), saw_grouped_lattice))
}

/// A rigid frame whose linear part can be a reflection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RigidFrame {
    /// The x axis, the y axis, the z axis, and the origin.
    pub(crate) lanes: FiniteVector<12>,
    pub(crate) mirrored: bool,
    /// The bytes that the frame occupies.
    pub(crate) length: usize,
}

/// Decode a row-major rotation or reflection and its origin in the §9.1
/// `frame_scalar` lattice.
pub(crate) fn decode_rigid_frame_prefix(body: &[u8]) -> Option<RigidFrame> {
    let (slots, length, _) = frame_scalar_slots::<12>(body)?;
    let mirrored = crate::vecmath::local_system_transform(slots)?
        .rigid_mirrored(EPS_SUPPORT_FRAME_AGREEMENT)?;
    Some(RigidFrame {
        lanes: frame_columns(FiniteVector::new(slots)?)?,
        mirrored,
        length,
    })
}

/// The columns of a row-major frame and then its origin.
pub(crate) fn frame_columns(slots: FiniteVector<12>) -> Option<FiniteVector<12>> {
    let columns = crate::vecmath::local_system_columns(slots.get());
    FiniteVector::new(columns.as_flattened().try_into().ok()?)
}

/// Decode `count` consecutive scalar slots using the §9.1 `frame_scalar`
/// lattice, `0xe4..=0xe6` repeat runs, and `0x00 <constant_tag> <low_byte>`
/// constant overrides.
pub(crate) fn decode_spline_frame_scalar_slots_prefix(
    body: &[u8],
    count: usize,
) -> Option<(Vec<f64>, usize)> {
    let mut view = View::over_retained(body);
    let mut values = Vec::with_capacity(count.min(body.len()));
    while values.len() < count {
        let cursor = view.read_len();
        let head = view.u8()?;
        match head {
            0xe4..=0xe6 => {
                let &previous = values.last()?;
                let (repeat, _) = crate::psb::repeat_run(body, cursor, |_, _| None)?;
                let next = values.len().checked_add(repeat)?;
                if next > count {
                    return None;
                }
                values.resize(next, previous);
            }
            0x00 => {
                if let Some((value, end)) = decode_old_constant_override(body, cursor) {
                    view.seek(end)?;
                    values.push(value);
                } else {
                    values.push(frame_scalar(head, &mut view)?);
                }
            }
            _ => {
                values.push(frame_scalar(head, &mut view)?);
            }
        }
    }
    Some((values, view.read_len()))
}

/// Decode a twelve-slot named prototype `local_sys` body encoded with the
/// §9.1 `frame_scalar` lattice and `0xe4..=0xe6` repeat runs, requiring a
/// strictly right-handed orthonormal upper 3x3 matrix.
pub(crate) fn decode_grouped_frame_local_system_prefix(
    body: &[u8],
) -> Option<(FiniteVector<12>, usize)> {
    let (values, end) = decode_grouped_frame_scalars_prefix::<12>(body)?;
    let frame = crate::vecmath::local_system_transform(values.get())?;
    (frame.rigid_deviation() <= EPS_SUPPORT_FRAME_AGREEMENT
        && frame.rigid_mirrored(EPS_SUPPORT_FRAME_AGREEMENT) == Some(false))
    .then_some(())?;
    Some((values, end))
}

#[cfg(test)]
mod tests;
