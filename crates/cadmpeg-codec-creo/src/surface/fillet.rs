// SPDX-License-Identifier: Apache-2.0
//! Type-41 (`0x29`, `fillet_srf`) named and positional surface decoding.

use crate::psb;
use crate::scalar;
use crate::vecmath::{dot, normalize, sub};
use cadmpeg_core::decode::{bounded_len, View};

// resource-cap: MAX_FILLET_SPLINE_POINTS = 2
const MAX_FILLET_SPLINE_POINTS: usize = 4096;
const EPS_SPLINE_PARAM_MATCH: f64 = 1.0e-6;
const EPS_FILLET_AXIS: f64 = 1.0e-9;
const EPS_FILLET_ORTHO: f64 = 1.0e-3;
const TAN_COND_ENDPOINT: u32 = 0;
const TAN_COND_CURVE_END: u32 = 3;
const TAN_COND_ALL_POINTS: u32 = 4;
const SPLINE_TYPE_FILLET: u32 = 12;
const GEN_INFO_EMPTY_ARRAY: u8 = 0xe2;

/// Decoded three-spline carrier of a `fillet_srf` (`0x29`) surface row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilletSurfaceCarrier {
    pub(crate) u_bounds: [f64; 2],
    pub(crate) v_bounds: [f64; 2],
    pub(crate) params: Vec<f64>,
    pub(crate) pnt_points: Vec<[f64; 3]>,
    pub(crate) ctr_points: Vec<[f64; 3]>,
    pub(crate) tan_points: Vec<[f64; 3]>,
    pub(crate) pnt_end_tangents: [[f64; 3]; 2],
    pub(crate) ctr_end_tangents: [[f64; 3]; 2],
    pub(crate) tan_end_tangents: [[f64; 3]; 2],
    pub(crate) par_v: [f64; 2],
}

impl FilletSurfaceCarrier {
    pub(crate) fn from_splines(
        u_bounds: [f64; 2],
        v_bounds: [f64; 2],
        pnt: (Vec<[f64; 3]>, [[f64; 3]; 2], Vec<f64>),
        ctr: (Vec<[f64; 3]>, [[f64; 3]; 2], Vec<f64>),
        tan: (Vec<[f64; 3]>, [[f64; 3]; 2], Vec<f64>),
        par_v: [f64; 2],
    ) -> Option<Self> {
        let envelope = [
            u_bounds[0],
            v_bounds[0],
            u_bounds[1],
            v_bounds[1],
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ];
        validate_and_build_carrier(
            &envelope,
            DecodedFilletSpline {
                points: pnt.0,
                end_tangents: pnt.1,
                params: pnt.2,
            },
            DecodedFilletSpline {
                points: ctr.0,
                end_tangents: ctr.1,
                params: ctr.2,
            },
            DecodedFilletSpline {
                points: tan.0,
                end_tangents: tan.1,
                params: tan.2,
            },
            par_v,
        )
    }
}

#[derive(Debug, Clone)]
struct DecodedFilletSpline {
    points: Vec<[f64; 3]>,
    end_tangents: [[f64; 3]; 2],
    params: Vec<f64>,
}

/// First two IEEE-754 bytes for a DICT-encoded coordinate prefix inside a
/// `fillet_srf` record, adding `0xa4 -> 0xbfc0`.
fn fillet_dict_head(prefix: u8) -> Option<u16> {
    if prefix == 0xa4 {
        return Some(0xbfc0);
    }
    scalar::dict_head(prefix)
}

fn constant_bits(selector: u8) -> Option<u64> {
    match selector {
        0x04 => Some(0x3fef_ffff_ffff_ffff),
        0x05 => Some(0xbfef_ffff_ffff_ffff),
        0x0d => Some(0x3fd0_0000_0000_0000),
        0x0e => Some(0x3fe0_0000_0000_0000),
        0x0f => Some(0x3ff0_0000_0000_0000),
        0x10 => Some(0xbff0_0000_0000_0000),
        0x18 => Some(0),
        _ => None,
    }
}

fn decode_grouped_ieee(head: u8, view: &mut View<'_>, raw: &mut [u8; 8]) -> Option<()> {
    let (base, first_lead) = if head < 0x32 {
        (0x19_u8, 0x3c_u8)
    } else {
        (0x32_u8, 0xbc_u8)
    };
    let rank = head.checked_sub(base)?;
    raw[0] = first_lead.checked_add(rank / 5)?;
    match rank % 5 {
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

#[derive(Clone, Copy)]
pub(crate) enum ScalarLane {
    Fillet,
    SurfaceRow,
}

impl ScalarLane {
    fn constant(self, selector: u8) -> Option<u64> {
        constant_bits(selector).or_else(|| match self {
            Self::Fillet => None,
            Self::SurfaceRow => match selector {
                0x0b => Some(0.06_f64.to_bits()),
                0x0c => Some(0.1_f64.to_bits()),
                _ => scalar::sweep::angle(selector).map(f64::to_bits),
            },
        })
    }
}

fn decode_scalar_run(
    body: &[u8],
    offset: usize,
    previous: Option<f64>,
    lane: ScalarLane,
) -> Option<(f64, usize, usize)> {
    let mut view = View::over_retained(body).child(offset, body.len())?;
    let head = view.u8()?;
    if matches!(head, 0xe4..=0xe6) {
        let value = previous?;
        let repeat = usize::from(head - 0xe3);
        return Some((value, repeat, offset.checked_add(view.read_len())?));
    }
    if head == 0xe7 {
        let value = previous?;
        let (repeat, end) = psb::complete_compact_int(body, offset.checked_add(1)?)?;
        let repeat = usize::try_from(repeat).ok()?;
        (repeat > 0 && (!matches!(lane, ScalarLane::SurfaceRow) || repeat <= 127)).then_some(())?;
        return Some((value, repeat, end));
    }
    let mut raw = [0_u8; 8];
    match head {
        0x00..=0x02 => {
            let selector = view.u8()?;
            raw = lane.constant(selector)?.to_be_bytes();
            let tail_len = usize::from(head) + 1;
            let tail = view.take(tail_len)?;
            raw.get_mut(8 - tail_len..)?.copy_from_slice(tail);
        }
        0x03..=0x18 => raw = lane.constant(head)?.to_be_bytes(),
        0x19..=0x4a => decode_grouped_ieee(head, &mut view, &mut raw)?,
        0x4b..=0xdf => {
            raw[..2].copy_from_slice(&fillet_dict_head(head)?.to_be_bytes());
            raw[2..].copy_from_slice(view.take(6)?);
        }
        0xea => raw[..3].copy_from_slice(view.take(3)?),
        0xeb if matches!(lane, ScalarLane::SurfaceRow) => {
            raw[..4].copy_from_slice(view.take(4)?);
        }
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
    let value = scalar::be_f64(raw);
    value
        .is_finite()
        .then_some((value, 1, offset.checked_add(view.read_len())?))
}

fn read_scalars(body: &[u8], offset: usize, count: usize) -> Option<(Vec<f64>, usize)> {
    read_scalars_with(body, offset, count, ScalarLane::Fillet)
}

pub(crate) fn read_scalars_with(
    body: &[u8],
    offset: usize,
    count: usize,
    lane: ScalarLane,
) -> Option<(Vec<f64>, usize)> {
    if matches!(lane, ScalarLane::SurfaceRow) {
        bounded_len(
            u64::try_from(count).ok()?,
            1,
            body.len().checked_sub(offset)?.checked_mul(64)?,
        )?;
    }
    let mut values = Vec::with_capacity(count.min(MAX_FILLET_SPLINE_POINTS * 3));
    let mut cursor = offset;
    let mut previous = None;
    while values.len() < count {
        let (value, repeat, next) = decode_scalar_run(body, cursor, previous, lane)?;
        if next <= cursor {
            return None;
        }
        let new_len = values.len().checked_add(repeat)?;
        if new_len > count {
            return None;
        }
        values.resize(new_len, value);
        previous = Some(value);
        cursor = next;
    }
    Some((values, cursor))
}

fn read_points(body: &[u8], offset: usize, count: usize) -> Option<(Vec<[f64; 3]>, usize)> {
    let scalar_count = count.checked_mul(3)?;
    let (scalars, end) = read_scalars(body, offset, scalar_count)?;
    let mut points = Vec::with_capacity(count);
    for chunk in scalars.chunks_exact(3) {
        points.push([chunk[0], chunk[1], chunk[2]]);
    }
    Some((points, end))
}

pub(super) fn skip_optional_ref(body: &[u8], offset: usize) -> Option<usize> {
    if body.get(offset) != Some(&psb::token::ENTITY_REF) {
        return Some(offset);
    }
    psb::complete_compact_int(body, offset.checked_add(1)?).map(|(_, end)| end)
}

fn read_signed_or_compact(body: &[u8], offset: usize) -> Option<(Option<u32>, usize)> {
    if body.get(offset) == Some(&0xf6) {
        return Some((None, offset + 1));
    }
    psb::complete_compact_int(body, offset).map(|(value, end)| (Some(value), end))
}

fn read_positional_spline_header(body: &[u8], offset: usize) -> Option<(u32, usize)> {
    let (_, cursor) = read_signed_or_compact(body, offset)?;
    let (spline_type, cursor) = psb::complete_compact_int(body, cursor)?;
    (spline_type == SPLINE_TYPE_FILLET).then_some(())?;
    (body.get(cursor) == Some(&GEN_INFO_EMPTY_ARRAY)).then_some(())?;
    let (_, cursor) = read_signed_or_compact(body, cursor + 1)?;
    let (tan_cond, cursor) = psb::complete_compact_int(body, cursor)?;
    matches!(
        tan_cond,
        TAN_COND_ENDPOINT | TAN_COND_CURVE_END | TAN_COND_ALL_POINTS
    )
    .then_some((tan_cond, cursor))
}

pub(super) fn read_named_field_prefix(
    body: &[u8],
    offset: usize,
    name: &str,
) -> Option<(u8, usize)> {
    (body.get(offset) == Some(&psb::token::NAMED_RECORD)).then_some(())?;
    let field_type = *body.get(offset.checked_add(1)?)?;
    let name_bytes = name.as_bytes();
    let name_start = offset.checked_add(2)?;
    let name_end = name_start.checked_add(name_bytes.len())?;
    (body.get(name_start..name_end) == Some(name_bytes) && body.get(name_end) == Some(&0))
        .then_some((field_type, name_end.checked_add(1)?))
}

fn read_positional_spline_block(
    body: &[u8],
    offset: usize,
    inherited_count: Option<usize>,
    allow_named_tangents: bool,
) -> Option<(DecodedFilletSpline, usize)> {
    let (tan_cond, mut cursor) = read_positional_spline_header(body, offset)?;
    let count = if body.get(cursor) == Some(&0xfc) {
        let (explicit, next) = psb::complete_compact_int(body, cursor + 1)?;
        cursor = next;
        usize::try_from(explicit).ok()?
    } else {
        inherited_count?
    };
    if !(2..=MAX_FILLET_SPLINE_POINTS).contains(&count) {
        return None;
    }
    let (points, next) = read_points(body, cursor, count)?;
    cursor = skip_optional_ref(body, next)?;

    let tangents = if allow_named_tangents && body.get(cursor) == Some(&psb::token::NAMED_RECORD) {
        let after_name =
            if let Some((_, after)) = read_named_field_prefix(body, cursor, "end_tangts") {
                after
            } else if let Some((_, after)) = read_named_field_prefix(body, cursor, "tangts") {
                after
            } else {
                return None;
            };
        (body.get(after_name) == Some(&0xf9)).then_some(())?;
        let (t_count, after_count) = psb::complete_compact_int(body, after_name + 1)?;
        let t_count = usize::try_from(t_count).ok()?;
        (body.get(after_count) == Some(&0x03)).then_some(())?;
        let (vecs, next) = read_points(body, after_count + 1, t_count)?;
        cursor = next;
        vecs
    } else {
        let mut t_count = if body.get(cursor) == Some(&0xf9) {
            let (declared, after_count) = psb::complete_compact_int(body, cursor + 1)?;
            (body.get(after_count) == Some(&0x03)).then_some(())?;
            cursor = after_count + 1;
            usize::try_from(declared).ok()?
        } else if tan_cond == TAN_COND_ALL_POINTS {
            count
        } else {
            2
        };
        if body.get(cursor) == Some(&0xfc) {
            let (explicit, next) = psb::complete_compact_int(body, cursor + 1)?;
            t_count = usize::try_from(explicit).ok()?;
            cursor = next;
        }
        if !(2..=MAX_FILLET_SPLINE_POINTS).contains(&t_count) {
            return None;
        }
        let (vecs, next) = read_points(body, cursor, t_count)?;
        cursor = next;
        vecs
    };

    cursor = skip_optional_ref(body, cursor)?;
    if body.get(cursor) == Some(&0xf8) {
        let (param_count, next) = psb::complete_compact_int(body, cursor + 1)?;
        (usize::try_from(param_count).ok() == Some(count)).then_some(())?;
        cursor = next;
    }
    let (params, end) = read_scalars(body, cursor, count)?;
    let end_tangents = [*tangents.first()?, *tangents.last()?];
    Some((
        DecodedFilletSpline {
            points,
            end_tangents,
            params,
        },
        end,
    ))
}

fn validate_and_build_carrier(
    envelope: &[f64],
    pnt: DecodedFilletSpline,
    ctr: DecodedFilletSpline,
    tan: DecodedFilletSpline,
    par_v: [f64; 2],
) -> Option<FilletSurfaceCarrier> {
    if envelope.len() != 10 {
        return None;
    }
    let [u_min, v_min, u_max, v_max] = [envelope[0], envelope[1], envelope[2], envelope[3]];
    if !u_min.is_finite()
        || !u_max.is_finite()
        || !v_min.is_finite()
        || !v_max.is_finite()
        || u_max <= u_min + EPS_FILLET_AXIS
        || u_max - u_min > std::f64::consts::TAU + 1.0e-5
    {
        return None;
    }
    let n = pnt.params.len();
    if n < 2 || ctr.params.len() != n || tan.params.len() != n {
        return None;
    }
    for pair in pnt.params.windows(2) {
        if !(pair[0].is_finite() && pair[1].is_finite() && pair[0] < pair[1]) {
            return None;
        }
    }
    for index in 0..n {
        if (pnt.params[index] - ctr.params[index]).abs() > EPS_SPLINE_PARAM_MATCH
            || (pnt.params[index] - tan.params[index]).abs() > EPS_SPLINE_PARAM_MATCH
        {
            return None;
        }
        let radial = sub(pnt.points[index], ctr.points[index]);
        let r_norm = dot(radial, radial).sqrt();
        let t_unit = normalize(tan.points[index])?;
        if !r_norm.is_finite() || r_norm <= EPS_FILLET_AXIS {
            return None;
        }
        let r_unit = [radial[0] / r_norm, radial[1] / r_norm, radial[2] / r_norm];
        if dot(r_unit, t_unit).abs() > EPS_FILLET_ORTHO {
            return None;
        }
    }
    if !par_v[0].is_finite() || !par_v[1].is_finite() || par_v[1] <= par_v[0] {
        return None;
    }
    Some(FilletSurfaceCarrier {
        u_bounds: [u_min, u_max],
        v_bounds: [v_min, v_max],
        params: pnt.params,
        pnt_points: pnt.points,
        ctr_points: ctr.points,
        tan_points: tan.points,
        pnt_end_tangents: pnt.end_tangents,
        ctr_end_tangents: ctr.end_tangents,
        tan_end_tangents: tan.end_tangents,
        par_v,
    })
}

/// Decode a positional type-41 (`0x29`, `fillet_srf`) surface body starting at
/// the 10-scalar envelope and ending at the closing `0xe3` after `offset_type`.
pub(crate) fn decode_positional_fillet_body(
    body: &[u8],
    inherited_point_count: Option<usize>,
) -> Option<(FilletSurfaceCarrier, usize)> {
    let (envelope, env_end) = read_scalars(body, 0, 10)?;
    let env_end = skip_optional_ref(body, env_end)?;
    (body.get(env_end) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let mut cursor = env_end + 1;
    if body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE) {
        cursor += 1;
    }

    let (pnt, next) = read_positional_spline_block(body, cursor, inherited_point_count, true)?;
    let n = pnt.params.len();
    cursor = skip_optional_ref(body, next)?;
    (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let (ctr, next) = read_positional_spline_block(body, cursor + 1, Some(n), false)?;
    (ctr.params.len() == n).then_some(())?;
    cursor = skip_optional_ref(body, next)?;
    (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let (tan, next) = read_positional_spline_block(body, cursor + 1, Some(n), false)?;
    (tan.params.len() == n).then_some(())?;
    cursor = skip_optional_ref(body, next)?;

    let (par_v, next) = read_scalars(body, cursor, 2)?;
    let (offset_type, after_offset) = psb::complete_compact_int(body, next)?;
    (offset_type == 0).then_some(())?;
    (body.get(after_offset) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let body_end = after_offset + 1;

    let carrier = validate_and_build_carrier(&envelope, pnt, ctr, tan, [par_v[0], par_v[1]])?;
    Some((carrier, body_end))
}

pub(crate) fn decode_named_fillet_prototype_body(body: &[u8]) -> Option<FilletSurfaceCarrier> {
    let (envelope, env_end) = read_scalars(body, 0, 10)?;
    let env_end = skip_optional_ref(body, env_end)?;
    let (_, mut cursor) = read_named_field_prefix(body, env_end, "srf_prim_ptr(fillet_srf)")?;
    (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    cursor += 1;

    let (_, after_pnt_name) = read_named_field_prefix(body, cursor, "pnt_spline")?;
    (body.get(after_pnt_name) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    cursor = after_pnt_name + 1;

    let (_, after_id_name) = read_named_field_prefix(body, cursor, "id")?;
    let (_, after_id) = read_signed_or_compact(body, after_id_name)?;
    let (_, after_type_name) = read_named_field_prefix(body, after_id, "type")?;
    let (spline_type, after_type) = psb::complete_compact_int(body, after_type_name)?;
    (spline_type == SPLINE_TYPE_FILLET).then_some(())?;
    let (_, after_gen_name) = read_named_field_prefix(body, after_type, "gen_info")?;
    (body.get(after_gen_name) == Some(&GEN_INFO_EMPTY_ARRAY)).then_some(())?;
    let (_, after_flip_name) = read_named_field_prefix(body, after_gen_name + 1, "flip")?;
    let mut flip_cursor = after_flip_name;
    if body.get(flip_cursor) == Some(&0xf1) {
        flip_cursor += 1;
    }
    let (_, after_flip) = read_signed_or_compact(body, flip_cursor)?;
    let (_, after_tc_name) = read_named_field_prefix(body, after_flip, "tan_cond")?;
    let (_, after_tc) = psb::complete_compact_int(body, after_tc_name)?;

    let (_, after_ipnts_name) = read_named_field_prefix(body, after_tc, "i_pnts")?;
    (body.get(after_ipnts_name) == Some(&0xf9)).then_some(())?;
    let (n_u32, after_n) = psb::complete_compact_int(body, after_ipnts_name + 1)?;
    let count = usize::try_from(n_u32).ok()?;
    if !(2..=MAX_FILLET_SPLINE_POINTS).contains(&count) {
        return None;
    }
    (body.get(after_n) == Some(&0x03)).then_some(())?;
    let (pnt_points, after_pnt_points) = read_points(body, after_n + 1, count)?;

    let tangents_name_after =
        if let Some((_, after)) = read_named_field_prefix(body, after_pnt_points, "end_tangts") {
            after
        } else if let Some((_, after)) = read_named_field_prefix(body, after_pnt_points, "tangts") {
            after
        } else {
            return None;
        };
    (body.get(tangents_name_after) == Some(&0xf9)).then_some(())?;
    let (t_count, after_t_count) = psb::complete_compact_int(body, tangents_name_after + 1)?;
    let t_count = usize::try_from(t_count).ok()?;
    (body.get(after_t_count) == Some(&0x03)).then_some(())?;
    let (pnt_tangents, after_pnt_tangents) = read_points(body, after_t_count + 1, t_count)?;

    let (_, after_params_name) = read_named_field_prefix(body, after_pnt_tangents, "params")?;
    (body.get(after_params_name) == Some(&0xf8)).then_some(())?;
    let (p_count, after_p_count) = psb::complete_compact_int(body, after_params_name + 1)?;
    (usize::try_from(p_count).ok() == Some(count)).then_some(())?;
    let (pnt_params, after_pnt_params) = read_scalars(body, after_p_count, count)?;
    let pnt = DecodedFilletSpline {
        points: pnt_points,
        end_tangents: [*pnt_tangents.first()?, *pnt_tangents.last()?],
        params: pnt_params,
    };

    let (_, mut ctr_cursor) = read_named_field_prefix(body, after_pnt_params, "ctr_spline")?;
    if body.get(ctr_cursor) == Some(&0xf1) {
        ctr_cursor += 1;
    }
    (body.get(ctr_cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    ctr_cursor = skip_optional_ref(body, ctr_cursor + 1)?;
    let (ctr, after_ctr) = read_positional_spline_block(body, ctr_cursor, Some(count), false)?;

    let (_, mut tan_cursor) = read_named_field_prefix(body, after_ctr, "tan_spline")?;
    if body.get(tan_cursor) == Some(&0xf1) {
        tan_cursor += 1;
    }
    (body.get(tan_cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    tan_cursor = skip_optional_ref(body, tan_cursor + 1)?;
    let (tan, after_tan) = read_positional_spline_block(body, tan_cursor, Some(count), false)?;

    let (_, after_p0_name) = read_named_field_prefix(body, after_tan, "par_v_0")?;
    let (pv0, after_p0) = read_scalars(body, after_p0_name, 1)?;
    let (_, after_p1_name) = read_named_field_prefix(body, after_p0, "par_v_1")?;
    let (pv1, _after_p1) = read_scalars(body, after_p1_name, 1)?;

    validate_and_build_carrier(&envelope, pnt, ctr, tan, [pv0[0], pv1[0]])
}
