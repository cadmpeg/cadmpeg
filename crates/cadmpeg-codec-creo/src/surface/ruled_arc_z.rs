// SPDX-License-Identifier: Apache-2.0
//! `0x2a` `ruled_srf` decoding for `arc_z` and `line` rails.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::transform::Turn;

use crate::psb;
use crate::scalar;

use super::{
    decode_inline_surface_envelope, named_record_boundary, named_record_length, ExtrusionVariant,
    PositionalRuledArcZFrame, PositionalRuledArcZRail, PositionalRuledLineRail,
    PositionalRuledRail, SurfaceKind,
};

const EPS_RADIUS_AGREEMENT: f64 = 1.0e-9;
const EPS_SWEEP_AGREEMENT: f64 = 1.0e-6;
const EPS_FRAME_UNIT: f64 = 1.0e-6;
const LINEAR_KIND: SurfaceKind = SurfaceKind::Extrusion(ExtrusionVariant::Linear);

#[derive(Clone, Copy)]
enum Framing {
    Labelled,
    Positional,
}

impl Framing {
    fn value_start(self, body: &[u8], cursor: usize, label: &[u8]) -> Option<usize> {
        match self {
            Self::Positional => Some(cursor),
            Self::Labelled => {
                body.get(cursor..)?.starts_with(label).then_some(())?;
                cursor.checked_add(label.len())
            }
        }
    }
}

/// Decoded `0x2a` `ruled_srf` record with its bounding token offset.
#[derive(Debug, Clone, Copy)]
pub(super) struct RuledArcZBody {
    pub(super) frame: PositionalRuledArcZFrame,
    pub(super) terminal_close: Option<usize>,
}

/// Decode `local_sys`, `height`, and two rails, including at least one `arc_z`.
pub(super) fn decode_ruled_arc_z_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<RuledArcZBody> {
    if let Some(start) = named_record_boundary(LINEAR_KIND, body, cache) {
        if let Some(decoded) = decode_labelled(body, start, cache) {
            return Some(decoded);
        }
    }
    if let Some(decoded) = try_decode_from(body, 0, cache) {
        return Some(decoded);
    }
    if let Some(envelope) = decode_inline_surface_envelope(LINEAR_KIND, body, cache) {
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

fn decode_labelled(
    body: &[u8],
    start: usize,
    cache: &scalar::ScalarCache,
) -> Option<RuledArcZBody> {
    let framing = Framing::Labelled;
    let cursor = framing.value_start(body, start, b"\xe0\x00srf_prim_ptr(ruled_srf)\x00")?;
    (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let (frame, cursor) = decode_fields(framing, body, cursor.checked_add(1)?, cache)?;
    matches!(
        body.get(cursor),
        None | Some(&(psb::token::COMPOUND_CLOSE | 0xf2))
    )
    .then_some(RuledArcZBody {
        frame,
        terminal_close: None,
    })
}

fn try_decode_from(
    body: &[u8],
    start: usize,
    cache: &scalar::ScalarCache,
) -> Option<RuledArcZBody> {
    let (frame, cursor) = decode_fields(Framing::Positional, body, start, cache)?;
    let terminal_close = if cursor == body.len() || named_record_length(body, cursor).is_some() {
        None
    } else if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        Some(cursor)
    } else {
        return None;
    };
    Some(RuledArcZBody {
        frame,
        terminal_close,
    })
}

fn decode_fields(
    framing: Framing,
    body: &[u8],
    start: usize,
    cache: &scalar::ScalarCache,
) -> Option<(PositionalRuledArcZFrame, usize)> {
    let start = framing.value_start(body, start, b"\xe0\x02local_sys\x00\xf9\x04\x03")?;
    let (local_sys, cursor) = decode_local_system(body, start, cache)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x02height\x00")?;
    let (height, mut cursor) = decode_height(body, cursor, cache)?;
    height.is_finite().then_some(())?;
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        cursor = cursor.checked_add(1)?;
    }
    let (first, mut cursor) = decode_rail(
        framing,
        [b"\xe0\x00curve_1(line)\x00", b"\xe0\x00curve_1(arc_z)\x00"],
        body,
        cursor,
        local_sys,
        cache,
    )?;
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        cursor = cursor.checked_add(1)?;
    }
    let (second, cursor) = decode_rail(
        framing,
        [b"\xe0\x00curve_2(line)\x00", b"\xe0\x00curve_2(arc_z)\x00"],
        body,
        cursor,
        local_sys,
        cache,
    )?;
    (first.arc_z().is_some() || second.arc_z().is_some()).then_some(())?;
    Some((
        PositionalRuledArcZFrame {
            height,
            first,
            second,
        },
        cursor,
    ))
}

fn decode_rail(
    framing: Framing,
    [line, arc]: [&[u8]; 2],
    body: &[u8],
    start: usize,
    local_sys: [f64; 12],
    cache: &scalar::ScalarCache,
) -> Option<(PositionalRuledRail, usize)> {
    let (is_line, cursor) = match framing {
        Framing::Positional => {
            let next = consume_entity_id(body, start)?;
            (body.get(next) == Some(&0xe2), start)
        }
        Framing::Labelled => {
            let (is_line, mut cursor) = framing
                .value_start(body, start, line)
                .map(|cursor| (true, cursor))
                .or_else(|| {
                    framing
                        .value_start(body, start, arc)
                        .map(|cursor| (false, cursor))
                })?;
            if body.get(cursor) == Some(&0xf1) {
                cursor = cursor.checked_add(1)?;
            }
            (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
            (is_line, cursor.checked_add(1)?)
        }
    };
    if is_line {
        decode_line_rail(framing, body, cursor, local_sys, cache)
            .map(|(rail, next)| (PositionalRuledRail::Line(rail), next))
    } else {
        decode_arc_z_rail(framing, body, cursor, local_sys, cache)
            .map(|(rail, next)| (PositionalRuledRail::ArcZ(rail), next))
    }
}

fn decode_line_rail(
    framing: Framing,
    body: &[u8],
    start: usize,
    local_sys: [f64; 12],
    cache: &scalar::ScalarCache,
) -> Option<(PositionalRuledLineRail, usize)> {
    let cursor = framing.value_start(body, start, b"\xe0\x01id\x00")?;
    let cursor = consume_entity_id(body, cursor)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x00gen_info\x00")?;
    let cursor = consume_gen_info(body, cursor)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x01flip\x00")?;
    let (flip, cursor) = decode_flip(body, cursor)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x02end1\x00")?;
    let (end1, cursor) = decode_point3(body, cursor, cache)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x02end2\x00")?;
    let (end2, cursor) = decode_point3(body, cursor, cache)?;
    let (start, end) = if flip > 0.0 {
        (end1, end2)
    } else {
        (end2, end1)
    };
    UnitVector3::normalized_with_length(Vector3::new(
        end[0] - start[0],
        end[1] - start[1],
        end[2] - start[2],
    ))?;
    Some((
        PositionalRuledLineRail {
            start: FinitePoint3::new(transform_point(&local_sys, start))?,
            end: FinitePoint3::new(transform_point(&local_sys, end))?,
        },
        cursor,
    ))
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
    crate::vecmath::local_system_transform(*m)
        .is_some_and(|transform| transform.rigid_mirrored(EPS_FRAME_UNIT) == Some(false))
}

fn direction_slot_scalar(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    match *body.get(offset)? {
        0x0f => Some((1.0, offset.checked_add(1)?)),
        0x10 => Some((-1.0, offset.checked_add(1)?)),
        0x18 => Some((0.0, offset.checked_add(1)?)),
        _ => crate::reference::arc_z_coordinate(body, offset, cache),
    }
}

fn decode_height(body: &[u8], offset: usize, cache: &scalar::ScalarCache) -> Option<(f64, usize)> {
    if body.get(offset) == Some(&0x18)
        && (matches!(
            body.get(offset.checked_add(1)?).copied(),
            Some(psb::token::COMPOUND_CLOSE | 0xf6 | psb::token::ENTITY_REF)
        ) || body
            .get(offset.checked_add(1)?)
            .and_then(|_| {
                let next = offset.checked_add(1)?;
                let (_, end) = psb::compact_int(body, next)?;
                (body.get(end) == Some(&0xe2)
                    || psb::compact_int(body, end).map(|(kind, _)| kind) == Some(15))
                .then_some(())
            })
            .is_some())
    {
        return Some((0.0, offset.checked_add(1)?));
    }
    coord_or_zero(body, offset, cache)
}

fn coord_or_zero(body: &[u8], offset: usize, cache: &scalar::ScalarCache) -> Option<(f64, usize)> {
    if body.get(offset) == Some(&0x18)
        && (offset.checked_add(1)? == body.len()
            || matches!(
                body.get(offset.checked_add(1)?),
                Some(0x18 | 0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf6..=0xf8)
            ))
    {
        return Some((0.0, offset.checked_add(1)?));
    }
    crate::reference::arc_z_coordinate(body, offset, cache)
}

fn angle_scalar(body: &[u8], offset: usize, cache: &scalar::ScalarCache) -> Option<(f64, usize)> {
    let head = *body.get(offset)?;
    if head == 0x00 {
        if let Some(literal) = scalar::revolution_frames::parameter_literal(body, offset) {
            return Some(literal);
        }
    } else if matches!(head, 0x11..=0x16) {
        return scalar::revolution_frames::parameter_literal(body, offset);
    }
    if head == 0x18
        && (offset.checked_add(1)? == body.len()
            || matches!(
                body.get(offset.checked_add(1)?),
                Some(0x11..=0x16 | 0x18 | 0xe0..=0xe3 | 0xf1 | 0xf2 | 0xf6..=0xf8)
            )
            || scalar::revolution_frames::parameter_literal(body, offset.checked_add(1)?).is_some()
            || crate::reference::arc_z_coordinate(body, offset.checked_add(1)?, cache).is_some())
    {
        return Some((0.0, offset.checked_add(1)?));
    }
    coord_or_zero(body, offset, cache)
}

fn decode_arc_z_rail(
    framing: Framing,
    body: &[u8],
    start: usize,
    local_sys: [f64; 12],
    cache: &scalar::ScalarCache,
) -> Option<(PositionalRuledArcZRail, usize)> {
    let cursor = framing.value_start(body, start, b"\xe0\x01id\x00")?;
    let cursor = consume_entity_id(body, cursor)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x01type\x00")?;
    let (entity_type, next) = psb::compact_int(body, cursor)?;
    (entity_type == 15).then_some(())?;
    let cursor = framing.value_start(body, next, b"\xe0\x00gen_info\x00")?;
    let cursor = consume_gen_info(body, cursor)?;
    let cursor = framing.value_start(body, cursor, b"\xe0\x01flip\x00")?;
    let (flip, next) = decode_flip(body, cursor)?;
    let cursor = framing.value_start(body, next, b"\xe0\x02center\x00")?;
    let (center_local, next) = decode_point3(body, cursor, cache)?;
    let cursor = framing.value_start(body, next, b"\xe0\x02radius\x00")?;
    let (radius_val, next) = coord_or_zero(body, cursor, cache)?;
    let radius = PositiveLength::new(radius_val)?;
    let cursor = framing.value_start(body, next, b"\xe0\x02end1\x00")?;
    let (end1_local, next) = decode_point3(body, cursor, cache)?;
    let cursor = framing.value_start(body, next, b"\xe0\x02end2\x00")?;
    let (end2_local, next) = decode_point3(body, cursor, cache)?;
    let cursor = framing.value_start(body, next, b"\xe0\x02t0\x00")?;
    let (t0, next) = angle_scalar(body, cursor, cache)?;
    let t1_offset = framing.value_start(body, next, b"\xe0\x02t1\x00")?;
    let (t1_candidate, next) = angle_scalar(body, t1_offset, cache)?;
    let next = framing.value_start(body, next, b"\xe0\x02z_vec\x00")?;
    let (z_local_raw, mut cursor) = decode_direction3(body, next, cache)?;
    let (z_local, _) = UnitVector3::normalized_with_length(Vector3::from(z_local_raw))?;
    cursor = consume_optional_trailing_ref(body, cursor)?;

    let d1 = Vector3::new(
        end1_local[0] - center_local[0],
        end1_local[1] - center_local[1],
        end1_local[2] - center_local[2],
    );
    let d2 = Vector3::new(
        end2_local[0] - center_local[0],
        end2_local[1] - center_local[1],
        end2_local[2] - center_local[2],
    );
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
        let expected = Turn::new(z_local, sweep).vector(*u1.as_raw());
        let target = *u2.as_raw();
        let diff = Vector3::new(
            expected.x - target.x,
            expected.y - target.y,
            expected.z - target.z,
        );
        diff.dot(diff).sqrt() <= EPS_SWEEP_AGREEMENT
    };
    let (t1, end_bound_assumed) = if matches_sweep(t1_candidate) {
        (t1_candidate, false)
    } else if body.get(t1_offset) == Some(&0x11)
        && t0 != 0.0
        && matches_sweep(t0 + std::f64::consts::PI)
    {
        (t0 + std::f64::consts::PI, true)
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
        UnitVector3::normalized(Turn::new(axis, -t0).vector(*start_dir.as_raw()))?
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
            end_bound_assumed,
        },
        cursor,
    ))
}

fn consume_entity_id(body: &[u8], start: usize) -> Option<usize> {
    match *body.get(start)? {
        0xf6 => Some(start.checked_add(1)?),
        psb::token::ENTITY_REF => psb::skip_entity_ref(body, start),
        _ => psb::compact_int(body, start).map(|(_, next)| next),
    }
}

fn consume_gen_info(body: &[u8], start: usize) -> Option<usize> {
    (body.get(start) == Some(&0xe2)).then_some(())?;
    let mut cursor = start.checked_add(1)?;
    if body.get(cursor) == Some(&psb::token::ENTITY_REF) {
        let (_, after_ref) = psb::reference_id(body, cursor.checked_add(1)?).ok()?;
        let (_, after_sub) = psb::compact_int(body, after_ref)?;
        cursor = after_sub;
    }
    Some(cursor)
}

fn decode_flip(body: &[u8], mut cursor: usize) -> Option<(f64, usize)> {
    if body.get(cursor) == Some(&0xf1) {
        cursor = cursor.checked_add(1)?;
    }
    let flip = match *body.get(cursor)? {
        0x01 => 1.0,
        0xf6 => -1.0,
        _ => return None,
    };
    Some((flip, cursor.checked_add(1)?))
}

fn skip_vec3_opener(body: &[u8], offset: usize) -> Option<usize> {
    if body.get(offset..offset.checked_add(2)?) == Some(&[psb::token::ARRAY_OPEN, 0x03]) {
        offset.checked_add(2)
    } else {
        Some(offset)
    }
}

fn decode_point3(
    body: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<([f64; 3], usize)> {
    let mut cursor = skip_vec3_opener(body, offset)?;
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
    let start = skip_vec3_opener(body, offset)?;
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
                slot = slot.checked_add(1_usize)?;
                cursor = cursor.checked_add(1)?;
            }
            0x10 => {
                values[slot] = -1.0;
                slot = slot.checked_add(1_usize)?;
                cursor = cursor.checked_add(1)?;
            }
            0x18 => {
                values[slot] = 0.0;
                slot = slot.checked_add(1_usize)?;
                cursor = cursor.checked_add(1)?;
            }
            0xe4 | 0xe5 => {
                let (count, end) = psb::repeat_run(body, cursor, |_, _| None)?;
                let prev = *values.get(slot.checked_sub(1)?)?;
                let next = slot.checked_add(count)?;
                values.get_mut(slot..next)?.fill(prev);
                slot = next;
                cursor = end;
            }
            _ => return None,
        }
    }
    Some((values, cursor))
}

fn consume_optional_trailing_ref(body: &[u8], cursor: usize) -> Option<usize> {
    if body.get(cursor) == Some(&0xf1) {
        if let Some((_, next)) = psb::entity_ref(body, cursor.checked_add(1)?) {
            return Some(next);
        }
    }
    Some(psb::skip_entity_ref_before(body, cursor, psb::token::COMPOUND_CLOSE).unwrap_or(cursor))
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
