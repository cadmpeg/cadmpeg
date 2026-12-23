// SPDX-License-Identifier: Apache-2.0
//! PSB scalar forms with context-independent IEEE-754 mappings.

pub(crate) mod sheet_frames;
pub(crate) mod sweep;

pub(crate) mod revolution_frames;

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::bytes::{assemble_f32_be, assemble_f64_be};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::units::FiniteVector;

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
    dimensions_end: usize,
    values_start: usize,
    slot_count: usize,
) -> Option<&[u8]> {
    (dimensions_end > 1 && values_start > dimensions_end).then_some(())?;
    let remaining = payload.get(values_start..)?;
    (slot_count <= remaining.len() || slot_count <= POSITIONAL_SLOT_TABLE_WIDTH)
        .then_some(remaining)
}

fn repeat_scalar_slots(values: &mut [f64], slot: &mut usize, token: u8) -> Option<()> {
    let count = match token {
        0xe4..=0xe6 => usize::from(token - 0xe3),
        _ => return None,
    };
    let previous = *values.get(slot.checked_sub(1)?)?;
    let end = slot.checked_add(count)?;
    values.get_mut(*slot..end)?.fill(previous);
    *slot = end;
    Some(())
}

pub(crate) const COMPACT_PLANE_ORIGIN_REFUSAL: &str =
    "compact plane rotation requires exactly twelve finite slots and no trailing bytes";

/// Expand the leading compact rotation image into the three direction rows,
/// with the origin left zero for the caller's separate origin production.
/// Returns the consumed prefix length.
pub(crate) fn decode_compact_rotation_frame_prefix(
    body: &[u8],
) -> Option<(FiniteVector<12>, usize)> {
    let mut values = [0.0; 9];
    let mut slot = 0usize;
    let mut repeated = false;
    let mut view = View::over_retained(body);
    while slot < 9 {
        match view.u8()? {
            token @ 0xe4..=0xe6 => {
                repeat_scalar_slots(&mut values, &mut slot, token)?;
                repeated = true;
            }
            0xe7 => {
                let (count, end) = crate::psb::reference_id(body, view.read_len()).ok()?;
                let count = usize::try_from(count).ok()?;
                (count > 0).then_some(())?;
                let previous = *values.get(slot.checked_sub(1)?)?;
                let next = slot.checked_add(count)?;
                (previous == 0.0 && next <= values.len()).then_some(())?;
                values.get_mut(slot..next)?.fill(previous);
                slot = next;
                view.seek(end)?;
                repeated = true;
            }
            token @ (0x18 | 0x0f | 0x10) => {
                values[slot] = match token {
                    0x0f => 1.0,
                    0x10 => -1.0,
                    _ => 0.0,
                };
                slot += 1;
            }
            _ => return None,
        }
    }
    repeated.then_some(())?;
    let [u, v, normal] =
        [0, 1, 2].map(|column| [values[column], values[column + 3], values[column + 6]]);
    if ![u, v, normal]
        .into_iter()
        .all(|axis| axis.into_iter().map(|value| value * value).sum::<f64>() == 1.0)
        || crate::vecmath::dot(u, v) != 0.0
        || crate::vecmath::dot(u, normal) != 0.0
        || crate::vecmath::dot(v, normal) != 0.0
    {
        return None;
    }
    if <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(u).cross(cadmpeg_ir::math::Vector3::from(v)),
    ) != normal
    {
        return None;
    }
    let slots = FiniteVector::new([
        u[0], u[1], u[2], v[0], v[1], v[2], normal[0], normal[1], normal[2], 0.0, 0.0, 0.0,
    ])?;
    Some((slots, view.read_len()))
}

/// Expand a compact plane rotation and origin into two support directions.
pub(crate) fn decode_compact_plane_rotation(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<FiniteVector<12>, &'static str>> {
    decode_compact_plane_rotation_impl(body, cache, true)
        .map(|result| result.map(|(values, _)| values))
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
    let mut values = [0.0; 12];
    let mut slot = 0usize;
    let mut repeated = false;
    let mut view = View::over_retained(body);
    while slot < 9 {
        match view.u8()? {
            token @ 0xe4..=0xe6 => {
                repeat_scalar_slots(&mut values, &mut slot, token)?;
                repeated = true;
            }
            0xe7 => {
                let (count, end) = crate::psb::reference_id(body, view.read_len()).ok()?;
                let count = usize::try_from(count).ok()?;
                (count > 0).then_some(())?;
                let previous = *values.get(slot.checked_sub(1)?)?;
                let next = slot.checked_add(count)?;
                (previous == 0.0 && next == values.len() && (!require_full || end == body.len()))
                    .then_some(())?;
                values.get_mut(slot..next)?.fill(previous);
                slot = next;
                view.seek(end)?;
                repeated = true;
            }
            token @ (0x18 | 0x0f | 0x10) => {
                values[slot] = match token {
                    0x0f => 1.0,
                    0x10 => -1.0,
                    _ => 0.0,
                };
                slot += 1;
            }
            _ => return None,
        }
    }
    repeated.then_some(())?;
    let [u, v, normal] =
        [0, 1, 2].map(|column| [values[column], values[column + 3], values[column + 6]]);
    if ![u, v, normal]
        .into_iter()
        .all(|axis| axis.into_iter().map(|value| value * value).sum::<f64>() == 1.0)
        || crate::vecmath::dot(u, v) != 0.0
        || crate::vecmath::dot(u, normal) != 0.0
        || crate::vecmath::dot(v, normal) != 0.0
    {
        return None;
    }
    if <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(u).cross(cadmpeg_ir::math::Vector3::from(v)),
    ) != normal
    {
        return Some(Err(
            "compact plane rotation requires a right-handed signed basis",
        ));
    }
    let origin = (|| {
        while slot < values.len() {
            let (value, repeat, end) = decode_stateful_scalar_run(
                body,
                view.read_len(),
                Some(values[slot - 1]),
                cache,
                StatefulScalarKind::Plane,
            )?;
            let next = slot.checked_add(repeat)?;
            values.get_mut(slot..next)?.fill(value);
            view.seek(end)?;
            slot = next;
        }
        (!require_full || view.is_empty()).then_some(())?;
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            [values[9], values[10], values[11]].into(),
            normal.into(),
            u.into(),
        )
        .ok()?;
        Some((
            FiniteVector::new([
                u[0], u[1], u[2], 0.0, 0.0, 0.0, v[0], v[1], v[2], values[9], values[10],
                values[11],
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
    /// Unique leading payload byte for each paired-form tail. `None` marks a
    /// tail shared by distinct cache images.
    paired_byte_1_by_tail: BTreeMap<[u8; 6], Option<u8>>,
}

impl ScalarCache {
    /// Build the dictionary in first-appearance order from every complete
    /// eight-byte sequence beginning with `0x46` in one section.
    #[cfg(test)]
    pub(crate) fn from_section(section: &[u8]) -> Self {
        let mut entries = Vec::<f64>::new();
        let mut seen = HashSet::<[u8; 8]>::new();
        let mut paired_byte_1_by_tail = BTreeMap::new();
        for offset in 0..section.len() {
            if section[offset] != 0x46 {
                continue;
            }
            let Some(&[byte_0, byte_1, byte_2, byte_3, byte_4, byte_5, byte_6, byte_7]) =
                section.get(offset..offset + 8)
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
            let paired_byte_1 = paired_byte_1_by_tail.entry(tail).or_insert(Some(raw[1]));
            if let Some(existing) = *paired_byte_1 {
                if existing != raw[1] {
                    *paired_byte_1 = None;
                }
            }
            entries.push(f64::from_be_bytes(ieee));
        }
        Self {
            entries,
            paired_byte_1_by_tail,
        }
    }

    /// Build the scalar dictionary of one section.
    pub(crate) fn from_section_checked(section: &[u8]) -> Self {
        let mut entries = Vec::<f64>::new();
        let mut seen = HashSet::<[u8; 8]>::new();
        let mut paired_byte_1_by_tail = BTreeMap::new();
        for offset in 0..section.len() {
            if section[offset] != 0x46 {
                continue;
            }
            let Some(&[byte_0, byte_1, byte_2, byte_3, byte_4, byte_5, byte_6, byte_7]) =
                section.get(offset..offset + 8)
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

// Only prefixes decoded by the generic row/f9 lane belong here. Other scalar
// lanes must classify their own prefixes before delegating to this lane.
const GENERIC_LANE_OPENERS: &[u8] = &[
    0x0d, 0x0f, 0x18, 0x29, 0x2a, 0x2d, 0x2e, 0x2f, 0x41, 0x42, 0x43, 0x46, 0x47, 0x48, 0x4b, 0x5e,
    0x66, 0x67, 0x68, 0x6a, 0x71, 0x76, 0x77, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a,
    0x8b, 0x8c, 0x8d, 0x8e, 0x8f, 0x9e, 0xa3, 0xaf, 0xb0, 0xb1, 0xb3, 0xb9, 0xbf, 0xd1, 0xd3, 0xde,
    0xdf, 0xe4, 0xe6, 0xe8,
];

/// Decode one scalar in a row or `f9` scalar lane using its section cache.
pub(crate) fn decode_in_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match *data.get(offset)? {
        0x18 => {
            let next = *data.get(offset + 1)?;
            if GENERIC_LANE_OPENERS.contains(&next)
                || matches!(next, 0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf7 | 0xf8)
            {
                return Some((0.0, offset + 1));
            }
            let (index, end) = compact_int(data, offset + 1);
            (end > offset + 1).then(|| cache.value(index).map(|value| (value, end)))?
        }
        0x9e | 0xa3 => {
            let tail = data.get(offset + 1..offset + 7)?;
            let byte_1 = cache.paired_byte_1(tail)?;
            let mut raw = [0; 8];
            raw[0] = if data[offset] == 0x9e { 0x40 } else { 0xc0 };
            raw[1] = byte_1;
            raw[2..].copy_from_slice(tail);
            // endian-exception: reconstructed-scalar
            Some((f64::from_be_bytes(raw), offset + 7))
        }
        0x76 | 0xb3 => {
            let tail = data.get(offset + 1..offset + 7)?;
            let mut raw = [0; 8];
            raw[..2].copy_from_slice(if data[offset] == 0x76 {
                &[0x3f, 0xeb]
            } else {
                &[0xbf, 0xe0]
            });
            raw[2..].copy_from_slice(tail);
            // endian-exception: reconstructed-scalar
            Some((f64::from_be_bytes(raw), offset + 7))
        }
        0xe8 if data.get(offset + 1) == Some(&0) => Some((1.0, offset + 2)),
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
    if data.get(offset) == Some(&0x18) && data.get(offset + 1) == Some(&0x0e) {
        return Some((0.0, offset + 1));
    }
    if data.get(offset) == Some(&0x0e) {
        return Some((-0.5, offset + 1));
    }
    if data.get(offset) == Some(&0x71) {
        return ieee7(data, offset, 0x3f);
    }
    decode_in_lane(data, offset, cache)
}

/// Decode one scalar in a complete positional pcurve parameter lane.
///
/// Pcurve rows use the generic row forms first. Their remaining seven-byte
/// positive DICT forms are selected by the pcurve grammar, so they are tried
/// only after the generic lane declines the prefix.
pub(crate) fn decode_in_pcurve_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    decode_in_row_lane(data, offset, cache).or_else(|| decode_positive_dict(data, offset))
}

/// Decode one scalar in a positional surface-row lane.
pub(crate) fn decode_in_surface_row_lane(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if data.get(offset) == Some(&0x18)
        && matches!(data.get(offset + 1), Some(0x73 | 0x92 | 0xa0 | 0xbb | 0xda))
    {
        return Some((0.0, offset + 1));
    }
    if data.get(offset) == Some(&0xa0) {
        let tail = data.get(offset + 1..offset + 7)?;
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&[0xc0, 0x15]);
        raw[2..].copy_from_slice(tail);
        // endian-exception: reconstructed-scalar
        return Some((f64::from_be_bytes(raw), offset + 7));
    }
    if matches!(data.get(offset), Some(0x92 | 0xda)) {
        let payload = data.get(offset + 1..)?.first_chunk::<6>()?;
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
        return Some((cadmpeg_core::convert::f64_from_i64(signed)?, offset + 7));
    }
    if let Some(high) = match data.get(offset) {
        Some(0x73) => Some(0x3fe8),
        Some(0xa7) => Some(0xbfd3),
        Some(0xbb) => Some(0xbfe8),
        _ => None,
    } {
        return ieee7_dict(data, offset, high);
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
    if data.get(offset) == Some(&0x2d)
        && (data.get(offset + 7).is_none()
            || matches!(
                data.get(offset + 7),
                Some(0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf6..=0xf8)
            ))
    {
        let tail = data.get(offset + 1..offset + 7)?;
        let mut raw = [0; 8];
        raw[0] = 0xc0;
        raw[1..7].copy_from_slice(tail);
        // endian-exception: reconstructed-scalar
        return Some((f64::from_be_bytes(raw), offset + 7));
    }
    decode_in_surface_row_lane(data, offset, cache)
}

/// Decode the first coordinate of a tabulated-cylinder directrix control point.
///
/// This lane has its own signed DICT lattices and fixed-width forms. They take
/// precedence over the same prefix bytes in positional surface-row lanes.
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

/// The first two IEEE bytes a positive DICT prefix selects.
pub(crate) fn positive_dict_head(prefix: u8) -> Option<u16> {
    let p = u16::from(prefix);
    match prefix {
        0x4b => Some(0x3fb0),
        0x4c => Some(0x3fb1),
        0x4d => Some(0x3fb5),
        0x4e..=0x53 => Some(0x3f72 + p),
        0x54..=0x57 => Some(0x3f73 + p),
        0x58..=0x59 => Some(0x3f74 + p),
        0x5a..=0xa3 => Some(0x3f75 + p),
        _ => None,
    }
}

/// The first two IEEE bytes a signed DICT prefix selects.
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
    Some(base + u16::from(prefix))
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
        return ieee8(data, offset, 0xbc);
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
    let head = match *data.get(offset)? {
        0x4f => 0x3fc1,
        0x50 => 0x3fc2,
        0x57 => 0x3fca,
        _ => return None,
    };
    ieee7_dict(data, offset, head)
}

/// Decode a model-space coordinate in an `ActDatums` outline.
///
/// Named and positional datum outlines use the backed subset of the bounded
/// positive/negative DICT lattice for the second coordinate of a
/// tabulated-cylinder directrix. The unresolved `45` and `5c` forms are
/// excluded here so the datum walker can retain their seven-byte slot
/// boundaries without assigning numeric values.
pub(crate) fn decode_datum_outline_coordinate(
    data: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if matches!(data.get(offset), Some(0x45 | 0x5c)) {
        return None;
    }
    decode_second_coordinate_lane(data, offset, cache)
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
    if matches!(head, 0x5c | 0x5e..=0xa3) {
        return ieee7_dict(data, offset, 0x3f75 + u16::from(head));
    }
    if matches!(head, 0xa4..=0xa6) {
        return ieee7_dict(data, offset, 0xbf2b + u16::from(head));
    }
    if matches!(head, 0xa7..=0xb2) {
        return ieee7_dict(data, offset, 0xbf2c + u16::from(head));
    }
    if matches!(head, 0xb3..=0xcf) {
        return ieee7_dict(data, offset, 0xbf2d + u16::from(head));
    }
    if matches!(head, 0xd0..=0xdc) {
        return ieee7_dict(data, offset, 0xbf2e + u16::from(head));
    }
    if head == 0xdd {
        return ieee7_dict(data, offset, 0xbf2f + u16::from(head));
    }
    if matches!(head, 0xde..=0xdf) {
        return ieee7_dict(data, offset, 0xbf32 + u16::from(head));
    }
    decode_in_surface_row_lane(data, offset, cache)
}

/// Whether `byte` opens a dedicated scalar form in the second
/// directrix-coordinate lane.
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
        return Some((0.5, offset + 1));
    }
    if slot == 6 && data.get(offset) == Some(&0x41) {
        return ieee8(data, offset, 0xbf);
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
        return Some((f64::from_bits(0x3fef_ffff_ffff_ffff), offset + 1));
    }
    if data.get(offset) == Some(&0x28) {
        return ieee8(data, offset, 0x3f);
    }
    if data.get(offset) == Some(&0x2d) {
        return ieee8(data, offset, 0x40);
    }
    if data.get(offset) == Some(&0x0f) {
        return Some((1.0, offset + 1));
    }
    let head = *data.get(offset)?;
    if GENERIC_LANE_OPENERS.contains(&head) {
        return decode_in_lane(data, offset, cache);
    }
    if (0x19..=0x4a).contains(&head) {
        let mut view = View::over_retained(data);
        view.seek(offset)?;
        let value = crate::assembly::frame_scalar(view.u8()?, &mut view)?;
        return value.is_finite().then_some((value, view.read_len()));
    }
    if matches!(head, 0x5b..=0xa3) {
        return ieee7_dict(data, offset, 0x3f75 + u16::from(head));
    }
    if head == 0xb7 {
        return decode_positive_dict(data, offset);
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
        return ieee7_dict(data, offset, 0x3f75 + u16::from(head));
    }
    if matches!(head, 0x71 | 0x74 | 0x76 | 0x81 | 0x90 | 0x91 | 0xb7) {
        return decode_positive_dict(data, offset);
    }
    decode_in_lane(data, offset, cache)
}

/// Whether a byte opens a dedicated coordinate form in the named-local-system
/// lane rather than a generic compact scalar or cache reference.
pub(crate) fn is_named_local_system_coordinate_opener(byte: u8) -> bool {
    matches!(
        byte,
        0x0e | 0x28 | 0x2c | 0x41 | 0x45 | 0x4c..=0x4d | 0x50 | 0x54 | 0x5c..=0xdf
    )
}

/// Read a complete full-width section scalar image.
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
        return Some((View::f64_be_at(data, offset + 1)?, offset + 9));
    }
    decode_tabulated_cylinder_second_coordinate(data, offset, cache)
}

/// Decode a complete twelve-slot support frame using the local-system macro
/// language shared by feature definitions and curve-equation entities.
pub(crate) fn decode_explicit_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::Explicit)
}

/// Decode the feature-definition variant of the twelve-slot support frame.
pub(crate) fn decode_feature_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::Feature)
}

/// Decode the leading `f9 4 3` planar frame of a saved section conic.
///
/// Saved conic records may store additional fields after the frame, so the
/// consumed byte count is returned with the expanded frame.
pub(crate) fn decode_saved_conic_local_system_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(cadmpeg_ir::units::FiniteVector<12>, usize)> {
    (body.first() == Some(&0xf9)).then_some(())?;
    let (rows, cursor) = compact_int(body, 1);
    let (columns, mut cursor) = compact_int(body, cursor);
    (rows == 4 && columns == 3).then_some(())?;

    let mut values = [0.0; 12];
    for (slot, value) in values.iter_mut().enumerate().take(5) {
        let (decoded, next) = decode_named_local_system_coordinate(body, cursor, slot, cache)?;
        *value = decoded;
        cursor = next;
    }
    (body.get(cursor..cursor + 3) == Some(&[0x18, 0xe5, 0x0f])).then_some(())?;
    values[5..9].copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
    cursor += 3;
    for value in values.iter_mut().skip(9) {
        let (decoded, next) = decode_tabulated_cylinder_first_frame_coordinate(body, cursor, cache)
            .or_else(|| decode_in_row_lane(body, cursor, cache))?;
        *value = decoded;
        cursor = next;
    }
    Some((cadmpeg_ir::units::FiniteVector::new(values)?, cursor))
}

/// Decode a positional plane local system, including its terminal-zero macro.
pub(crate) fn decode_positional_plane_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::PositionalPlane)
}

/// Decode a positional cylinder local system whose origin uses the cylinder
/// first-coordinate lane.
pub(crate) fn decode_positional_cylinder_local_system_slots(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<FiniteVector<12>> {
    decode_local_system_slots(body, cache, LocalSystemVariant::PositionalCylinder)
}

/// Decode the twelve-slot local-system prefix in a positional torus body.
///
/// The returned byte count leaves the following radius suffix unconsumed.
pub(crate) fn decode_positional_torus_local_system_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    let prefix = decode_local_system_slot_prefix(body, cache, LocalSystemVariant::PositionalTorus)?;
    Some((finite_local_system_slots(prefix.values)?, prefix.cursor))
}

/// Expanded local-system slots and the cursor after the image that carried
/// them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct InlineLocalSystemFrame {
    /// Expanded twelve-slot local-system values.
    pub(crate) values: FiniteVector<12>,
    /// First byte after the local-system image.
    pub(crate) cursor: usize,
}

/// A local system in an inline non-plane surface row.
///
/// The two image forms take different follow-on parses, so they are separate
/// variants. A compact image states the three direction triples only, and its
/// origin slots stay zero until the separate origin operand at `cursor` is
/// decoded. An explicit image states all twelve slots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum InlineNonPlaneLocalSystemPrefix {
    /// Compact image. The origin operand follows at the frame cursor.
    Compact(InlineLocalSystemFrame),
    /// Explicit image. The frame is complete.
    Explicit(InlineLocalSystemFrame),
}

// resource-cap: MAX_INLINE_EXPLICIT_FRAME_CANDIDATES = 4
pub(crate) const MAX_INLINE_EXPLICIT_FRAME_CANDIDATES: usize = 16;
// resource-cap: MAX_INLINE_ORIGIN_CANDIDATES = 4
pub(crate) const MAX_INLINE_ORIGIN_CANDIDATES: usize = 8;

/// Decode the bounded local-system prefix used by inline non-plane rows.
///
/// This lane is separate from the older positional-cylinder grammars. Compact
/// images name only an axis coordinate; explicit frames use the three
/// component lanes and the four-slot `18 e5 0f` fill.
pub(crate) fn decode_inline_non_plane_local_system_prefix(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
) -> Result<impl Iterator<Item = InlineNonPlaneLocalSystemPrefix>, CodecError> {
    let compact = decode_inline_compact_image(body)
        .and_then(|(axes, reference_sign, axis_sign, cursor)| {
            let values = FiniteVector::new(compact_inline_frame(axes, reference_sign, axis_sign))?;
            Some(InlineNonPlaneLocalSystemPrefix::Compact(
                InlineLocalSystemFrame { values, cursor },
            ))
        })
        .or_else(|| {
            let (values, cursor) = decode_compact_rotation_frame_prefix(body)?;
            Some(InlineNonPlaneLocalSystemPrefix::Compact(
                InlineLocalSystemFrame { values, cursor },
            ))
        });

    let mut explicit = [None; MAX_INLINE_EXPLICIT_FRAME_CANDIDATES];
    let mut count = 0;
    let mut values = [0.0; 12];
    walk_inline_explicit_local_system(
        ctx,
        body,
        cache,
        (0, 0),
        &mut values,
        &mut explicit,
        &mut count,
    )?;
    Ok(compact
        .into_iter()
        .chain(explicit.into_iter().flatten().map(|(values, cursor)| {
            InlineNonPlaneLocalSystemPrefix::Explicit(InlineLocalSystemFrame { values, cursor })
        })))
}

/// Decode the three origin slots that follow a compact inline local-system
/// image. `carried` is the image's final direction slot, the value an opening
/// repeat token copies.
pub(crate) fn decode_inline_non_plane_origin_prefix(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cursor: usize,
    carried: f64,
    cache: &ScalarCache,
) -> Result<impl Iterator<Item = ([f64; 3], usize)>, CodecError> {
    let mut values = [0.0; 3];
    let mut results = [None; MAX_INLINE_ORIGIN_CANDIDATES];
    let mut count = 0;
    walk_inline_origin(
        ctx,
        body,
        cache,
        (0, cursor, carried),
        &mut values,
        &mut results,
        &mut count,
    )?;
    Ok(results.into_iter().flatten())
}

/// Decode one inline family suffix scalar. The suffix has its own compact
/// unit and half-unit tokens; `0x0f` is one here, not the row-lane zero token.
pub(crate) fn decode_inline_surface_suffix_scalar(
    body: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match body.get(offset)? {
        0x0e => Some((0.5, offset + 1)),
        0x0f => Some((1.0, offset + 1)),
        0x18 => Some((0.0, offset + 1)),
        _ => decode_positive_dict(body, offset)
            .or_else(|| decode_in_surface_row_lane(body, offset, cache)),
    }
}

/// Decode one type-26 `radius1` or `radius2` slot of an inline family suffix.
///
/// The slot extends the suffix lane with `0d` for one quarter and the
/// eight-byte `2d <tail7>` form, which reconstructs `40 <tail7>`.
pub(crate) fn decode_type26_radius_slot(
    body: &[u8],
    offset: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    match body.get(offset)? {
        0x0d => Some((0.25, offset + 1)),
        0x2d => ieee8(body, offset, 0x40),
        _ => decode_inline_surface_suffix_scalar(body, offset, cache),
    }
}

/// The ordered axis pair a compact inline local-system image states: the frame
/// axis and the reference coordinate.
///
/// The two axes are always distinct, so the six variants are the complete
/// domain of the pair and the distinctness carries no run-time check. Each
/// variant names the frame axis first.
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
    /// The frame axis.
    const fn axis(self) -> Axis {
        match self {
            Self::XY | Self::XZ => Axis::X,
            Self::YX | Self::YZ => Axis::Y,
            Self::ZX | Self::ZY => Axis::Z,
        }
    }

    /// The reference coordinate.
    const fn reference(self) -> Axis {
        match self {
            Self::YX | Self::ZX => Axis::X,
            Self::XY | Self::ZY => Axis::Y,
            Self::XZ | Self::YZ => Axis::Z,
        }
    }
}

fn decode_inline_compact_image(body: &[u8]) -> Option<(CompactFrameAxes, f64, f64, usize)> {
    const X_POSITIVE_Y_IMAGE: &[u8] = &[0x18, 0x0f, 0x18, 0xe5, 0x0f, 0xe4, 0x18, 0xe4];
    let sign = |byte| match byte {
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        _ => None,
    };
    if body.len() >= 7 {
        if body[1] == 0x18 && body[2] == 0xe5 && body[4] == 0x18 && body[5] == 0xe5 {
            let reference_sign = sign(body[0])?;
            sign(body[3])?;
            let axis_sign = sign(body[6])?;
            return Some((CompactFrameAxes::ZX, reference_sign, axis_sign, 7));
        }
        if body[0] == 0x18 && body[2] == 0x18 && body[4] == 0x18 && body[5] == 0xe6 {
            sign(body[1])?;
            let reference_sign = sign(body[3])?;
            let axis_sign = sign(body[6])?;
            return Some((CompactFrameAxes::ZY, reference_sign, axis_sign, 7));
        }
        if body[1] == 0x18 && body[2] == 0xe6 && body[4] == 0x18 && body[6] == 0x18 {
            let reference_sign = sign(body[0])?;
            let axis_sign = sign(body[3])?;
            sign(body[5])?;
            return Some((CompactFrameAxes::YX, reference_sign, axis_sign, 7));
        }
    }

    if let [0x18, first, 0x18, 0xe5, axis, reference, 0x18, 0xe4, ..] = body {
        if let (Some(first), Some(axis_sign), Some(reference_sign)) =
            (sign(*first), sign(*axis), sign(*reference))
        {
            return (axis_sign == first * reference_sign).then_some((
                CompactFrameAxes::YZ,
                reference_sign,
                axis_sign,
                8,
            ));
        }
    }
    if let [0x18, 0xe4, axis, 0x18, 0x0f, 0x18, reference, 0x18, 0xe4, ..] = body {
        let axis_sign = sign(*axis)?;
        let reference_sign = sign(*reference)?;
        return (axis_sign == -reference_sign).then_some((
            CompactFrameAxes::XZ,
            reference_sign,
            axis_sign,
            9,
        ));
    }
    body.starts_with(X_POSITIVE_Y_IMAGE).then_some((
        CompactFrameAxes::XY,
        1.0,
        1.0,
        X_POSITIVE_Y_IMAGE.len(),
    ))
}

/// Expand a compact image to the twelve local-system slots.
///
/// The reference direction takes the reference coordinate, the frame axis
/// takes the axis coordinate, and the second direction is their cross product,
/// which is a unit vector because the two axes are distinct model axes.
fn compact_inline_frame(axes: CompactFrameAxes, reference_sign: f64, axis_sign: f64) -> [f64; 12] {
    let axis = axes.axis().index();
    let reference = axes.reference().index();
    let mut axis_direction = [0.0; 3];
    axis_direction[axis] = axis_sign;
    let mut reference_direction = [0.0; 3];
    reference_direction[reference] = reference_sign;
    let mut values = [0.0; 12];
    values[..3].copy_from_slice(&reference_direction);
    values[3..6].copy_from_slice(&[
        axis_direction[1] * reference_direction[2] - axis_direction[2] * reference_direction[1],
        axis_direction[2] * reference_direction[0] - axis_direction[0] * reference_direction[2],
        axis_direction[0] * reference_direction[1] - axis_direction[1] * reference_direction[0],
    ]);
    values[6 + axis] = axis_sign;
    values
}

fn walk_inline_explicit_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    position: (usize, usize),
    values: &mut [f64; 12],
    results: &mut [Option<(FiniteVector<12>, usize)>; 16],
    count: &mut usize,
) -> Result<(), CodecError> {
    let (slot, cursor) = position;

    let _depth = ctx.enter_nested("creo inline explicit frame depth")?;
    if *count >= results.len() {
        return Ok(());
    }
    if slot == 12 {
        if let Some(values) = finite_local_system_slots(*values) {
            results[*count] = Some((values, cursor));
            *count += 1;
        }
        return Ok(());
    }

    if slot == 5 && body.get(cursor..cursor + 3) == Some(&[0x18, 0xe5, 0x0f]) {
        values[slot..slot + 4].copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
        walk_inline_explicit_local_system(
            ctx,
            body,
            cache,
            (slot + 4, cursor + 3),
            values,
            results,
            count,
        )?;
    }
    if slot == 5 && body.get(cursor..cursor + 3) == Some(&[0x18, 0xe5, 0x10]) {
        values[slot..slot + 4].copy_from_slice(&[0.0, 0.0, 0.0, -1.0]);
        walk_inline_explicit_local_system(
            ctx,
            body,
            cache,
            (slot + 4, cursor + 3),
            values,
            results,
            count,
        )?;
    }
    if slot <= 9 && body.get(cursor..cursor + 2) == Some(&[0x18, 0xe5]) {
        values[slot..slot + 3].copy_from_slice(&[0.0, 1.0, 0.0]);
        walk_inline_explicit_local_system(
            ctx,
            body,
            cache,
            (slot + 3, cursor + 2),
            values,
            results,
            count,
        )?;
    }

    for (value, next) in decode_inline_local_system_coordinates(body, cursor, slot, cache) {
        values[slot] = value;
        walk_inline_explicit_local_system(
            ctx,
            body,
            cache,
            (slot + 1, next),
            values,
            results,
            count,
        )?;
    }
    Ok(())
}

fn walk_inline_origin(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    position: (usize, usize, f64),
    values: &mut [f64; 3],
    results: &mut [Option<([f64; 3], usize)>; 8],
    count: &mut usize,
) -> Result<(), CodecError> {
    let (slot, cursor, previous) = position;

    let _depth = ctx.enter_nested("creo inline origin depth")?;
    if *count >= results.len() {
        return Ok(());
    }
    if slot == 3 {
        results[*count] = Some((*values, cursor));
        *count += 1;
        return Ok(());
    }
    if let Some(token @ 0xe4..=0xe6) = body.get(cursor).copied() {
        let next_slot = slot + usize::from(token - 0xe3);
        if let Some(repeated) = values.get_mut(slot..next_slot) {
            repeated.fill(previous);
            walk_inline_origin(
                ctx,
                body,
                cache,
                (next_slot, cursor + 1, previous),
                values,
                results,
                count,
            )?;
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
        .then(|| decode_inline_local_system_coordinates(body, cursor, slot + 9, cache))
        .into_iter()
        .flatten();
    for (value, next) in signed.into_iter().chain(lanes) {
        values[slot] = value;
        walk_inline_origin(
            ctx,
            body,
            cache,
            (slot + 1, next, value),
            values,
            results,
            count,
        )?;
    }
    Ok(())
}

/// The three-byte `1b X Y` or `34 X Y` scalar of a compact inline origin.
fn three_byte_tiny_scalar(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let high = match view.u8()? {
        0x1b => 0x3c,
        0x34 => 0xbc,
        _ => return None,
    };
    let value = be_f64([high, view.u8()?, view.u8()?, 0, 0, 0, 0, 0]);
    Some((value, view.read_len()))
}

fn decode_inline_local_system_coordinates(
    body: &[u8],
    cursor: usize,
    slot: usize,
    cache: &ScalarCache,
) -> impl Iterator<Item = (f64, usize)> {
    // Four special forms and three scalar lanes are the complete candidate set.
    let mut candidates = [None; 7];
    let mut count = 0;
    // The inline local-system lane assigns the signed IEEE form to `0x28`.
    // The same byte is positive in the generic directrix lanes, so this
    // interpretation must be selected before those lane decoders run.
    if body.get(cursor) == Some(&0x28) {
        if let Some((value, next)) = ieee8(body, cursor, 0xbf) {
            candidates[count] = Some((value, next));
            count += 1;
        }
    }
    // Named local-system records use the reflected sign for this third-frame
    // coordinate. Keep the same slot-specific rule for positional frames.
    if slot == 6 && body.get(cursor) == Some(&0x41) {
        if let Some((value, next)) = ieee8(body, cursor, 0xbf) {
            candidates[count] = Some((value, next));
            count += 1;
        }
    }
    if matches!(body.get(cursor), Some(0x0f | 0x10 | 0xe6)) {
        candidates[count] = Some((0.0, cursor + 1));
        count += 1;
    }
    if body.get(cursor) == Some(&0x18) {
        candidates[count] = Some((0.0, cursor + 1));
        count += 1;
    }
    // Keep the candidate set within the slot's coordinate lane. A prefix can
    // still be ambiguous with the generic positional row lane (for example,
    // `0x46` is signed in the first-coordinate lane and positive in the row
    // lane), but accepting both tabulated coordinate lanes turns one scalar
    // into an unrelated second frame interpretation.
    let decoded = match slot % 3 {
        0 => decode_tabulated_cylinder_first_coordinate(body, cursor, cache),
        1 => decode_tabulated_cylinder_second_coordinate(body, cursor, cache),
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
            candidates[count] = Some(candidate);
            count += 1;
        }
    }
    candidates.into_iter().flatten()
}

/// Storage layout of a complete positional plane support frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaneSupportFrameLayout {
    CompactRotation,
    /// The decoder expanded a compact or specialized form into support triples.
    SupportTriples,
    /// The generic form stores the parameter direction, zero rank, and plane
    /// normal as three consecutive triples.
    DirectNormalTriples,
    /// The generic form stores a 3x3 frame in row-major bytes, so its columns
    /// are the frame directions.
    MatrixColumns,
    RotationColumns,
}

const EPS_PLANE_LAYOUT_NONZERO: f64 = 1.0e-6;
const EPS_PLANE_LAYOUT_RELATIVE: f64 = 1.0e-9;

fn valid_equal_scale_orthogonal_directions(first: [f64; 3], second: [f64; 3]) -> bool {
    let first_magnitude = first.iter().map(|value| value * value).sum::<f64>().sqrt();
    let second_magnitude = second.iter().map(|value| value * value).sum::<f64>().sqrt();
    let scale = first_magnitude.max(second_magnitude).max(1.0);
    first_magnitude.is_finite()
        && second_magnitude.is_finite()
        && first_magnitude > EPS_PLANE_LAYOUT_NONZERO
        && second_magnitude > EPS_PLANE_LAYOUT_NONZERO
        && (first_magnitude - second_magnitude).abs() <= EPS_PLANE_LAYOUT_RELATIVE * scale
        && first
            .into_iter()
            .zip(second)
            .map(|(first, second)| first * second)
            .sum::<f64>()
            .abs()
            <= EPS_PLANE_LAYOUT_RELATIVE * first_magnitude * second_magnitude
}

fn plane_support_layout(values: &[f64; 12], saw_zero_slot_prefix: bool) -> PlaneSupportFrameLayout {
    let direct_zero_rank = values[3..6].iter().all(|value| *value == 0.0);
    let direct_frame = direct_zero_rank
        && valid_equal_scale_orthogonal_directions(
            [values[0], values[1], values[2]],
            [values[6], values[7], values[8]],
        );
    if direct_frame {
        return PlaneSupportFrameLayout::DirectNormalTriples;
    }

    let matrix_zero_rank = [values[1], values[4], values[7]]
        .into_iter()
        .all(|value| value == 0.0);
    let matrix_frame = matrix_zero_rank
        && valid_equal_scale_orthogonal_directions(
            [values[0], values[3], values[6]],
            [values[2], values[5], values[8]],
        );
    if saw_zero_slot_prefix && matrix_frame {
        PlaneSupportFrameLayout::MatrixColumns
    } else {
        PlaneSupportFrameLayout::SupportTriples
    }
}

/// Loss note when plane-support lane search stops at `cap`.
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

/// Decode a positional plane support frame and retain its storage layout.
pub(crate) fn decode_plane_support_local_system(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    cache: &ScalarCache,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<(FiniteVector<12>, PlaneSupportFrameLayout)>, CodecError> {
    if let Some(frame) = decode_support_frame_productions(ctx, body, cache, losses)? {
        return Ok(Some(frame));
    }
    // A complete angular-stream rotation is read here only when no support-frame
    // production admits the body. Where a production does admit it, the plane
    // row's own envelope arbitrates (`surface::plane_local_systems_for_rows`);
    // the caller attributes an incomplete rotation.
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
    if let Some((values, cursor)) = decode_compact_y_plane_support(body, cache)
        .or_else(|| decode_diagonal_z_plane_support(body, cache))
    {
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
        let Some((origin, end)) = decode_plane_support_origin(
            body,
            cursor,
            cache,
            PlaneOriginLane::Rotation(directions[8]),
        ) else {
            return Ok(None);
        };
        let mut values = [0.0; 12];
        values[..9].copy_from_slice(&directions);
        values[9..].copy_from_slice(&origin);
        if end != body.len() || rotation_plane_axes(&values).is_none() {
            return Ok(None);
        }
        return Ok(finite_local_system_slots(values)
            .map(|slots| (slots, PlaneSupportFrameLayout::RotationColumns)));
    }
    // An orthogonal-rank image whose rank triple is the signed unit row of a
    // complete angular-stream rotation is that rotation.
    if decode_prefixed_orthogonal_plane_support(body, cache)
        .or_else(|| decode_trailing_rank_orthogonal_plane_support(body, cache))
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
        if axis_unit_matrix_prefix(body, &frame)
            && orthogonal_plane_columns(&frame.values).is_some()
        {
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
    // Compact image bodies have a distinct token grammar.  Their numeric
    // values can accidentally form another orthogonal frame when replayed as
    // coordinate-lane scalars, but that is not an alternate interpretation of
    // the stored body.  Lane arbitration applies only to the raw generic
    // support-frame form; the compact forms remain governed by their primary
    // grammar above.
    if matches!(body.first(), Some(0x0e | 0x0f | 0x10 | 0x18)) {
        if cursor != body.len() {
            return Ok(None);
        }
        return Ok(Some((
            match finite_local_system_slots(values) {
                Some(value) => value,
                None => return Ok(None),
            },
            layout,
        )));
    }
    let (variants, capped) = decode_plane_support_lane_variants(ctx, body, cache)?;
    if let Some(cap) = capped {
        let loss = plane_support_variants_capped_loss(cap);
        if !losses.contains(&loss) {
            losses.push(loss);
        }
        return Ok(None);
    }
    let mut variants = variants.into_iter();
    Ok(match (variants.next(), variants.next()) {
        (Some(variant), None) => Some(variant),
        (None, None) => {
            if cursor != body.len() {
                return Ok(None);
            }
            Some((
                match finite_local_system_slots(values) {
                    Some(value) => value,
                    None => return Ok(None),
                },
                layout,
            ))
        }
        _ => None,
    })
}

// resource-cap: MAX_PLANE_SUPPORT_LANE_VARIANTS = 4
const MAX_PLANE_SUPPORT_LANE_VARIANTS: usize = 64;

/// Search steps one plane-support lane search may take. A stored slot can
/// branch up to four ways, so the walk is exponential in the number of
/// ambiguous slots, and the frames it keeps depend on every value taken on
/// the way, so steps from the same body position cannot share results.
// resource-cap: MAX_PLANE_SUPPORT_LANE_VISITS = 4
const MAX_PLANE_SUPPORT_LANE_VISITS: usize = 4096;

/// The bound that stopped a plane-support lane search early.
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
    search.visits += 1;
    true
}

fn plane_support_values_have_valid_frame(
    values: &[f64; 12],
    layout: PlaneSupportFrameLayout,
) -> bool {
    if matches!(layout, PlaneSupportFrameLayout::MatrixColumns) {
        let first = [values[0], values[3], values[6]];
        let second = [values[2], values[5], values[8]];
        return valid_equal_scale_orthogonal_directions(first, second);
    }
    let supports = [
        [values[0], values[1], values[2]],
        [values[3], values[4], values[5]],
        [values[6], values[7], values[8]],
    ];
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
                results[progress.variants] = Some((frame, layout));
                progress.variants += 1;
            }
            return Ok(());
        }

        if body.get(cursor..cursor + 2) == Some(&[0x18, 0xe5]) && slot + 3 <= 12 {
            values[slot..slot + 3].copy_from_slice(&[0.0, 1.0, 0.0]);
            walk(
                ctx,
                body,
                cache,
                values,
                (slot + 3, cursor + 2, saw_zero_slot_prefix),
                results,
                progress,
            )?;
        }
        if body.get(cursor) == Some(&0x18)
            && body
                .get(cursor + 1)
                .is_some_and(|byte| matches!(byte, 0x10 | 0xe4 | 0xe6))
        {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (slot + 1, cursor + 1, true),
                results,
                progress,
            )?;
        }
        if body.get(cursor) == Some(&0x18)
            && slot < 11
            && plane_support_coordinate_variants(body, cursor + 1, slot + 1, cache)
                .iter()
                .any(Option::is_some)
        {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (slot + 1, cursor + 1, true),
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
                (slot + 1, cursor + 1, saw_zero_slot_prefix),
                results,
                progress,
            )?;
        }
        if body.get(cursor) == Some(&0x18) && cursor + 1 == body.len() {
            values[slot] = 0.0;
            walk(
                ctx,
                body,
                cache,
                values,
                (slot + 1, cursor + 1, true),
                results,
                progress,
            )?;
        }

        let candidates = if slot < 9 {
            plane_support_coordinate_variants(body, cursor, slot, cache)
        } else if body.get(cursor) == Some(&0x0e) {
            [Some((0.5, cursor + 1)), None]
        } else if matches!(body.get(cursor), Some(0x0f | 0x10 | 0x18 | 0xe6)) {
            [Some((0.0, cursor + 1)), None]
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
                (slot + 1, next, saw_zero_slot_prefix),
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

/// Decode a positional plane support frame whose origin uses the named
/// local-system sign for compact one-half coordinates.
#[cfg(test)]
fn decode_plane_support_local_system_slots(body: &[u8], cache: &ScalarCache) -> Option<[f64; 12]> {
    crate::decode::with_service_context(|ctx| {
        decode_plane_support_local_system(ctx, body, cache, &mut Vec::new())
    })
    .expect("decode the plane support local system")
    .map(|(values, _)| values.get())
}

#[derive(Clone, Copy)]
enum LocalSystemVariant {
    Explicit,
    Feature,
    PositionalPlane,
    PositionalCylinder,
    PositionalTorus,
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
        if let token @ 0xe4..=0xe6 = token {
            let repeat = usize::from(token - 0xe3);
            let value = previous?;
            let end = count.checked_add(repeat)?;
            values.get_mut(count..end)?.fill(value);
            count = end;
            cursor += 1;
            continue;
        }
        let (value, next) = if token == 0x18
            && (cursor + 1 == body.len()
                || body.get(cursor + 1).is_some_and(|byte| {
                    matches!(byte, 0x0e | 0x0f | 0x10 | 0x18 | 0x41 | 0xe4..=0xe7)
                })
                || decode_tabulated_cylinder_first_coordinate(body, cursor + 1, cache).is_some()
                || surface_row_tiny_literal(body, cursor + 1).is_some())
        {
            saw_zero_slot_prefix = true;
            (0.0, cursor + 1)
        } else if token == 0x0e {
            (0.5, cursor + 1)
        } else if token == 0x0f {
            (1.0, cursor + 1)
        } else if token == 0x10 {
            (-1.0, cursor + 1)
        } else if token == 0x41 {
            ieee8(body, cursor, 0xbf)?
        } else {
            decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
                .or_else(|| surface_row_tiny_literal(body, cursor))?
        };
        (value.is_finite() && next > cursor && next <= body.len()).then_some(())?;
        values[count] = value;
        previous = Some(value);
        count += 1;
        cursor = next;
    }
    (count == values.len()).then_some(LocalSystemSlotPrefix {
        values,
        cursor,
        saw_zero_slot_prefix,
    })
}

fn decode_local_system_slot_prefix(
    body: &[u8],
    cache: &ScalarCache,
    variant: LocalSystemVariant,
) -> Option<LocalSystemSlotPrefix> {
    if matches!(variant, LocalSystemVariant::PositionalTorus) {
        return decode_positional_torus_local_system_slots(body, cache);
    }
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
    if body == [0x18, 0xe4, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x18, 0xe6] {
        return Some(LocalSystemSlotPrefix {
            values: [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            cursor: body.len(),
            saw_zero_slot_prefix: false,
        });
    }
    let mut values = [0.0; 12];
    let mut count = 0;
    let mut cursor = 0;
    let mut saw_zero_slot_prefix = false;
    while cursor < body.len() && count < values.len() {
        if body.get(cursor..cursor + 2) == Some(&[0x18, 0xe5]) {
            if matches!(variant, LocalSystemVariant::Feature) && count == 4 {
                values
                    .get_mut(count..count + 5)?
                    .copy_from_slice(&[0.0, 0.0, 1.0, 0.0, 0.0]);
                count += 5;
            } else {
                values
                    .get_mut(count..count + 3)?
                    .copy_from_slice(&[0.0, 1.0, 0.0]);
                count += 3;
            }
            cursor += 2;
            continue;
        }
        if body.get(cursor) == Some(&0x18)
            && body
                .get(cursor + 1)
                .is_some_and(|byte| matches!(byte, 0x10 | 0xe4 | 0xe6))
        {
            saw_zero_slot_prefix = true;
            values[count] = 0.0;
            count += 1;
            cursor += 1;
            continue;
        }
        if matches!(variant, LocalSystemVariant::PlaneSupport)
            && body.get(cursor) == Some(&0x18)
            && count < 11
            && (decode_plane_support_coordinate(body, cursor + 1, count + 1, cache).is_some()
                || surface_row_tiny_literal(body, cursor + 1).is_some())
        {
            saw_zero_slot_prefix = true;
            values[count] = 0.0;
            count += 1;
            cursor += 1;
            continue;
        }
        if matches!(variant, LocalSystemVariant::PositionalCylinder)
            && body.get(cursor) == Some(&0x18)
            && count < 11
            && decode_positional_cylinder_support_coordinate(body, cursor + 1, count + 1, cache)
                .is_some()
        {
            saw_zero_slot_prefix = true;
            values[count] = 0.0;
            count += 1;
            cursor += 1;
            continue;
        }
        if matches!(variant, LocalSystemVariant::PositionalTorus)
            && body.get(cursor) == Some(&0x18)
            && count < 11
            && (decode_tabulated_cylinder_first_coordinate(body, cursor + 1, cache).is_some()
                || surface_row_tiny_literal(body, cursor + 1).is_some())
        {
            saw_zero_slot_prefix = true;
            values[count] = 0.0;
            count += 1;
            cursor += 1;
            continue;
        }
        if body.get(cursor) == Some(&0x10) {
            values[count] = 0.0;
            count += 1;
            cursor += 1;
            continue;
        }
        if !matches!(variant, LocalSystemVariant::Explicit)
            && body.get(cursor) == Some(&0x18)
            && cursor + 1 == body.len()
        {
            saw_zero_slot_prefix = true;
            values[count] = 0.0;
            count += 1;
            cursor += 1;
            continue;
        }
        let row = decode_in_row_lane(body, cursor, cache);
        let (value, next) = match (variant, count) {
            (LocalSystemVariant::PlaneSupport, 9..=11)
                if matches!(body.get(cursor), Some(0x00..=0x02)) =>
            {
                let head = *body.get(cursor)?;
                let selector = *body.get(cursor + 1)?;
                let base = match selector {
                    0x0c => 0.1_f64,
                    0x0e => 0.5,
                    0x0f => 1.0,
                    0x10 => -1.0,
                    _ => return None,
                };
                let width = usize::from(head) + 1;
                let tail = body.get(cursor + 2..cursor + 2 + width)?;
                let mut raw = base.to_be_bytes();
                raw.get_mut(8 - width..)?.copy_from_slice(tail);
                (
                    cadmpeg_core::decode::View::f64_be_at(&raw, 0)?,
                    cursor + 2 + width,
                )
            }
            (LocalSystemVariant::PlaneSupport, 0..=8) => {
                decode_plane_support_coordinate(body, cursor, count, cache)
                    .or_else(|| surface_row_tiny_literal(body, cursor))?
            }
            (LocalSystemVariant::PlaneSupport, 9..=11) if body.get(cursor) == Some(&0x0e) => {
                (0.5, cursor + 1)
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
            (LocalSystemVariant::PositionalTorus, _) if body.get(cursor) == Some(&0x41) => {
                ieee8(body, cursor, 0xbf)?
            }
            (LocalSystemVariant::PositionalTorus, 0..=11) => {
                decode_tabulated_cylinder_first_coordinate(body, cursor, cache)
                    .or(row)
                    .or_else(|| surface_row_tiny_literal(body, cursor))?
            }
            _ => row?,
        };
        values[count] = value;
        count += 1;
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
    if body == [0x18, 0xe4, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x18, 0xe6] {
        return Some((
            [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            body.len(),
        ));
    }
    if let Some(frame) = decode_inline_plane_support_image(body, cache) {
        return Some(frame);
    }
    if let Some(frame) = decode_compact_x_plane_support(body, cache) {
        return Some(frame);
    }
    if let Some(frame) = decode_compact_axis_plane_support(body, cache) {
        return Some(frame);
    }
    if let Some(frame) = decode_prefixed_orthogonal_plane_support(body, cache) {
        return Some(frame);
    }
    if let Some(frame) = decode_trailing_rank_orthogonal_plane_support(body, cache) {
        return Some(frame);
    }
    if let Some(frame) = decode_reflected_component_plane_support(body, cache) {
        return Some(frame);
    }
    if let Some(frame) = decode_trailing_rank_reflected_plane_support(body, cache) {
        return Some(frame);
    }
    None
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

fn support_slots_to_local_system(slots: FiniteVector<12>) -> Option<FiniteVector<12>> {
    let slots = slots.get();
    let u = [slots[0], slots[1], slots[2]];
    let v = [slots[6], slots[7], slots[8]];
    let n = <[f64; 3]>::from(
        cadmpeg_ir::math::Vector3::from(u).cross(cadmpeg_ir::math::Vector3::from(v)),
    );
    FiniteVector::new([
        u[0], v[0], n[0], u[1], v[1], n[1], u[2], v[2], n[2], slots[9], slots[10], slots[11],
    ])
}

pub(crate) fn axis_unit_matrix_slots(body: &[u8], cache: &ScalarCache) -> Option<FiniteVector<12>> {
    let slots = match decode_compact_plane_rotation(body, cache) {
        Some(Ok(values)) => values,
        _ => decode_compact_plane_rotation(body.strip_suffix(&[0xe1])?, cache)?.ok()?,
    };
    support_slots_to_local_system(slots)
}

/// Expand a leading compact unit-axis frame and origin into a column-major
/// twelve-slot local system, returning the byte count consumed.
pub(crate) fn axis_unit_matrix_slots_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<(FiniteVector<12>, usize)> {
    let (slots, end) = decode_compact_plane_rotation_impl(body, cache, false)?.ok()?;
    Some((support_slots_to_local_system(slots)?, end))
}

fn orthogonal_plane_columns(values: &[f64; 12]) -> Option<[[f64; 3]; 3]> {
    let u = [values[0], values[3], values[6]];
    let v = [values[1], values[4], values[7]];
    let n = [values[2], values[5], values[8]];
    values.iter().all(|value| value.is_finite()).then_some(())?;
    for direction in [u, v, n] {
        ((crate::vecmath::dot(direction, direction) - 1.0).abs() <= EPS_SUPPORT_FRAME_AGREEMENT)
            .then_some(())?;
    }
    for (first, second) in [(u, v), (u, n), (v, n)] {
        (crate::vecmath::dot(first, second).abs() <= EPS_SUPPORT_FRAME_AGREEMENT).then_some(())?;
    }
    Some([u, v, n])
}

pub(crate) fn rotation_plane_axes(values: &[f64; 12]) -> Option<([f64; 3], [f64; 3])> {
    let [u, v, n] = orthogonal_plane_columns(values)?;
    ((crate::vecmath::dot(
        <[f64; 3]>::from(
            cadmpeg_ir::math::Vector3::from(u).cross(cadmpeg_ir::math::Vector3::from(v)),
        ),
        n,
    ) - 1.0)
        .abs()
        <= EPS_SUPPORT_FRAME_AGREEMENT)
        .then_some(())?;
    Some((crate::vecmath::normalize(u)?, crate::vecmath::normalize(n)?))
}

fn rotation_plane_prefix(body: &[u8], cache: &ScalarCache) -> Option<([f64; 9], usize)> {
    let explicit_direction = |offset| matches!(body.get(offset), Some(0x41 | 0x45 | 0x71 | 0xb9));
    explicit_direction(0).then_some(())?;
    let (a, cursor) = decode_plane_support_coordinate(body, 0, 0, cache)?;
    (body.get(cursor) == Some(&0x18)).then_some(())?;
    explicit_direction(cursor + 1).then_some(())?;
    let (b, cursor) = decode_plane_support_coordinate(body, cursor + 1, 2, cache)?;
    let middle = match body.get(cursor..cursor + 3)? {
        [0x18, 0x0f, 0x18] => 1.0,
        [0x18, 0x10, 0x18] => -1.0,
        _ => return None,
    };
    explicit_direction(cursor + 3).then_some(())?;
    let (c, cursor) = decode_plane_support_coordinate(body, cursor + 3, 6, cache)?;
    (body.get(cursor) == Some(&0x18)).then_some(())?;
    explicit_direction(cursor + 1).then_some(())?;
    let (d, cursor) = decode_plane_support_coordinate(body, cursor + 1, 8, cache)?;
    [a, b, c, d]
        .into_iter()
        .all(|value| value != 0.0)
        .then_some(())?;
    let directions = [a, 0.0, b, 0.0, middle, 0.0, c, 0.0, d];
    let mut values = [0.0; 12];
    values[..9].copy_from_slice(&directions);
    orthogonal_plane_columns(&values)?;
    Some((directions, cursor))
}

fn decode_diagonal_z_plane_support(body: &[u8], cache: &ScalarCache) -> Option<([f64; 12], usize)> {
    let sign = |token: u8| match token {
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        _ => None,
    };
    let [a, 0x18, 0xe5, b, 0x18, 0xe5, c] = *body.get(..7)? else {
        return None;
    };
    let parameter_sign = sign(a)?;
    let middle_sign = sign(b)?;
    let normal_sign = sign(c)?;
    (middle_sign == parameter_sign * normal_sign).then_some(())?;
    let (origin, cursor) =
        decode_plane_support_origin(body, 7, cache, PlaneOriginLane::Compact(normal_sign))?;
    Some((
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
            origin[0],
            origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_inline_plane_support_image(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let [0x18, 0xe4, a, 0x18, 0x0f, 0x18, c, 0x18, 0xe4] = *body.get(..9)? else {
        return None;
    };
    let parameter_sign = match (a, c) {
        (0x0f, 0x10) => -1.0,
        (0x10, 0x0f) => 1.0,
        _ => return None,
    };
    let prefix_end = 9;
    let (origin, cursor) =
        decode_plane_support_origin(body, prefix_end, cache, PlaneOriginLane::Compact(0.0))?;
    Some((
        [
            0.0,
            0.0,
            parameter_sign,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            origin[0],
            origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_reflected_xy_cylinder_local_system(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let (first_x, cursor) = decode_positional_cylinder_support_coordinate(body, 0, 0, cache)?;
    let (first_y, cursor) = decode_positional_cylinder_support_coordinate(body, cursor, 1, cache)?;
    (body.get(cursor) == Some(&0x18)).then_some(())?;
    let (stored_first_y, cursor) =
        decode_positional_cylinder_support_coordinate(body, cursor + 1, 3, cache)?;
    let (stored_first_x, cursor) =
        decode_positional_cylinder_support_coordinate(body, cursor, 4, cache)?;
    (body.get(cursor..cursor + 3) == Some(&[0x18, 0xe5, 0x0f])).then_some(())?;
    let mut cursor = cursor + 3;

    [first_x, first_y, stored_first_y, stored_first_x]
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    let scale = first_x.abs().max(first_y.abs()).max(1.0);
    ((first_x.mul_add(first_x, first_y * first_y) - 1.0).abs()
        <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;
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

fn decode_compact_y_plane_support(body: &[u8], cache: &ScalarCache) -> Option<([f64; 12], usize)> {
    let [a, 0x18, 0xe6, b, 0x18, c, 0x18] = *body.get(..7)? else {
        return None;
    };
    let sign = |token| match token {
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        _ => None,
    };
    let parameter = sign(a)?;
    let normal = sign(b)?;
    (normal == -parameter * sign(c)?).then_some(())?;
    let (origin, cursor) =
        decode_plane_support_origin(body, 7, cache, PlaneOriginLane::Compact(0.0))?;
    Some((
        [
            parameter, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, normal, 0.0, origin[0], origin[1], origin[2],
        ],
        cursor,
    ))
}

fn decode_compact_x_plane_support(body: &[u8], cache: &ScalarCache) -> Option<([f64; 12], usize)> {
    let [0x18, 0xe4, a, b, 0x18, 0xe5, c, 0x18] = *body.get(..8)? else {
        return None;
    };
    let (first_y, second_z) = match (a, b, c) {
        (0x0f, 0xe4, 0x0f) => (1.0, 1.0),
        (0x10, 0xe4, 0x0f) => (-1.0, 1.0),
        (0x10, 0x0f, 0x10) => (1.0, -1.0),
        (0x0f, 0x10, 0x10) => (-1.0, -1.0),
        _ => return None,
    };
    let (origin, cursor) =
        decode_plane_support_origin(body, 8, cache, PlaneOriginLane::Compact(0.0))?;
    Some((
        [
            0.0, first_y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, second_z, origin[0], origin[1], origin[2],
        ],
        cursor,
    ))
}

fn decode_compact_axis_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let prefix = [0x18, 0x0f, 0x18, 0xe5, 0x0f, 0xe4, 0x18, 0xe4];
    body.starts_with(&prefix).then_some(())?;
    let (origin, cursor) =
        decode_plane_support_origin(body, prefix.len(), cache, PlaneOriginLane::Support)?;
    Some((
        [
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, origin[0], origin[1], origin[2],
        ],
        cursor,
    ))
}

fn decode_prefixed_orthogonal_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    for slot in 0..3 {
        let (value, next) = decode_zero_or_plane_support_coordinate(body, cursor, slot, cache)?;
        (value == 0.0).then_some(())?;
        cursor = next;
    }
    let (first_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 3, cache)?;
    cursor = next;
    let (first_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 4, cache)?;
    (first_y == 0.0).then_some(())?;
    cursor = next;
    let (first_z, next) = decode_zero_or_plane_support_coordinate(body, cursor, 5, cache)?;
    cursor = next;
    (body.get(cursor) == Some(&0xe4)).then_some(())?;
    cursor += 1;
    let (second_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 7, cache)?;
    (second_y == 0.0).then_some(())?;
    cursor = next;
    let (stored_first_x_magnitude, next) =
        decode_zero_or_plane_support_coordinate(body, cursor, 8, cache)?;
    cursor = next;

    [first_x, first_z, stored_first_x_magnitude]
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    let scale = first_x.abs().max(first_z.abs()).max(1.0);
    ((first_x.mul_add(first_x, first_z * first_z) - 1.0).abs()
        <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;
    ((stored_first_x_magnitude.abs() - first_x.abs()).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;

    let (origin, cursor) =
        decode_plane_support_origin(body, cursor, cache, PlaneOriginLane::Support)?;
    Some((
        [
            first_x, 0.0, first_z, 0.0, 0.0, 0.0, first_z, 0.0, -first_x, origin[0], origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_trailing_rank_orthogonal_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    let (first_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 0, cache)?;
    cursor = next;
    let (first_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 1, cache)?;
    (first_y == 0.0).then_some(())?;
    cursor = next;
    let (first_z, next) = decode_zero_or_plane_support_coordinate(body, cursor, 2, cache)?;
    cursor = next;
    (body.get(cursor) == Some(&0xe4)).then_some(())?;
    cursor += 1;
    let (second_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 4, cache)?;
    (second_y == 0.0).then_some(())?;
    cursor = next;
    let (stored_first_x_magnitude, next) =
        decode_zero_or_plane_support_coordinate(body, cursor, 5, cache)?;
    cursor = next;
    for slot in 6..9 {
        let (value, next) = decode_zero_or_plane_support_coordinate(body, cursor, slot, cache)?;
        (value == 0.0).then_some(())?;
        cursor = next;
    }

    [first_x, first_z, stored_first_x_magnitude]
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    let scale = first_x.abs().max(first_z.abs()).max(1.0);
    ((first_x.mul_add(first_x, first_z * first_z) - 1.0).abs()
        <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;
    ((stored_first_x_magnitude.abs() - first_x.abs()).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;

    let (origin, cursor) =
        decode_plane_support_origin(body, cursor, cache, PlaneOriginLane::Support)?;
    Some((
        [
            first_x, 0.0, first_z, 0.0, 0.0, 0.0, first_z, 0.0, -first_x, origin[0], origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_reflected_component_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    let (first_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 0, cache)?;
    cursor = next;
    let (first_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 1, cache)?;
    (first_y == 0.0).then_some(())?;
    cursor = next;
    let (first_z, next) = decode_zero_or_plane_support_coordinate(body, cursor, 2, cache)?;
    cursor = next;
    for slot in 3..6 {
        let (value, next) = decode_zero_or_plane_support_coordinate(body, cursor, slot, cache)?;
        (value == 0.0).then_some(())?;
        cursor = next;
    }
    let (second_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 6, cache)?;
    cursor = next;
    let (second_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 7, cache)?;
    (second_y == 0.0).then_some(())?;
    cursor = next;
    let (stored_first_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 8, cache)?;
    cursor = next;

    [first_x, first_z, second_x, stored_first_x]
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    let scale = first_x.abs().max(first_z.abs()).max(1.0);
    ((first_x.mul_add(first_x, first_z * first_z) - 1.0).abs()
        <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;
    ((second_x - first_z).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;
    ((stored_first_x - first_x).abs() <= EPS_SUPPORT_FRAME_AGREEMENT * scale).then_some(())?;

    let (origin, cursor) =
        decode_plane_support_origin(body, cursor, cache, PlaneOriginLane::Support)?;
    Some((
        [
            first_x, 0.0, first_z, 0.0, 0.0, 0.0, first_z, 0.0, -first_x, origin[0], origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_trailing_rank_reflected_plane_support(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<([f64; 12], usize)> {
    let mut cursor = 0;
    let (first_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 0, cache)?;
    (first_x == 0.0).then_some(())?;
    cursor = next;
    let (first_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 1, cache)?;
    cursor = next;
    let (first_z, next) = decode_zero_or_plane_support_coordinate(body, cursor, 2, cache)?;
    cursor = next;
    let (stored_second_x, next) = decode_zero_or_plane_support_coordinate(body, cursor, 3, cache)?;
    (stored_second_x == 0.0).then_some(())?;
    cursor = next;
    let (stored_second_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 4, cache)?;
    cursor = next;
    let (stored_first_y, next) = decode_zero_or_plane_support_coordinate(body, cursor, 5, cache)?;
    cursor = next;
    for slot in 6..8 {
        let (value, next) = decode_zero_or_plane_support_coordinate(body, cursor, slot, cache)?;
        (value == 0.0).then_some(())?;
        cursor = next;
    }
    (body.get(cursor) == Some(&0xe4)).then_some(())?;
    cursor += 1;

    [first_y, first_z, stored_second_y, stored_first_y]
        .into_iter()
        .all(f64::is_finite)
        .then_some(())?;
    let scale = first_y.abs().max(first_z.abs()).max(1.0);
    ((first_y.mul_add(first_y, first_z * first_z) - 1.0).abs()
        <= EPS_SUPPORT_FRAME_AGREEMENT * scale)
        .then_some(())?;
    (stored_second_y == first_z).then_some(())?;
    (stored_first_y == first_y).then_some(())?;

    let (origin, cursor) =
        decode_plane_support_origin(body, cursor, cache, PlaneOriginLane::Support)?;
    Some((
        [
            0.0, first_y, first_z, 0.0, 0.0, 0.0, 0.0, first_z, -first_y, origin[0], origin[1],
            origin[2],
        ],
        cursor,
    ))
}

fn decode_zero_or_plane_support_coordinate(
    body: &[u8],
    offset: usize,
    slot: usize,
    cache: &ScalarCache,
) -> Option<(f64, usize)> {
    if matches!(body.get(offset), Some(0x0f | 0x10 | 0x18 | 0xe6)) {
        Some((0.0, offset + 1))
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
        body.get(token.offset..token.offset + HELD_PCURVE_OPEN.len()) == Some(HELD_PCURVE_OPEN)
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
        let (value, repeat, next) = match pcurve_chart_coordinate(body, cursor)
            .filter(|_| matches!(kind, StatefulScalarKind::Pcurve))
        {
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
        frame.token_count += 1;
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

fn rotation_pcurve_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let old_constant = |tag| match tag {
        0x0e => Some(0.5_f64),
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        0x11 => Some(std::f64::consts::PI),
        0x12 => Some(std::f64::consts::FRAC_PI_2),
        0x13 => Some(std::f64::consts::TAU),
        _ => None,
    };
    let expanded_constant = |tag| match tag {
        0x04 => Some(f64::from_bits(0x3fef_ffff_ffff_ffff)),
        0x0e => Some(0.5_f64),
        0x0f => Some(1.0),
        0x10 => Some(-1.0),
        0x11 => Some(std::f64::consts::PI),
        0x12 => Some(std::f64::consts::FRAC_PI_2),
        0x13 => Some(std::f64::consts::TAU),
        0x14 => Some(3.0 * std::f64::consts::FRAC_PI_2),
        0x15 => Some(-std::f64::consts::PI),
        0x16 => Some(-std::f64::consts::FRAC_PI_2),
        0x18 => Some(0.0),
        _ => None,
    };
    let value = match view.u8()? {
        0x00 => {
            let base = old_constant(view.u8()?)?;
            let mut raw = base.to_be_bytes();
            raw[7] = view.u8()?;
            be_f64(raw)
        }
        head @ 0x01..=0x02 => {
            let base = expanded_constant(view.u8()?)?;
            let mut raw = base.to_be_bytes();
            let tail_len = usize::from(head) + 1;
            raw.get_mut(8 - tail_len..)?
                .copy_from_slice(view.take(tail_len)?);
            be_f64(raw)
        }
        tag @ (0x1b | 0x34) => be_f64([
            if tag == 0x1b { 0x3c } else { 0xbc },
            view.u8()?,
            view.u8()?,
            0,
            0,
            0,
            0,
            0,
        ]),
        tag @ (0x11 | 0x13) => old_constant(tag)?,
        _ => return None,
    };
    Some((value, view.read_len()))
}

/// Decode a grouped lattice scalar `19..4a`: leading byte and form from
/// `(head - base) / 5` and `% 5`. Form 3 carries the same eight-byte shape as
/// form 0 in the observed pcurve streams.
fn grouped_lattice_literal(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    if !(0x19..=0x4a).contains(&head) {
        return None;
    }
    let (base, first_lead) = if head < 0x32 {
        (0x19_u8, 0x3c_u8)
    } else {
        (0x32_u8, 0xbc_u8)
    };
    let rank = head - base;
    let lead = first_lead.checked_add(rank / 5)?;
    let mut raw = [0_u8; 8];
    raw[0] = lead;
    let (end, fill) = match rank % 5 {
        0 => {
            raw[1..].copy_from_slice(data.get(offset + 1..offset + 8)?);
            (offset + 8, None)
        }
        1 => {
            let tail = data.get(offset + 1..offset + 3)?;
            raw[1] = tail[0];
            (offset + 3, Some(tail[1]))
        }
        2 => {
            let tail = data.get(offset + 1..offset + 3)?;
            raw[1..3].copy_from_slice(tail);
            (offset + 3, None)
        }
        3 => {
            raw[1..4].copy_from_slice(data.get(offset + 1..offset + 4)?);
            (offset + 4, None)
        }
        4 => {
            raw[1..7].copy_from_slice(data.get(offset + 1..offset + 7)?);
            (offset + 7, None)
        }
        _ => return None,
    };
    if let Some(fill) = fill {
        raw[2..].fill(fill);
    }
    let value = be_f64(raw);
    value.is_finite().then_some((value, end))
}

/// One expanded constant-replacement literal in a two-chart scalar stream:
/// heads `00..=02` select a constant and replace their `n + 1` low bytes.
pub(crate) fn two_chart_constant_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let head = view.u8()?;
    if head > 0x02 {
        return None;
    }
    let base = match view.u8()? {
        0x04 => f64::from_bits(0x3fef_ffff_ffff_ffff),
        0x0e => 0.5,
        0x0f => 1.0,
        0x10 => -1.0,
        0x11 => std::f64::consts::PI,
        0x12 => std::f64::consts::FRAC_PI_2,
        0x13 => std::f64::consts::TAU,
        0x14 => 3.0 * std::f64::consts::FRAC_PI_2,
        0x15 => -std::f64::consts::PI,
        0x16 => -std::f64::consts::FRAC_PI_2,
        0x18 => 0.0,
        _ => return None,
    };
    let mut raw = base.to_be_bytes();
    let tail_len = usize::from(head) + 1;
    raw.get_mut(8 - tail_len..)?
        .copy_from_slice(view.take(tail_len)?);
    let value = be_f64(raw);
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

/// Near-zero tokens shared by positional surface-row frame lanes.
fn surface_row_tiny_literal(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(data);
    view.seek(offset)?;
    let (high, repeat) = match view.u8()? {
        0x1a => (0x3c, true),
        0x1b => (0x3c, false),
        0x1f => (0x3d, true),
        0x20 => (0x3d, false),
        0x33 => (0xbc, true),
        0x34 => (0xbc, false),
        0x38 => (0xbd, true),
        0x39 => (0xbd, false),
        0x36 => return ieee7(data, offset, 0xbc),
        0x37 => return ieee8(data, offset, 0x3c),
        0x00 => {
            (view.u8()? == 0x04).then_some(())?;
            let low = view.u8()?;
            return Some((
                f64::from_bits(0x3fef_ffff_ffff_ff00 | u64::from(low)),
                view.read_len(),
            ));
        }
        _ => return None,
    };
    let second = view.u8()?;
    let fill = view.u8()?;
    let mut image = [if repeat { fill } else { 0 }; 8];
    image[0] = high;
    image[1] = second;
    image[2] = fill;
    Some((be_f64(image), view.read_len()))
}

/// A tiny-magnitude literal of the stateful plane lane: a surface-row
/// near-zero form, the eight-byte `3c` form, or a constant-replacement image.
fn plane_tiny_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    if let Some(replaced) = plane_constant_replacement(body, cursor) {
        return Some(replaced);
    }
    if body.get(cursor) == Some(&0x04) {
        return Some((f64::from_bits(0x3fef_ffff_ffff_ffff), cursor + 1));
    }
    if body.get(cursor) == Some(&0x3c) {
        return ieee8(body, cursor, 0xbe);
    }
    surface_row_tiny_literal(body, cursor)
}

/// The plane-lane constant-replacement image `00..02 <selector> <tail>`:
/// select a base constant and replace its low one, two, or three IEEE bytes.
fn plane_constant_replacement(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let head = *body.get(cursor)?;
    if head > 0x02 {
        return None;
    }
    if matches!(
        body.get(cursor..cursor + 3),
        Some([0x00, 0x0c, 0x98 | 0x9a])
    ) {
        return None;
    }
    let base = match *body.get(cursor + 1)? {
        0x04 => f64::from_bits(0x3fef_ffff_ffff_ffff),
        0x0c => 0.1,
        0x0e => 0.5,
        0x0f => 1.0,
        0x10 => -1.0,
        0x18 => 0.0,
        _ => return None,
    };
    let width = usize::from(head) + 1;
    let tail = body.get(cursor + 2..cursor + 2 + width)?;
    let mut raw = base.to_be_bytes();
    raw.get_mut(8 - width..)?.copy_from_slice(tail);
    // endian-exception: reconstructed-scalar
    let value = f64::from_be_bytes(raw);
    Some((value, cursor + 2 + width))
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
    if matches!(kind, StatefulScalarKind::CylinderRotation) && matches!(token, 0x19 | 0x32) {
        let (value, end) = ieee8(body, cursor, if token == 0x19 { 0x3c } else { 0xbc })?;
        return value.is_finite().then_some((value, 1, end));
    }
    if matches!(kind, StatefulScalarKind::CylinderRotation) && token == 0x41 {
        let (value, end) = ieee8(body, cursor, 0xbf)?;
        return value.is_finite().then_some((value, 1, end));
    }
    if matches!(kind, StatefulScalarKind::CylinderRotation) && token == 0xea {
        let mut image = [0; 8];
        image[..3].copy_from_slice(body.get(cursor + 1..cursor + 4)?);
        // endian-exception: reconstructed-scalar
        let value = f64::from_be_bytes(image);
        return value.is_finite().then_some((value, 1, cursor + 4));
    }
    if matches!(kind, StatefulScalarKind::Plane) && token == 0xec {
        let mut image = [0; 8];
        image[..7].copy_from_slice(body.get(cursor + 1..cursor + 8)?);
        // endian-exception: reconstructed-scalar
        let value = f64::from_be_bytes(image);
        return value.is_finite().then_some((value, 1, cursor + 8));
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
        return Some((f64::from_bits(0x3fef_ffff_ffff_ffff), 1, cursor + 1));
    }
    if matches!(kind, StatefulScalarKind::RevolutionEndpoint)
        && matches!(token, 0x19 | 0x32 | 0x1b | 0x34)
    {
        return revolution_frames::run(body, cursor, previous, cache);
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
        return Some((0.25, 1, cursor + 1));
    }
    let run = match token {
        0xe4..=0xe6 => (previous?, usize::from(token - 0xe3), cursor + 1),
        0xe7 if matches!(
            kind,
            StatefulScalarKind::Pcurve
                | StatefulScalarKind::LegacyTwoChart
                | StatefulScalarKind::RevolutionEndpoint
        ) =>
        {
            let (count, end) = compact_int(body, cursor + 1);
            (end > cursor + 1 && count > 0).then_some(())?;
            (previous?, usize::try_from(count).ok()?, end)
        }
        0x18 => (0.0, 1, cursor + 1),
        0xea if matches!(
            kind,
            StatefulScalarKind::Pcurve
                | StatefulScalarKind::LegacyTwoChart
                | StatefulScalarKind::RevolutionEndpoint
        ) =>
        {
            let bytes = body.get(cursor + 1..cursor + 4)?;
            (
                // endian-exception: reconstructed-scalar
                f64::from_be_bytes([bytes[0], bytes[1], bytes[2], 0, 0, 0, 0, 0]),
                1,
                cursor + 4,
            )
        }
        0x12 if matches!(
            kind,
            StatefulScalarKind::Pcurve
                | StatefulScalarKind::LegacyTwoChart
                | StatefulScalarKind::RevolutionEndpoint
        ) =>
        {
            (std::f64::consts::FRAC_PI_2, 1, cursor + 1)
        }
        0x0e => (0.5, 1, cursor + 1),
        0x0f => (1.0, 1, cursor + 1),
        0x10 => (-1.0, 1, cursor + 1),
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

/// A pcurve chart coordinate whose form differs from the signed
/// first-coordinate lane.
pub(crate) fn pcurve_chart_coordinate(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    match *body.get(cursor)? {
        0x41 => ieee8(body, cursor, 0xbf),
        0x58 => ieee7_dict(body, cursor, 0x3fcc),
        0x59 => ieee7_dict(body, cursor, 0x3fcd),
        0x5a => ieee7_dict(body, cursor, 0x3fcf),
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
        let (decoded, next) = match token {
            0x18 => (0.0, cursor + 1),
            0x0e => (0.5, cursor + 1),
            0x0f | 0x10 | 0xe6 => (0.0, cursor + 1),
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
        index += 1;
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

/// Decode one scalar in the positive seven-byte DICT lane.
///
/// The enclosing record grammar must establish this lane. Several prefix
/// bytes have different meanings in positional row and generic scalar lanes.
pub(crate) fn decode_positive_dict(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let prefix = *data.get(offset)?;
    let (byte_0, byte_1) = if prefix == 0xb7 {
        (0x3f, 0xe4)
    } else if (0x5b..=0xa3).contains(&prefix) {
        // wrapping-exception: DICT prefix remapping reconstructs the low IEEE byte modulo 256
        let byte_1 = prefix.wrapping_add(0x75);
        (if byte_1 >= 0x80 { 0x3f } else { 0x40 }, byte_1)
    } else {
        return None;
    };
    ieee7_with_prefix(data, offset, byte_0, byte_1)
}

/// Decode one scalar with a defined byte-to-IEEE mapping.
///
/// Returns the value and first unread offset. Returns `None` when the prefix
/// requires interpretation by the enclosing record grammar or input is
/// truncated.
pub(crate) fn decode(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    let head = *data.get(offset)?;
    match head {
        0x0d => Some((-1.0, offset + 1)),
        0x0f | 0xe6 => Some((0.0, offset + 1)),
        0xe4 => Some((1.0, offset + 1)),
        0x29 | 0x2a | 0x2e | 0x2f | 0x42 | 0x43 | 0x47 | 0x48 => short_form_float(data, offset),
        0x46 => ieee8(data, offset, 0x40),
        0x71 => ieee8(data, offset, 0x3f),
        0x2d => ieee8(data, offset, 0xc0),
        0x6a => ieee7(data, offset, 0x40),
        0x5e => ieee7_with_prefix(data, offset, 0x3f, 0xd3),
        0xa3 => ieee7(data, offset, 0xc0),
        0xb9 | 0xd1 | 0xd3 | 0xde | 0xdf | 0xaf | 0xb0 | 0xb1 | 0xbf => ieee7(data, offset, 0xbf),
        0x41 | 0x4b | 0x66 | 0x67 | 0x68 | 0x77 | 0x82..=0x8f => ieee7(data, offset, 0x3f),
        _ => None,
    }
}

pub(crate) fn ieee8(data: &[u8], offset: usize, first: u8) -> Option<(f64, usize)> {
    let tail = data.get(offset + 1..offset + 8)?;
    let mut raw = [0; 8];
    raw[0] = first;
    raw[1..].copy_from_slice(tail);
    // endian-exception: reconstructed-scalar
    Some((f64::from_be_bytes(raw), offset + 8))
}
pub(crate) fn ieee7(data: &[u8], offset: usize, first: u8) -> Option<(f64, usize)> {
    let tail = data.get(offset + 1..offset + 7)?;
    let mut raw = [0; 8];
    raw[0] = first;
    raw[1..7].copy_from_slice(tail);
    // endian-exception: reconstructed-scalar
    Some((f64::from_be_bytes(raw), offset + 7))
}

pub(crate) fn ieee7_with_prefix(
    data: &[u8],
    offset: usize,
    first: u8,
    second: u8,
) -> Option<(f64, usize)> {
    let tail = data.get(offset + 1..offset + 7)?;
    let mut raw = [0; 8];
    raw[0] = first;
    raw[1] = second;
    raw[2..].copy_from_slice(tail);
    // endian-exception: reconstructed-scalar
    Some((f64::from_be_bytes(raw), offset + 7))
}

pub(crate) fn ieee7_dict(data: &[u8], offset: usize, high: u16) -> Option<(f64, usize)> {
    let [first, second] = high.to_be_bytes();
    ieee7_with_prefix(data, offset, first, second)
}

#[cfg(test)]
mod tests;
