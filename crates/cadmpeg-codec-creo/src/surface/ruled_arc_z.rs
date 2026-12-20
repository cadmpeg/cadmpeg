// SPDX-License-Identifier: Apache-2.0
//! Positional `0x2a` `ruled_srf` decoding for `arc_z` rail pairs.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

use crate::psb;
use crate::scalar;

use super::{
    decode_inline_surface_envelope, named_record_length, ExtrusionVariant,
    PositionalRuledArcZFrame, PositionalRuledArcZRail, SurfaceKind,
};

const EPS_RADIUS_AGREEMENT: f64 = 1.0e-9;
const EPS_SWEEP_AGREEMENT: f64 = 1.0e-6;
const EPS_FRAME_UNIT: f64 = 1.0e-6;

/// Decoded positional `0x2a` `ruled_srf` record with its bounding token offset.
#[derive(Debug, Clone, Copy)]
pub(super) struct RuledArcZBody {
    pub(super) frame: PositionalRuledArcZFrame,
    pub(super) terminal_close: Option<usize>,
}

/// Decode a positional `0x2a` `ruled_srf` replay containing `local_sys`,
/// `height`, and two `arc_z` curve records (`type = 15`).
pub(super) fn decode_ruled_arc_z_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<RuledArcZBody> {
    if let Some(decoded) = try_decode_from(body, 0, cache) {
        return Some(decoded);
    }
    if let Some(envelope) = decode_inline_surface_envelope(
        SurfaceKind::Extrusion(ExtrusionVariant::Linear),
        body,
        cache,
    ) {
        if let Some(start) = envelope.close.checked_add(1) {
            if let Some(decoded) = try_decode_from(body, start, cache) {
                return Some(decoded);
            }
        }
    }
    let first_close = body.iter().position(|&b| b == psb::token::COMPOUND_CLOSE)?;
    let prefix = body.get(..first_close)?;
    if prefix.contains(&psb::token::NAMED_RECORD) {
        return None;
    }
    let start = first_close.checked_add(1)?;
    try_decode_from(body, start, cache)
}

fn try_decode_from(
    body: &[u8],
    start: usize,
    cache: &scalar::ScalarCache,
) -> Option<RuledArcZBody> {
    let (local_sys, mut cursor) = decode_local_system(body, start, cache)?;
    let (height, next) = decode_height(body, cursor, cache)?;
    height.is_finite().then_some(())?;
    cursor = next;
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        cursor += 1;
    }
    let (first, next) = decode_arc_z_rail(body, cursor, local_sys, cache)?;
    cursor = next;
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        cursor += 1;
    }
    let (second, cursor) = decode_arc_z_rail(body, cursor, local_sys, cache)?;
    let terminal_close = if cursor == body.len() || named_record_length(body, cursor).is_some() {
        None
    } else if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        Some(cursor)
    } else {
        return None;
    };
    Some(RuledArcZBody {
        frame: PositionalRuledArcZFrame {
            height,
            first,
            second,
        },
        terminal_close,
    })
}

fn decode_local_system(
    body: &[u8],
    start: usize,
    cache: &scalar::ScalarCache,
) -> Option<([f64; 12], usize)> {
    let slice = body.get(start..)?;
    if let Some((slots, consumed)) = scalar::axis_unit_matrix_slots_prefix(slice, cache) {
        let m = slots.get();
        return valid_local_system(&m).then_some((m, start.checked_add(consumed)?));
    }
    let mut values = [0.0; 12];
    let mut cursor = start;
    for slot_val in values.iter_mut().take(9) {
        let (value, next) = direction_slot_scalar(body, cursor, cache)?;
        *slot_val = value;
        cursor = next;
    }
    for slot_val in values.iter_mut().skip(9) {
        let (value, next) = coord_or_zero(body, cursor, cache)?;
        *slot_val = value;
        cursor = next;
    }
    valid_local_system(&values).then_some((values, cursor))
}

fn valid_local_system(m: &[f64; 12]) -> bool {
    if !m.iter().all(|v| v.is_finite()) {
        return false;
    }
    let x = Vector3::new(m[0], m[3], m[6]);
    let y = Vector3::new(m[1], m[4], m[7]);
    let z = Vector3::new(m[2], m[5], m[8]);
    let axes = [x, y, z];
    axes.iter()
        .all(|axis| (axis.dot(*axis) - 1.0).abs() <= EPS_FRAME_UNIT)
        && x.dot(y).abs() <= EPS_FRAME_UNIT
        && x.dot(z).abs() <= EPS_FRAME_UNIT
        && y.dot(z).abs() <= EPS_FRAME_UNIT
        && (x.cross(y).dot(z) - 1.0).abs() <= EPS_FRAME_UNIT
}

fn direction_slot_scalar(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    match *body.get(offset)? {
        0x0f => Some((1.0, offset + 1)),
        0x10 => Some((-1.0, offset + 1)),
        0x18 => Some((0.0, offset + 1)),
        _ => crate::reference::arc_z_coordinate(body, offset, cache),
    }
}

fn decode_height(body: &[u8], offset: usize, cache: &scalar::ScalarCache) -> Option<(f64, usize)> {
    if body.get(offset) == Some(&0x18)
        && (matches!(
            body.get(offset + 1).copied(),
            Some(psb::token::COMPOUND_CLOSE | 0xf6 | psb::token::ENTITY_REF)
        ) || body
            .get(offset + 1)
            .and_then(|_| {
                let next = offset + 1;
                let (_, end) = psb::complete_compact_int(body, next)?;
                (psb::complete_compact_int(body, end).map(|(k, _)| k) == Some(15)).then_some(())
            })
            .is_some())
    {
        return Some((0.0, offset + 1));
    }
    coord_or_zero(body, offset, cache)
}

fn coord_or_zero(body: &[u8], offset: usize, cache: &scalar::ScalarCache) -> Option<(f64, usize)> {
    if body.get(offset) == Some(&0x18)
        && (offset + 1 == body.len()
            || matches!(
                body.get(offset + 1),
                Some(0x18 | 0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf6..=0xf8)
            ))
    {
        return Some((0.0, offset + 1));
    }
    crate::reference::arc_z_coordinate(body, offset, cache)
}

fn angle_scalar(body: &[u8], offset: usize, cache: &scalar::ScalarCache) -> Option<(f64, usize)> {
    let head = *body.get(offset)?;
    if matches!(head, 0x11..=0x16) {
        return scalar::revolution_frames::parameter_literal(body, offset);
    }
    if head == 0x18
        && (offset + 1 == body.len()
            || matches!(
                body.get(offset + 1),
                Some(0x11..=0x16 | 0x18 | 0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf6..=0xf8)
            )
            || crate::reference::arc_z_coordinate(body, offset + 1, cache).is_some())
    {
        return Some((0.0, offset + 1));
    }
    coord_or_zero(body, offset, cache)
}

fn decode_arc_z_rail(
    body: &[u8],
    start: usize,
    local_sys: [f64; 12],
    cache: &scalar::ScalarCache,
) -> Option<(PositionalRuledArcZRail, usize)> {
    let mut cursor = consume_entity_id(body, start)?;
    let (entity_type, next) = psb::complete_compact_int(body, cursor)?;
    (entity_type == 15).then_some(())?;
    cursor = consume_gen_info(body, next)?;
    let (flip, next) = decode_flip(body, cursor)?;
    cursor = next;
    let (center_local, next) = decode_point3(body, cursor, cache)?;
    let (radius_val, next) = coord_or_zero(body, next, cache)?;
    let radius = PositiveLength::new(radius_val)?;
    let (end1_local, next) = decode_point3(body, next, cache)?;
    let (end2_local, next) = decode_point3(body, next, cache)?;
    let (t0, next) = angle_scalar(body, next, cache)?;
    let t1_offset = next;
    let (t1_candidate, next) = angle_scalar(body, t1_offset, cache)?;
    let (z_local_raw, mut cursor) = decode_direction3(body, next, cache)?;
    let (z_local, _) = UnitVector3::normalized_with_length(Vector3::from(z_local_raw))?;
    cursor = consume_optional_trailing_ref(body, cursor);

    let d1 = Vector3::from(end1_local) - Vector3::from(center_local);
    let d2 = Vector3::from(end2_local) - Vector3::from(center_local);
    let r = radius.get();
    let scale = r.max(1.0);
    let (u1, l1) = UnitVector3::normalized_with_length(d1)?;
    let (u2, l2) = UnitVector3::normalized_with_length(d2)?;
    ((l1.get() - r).abs() <= EPS_RADIUS_AGREEMENT * scale
        && (l2.get() - r).abs() <= EPS_RADIUS_AGREEMENT * scale
        && d1.dot(*z_local.as_raw()).abs() <= EPS_RADIUS_AGREEMENT * scale
        && d2.dot(*z_local.as_raw()).abs() <= EPS_RADIUS_AGREEMENT * scale)
        .then_some(())?;

    let matches_sweep = |t1_val: f64| {
        if !(t0.is_finite() && t1_val.is_finite() && t1_val > t0) {
            return false;
        }
        let sweep = t1_val - t0;
        let expected = rotate_unit_vector(u1, z_local, sweep);
        let diff = *expected.as_raw() - *u2.as_raw();
        diff.dot(diff).sqrt() <= EPS_SWEEP_AGREEMENT
    };
    let t1 = if matches_sweep(t1_candidate) {
        t1_candidate
    } else if body.get(t1_offset) == Some(&0x11)
        && t0 != 0.0
        && matches_sweep(t0 + std::f64::consts::PI)
    {
        t0 + std::f64::consts::PI
    } else {
        return None;
    };

    let center = FinitePoint3::new(transform_point(&local_sys, center_local))?;
    let z_model = transform_unit(&local_sys, *z_local.as_raw())?;
    let axis = if flip > 0.0 {
        z_model
    } else {
        UnitVector3::normalized_with_length(z_model.as_raw().scale(-1.0))?.0
    };
    let start_dir_local = if flip > 0.0 { u1 } else { u2 };
    let start_dir = transform_unit(&local_sys, *start_dir_local.as_raw())?;
    let ref_direction = if t0 == 0.0 {
        start_dir
    } else {
        rotate_unit_vector(start_dir, axis, -t0)
    };
    OrthonormalFrame3::from_units(axis, ref_direction)?;

    Some((
        PositionalRuledArcZRail {
            center,
            axis,
            ref_direction,
            radius,
            t0,
            t1,
        },
        cursor,
    ))
}

fn consume_entity_id(body: &[u8], start: usize) -> Option<usize> {
    match *body.get(start)? {
        0xf6 => Some(start + 1),
        psb::token::ENTITY_REF => psb::reference_id(body, start + 1)
            .ok()
            .map(|(_, next)| next),
        _ => psb::complete_compact_int(body, start).map(|(_, next)| next),
    }
}

fn consume_gen_info(body: &[u8], start: usize) -> Option<usize> {
    (body.get(start) == Some(&0xe2)).then_some(())?;
    let mut cursor = start + 1;
    if body.get(cursor) == Some(&psb::token::ENTITY_REF) {
        let (_, after_ref) = psb::reference_id(body, cursor + 1).ok()?;
        let (_, after_sub) = psb::complete_compact_int(body, after_ref)?;
        cursor = after_sub;
    }
    Some(cursor)
}

fn decode_flip(body: &[u8], mut cursor: usize) -> Option<(f64, usize)> {
    if body.get(cursor) == Some(&0xf1) {
        cursor += 1;
    }
    let flip = match *body.get(cursor)? {
        0x01 => 1.0,
        0xf6 => -1.0,
        _ => return None,
    };
    Some((flip, cursor + 1))
}

fn skip_vec3_opener(body: &[u8], offset: usize) -> usize {
    if body.get(offset..offset + 2) == Some(&[psb::token::ARRAY_OPEN, 0x03]) {
        offset + 2
    } else {
        offset
    }
}

fn decode_point3(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<([f64; 3], usize)> {
    let mut cursor = skip_vec3_opener(body, offset);
    let mut coords = [0.0; 3];
    for slot in &mut coords {
        let (val, next) = coord_or_zero(body, cursor, cache)?;
        val.is_finite().then_some(())?;
        *slot = val;
        cursor = next;
    }
    Some((coords, cursor))
}

fn decode_direction3(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<([f64; 3], usize)> {
    let start = skip_vec3_opener(body, offset);
    if let Some((coords, cursor)) = decode_compact_vec3(body, start) {
        let v = Vector3::from(coords);
        if v.dot(v) > 0.0 {
            return Some((coords, cursor));
        }
    }
    let mut cursor = start;
    let mut coords = [0.0; 3];
    for slot in &mut coords {
        let (val, next) = coord_or_zero(body, cursor, cache)?;
        val.is_finite().then_some(())?;
        *slot = val;
        cursor = next;
    }
    Some((coords, cursor))
}

fn decode_compact_vec3(body: &[u8], start: usize) -> Option<([f64; 3], usize)> {
    let mut values = [0.0; 3];
    let mut slot = 0usize;
    let mut cursor = start;
    while slot < 3 {
        let token = *body.get(cursor)?;
        match token {
            0x0f => {
                values[slot] = 1.0;
                slot += 1;
                cursor += 1;
            }
            0x10 => {
                values[slot] = -1.0;
                slot += 1;
                cursor += 1;
            }
            0x18 => {
                values[slot] = 0.0;
                slot += 1;
                cursor += 1;
            }
            0xe4 | 0xe5 => {
                let count = usize::from(token - 0xe3);
                let prev = *values.get(slot.checked_sub(1)?)?;
                let next = slot.checked_add(count)?;
                values.get_mut(slot..next)?.fill(prev);
                slot = next;
                cursor += 1;
            }
            _ => return None,
        }
    }
    Some((values, cursor))
}

fn consume_optional_trailing_ref(body: &[u8], cursor: usize) -> usize {
    if body.get(cursor..cursor + 2) == Some(&[0xf1, psb::token::ENTITY_REF]) {
        if let Ok((_, next)) = psb::reference_id(body, cursor + 2) {
            return next;
        }
    }
    if body.get(cursor) == Some(&psb::token::ENTITY_REF) {
        if let Ok((_, next)) = psb::reference_id(body, cursor + 1) {
            if body.get(next) == Some(&psb::token::COMPOUND_CLOSE) {
                return next;
            }
        }
    }
    cursor
}

fn transform_point(m: &[f64; 12], p: [f64; 3]) -> Point3 {
    Point3::new(
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[9],
        m[3] * p[0] + m[4] * p[1] + m[5] * p[2] + m[10],
        m[6] * p[0] + m[7] * p[1] + m[8] * p[2] + m[11],
    )
}

fn transform_unit(m: &[f64; 12], v: Vector3) -> Option<UnitVector3> {
    let world = Vector3::new(
        m[0] * v.x + m[1] * v.y + m[2] * v.z,
        m[3] * v.x + m[4] * v.y + m[5] * v.z,
        m[6] * v.x + m[7] * v.y + m[8] * v.z,
    );
    UnitVector3::normalized_with_length(world).map(|(unit, _)| unit)
}

fn rotate_unit_vector(v: UnitVector3, axis: UnitVector3, angle: f64) -> UnitVector3 {
    let (s, c) = angle.sin_cos();
    let v_raw = *v.as_raw();
    let k = *axis.as_raw();
    let rotated = v_raw.scale(c) + k.cross(v_raw).scale(s) + k.scale(k.dot(v_raw) * (1.0 - c));
    UnitVector3::normalized_with_length(rotated).map_or(v, |(unit, _)| unit)
}
