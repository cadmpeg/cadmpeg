// SPDX-License-Identifier: Apache-2.0
//! Compressed NURBS surface decoding, evaluation, projection, and isocurve
//! extraction for ISO 14739-1 compressed B-rep faces.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::space::{cross as vec_cross, vec_add, vec_len, vec_scale, vec_sub};
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};

use crate::bits::{BitError, BitReader};

use crate::model::geomz::{CompressedNurbsSurface, CompressedReadWarning, KnotForm};

/// Hard upper bound on a single compressed NURBS control net (`count_u * count_v`).
// resource-cap: MAX_NURBS_CONTROL_POINTS = 1
const MAX_NURBS_CONTROL_POINTS: usize = 16_000_000;

/// Degeneracy threshold for local control-net prediction frames.
const FRAME_EPS: f64 = 1e-12;

/// Minimum bit width required to represent knot multiplicities for `degree`.
fn multiplicity_bits(degree: u32) -> u32 {
    if degree == 0 {
        return 2;
    }
    let Some(val) = degree.checked_add(1) else {
        return u32::BITS;
    };
    u32::BITS
        .checked_sub(val.leading_zeros())
        .unwrap_or(u32::BITS)
}

fn read_multiplicities(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    degree: u32,
    axis: char,
) -> Result<(Vec<u32>, u64), BitError> {
    let start = reader.bit_pos();
    let count_u32 = reader.read_u32_varbits(16)?;
    let count = usize::try_from(count_u32)
        .map_err(|_| BitError::invalid(start, "NURBS knot count overflows usize"))?;
    if count < 2 {
        return Err(BitError::invalid(
            start,
            format!("compressed NURBS {axis} knot count {count} < 2"),
        ));
    }
    if count > reader.bits_left() {
        return Err(BitError::truncated(
            start,
            format!(
                "compressed NURBS {axis} knot count {count} exceeds {} bits left",
                reader.bits_left()
            ),
        ));
    }
    ctx.charge_entities(u64_from_index(count), "PRC compressed NURBS multiplicities")?;
    let bits = multiplicity_bits(degree);
    let mut mult = Vec::new();
    mult.try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "multiplicity allocation failed"))?;
    let mut sum: u64 = 0;
    for i in 0..count {
        let reuse_previous = reader.read_bool()?;
        let m = if reuse_previous {
            match i.checked_sub(1) {
                None => 1,
                Some(prev) => mult.get(prev).copied().unwrap_or(1),
            }
        } else {
            reader.read_u32_varbits(bits)?
        };
        if m == 0 {
            return Err(BitError::invalid(
                reader.bit_pos(),
                format!("compressed NURBS {axis} knot multiplicity is zero"),
            ));
        }
        sum = sum
            .checked_add(u64::from(m))
            .ok_or_else(|| BitError::invalid(start, "knot multiplicity sum overflow"))?;
        mult.push(m);
    }
    Ok((mult, sum))
}

fn read_control_points(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    count_u: usize,
    count_v: usize,
    bits_isomin: u32,
    bits_rest: u32,
    nurbs_tolerance: f64,
) -> Result<Vec<[f64; 3]>, BitError> {
    let start = reader.bit_pos();
    let total = count_u
        .checked_mul(count_v)
        .ok_or_else(|| BitError::invalid(start, "NURBS control point count overflow"))?;
    if total == 0 || total > MAX_NURBS_CONTROL_POINTS {
        return Err(BitError::invalid(
            start,
            format!("NURBS control net {count_u}x{count_v} out of range"),
        ));
    }
    // Each interior point consumes at least the 2-bit prediction mode tag.
    let min_bits = count_u
        .checked_sub(1)
        .zip(count_v.checked_sub(1))
        .and_then(|(du, dv)| du.checked_mul(dv))
        .and_then(|m| m.checked_mul(2))
        .ok_or_else(|| BitError::invalid(start, "NURBS control net bit count overflow"))?;
    if min_bits > reader.bits_left() {
        return Err(BitError::truncated(
            start,
            format!(
                "NURBS control net {count_u}x{count_v} requires >= {min_bits} bits ({} left)",
                reader.bits_left()
            ),
        ));
    }
    ctx.charge_entities(u64_from_index(total), "PRC compressed NURBS control points")?;

    let iso_width = bits_isomin
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(start, "isomin bit width overflow"))?;
    let rest_width = bits_rest
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(start, "rest bit width overflow"))?;
    if iso_width > 32 || rest_width > 32 {
        return Err(BitError::invalid(
            start,
            format!("control point widths ({iso_width}, {rest_width}) exceed 32"),
        ));
    }

    let mut pts = Vec::new();
    pts.try_reserve_exact(total)
        .map_err(|_| BitError::invalid(start, "control point allocation failed"))?;
    pts.resize(total, [0.0; 3]);

    let p00 = reader.read_vec3()?;
    if let Some(slot) = pts.get_mut(0) {
        *slot = p00;
    }

    for j in 1..count_v {
        let dx = f64::from(reader.read_i32_varbits(iso_width)?) * nurbs_tolerance;
        let dy = f64::from(reader.read_i32_varbits(iso_width)?) * nurbs_tolerance;
        let dz = f64::from(reader.read_i32_varbits(iso_width)?) * nurbs_tolerance;
        let prev_j = j
            .checked_sub(1)
            .ok_or_else(|| BitError::invalid(start, "control net v index underflow"))?;
        let prev = pts.get(prev_j).copied().unwrap_or([0.0; 3]);
        if let Some(slot) = pts.get_mut(j) {
            *slot = [prev[0] + dx, prev[1] + dy, prev[2] + dz];
        }
    }

    for i in 1..count_u {
        let prev_i = i
            .checked_sub(1)
            .ok_or_else(|| BitError::invalid(start, "control net u index underflow"))?;
        let prev_idx = prev_i
            .checked_mul(count_v)
            .ok_or_else(|| BitError::invalid(start, "control net index overflow"))?;
        let curr_idx = i
            .checked_mul(count_v)
            .ok_or_else(|| BitError::invalid(start, "control net index overflow"))?;
        let dx = f64::from(reader.read_i32_varbits(iso_width)?) * nurbs_tolerance;
        let dy = f64::from(reader.read_i32_varbits(iso_width)?) * nurbs_tolerance;
        let dz = f64::from(reader.read_i32_varbits(iso_width)?) * nurbs_tolerance;
        let prev = pts.get(prev_idx).copied().unwrap_or([0.0; 3]);
        if let Some(slot) = pts.get_mut(curr_idx) {
            *slot = [prev[0] + dx, prev[1] + dy, prev[2] + dz];
        }
    }

    for i in 1..count_u {
        let prev_i = i
            .checked_sub(1)
            .ok_or_else(|| BitError::invalid(start, "control net u index underflow"))?;
        let prev_row = prev_i
            .checked_mul(count_v)
            .ok_or_else(|| BitError::invalid(start, "control net row overflow"))?;
        let curr_row = i
            .checked_mul(count_v)
            .ok_or_else(|| BitError::invalid(start, "control net row overflow"))?;
        for j in 1..count_v {
            let jm1 = j
                .checked_sub(1)
                .ok_or_else(|| BitError::invalid(start, "control net v index underflow"))?;
            let mode = reader.read_u32_varbits(2)?;
            let (ox, oy, oz) = match mode {
                0 => (0.0, 0.0, 0.0),
                1 => (
                    0.0,
                    0.0,
                    f64::from(reader.read_i32_varbits(rest_width)?) * nurbs_tolerance,
                ),
                2 => (
                    f64::from(reader.read_i32_varbits(rest_width)?) * nurbs_tolerance,
                    f64::from(reader.read_i32_varbits(rest_width)?) * nurbs_tolerance,
                    0.0,
                ),
                3 => (
                    f64::from(reader.read_i32_varbits(rest_width)?) * nurbs_tolerance,
                    f64::from(reader.read_i32_varbits(rest_width)?) * nurbs_tolerance,
                    f64::from(reader.read_i32_varbits(rest_width)?) * nurbs_tolerance,
                ),
                _ => return Err(BitError::invalid(start, "control point kind")),
            };
            let o_idx = prev_row
                .checked_add(jm1)
                .ok_or_else(|| BitError::invalid(start, "control net origin overflow"))?;
            let u_idx = curr_row
                .checked_add(jm1)
                .ok_or_else(|| BitError::invalid(start, "control net u overflow"))?;
            let v_idx = prev_row
                .checked_add(j)
                .ok_or_else(|| BitError::invalid(start, "control net v overflow"))?;
            let dst_idx = curr_row
                .checked_add(j)
                .ok_or_else(|| BitError::invalid(start, "control net dst overflow"))?;
            let origin = pts.get(o_idx).copied().unwrap_or([0.0; 3]);
            let p_u = pts.get(u_idx).copied().unwrap_or([0.0; 3]);
            let p_v = pts.get(v_idx).copied().unwrap_or([0.0; 3]);
            let u_vec = vec_sub(p_u, origin);
            let v_vec = vec_sub(p_v, origin);
            let predicted = vec_add(vec_add(origin, u_vec), v_vec);
            let normal = vec_cross(u_vec, v_vec);
            let lu = vec_len(u_vec);
            let lv = vec_len(v_vec);
            let ln = vec_len(normal);

            let point = if mode == 0 {
                predicted
            } else if mode == 3 || lu < FRAME_EPS || lv < FRAME_EPS || ln < FRAME_EPS {
                vec_add(predicted, [ox, oy, oz])
            } else {
                // Modes 1 and 2 store offsets in the local frame (U/|U|, N×U, N).
                let e1 = vec_scale(u_vec, 1.0 / lu);
                let e3 = vec_scale(normal, 1.0 / ln);
                let e2 = vec_cross(e3, e1);
                let delta = vec_add(
                    vec_add(vec_scale(e1, ox), vec_scale(e2, oy)),
                    vec_scale(e3, oz),
                );
                vec_add(predicted, delta)
            };
            if !point[0].is_finite() || !point[1].is_finite() || !point[2].is_finite() {
                return Err(BitError::invalid(
                    reader.bit_pos(),
                    "decompressed NURBS control point is not finite",
                ));
            }
            if let Some(slot) = pts.get_mut(dst_idx) {
                *slot = point;
            }
        }
    }
    Ok(pts)
}

fn expand_knots(
    distinct_values: &[f64],
    mult: &[u32],
    total_knots: usize,
) -> Result<Vec<f64>, BitError> {
    let mut out = Vec::new();
    out.try_reserve_exact(total_knots)
        .map_err(|_| BitError::invalid(0, "knot vector allocation failed"))?;
    for (&val, &m) in distinct_values.iter().zip(mult.iter()) {
        let count = usize::try_from(m)
            .map_err(|_| BitError::invalid(0, "knot multiplicity overflows usize"))?;
        for _ in 0..count {
            out.push(val);
        }
    }
    Ok(out)
}

/// Reconstructs distinct knots in `[0.0, 1.0]` for a pseudo-uniform vector
/// from its two stored boundary-span parameters.
fn reconstruct_pseudo_uniform(raw: [f64; 2], distinct: usize) -> Vec<f64> {
    if distinct <= 2 {
        return [0.0, 1.0].into_iter().rev().take(distinct).rev().collect();
    }
    // Each negative stored value encodes `ratio - 1.0` relative to the uniform
    // interior span width; a zero second value encodes ratio 1.0.
    let r0 = if raw[0] < 0.0 {
        1.0 + raw[0]
    } else if raw[0] > 0.0 {
        raw[0]
    } else {
        1.0
    };
    let r1 = if raw[1] < 0.0 {
        1.0 + raw[1]
    } else if raw[1] > 0.0 {
        raw[1]
    } else {
        1.0
    };
    let Some(spans) = distinct.checked_sub(1) else {
        return Vec::new();
    };
    let Some(inner_spans) = f64_from_index(spans.checked_sub(2).map_or(0, |v| v)) else {
        return Vec::new();
    };
    let Some(span_count) = f64_from_index(spans) else {
        return Vec::new();
    };
    let total = r0 + inner_spans + r1;
    if !(total.is_finite() && r0 > 0.0 && r1 > 0.0 && total > 0.0) {
        return (0..distinct)
            .filter_map(|k| Some(f64_from_index(k)? / span_count))
            .collect();
    }
    let mut vals = Vec::with_capacity(distinct);
    vals.push(0.0);
    let mut acc = r0 / total;
    vals.push(acc);
    let step = 1.0 / total;
    for _ in 2..spans {
        acc += step;
        vals.push(acc.min(1.0));
    }
    vals.push(1.0);
    vals
}

fn read_knot_vector(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    mult: &[u32],
    total_knots: usize,
    face_index: usize,
    axis: char,
    warnings: &mut Vec<CompressedReadWarning>,
) -> Result<(Vec<f64>, KnotForm), BitError> {
    let start = reader.bit_pos();
    let distinct = mult.len();
    let is_uniform = reader.read_bool()?;
    let (distinct_values, form) = if is_uniform {
        let spans = distinct
            .checked_sub(1)
            .ok_or_else(|| BitError::invalid(start, "uniform knot count underflow"))?;
        let denom = f64_from_index(spans)
            .ok_or_else(|| BitError::invalid(start, "uniform knot count overflow"))?;
        let vals = (0..distinct)
            .filter_map(|k| Some(f64_from_index(k)? / denom))
            .collect::<Vec<_>>();
        (vals, KnotForm::Uniform)
    } else {
        let unknown_form = reader.read_bool()?;
        let is_pseudo = if unknown_form {
            false
        } else {
            reader.read_bool()?
        };
        let nb = reader.read_u32_varbits(6)?;
        let stored = if is_pseudo {
            2usize
        } else {
            distinct
                .checked_sub(2)
                .ok_or_else(|| BitError::invalid(start, "delta knot count < 2"))?
        };
        if stored > reader.bits_left() {
            return Err(BitError::truncated(
                start,
                format!(
                    "NURBS {axis} knot count {stored} exceeds {} bits left",
                    reader.bits_left()
                ),
            ));
        }
        ctx.charge_entities(u64_from_index(stored), "PRC compressed NURBS knots")?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(stored)
            .map_err(|_| BitError::invalid(start, "knot array allocation failed"))?;
        if nb > 30 {
            for _ in 0..stored {
                raw.push(reader.read_double()?);
            }
        } else {
            let tol = if nb == 0 {
                2.0
            } else {
                let nb_i32 = i32::try_from(nb)
                    .map_err(|_| BitError::invalid(start, "knot bit width overflows i32"))?;
                let exp = 1i32
                    .checked_sub(nb_i32)
                    .ok_or_else(|| BitError::invalid(start, "knot scale exponent overflow"))?;
                2.0_f64.powi(exp)
            };
            let width = nb
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(start, "variable width overflow"))?;
            for _ in 0..stored {
                raw.push(reader.read_double_varbits(width, tol)?);
            }
        }
        if is_pseudo {
            let pair = [
                raw.first().copied().unwrap_or(1.0),
                raw.get(1).copied().unwrap_or(1.0),
            ];
            warnings.push(CompressedReadWarning::PseudoUniformKnots {
                face_index,
                axis,
                raw: pair,
            });
            let vals = reconstruct_pseudo_uniform(pair, distinct);
            (vals, KnotForm::PseudoUniform { raw: pair })
        } else {
            let mut vals = Vec::with_capacity(distinct);
            vals.push(0.0);
            let mut acc = 0.0;
            for &delta in &raw {
                acc += delta;
                vals.push(acc);
            }
            vals.push(1.0);
            (vals, KnotForm::Delta { unknown_form })
        }
    };
    let expanded = expand_knots(&distinct_values, mult, total_knots)?;
    Ok((expanded, form))
}

fn read_weights(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    count: usize,
    face_index: usize,
    warnings: &mut Vec<CompressedReadWarning>,
) -> Result<(Option<Vec<f64>>, bool), BitError> {
    let start = reader.bit_pos();
    let nb = reader.read_u32_varbits(6)?;
    if nb == 0 {
        warnings.push(CompressedReadWarning::ZeroWeightBits { face_index });
        return Ok((None, true));
    }
    if count > reader.bits_left() {
        return Err(BitError::truncated(
            start,
            format!(
                "NURBS weight count {count} exceeds {} bits left",
                reader.bits_left()
            ),
        ));
    }
    ctx.charge_entities(u64_from_index(count), "PRC compressed NURBS weights")?;
    let mut weights = Vec::new();
    weights
        .try_reserve_exact(count)
        .map_err(|_| BitError::invalid(start, "weights allocation failed"))?;
    if nb > 30 {
        for _ in 0..count {
            let w = reader.read_double()?;
            if !w.is_finite() {
                return Err(BitError::invalid(
                    reader.bit_pos(),
                    "non-finite NURBS weight",
                ));
            }
            weights.push(w);
        }
    } else {
        let weight_tol = reader.read_double()?;
        if !weight_tol.is_finite() || weight_tol <= 0.0 {
            return Err(BitError::invalid(
                start,
                format!("invalid compressed weight tolerance {weight_tol}"),
            ));
        }
        let width = nb
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(start, "weight width overflow"))?;
        for _ in 0..count {
            let w = reader.read_double_varbits(width, weight_tol)?;
            if !w.is_finite() {
                return Err(BitError::invalid(
                    reader.bit_pos(),
                    "non-finite NURBS weight",
                ));
            }
            weights.push(w);
        }
    }
    Ok((Some(weights), false))
}

/// Reads one `CompressedNURBS` surface record (`body_tol` is the body's
/// `brep_data_compressed_tolerance`; net units scale by `body_tol / 5`).
pub(crate) fn read_compressed_nurbs(
    reader: &mut BitReader<'_>,
    ctx: &DecodeContext<'_>,
    body_tol: f64,
    face_index: usize,
    warnings: &mut Vec<CompressedReadWarning>,
) -> Result<CompressedNurbsSurface, BitError> {
    let start = reader.bit_pos();
    let degree_u = reader.read_u32_varbits(5)?;
    let degree_v = reader.read_u32_varbits(5)?;
    let (mult_u, sum_u) = read_multiplicities(reader, ctx, degree_u, 'u')?;
    let (mult_v, sum_v) = read_multiplicities(reader, ctx, degree_v, 'v')?;
    let closed_u = reader.read_bool()?;
    let closed_v = reader.read_bool()?;
    let bits_isomin = reader.read_u32_varbits(20)?;
    let bits_rest = reader.read_u32_varbits(20)?;

    let min_sum_u = u64::from(degree_u)
        .checked_add(2)
        .ok_or_else(|| BitError::invalid(start, "degree_u overflow"))?;
    let min_sum_v = u64::from(degree_v)
        .checked_add(2)
        .ok_or_else(|| BitError::invalid(start, "degree_v overflow"))?;
    if sum_u < min_sum_u || sum_v < min_sum_v {
        return Err(BitError::invalid(
            start,
            format!(
                "invalid NURBS knot sums ({sum_u}, {sum_v}) for degrees ({degree_u}, {degree_v})"
            ),
        ));
    }
    let count_u_u64 = sum_u
        .checked_sub(u64::from(degree_u))
        .and_then(|v| v.checked_sub(1))
        .ok_or_else(|| BitError::invalid(start, "count_u underflow"))?;
    let count_v_u64 = sum_v
        .checked_sub(u64::from(degree_v))
        .and_then(|v| v.checked_sub(1))
        .ok_or_else(|| BitError::invalid(start, "count_v underflow"))?;
    let count_u = usize::try_from(count_u_u64)
        .map_err(|_| BitError::invalid(start, "count_u overflows usize"))?;
    let count_v = usize::try_from(count_v_u64)
        .map_err(|_| BitError::invalid(start, "count_v overflows usize"))?;
    let total_knots_u = usize::try_from(sum_u)
        .map_err(|_| BitError::invalid(start, "total_knots_u overflows usize"))?;
    let total_knots_v = usize::try_from(sum_v)
        .map_err(|_| BitError::invalid(start, "total_knots_v overflows usize"))?;

    let nurbs_tol = body_tol / 5.0;
    if !nurbs_tol.is_finite() || nurbs_tol <= 0.0 {
        return Err(BitError::invalid(
            start,
            format!("invalid NURBS tolerance {nurbs_tol}"),
        ));
    }
    let control_points = read_control_points(
        reader,
        ctx,
        count_u,
        count_v,
        bits_isomin,
        bits_rest,
        nurbs_tol,
    )?;
    let (knots_u, knot_form_u) = read_knot_vector(
        reader,
        ctx,
        &mult_u,
        total_knots_u,
        face_index,
        'u',
        warnings,
    )?;
    let (knots_v, knot_form_v) = read_knot_vector(
        reader,
        ctx,
        &mult_v,
        total_knots_v,
        face_index,
        'v',
        warnings,
    )?;
    let is_rational = reader.read_bool()?;
    let total_pts = count_u
        .checked_mul(count_v)
        .ok_or_else(|| BitError::invalid(start, "NURBS total point count overflow"))?;
    let (weights, zero_weight_bits) = if is_rational {
        read_weights(reader, ctx, total_pts, face_index, warnings)?
    } else {
        (None, false)
    };

    let mut surface = CompressedNurbsSurface {
        corners: [[None; 2]; 2],
        degree_u,
        degree_v,
        mult_u,
        mult_v,
        count_u,
        count_v,
        closed_u,
        closed_v,
        control_points,
        knots_u,
        knots_v,
        knot_form_u,
        knot_form_v,
        weights,
        zero_weight_bits,
    };
    surface.corners = patch_corner_points(&surface);
    Ok(surface)
}

/// Evaluates the valid parameter domain `[u_min, u_max]` of `knots`.
#[must_use]
pub(crate) fn knot_domain(knots: &[f64], degree: usize, count: usize) -> Option<[f64; 2]> {
    let lo = *knots.get(degree)?;
    let hi = *knots.get(count)?;
    (lo.is_finite() && hi.is_finite() && hi > lo).then_some([lo, hi])
}

/// Locates the non-degenerate knot span index holding `t`.
fn find_span(count: usize, degree: usize, t: f64, knots: &[f64]) -> Option<usize> {
    let highest = count.checked_sub(1)?;
    let hi_knot = *knots.get(count)?;
    let lo_knot = *knots.get(degree)?;
    if t >= hi_knot {
        let mut last = highest;
        while last > degree {
            let a = knots.get(last).copied()?;
            let b = knots.get(last.checked_add(1)?).copied()?;
            if a < b {
                break;
            }
            last = last.checked_sub(1)?;
        }
        return Some(last);
    }
    if t <= lo_knot {
        let mut first = degree;
        while first < highest {
            let a = knots.get(first).copied()?;
            let b = knots.get(first.checked_add(1)?).copied()?;
            if a < b {
                break;
            }
            first = first.checked_add(1)?;
        }
        return Some(first);
    }
    let mut low = degree;
    let mut high = count;
    let mut mid = low.checked_add(high.checked_sub(low)? / 2)?;
    for _ in 0..64 {
        let km = knots.get(mid).copied()?;
        let km1 = knots.get(mid.checked_add(1)?).copied()?;
        if t >= km && t < km1 {
            return Some(mid);
        }
        if t < km {
            high = mid;
        } else {
            low = mid;
        }
        mid = low.checked_add(high.checked_sub(low)? / 2)?;
    }
    Some(mid)
}

/// Highest order of a basis: the degree is a five-bit field.
// resource-cap: MAX_ORDER = 1
const MAX_ORDER: usize = 32;

fn basis_and_deriv(
    span: usize,
    t: f64,
    degree: usize,
    knots: &[f64],
) -> Option<([f64; MAX_ORDER], [f64; MAX_ORDER])> {
    let w = degree.checked_add(1)?;
    if w > MAX_ORDER {
        return None;
    }
    let mut ndu = [0.0f64; MAX_ORDER * MAX_ORDER];
    let mut left = [0.0f64; MAX_ORDER];
    let mut right = [0.0f64; MAX_ORDER];
    *ndu.get_mut(0)? = 1.0;
    for j in 1..=degree {
        let l_idx = span.checked_add(1)?.checked_sub(j)?;
        let r_idx = span.checked_add(j)?;
        *left.get_mut(j)? = t - *knots.get(l_idx)?;
        *right.get_mut(j)? = *knots.get(r_idx)? - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denom = *right.get(r.checked_add(1)?)? + *left.get(j.checked_sub(r)?)?;
            *ndu.get_mut(j.checked_mul(w)?.checked_add(r)?)? = denom;
            let num = *ndu.get(r.checked_mul(w)?.checked_add(j.checked_sub(1)?)?)?;
            let temp = if denom.abs() > 0.0 { num / denom } else { 0.0 };
            *ndu.get_mut(r.checked_mul(w)?.checked_add(j)?)? =
                saved + *right.get(r.checked_add(1)?)? * temp;
            saved = *left.get(j.checked_sub(r)?)? * temp;
        }
        *ndu.get_mut(j.checked_mul(w)?.checked_add(j)?)? = saved;
    }
    let mut basis = [0.0f64; MAX_ORDER];
    let mut deriv = [0.0f64; MAX_ORDER];
    for j in 0..=degree {
        *basis.get_mut(j)? = *ndu.get(j.checked_mul(w)?.checked_add(degree)?)?;
    }
    if degree > 0 {
        let d_f64 = f64_from_index(degree)?;
        for r in 0..=degree {
            let mut acc = 0.0;
            if r >= 1 {
                let num = *ndu.get(
                    r.checked_sub(1)?
                        .checked_mul(w)?
                        .checked_add(degree.checked_sub(1)?)?,
                )?;
                let den = *ndu.get(degree.checked_mul(w)?.checked_add(r.checked_sub(1)?)?)?;
                if den.abs() > 0.0 {
                    acc += num / den;
                }
            }
            if r < degree {
                let num = *ndu.get(r.checked_mul(w)?.checked_add(degree.checked_sub(1)?)?)?;
                let den = *ndu.get(degree.checked_mul(w)?.checked_add(r)?)?;
                if den.abs() > 0.0 {
                    acc -= num / den;
                }
            }
            *deriv.get_mut(r)? = acc * d_f64;
        }
    }
    Some((basis, deriv))
}

/// Evaluates position and partial derivatives `(p, du, dv)` on `surf`.
#[must_use]
pub(crate) fn eval_surface(
    surf: &CompressedNurbsSurface,
    u_raw: f64,
    v_raw: f64,
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let pu = usize::try_from(surf.degree_u).ok()?;
    let pv = usize::try_from(surf.degree_v).ok()?;
    let [u0, u1] = knot_domain(&surf.knots_u, pu, surf.count_u)?;
    let [v0, v1] = knot_domain(&surf.knots_v, pv, surf.count_v)?;
    let u = u_raw.clamp(u0, u1);
    let v = v_raw.clamp(v0, v1);
    let su = find_span(surf.count_u, pu, u, &surf.knots_u)?;
    let sv = find_span(surf.count_v, pv, v, &surf.knots_v)?;
    let (nu, dnu) = basis_and_deriv(su, u, pu, &surf.knots_u)?;
    let (nv, dnv) = basis_and_deriv(sv, v, pv, &surf.knots_v)?;
    let mut sum = [0.0f64; 3];
    let mut sum_u = [0.0f64; 3];
    let mut sum_v = [0.0f64; 3];
    let mut weight = 0.0f64;
    let mut weight_u = 0.0f64;
    let mut weight_v = 0.0f64;
    for row in 0..=pu {
        let ui = su.checked_sub(pu)?.checked_add(row)?;
        let n_u = *nu.get(row)?;
        let dn_u = *dnu.get(row)?;
        for column in 0..=pv {
            let vj = sv.checked_sub(pv)?.checked_add(column)?;
            let idx = ui.checked_mul(surf.count_v)?.checked_add(vj)?;
            let pole = *surf.control_points.get(idx)?;
            let wt = surf
                .weights
                .as_ref()
                .and_then(|ws| ws.get(idx).copied())
                .unwrap_or(1.0);
            let n_v = *nv.get(column)?;
            let dn_v = *dnv.get(column)?;
            let blend = n_u * n_v * wt;
            let blend_u = dn_u * n_v * wt;
            let blend_v = n_u * dn_v * wt;
            for c in 0..3 {
                sum[c] += pole[c] * blend;
                sum_u[c] += pole[c] * blend_u;
                sum_v[c] += pole[c] * blend_v;
            }
            weight += blend;
            weight_u += blend_u;
            weight_v += blend_v;
        }
    }
    if !(weight.is_finite() && weight.abs() > 0.0) {
        return None;
    }
    let point = [sum[0] / weight, sum[1] / weight, sum[2] / weight];
    let du = [
        (sum_u[0] - point[0] * weight_u) / weight,
        (sum_u[1] - point[1] * weight_u) / weight,
        (sum_u[2] - point[2] * weight_u) / weight,
    ];
    let dv = [
        (sum_v[0] - point[0] * weight_v) / weight,
        (sum_v[1] - point[1] * weight_v) / weight,
        (sum_v[2] - point[2] * weight_v) / weight,
    ];
    Some((point, du, dv))
}

/// The patch points at the ends of the knot domain: `[u][v]`, low then high.
fn patch_corner_points(surf: &CompressedNurbsSurface) -> [[Option<[f64; 3]>; 2]; 2] {
    let mut corners = [[None; 2]; 2];
    let (Ok(pu), Ok(pv)) = (
        usize::try_from(surf.degree_u),
        usize::try_from(surf.degree_v),
    ) else {
        return corners;
    };
    let (Some(us), Some(vs)) = (
        knot_domain(&surf.knots_u, pu, surf.count_u),
        knot_domain(&surf.knots_v, pv, surf.count_v),
    ) else {
        return corners;
    };
    for (column, u) in corners.iter_mut().zip(us) {
        for (corner, v) in column.iter_mut().zip(vs) {
            *corner = eval_surface(surf, u, v).map(|(p, _, _)| p);
        }
    }
    corners
}

/// One corner of a compressed NURBS patch given sides `0=Umin, 1=Vmin, 2=Umax, 3=Vmax`.
#[must_use]
pub(crate) fn eval_iso_corner(
    surf: &CompressedNurbsSurface,
    side_a: u8,
    side_b: u8,
) -> Option<[f64; 3]> {
    if (side_a & 1) == (side_b & 1) {
        return None;
    }
    let u = usize::from(side_a == 2 || side_b == 2);
    let v = usize::from(side_a == 3 || side_b == 3);
    *surf.corners.get(u)?.get(v)?
}

/// Degree, knots, poles and weights.
pub(crate) type BoundaryCurve = (u32, Vec<f64>, Vec<[f64; 3]>, Option<Vec<f64>>);

/// Extracts an exact boundary B-spline curve (`side`: `0=Umin, 1=Vmin, 2=Umax, 3=Vmax`).
/// Returned curve runs from `Vmin` to `Vmax` on `U` boundaries, or `Umin` to `Umax` on `V` boundaries.
#[must_use]
pub(crate) fn extract_boundary_curve(
    surf: &CompressedNurbsSurface,
    side: u8,
) -> Option<BoundaryCurve> {
    let (degree, knots, poles, weights) = match side {
        0 => {
            let mut poles = Vec::with_capacity(surf.count_v);
            let mut ws = surf
                .weights
                .as_ref()
                .map(|_| Vec::with_capacity(surf.count_v));
            for j in 0..surf.count_v {
                poles.push(*surf.control_points.get(j)?);
                if let (Some(dst), Some(src)) = (ws.as_mut(), surf.weights.as_ref()) {
                    dst.push(*src.get(j)?);
                }
            }
            (surf.degree_v, surf.knots_v.clone(), poles, ws)
        }
        2 => {
            let row = surf.count_u.checked_sub(1)?.checked_mul(surf.count_v)?;
            let mut poles = Vec::with_capacity(surf.count_v);
            let mut ws = surf
                .weights
                .as_ref()
                .map(|_| Vec::with_capacity(surf.count_v));
            for j in 0..surf.count_v {
                let idx = row.checked_add(j)?;
                poles.push(*surf.control_points.get(idx)?);
                if let (Some(dst), Some(src)) = (ws.as_mut(), surf.weights.as_ref()) {
                    dst.push(*src.get(idx)?);
                }
            }
            (surf.degree_v, surf.knots_v.clone(), poles, ws)
        }
        1 => {
            let mut poles = Vec::with_capacity(surf.count_u);
            let mut ws = surf
                .weights
                .as_ref()
                .map(|_| Vec::with_capacity(surf.count_u));
            for i in 0..surf.count_u {
                let idx = i.checked_mul(surf.count_v)?;
                poles.push(*surf.control_points.get(idx)?);
                if let (Some(dst), Some(src)) = (ws.as_mut(), surf.weights.as_ref()) {
                    dst.push(*src.get(idx)?);
                }
            }
            (surf.degree_u, surf.knots_u.clone(), poles, ws)
        }
        3 => {
            let last_v = surf.count_v.checked_sub(1)?;
            let mut poles = Vec::with_capacity(surf.count_u);
            let mut ws = surf
                .weights
                .as_ref()
                .map(|_| Vec::with_capacity(surf.count_u));
            for i in 0..surf.count_u {
                let idx = i.checked_mul(surf.count_v)?.checked_add(last_v)?;
                poles.push(*surf.control_points.get(idx)?);
                if let (Some(dst), Some(src)) = (ws.as_mut(), surf.weights.as_ref()) {
                    dst.push(*src.get(idx)?);
                }
            }
            (surf.degree_u, surf.knots_u.clone(), poles, ws)
        }
        _ => return None,
    };
    Some((degree, knots, poles, weights))
}
