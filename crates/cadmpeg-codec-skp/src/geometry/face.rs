// SPDX-License-Identifier: Apache-2.0
//! Face plane validation, loop validation, and winding checks for `skp` geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::point_plane::PointPlane;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::reference::derive_reference_direction;

use crate::loss::SkpLossCode;
use crate::model::{Definition, EdgeIdx, EdgeUse, Face, VertexIdx, MM_PER_INCH};

/// Default CADIR linear tolerance in millimetres.
const DOCUMENT_LINEAR_TOL_MM: f64 = 1.0e-6;

/// `SketchUp` planar modeling tolerance (0.001 in) expressed in millimetres.
const SKP_PLANAR_TOL_MM: f64 = 0.001 * MM_PER_INCH;

/// Minimum acceptable unit-vector norm when normalizing stored normals or axes.
pub(super) const MIN_NORM: f64 = 1.0e-12;

#[derive(Clone, Copy)]
pub(super) struct PreparedEdge {
    pub(super) start_v: VertexIdx,
    pub(super) end_v: VertexIdx,
    pub(super) len_mm: f64,
    pub(super) dir: Vector3,
}

pub(super) struct PreparedLoop {
    pub(super) source_ordinal: u32,
    pub(super) coedges: Vec<(EdgeIdx, bool)>,
    pub(super) points_mm: Vec<Point3>,
}

pub(super) struct PreparedFace {
    pub(super) entity_id: u64,
    pub(super) plane: PlaneSurface,
    pub(super) tolerance_mm: Option<f64>,
    pub(super) loops: Vec<PreparedLoop>,
    pub(super) classified: bool,
    pub(super) dropped_inner: bool,
    pub(super) hidden: bool,
}

type ValidatedLoop = (u32, Vec<(EdgeIdx, bool)>, Vec<Point3>);
type LoopBuild = (Vec<(EdgeIdx, bool)>, Vec<Point3>);

pub(super) fn prepare_face(
    def_key: u64,
    face: &Face,
    def: &Definition,
    vertex_pts: &[Option<Point3>],
    edges: &[Option<PreparedEdge>],
    losses: &mut Vec<LossNote>,
) -> Option<PreparedFace> {
    let raw_loops = face.loops.slice(&def.loops);
    if raw_loops.is_empty() {
        losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
            "face {} in definition {def_key} has no boundary loops",
            face.entity_id
        )));
        return None;
    }

    let mut valid_loops: Vec<ValidatedLoop> = Vec::new();
    let mut dropped_inner = false;

    for (ord, raw_loop) in raw_loops.iter().enumerate() {
        let Ok(ord_u32) = u32::try_from(ord) else {
            losses.push(SkpLossCode::GeometryLoopDropped.note(format!(
                "face {} in definition {def_key} loop ordinal {ord} exceeded u32 range",
                face.entity_id
            )));
            dropped_inner = true;
            continue;
        };
        let uses = raw_loop.edge_uses.slice(&def.edge_uses);
        match validate_loop(uses, def, vertex_pts, edges) {
            Ok((coedges, points_mm)) => valid_loops.push((ord_u32, coedges, points_mm)),
            Err(reason) => {
                if ord == 0 {
                    losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
                        "face {} in definition {def_key} outer loop invalid: {reason}",
                        face.entity_id
                    )));
                    return None;
                }
                dropped_inner = true;
                losses.push(SkpLossCode::GeometryLoopDropped.note(format!(
                    "face {} in definition {def_key} inner loop {ord} dropped: {reason}",
                    face.entity_id
                )));
            }
        }
    }

    let Some((_, _, outer_pts)) = valid_loops.first() else {
        return None;
    };
    let [nx, ny, nz, stored_d_in] = face.plane;
    let stored_n = Vector3::new(nx, ny, nz);
    let mut derived_plane = false;
    let normal =
        if stored_n.norm().is_finite() && stored_n.norm() > MIN_NORM && stored_d_in.is_finite() {
            stored_n.unit()?
        } else if let Some(fitted) = PointPlane::through(outer_pts) {
            derived_plane = true;
            losses.push(SkpLossCode::GeometryPlaneDerived.note(format!(
            "face {} in definition {def_key} had degenerate stored plane; derived from vertices",
            face.entity_id
        )));
            fitted.normal
        } else {
            losses.push(SkpLossCode::GeometryFaceDropped.note(format!(
                "face {} in definition {def_key} has degenerate plane and collinear vertices",
                face.entity_id
            )));
            return None;
        };

    let centroid = mean_point(outer_pts)?;
    let (origin_mm, max_err_mm, flipped_d) = if derived_plane {
        let gap = outer_pts
            .iter()
            .map(|p| p.vector_from(centroid).dot(normal).abs())
            .fold(0.0_f64, f64::max);
        (centroid, gap, false)
    } else {
        let d_mm = stored_d_in * MM_PER_INCH;
        let max_plus = valid_loops
            .iter()
            .flat_map(|(_, _, pts)| pts.iter())
            .map(|p| (normal.dot(Vector3::new(p.x, p.y, p.z)) + d_mm).abs())
            .fold(0.0_f64, f64::max);
        let max_minus = valid_loops
            .iter()
            .flat_map(|(_, _, pts)| pts.iter())
            .map(|p| (normal.dot(Vector3::new(p.x, p.y, p.z)) - d_mm).abs())
            .fold(0.0_f64, f64::max);
        let flipped = max_plus > SKP_PLANAR_TOL_MM && max_minus <= SKP_PLANAR_TOL_MM;
        let effective_err = if flipped { max_minus } else { max_plus };
        let origin = if max_plus > SKP_PLANAR_TOL_MM {
            centroid
        } else {
            let signed_dist = normal.dot(Vector3::new(centroid.x, centroid.y, centroid.z)) + d_mm;
            centroid.translated(normal, -signed_dist)
        };
        (origin, effective_err, flipped)
    };

    if !flipped_d && max_err_mm > SKP_PLANAR_TOL_MM {
        losses.push(SkpLossCode::GeometryFaceOffPlane.note(format!(
            "face {} in definition {def_key} deviates from stored plane by {max_err_mm:.6} mm",
            face.entity_id
        )));
    }
    let tolerance_mm =
        (max_err_mm > DOCUMENT_LINEAR_TOL_MM && max_err_mm.is_finite()).then_some(max_err_mm);

    let u_axis = derive_reference_direction(normal);
    let plane = PlaneSurface::try_new(origin_mm, normal, u_axis).ok()?;

    let mut loops = Vec::new();
    let mut classified = true;
    for (idx, (source_ordinal, coedges, points_mm)) in valid_loops.into_iter().enumerate() {
        let signed_area = polygon_signed_area(&points_mm, normal);
        if idx == 0 {
            if signed_area <= 0.0 {
                classified = false;
            }
        } else if signed_area >= 0.0 {
            classified = false;
        }
        loops.push(PreparedLoop {
            source_ordinal,
            coedges,
            points_mm,
        });
    }
    if !classified {
        losses.push(SkpLossCode::GeometryLoopUnclassified.note(format!(
            "face {} in definition {def_key} loop winding did not match outer-CCW/inner-CW",
            face.entity_id
        )));
    }

    Some(PreparedFace {
        entity_id: face.entity_id,
        plane,
        tolerance_mm,
        loops,
        classified,
        dropped_inner,
        hidden: face.flags.is_hidden(),
    })
}

fn validate_loop(
    uses: &[EdgeUse],
    def: &Definition,
    vertex_pts: &[Option<Point3>],
    edges: &[Option<PreparedEdge>],
) -> Result<LoopBuild, &'static str> {
    if uses.is_empty() {
        return Err("empty loop");
    }
    let mut coedges = Vec::new();
    let mut points = Vec::new();
    let mut first_start: Option<VertexIdx> = None;
    let mut prev_end: Option<VertexIdx> = None;
    for use_ in uses {
        let Some(Some(edge)) = edges.get(use_.edge.index()) else {
            if let Some(raw) = def.edges.get(use_.edge.index()) {
                if raw.start == raw.end {
                    continue;
                }
            }
            return Err("loop references invalid or zero-length edge");
        };
        let (sv, ev) = if use_.reversed {
            (edge.end_v, edge.start_v)
        } else {
            (edge.start_v, edge.end_v)
        };
        let Some(Some(pt)) = vertex_pts.get(sv.index()) else {
            return Err("loop references invalid vertex");
        };
        if let Some(expected) = prev_end {
            if sv != expected {
                return Err("loop has an open joint");
            }
        } else {
            first_start = Some(sv);
        }
        prev_end = Some(ev);
        coedges.push((use_.edge, use_.reversed));
        points.push(*pt);
    }
    if coedges.len() < 3 {
        return Err("loop has fewer than three edges");
    }
    if first_start != prev_end {
        return Err("loop does not close");
    }
    Ok((coedges, points))
}

fn mean_point(points: &[Point3]) -> Option<Point3> {
    let count = f64_from_index(points.len()).filter(|c| *c > 0.0)?;
    let inv = 1.0 / count;
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut sz = 0.0;
    for p in points {
        sx += p.x;
        sy += p.y;
        sz += p.z;
    }
    let pt = Point3::new(sx * inv, sy * inv, sz * inv);
    (pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()).then_some(pt)
}

fn polygon_signed_area(points: &[Point3], normal: Vector3) -> f64 {
    let Some((&origin, rest)) = points.split_first() else {
        return 0.0;
    };
    if rest.len() < 2 {
        return 0.0;
    }
    let mut acc = Vector3::new(0.0, 0.0, 0.0);
    for pair in rest.windows(2) {
        let [a, b] = *pair else {
            continue;
        };
        let u = a.vector_from(origin);
        let v = b.vector_from(origin);
        let cross = u.cross(v);
        acc = Vector3::new(acc.x + cross.x, acc.y + cross.y, acc.z + cross.z);
    }
    0.5 * acc.dot(normal)
}
