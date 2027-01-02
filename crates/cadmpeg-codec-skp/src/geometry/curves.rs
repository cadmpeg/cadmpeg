// SPDX-License-Identifier: Apache-2.0
//! Support curve ordering, composite polyline emission, and conic fitting.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, EllipseCurve, OrderedMajorRadius, PrincipalAxes,
};
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, Curve, CurveGeometry,
    SolvedCurveGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3};
use cadmpeg_ir::{SourceGeometryRole, SourceObjectAssociation};

use super::face::{PreparedEdge, MIN_NORM};
use super::DefEmitter;
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{ArcParams, EdgeIdx, VertexIdx, MM_PER_INCH};

/// Relative tolerance for recognizing an arc frame as circular.
const CIRCLE_AXIS_REL_TOL: f64 = 1.0e-6;

/// Relative tolerance for checking curve vertices against a stored conic frame.
const CONIC_FIT_REL_TOL: f64 = 1.0e-4;

/// Minimum minor-to-major radius ratio admitted for an analytic ellipse.
const MIN_ELLIPSE_RATIO: f64 = 1.0e-12;

/// Tolerance for classifying an arc angle sweep as zero or a full turn.
const FULL_TURN_ANGLE_TOL: f64 = 1.0e-6;
const ZERO_SWEEP_ANGLE_TOL: f64 = 1.0e-9;

/// Bytes charged per emitted support curve record.
const BYTES_PER_SUPPORT_CURVE: u64 = 160;

pub(super) fn emit_support_curves(
    emitter: &mut DefEmitter<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let curve_count = emitter.def.curves.len();
    if curve_count == 0 {
        return Ok(());
    }
    let count_u64 = u64_from_index(curve_count);
    let est_bytes = count_u64
        .checked_mul(BYTES_PER_SUPPORT_CURVE)
        .ok_or_else(|| CodecError::Malformed("support curve byte estimate overflow".to_owned()))?;
    emitter
        .ctx
        .charge_entities(count_u64, "skp support curves")?;
    emitter.ctx.retain_bytes(est_bytes, "skp support curves")?;

    let def_key = emitter.def_key;
    for skp_curve in &emitter.def.curves {
        let raw_edges = skp_curve.edges.slice(&emitter.def.curve_edges);
        if raw_edges.is_empty() {
            continue;
        }
        let ordered = order_curve_edges(emitter.ctx, raw_edges, &emitter.edges)?;
        let c_id = ids::curve_id(def_key, skp_curve.entity_id);
        let Some(object_id) = NonBlankString::new(format!("d{def_key}-c{}", skp_curve.entity_id))
        else {
            continue;
        };
        let assoc = SourceObjectAssociation {
            geometry_role: Some(SourceGeometryRole::Support),
            ..SourceObjectAssociation::new(cadmpeg_ir::codec_id!("skp"), object_id)
        };

        if let Some(arc) = skp_curve.arc {
            match build_arc_curve(&arc, raw_edges, &emitter.vertex_pts, &emitter.edges) {
                Some((geom, range)) => {
                    ir.geometry.curves.push(Curve {
                        parameter_range: Some(range),
                        source_object: Some(assoc),
                        ..Curve::new(c_id, CurveGeometry::Solved(geom))
                    });
                    continue;
                }
                None => {
                    emitter
                        .losses
                        .push(SkpLossCode::GeometryArcFrameMismatch.note(format!(
                        "arc curve {} in definition {def_key} did not match vertices or frame; \
                         retained as composite polyline",
                        skp_curve.entity_id
                    )));
                }
            }
        }

        emit_composite_polyline(c_id, assoc, &ordered, emitter, ir);
    }
    Ok(())
}

/// Orders curve member edges into connected chains with forward/reverse flags
/// in linear time using precomputed degree-1 seeds and per-vertex cursors.
pub(super) fn order_curve_edges(
    ctx: &DecodeContext,
    edges_in: &[EdgeIdx],
    prepared: &[Option<PreparedEdge>],
) -> Result<Vec<(EdgeIdx, bool, bool)>, CodecError> {
    let valid: Vec<EdgeIdx> = edges_in
        .iter()
        .copied()
        .filter(|e| prepared.get(e.index()).and_then(Option::as_ref).is_some())
        .collect();
    if valid.is_empty() {
        return Ok(Vec::new());
    }
    let mut adj: HashMap<VertexIdx, Vec<usize>> = HashMap::new();
    for (local, e_idx) in valid.iter().enumerate() {
        if let Some(Some(e)) = prepared.get(e_idx.index()) {
            adj.entry(e.start_v).or_default().push(local);
            adj.entry(e.end_v).or_default().push(local);
        }
    }
    let degree_one: Vec<usize> = valid
        .iter()
        .enumerate()
        .filter_map(|(local, e_idx)| {
            let e = prepared.get(e_idx.index())?.as_ref()?;
            let deg_s = adj.get(&e.start_v).map_or(0, Vec::len);
            let deg_e = adj.get(&e.end_v).map_or(0, Vec::len);
            (deg_s == 1 || deg_e == 1).then_some(local)
        })
        .collect();
    let mut adj_cursor: HashMap<VertexIdx, usize> = HashMap::new();
    let mut visited = ctx.alloc_filled(valid.len(), false, "skp curve chain visited")?;
    let mut out = Vec::new();

    // Walk open chains from their degree-1 endpoints first, then remaining cycles/self-loops.
    let mut walk_from = |seed: usize| {
        if visited.get(seed).copied().unwrap_or(true) {
            return;
        }
        let Some(&seed_edge) = valid.get(seed) else {
            return;
        };
        if let Some(flag) = visited.get_mut(seed) {
            *flag = true;
        }
        let Some(first_e) = prepared.get(seed_edge.index()).and_then(Option::as_ref) else {
            return;
        };
        let start_rev = adj.get(&first_e.end_v).map_or(0, Vec::len) == 1
            && adj.get(&first_e.start_v).map_or(0, Vec::len) > 1;
        let mut cur_end = if start_rev {
            first_e.start_v
        } else {
            first_e.end_v
        };
        out.push((seed_edge, !start_rev, true));
        while let Some(list) = adj.get(&cur_end) {
            let cursor = adj_cursor.entry(cur_end).or_insert(0);
            let mut next_opt = None;
            while let Some(&l) = list.get(*cursor) {
                let Some(next_cursor) = cursor.checked_add(1) else {
                    break;
                };
                *cursor = next_cursor;
                if visited.get(l).copied() == Some(false) {
                    next_opt = Some(l);
                    break;
                }
            }
            let Some(next_l) = next_opt else {
                break;
            };
            let Some(&next_edge) = valid.get(next_l) else {
                break;
            };
            if let Some(flag) = visited.get_mut(next_l) {
                *flag = true;
            }
            let Some(ne) = prepared.get(next_edge.index()).and_then(Option::as_ref) else {
                break;
            };
            let same_sense = ne.start_v == cur_end;
            cur_end = if same_sense { ne.end_v } else { ne.start_v };
            out.push((next_edge, same_sense, true));
        }
        if let Some(last) = out.last_mut() {
            last.2 = false;
        }
    };

    for seed in degree_one {
        walk_from(seed);
    }
    for seed in 0..valid.len() {
        walk_from(seed);
    }
    Ok(out)
}

fn emit_composite_polyline(
    curve_id: CurveId,
    assoc: SourceObjectAssociation,
    ordered: &[(EdgeIdx, bool, bool)],
    emitter: &DefEmitter<'_>,
    ir: &mut CadIr,
) {
    let mut segments = Vec::new();
    let mut total_len = 0.0_f64;
    let mut all_continuous = true;
    for (idx, &(e_idx, same_sense, cont_next)) in ordered.iter().enumerate() {
        let Some(Some((_, line_cid))) = emitter.emitted_edges.get(e_idx.index()) else {
            continue;
        };
        let Some(Some(pe)) = emitter.edges.get(e_idx.index()) else {
            continue;
        };
        total_len += pe.len_mm;
        let is_last = idx.checked_add(1) == Some(ordered.len());
        let transition = if cont_next || is_last {
            CompositeCurveTransition::Continuous
        } else {
            all_continuous = false;
            CompositeCurveTransition::Discontinuous
        };
        segments.push(CompositeCurveSegment {
            curve: line_cid.clone(),
            same_sense,
            transition,
        });
    }
    let Ok(segments) = CompositeCurveSegments::try_from(segments) else {
        return;
    };
    let parameter_range = all_continuous
        .then(|| IncreasingParameterInterval::new([0.0, total_len]))
        .flatten();
    ir.geometry.curves.push(Curve {
        parameter_range,
        source_object: Some(assoc),
        ..Curve::new(
            curve_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments,
                self_intersect: None,
            }),
        )
    });
}

fn build_arc_curve(
    arc: &ArcParams,
    raw_edges: &[EdgeIdx],
    vertex_pts: &[Option<Point3>],
    edges: &[Option<PreparedEdge>],
) -> Option<(SolvedCurveGeometry, IncreasingParameterInterval)> {
    let [cx, cy, cz] = arc.center;
    let [xx, xy, xz] = arc.x_axis;
    let [yx, yy, yz] = arc.y_axis;
    let [nx, ny, nz] = arc.normal;
    let center_in = Point3::new(cx, cy, cz);
    let raw_x_in = Vector3::new(xx, xy, xz);
    let raw_y_in = Vector3::new(yx, yy, yz);
    let n_in = Vector3::new(nx, ny, nz);
    if ![
        center_in.x,
        center_in.y,
        center_in.z,
        raw_x_in.x,
        raw_x_in.y,
        raw_x_in.z,
        raw_y_in.x,
        raw_y_in.y,
        raw_y_in.z,
        n_in.x,
        n_in.y,
        n_in.z,
        arc.radius,
        arc.start_angle,
        arc.end_angle,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }

    let raw_x_len = raw_x_in.norm();
    let raw_y_len = raw_y_in.norm();
    if raw_x_len <= MIN_NORM || raw_y_len <= MIN_NORM {
        return None;
    }
    // Readers may store either scaled conjugate axes (|x| = rx, |y| = ry) or
    // unit axes paired with `radius` and optional `minor_radius`.
    let (x_in, y_in) = if raw_x_in.is_unit_within(CIRCLE_AXIS_REL_TOL)
        && raw_y_in.is_unit_within(CIRCLE_AXIS_REL_TOL)
        && arc.radius > MIN_NORM
    {
        let ry = arc
            .minor_radius
            .filter(|r| r.is_finite() && *r > MIN_NORM)
            .unwrap_or(arc.radius);
        (raw_x_in.scale(arc.radius), raw_y_in.scale(ry))
    } else {
        (raw_x_in, raw_y_in)
    };
    let x_len_in = x_in.norm();
    let y_len_in = y_in.norm();
    let max_axis_in = x_len_in.max(y_len_in);
    let fit_tol_in = CONIC_FIT_REL_TOL * max_axis_in.max(1.0);

    let is_circle = arc.radius > MIN_NORM
        && (x_len_in - arc.radius).abs() <= CIRCLE_AXIS_REL_TOL * arc.radius
        && (y_len_in - arc.radius).abs() <= CIRCLE_AXIS_REL_TOL * arc.radius
        && x_in.dot(y_in).abs() <= CIRCLE_AXIS_REL_TOL * arc.radius * arc.radius;

    // Collect vertex positions in inches and detect whether the curve forms a closed cycle.
    let mut deg: HashMap<VertexIdx, usize> = HashMap::new();
    let mut v_seen = HashSet::new();
    let mut pts_in = Vec::new();
    for e_idx in raw_edges {
        let Some(Some(pe)) = edges.get(e_idx.index()) else {
            continue;
        };
        let start_deg = deg.entry(pe.start_v).or_insert(0);
        *start_deg = start_deg.checked_add(1)?;
        let end_deg = deg.entry(pe.end_v).or_insert(0);
        *end_deg = end_deg.checked_add(1)?;
        for vid in [pe.start_v, pe.end_v] {
            if v_seen.insert(vid) {
                let p_mm = vertex_pts.get(vid.index()).and_then(|p| *p)?;
                pts_in.push(Point3::new(
                    p_mm.x / MM_PER_INCH,
                    p_mm.y / MM_PER_INCH,
                    p_mm.z / MM_PER_INCH,
                ));
            }
        }
    }
    if pts_in.is_empty() {
        return None;
    }
    let is_closed_cycle = !deg.is_empty() && deg.values().all(|&d| d == 2);

    let sweep = arc.end_angle - arc.start_angle;
    let is_full_turn = (sweep.abs() < ZERO_SWEEP_ANGLE_TOL && is_closed_cycle)
        || cadmpeg_ir::scalar::is_full_turn(sweep, FULL_TURN_ANGLE_TOL);

    let center_mm = FinitePoint3::new(Point3::new(
        center_in.x * MM_PER_INCH,
        center_in.y * MM_PER_INCH,
        center_in.z * MM_PER_INCH,
    ))?;

    if is_circle {
        let r_in = arc.radius;
        for p in &pts_in {
            let err = (p.vector_from(center_in).norm() - r_in).abs();
            if err > fit_tol_in {
                return None;
            }
        }
        let u_dir = x_in.unit()?;
        let mut axis = x_in.cross(y_in).unit()?;
        let radius_mm = PositiveLength::new(r_in * MM_PER_INCH)?;
        let (a0, a1) = if is_full_turn {
            (0.0, TAU)
        } else if sweep >= 0.0 {
            normalize_increasing_arc(arc.start_angle, arc.end_angle)?
        } else {
            axis = axis.scale(-1.0);
            normalize_increasing_arc(-arc.start_angle, -arc.end_angle)?
        };
        let frame = OrthonormalFrame3::new(axis, u_dir)?;
        let range = IncreasingParameterInterval::new([a0, a1])?;
        return Some((
            SolvedCurveGeometry::Circle(CircleCurve::new(center_mm, frame, radius_mm)),
            range,
        ));
    }

    // General affine arc: verify vertices against the conjugate-axis ellipse.
    let xx = x_in.dot(x_in);
    let xy = x_in.dot(y_in);
    let yy = y_in.dot(y_in);
    let det = xx * yy - xy * xy;
    if det <= 1.0e-24 {
        return None;
    }
    for p in &pts_in {
        let rel = p.vector_from(center_in);
        let px = rel.dot(x_in);
        let py = rel.dot(y_in);
        let u = (yy * px - xy * py) / det;
        let w = (-xy * px + xx * py) / det;
        let rad = u.hypot(w);
        let err = if rad > MIN_NORM {
            let sx = x_in.scale(u / rad);
            let sy = y_in.scale(w / rad);
            let proj = Vector3::new(sx.x + sy.x, sx.y + sy.y, sx.z + sy.z);
            Vector3::new(rel.x - proj.x, rel.y - proj.y, rel.z - proj.z).norm()
        } else {
            max_axis_in
        };
        if err > fit_tol_in {
            return None;
        }
    }

    let principal = PrincipalAxes::of_conjugate(x_in, y_in);
    let mut major = principal.major;
    let mut minor = principal.minor;
    let mut phase = principal.phase;
    let mut major_len_in = major.norm();
    let mut minor_len_in = minor.norm();
    if minor_len_in > major_len_in {
        let old_major = major;
        major = minor;
        minor = old_major.scale(-1.0);
        std::mem::swap(&mut major_len_in, &mut minor_len_in);
        phase += std::f64::consts::FRAC_PI_2;
    }
    if major_len_in <= MIN_NORM || minor_len_in / major_len_in < MIN_ELLIPSE_RATIO {
        return None;
    }
    let major_dir = major.unit()?;
    let mut axis = major.cross(minor).unit()?;
    let major_mm = PositiveLength::new(major_len_in * MM_PER_INCH)?;
    let minor_mm = PositiveLength::new(minor_len_in * MM_PER_INCH)?;
    let radii = OrderedMajorRadius::new(major_mm, minor_mm)?;
    let (a0, a1) = if is_full_turn {
        (0.0, TAU)
    } else if sweep >= 0.0 {
        normalize_increasing_arc(arc.start_angle - phase, arc.end_angle - phase)?
    } else {
        axis = axis.scale(-1.0);
        normalize_increasing_arc(-(arc.start_angle - phase), -(arc.end_angle - phase))?
    };
    let frame = OrthonormalFrame3::new(axis, major_dir)?;
    let range = IncreasingParameterInterval::new([a0, a1])?;
    Some((
        SolvedCurveGeometry::Ellipse(EllipseCurve::new(center_mm, frame, radii)),
        range,
    ))
}

fn normalize_increasing_arc(start: f64, end: f64) -> Option<(f64, f64)> {
    let span = end - start;
    if !span.is_finite() || span <= 0.0 || span > TAU + FULL_TURN_ANGLE_TOL {
        return None;
    }
    let raw_base = f64::rem_euclid(start, TAU);
    let base = if raw_base >= TAU { 0.0 } else { raw_base };
    Some((base, base + span))
}
