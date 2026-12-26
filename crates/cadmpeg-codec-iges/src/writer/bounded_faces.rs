// SPDX-License-Identifier: Apache-2.0
//! Faces with unclassified loops for an IGES version that defines no Bounded
//! Surface (Type 143). A Trimmed Surface (Type 144) names one outer boundary,
//! so the writer classifies the loops first.

use super::degrade::ends_the_write;
use super::{boundary_coedge, TopologyIndex};
use crate::loss::IgesLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, pcurve_uv};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::LoopId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Face, FaceBoundary, FaceLoops, Loop, Sense};
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// The equal steps in which an edge or a parameter curve is sampled for the
/// polygon of its loop.
const CURVE_STEPS: u32 = 32;

/// The largest gap between two parameter curves of a closed loop, as a part
/// of the parameter extent of the loop. A gap of a whole turn is larger.
const PARAMETER_JOIN_RATIO: f64 = 1.0e-3;

/// The document with the loops of each unclassified face classified, where
/// `version` defines no Type 143: the only loop of a face is its outer loop,
/// and of several loops the outer loop encloses each other one, on a plane or
/// in the parameters of another support.
/// A `writer.loop-classification-assumed` note names each such face. A face
/// whose outer loop this rule does not give keeps its loops unclassified.
pub(super) fn classified_loops<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    version: crate::IgesVersion,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let unclassified = |face: &Face| {
        matches!(
            face.loops.boundary(),
            Some(FaceBoundary::Unspecified([_, ..]))
        )
    };
    if version.defines_bounded_surfaces() || !ir.geometry.faces.iter().any(unclassified) {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let index = TopologyIndex::new(ir);
    let mut outer_loops = BTreeMap::new();
    for face in &ir.geometry.faces {
        let Some(FaceBoundary::Unspecified(loops)) = face.loops.boundary() else {
            continue;
        };
        if let Some(outer) = outer_loop(ctx, &index, face, loops)? {
            outer_loops.insert(face.id.clone(), outer);
        }
    }
    let mut classified = ir.clone();
    let mut losses = Vec::new();
    for face in &mut classified.geometry.faces {
        let Some(outer) = outer_loops.get(&face.id) else {
            continue;
        };
        let inner = face
            .loops
            .stated()
            .filter(|loop_id| *loop_id != outer)
            .cloned()
            .collect::<Vec<_>>();
        losses.push(IgesLossCode::WriterLoopClassificationAssumed.note(format!(
            "IGES {} defines no Bounded Surface (Type 143) for face {}: it is written as a \
             Type 144 with outer loop {outer} and {} inner loop(s), which the document does \
             not classify",
            version.name(),
            face.id,
            inner.len()
        )));
        face.loops = FaceLoops::classified(outer.clone(), inner);
    }
    Ok((Cow::Owned(classified), losses))
}

/// The outer loop of `face` among its unclassified `loops`.
fn outer_loop(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    face: &Face,
    loops: &[LoopId],
) -> Result<Option<LoopId>, CodecError> {
    if let [only] = loops {
        return Ok(Some(only.clone()));
    }
    let Some(surface) = index.surfaces.get(face.surface.as_str()).copied() else {
        return Ok(None);
    };
    let mut polygons = Vec::new();
    for loop_id in loops {
        let Some(loop_) = index.loops.get(loop_id.as_str()).copied() else {
            return Ok(None);
        };
        let polygon = match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
                plane_polygon(ctx, index, plane, loop_)
            }
            _ => parameter_polygon(ctx, index, loop_),
        };
        match polygon {
            Ok(Some(polygon)) => polygons.push((loop_id, doubled_area(&polygon), polygon)),
            Ok(None) => return Ok(None),
            Err(error) if ends_the_write(&error) => return Err(error),
            Err(_) => return Ok(None),
        }
    }
    let Some((outer, area, polygon)) = polygons
        .iter()
        .max_by(|(_, left, _), (_, right, _)| left.total_cmp(right))
    else {
        return Ok(None);
    };
    let encloses_the_rest = polygons
        .iter()
        .filter(|(loop_id, _, _)| loop_id != outer)
        .all(|(_, other_area, other)| {
            area.is_finite() && *other_area > 0.0 && other_area < area && encloses(polygon, other)
        });
    Ok(encloses_the_rest.then(|| (*outer).clone()))
}

/// The polygon of `loop_` in the frame of `plane`, with each curved edge
/// sampled in [`CURVE_STEPS`] steps; `None` where an edge has no finite point.
fn plane_polygon(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    plane: &PlaneSurface,
    loop_: &Loop,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let origin = plane.origin().get();
    let u_axis = *plane.frame().reference().as_raw();
    let v_axis = plane.frame().axis().as_raw().cross(u_axis);
    let on_plane = |point: Point3| {
        let offset = point.vector_from(origin);
        Point2::new(offset.dot(u_axis), offset.dot(v_axis))
    };
    let mut points = Vec::new();
    for coedge_id in loop_.coedges() {
        let carrier = boundary_coedge(ctx, index, loop_, coedge_id)?;
        let [start, end] = carrier.span.range.get();
        let (first, from, to) = match carrier.coedge.sense {
            Sense::Forward => (carrier.span.start, start, end),
            Sense::Reversed => (carrier.span.end, end, start),
        };
        points.push(on_plane(first));
        if matches!(
            carrier.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ) {
            continue;
        }
        for step in 1..CURVE_STEPS {
            let Some(point) = finite_or_refusal(curve_point(
                EvaluationAdmission::Write(ctx),
                &carrier.geometry,
                stepped(from, to, step),
            ))?
            else {
                return Ok(None);
            };
            points.push(on_plane(point.get()));
        }
    }
    Ok(Some(points))
}

/// The polygon of `loop_` in the parameters of its support; `None` where a
/// coedge states no parameter curve, or where the parameter curves do not
/// close, as those of a loop about a periodic support do not.
fn parameter_polygon(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    loop_: &Loop,
) -> Result<Option<Vec<Point2>>, CodecError> {
    let mut chains = Vec::new();
    for coedge_id in loop_.coedges() {
        let Some(coedge) = index.coedges.get(coedge_id.as_str()).copied() else {
            return Ok(None);
        };
        let mut chain = Vec::new();
        for use_ in &coedge.pcurves {
            let Some(pcurve) = index.pcurves.get(use_.pcurve.as_str()).copied() else {
                return Ok(None);
            };
            let range = match (use_.parameter_range, pcurve.parameter_range()) {
                (Some(range), _) => range.endpoints(),
                (None, Some(range)) => range.get(),
                (None, None) => return Ok(None),
            };
            for step in 0..=CURVE_STEPS {
                let Some(point) = finite_or_refusal(pcurve_uv(
                    EvaluationAdmission::Write(ctx),
                    &pcurve.geometry,
                    stepped(range[0], range[1], step),
                ))?
                else {
                    return Ok(None);
                };
                chain.push(point.get());
            }
        }
        if chain.is_empty() {
            return Ok(None);
        }
        chains.push(chain);
    }
    Ok([false, true]
        .into_iter()
        .find_map(|reversed| joined(&chains, reversed)))
}

fn stepped(from: f64, to: f64, step: u32) -> f64 {
    (f64::from(step) / f64::from(CURVE_STEPS)).mul_add(to - from, from)
}

/// The closed polygon of `chains`, the first one against its order where
/// `reversed`, and each further one from its end nearer to the chain before
/// it; `None` where two chains, or the last and the first, do not meet.
fn joined(chains: &[Vec<Point2>], reversed: bool) -> Option<Vec<Point2>> {
    let extent = |coordinate: fn(&Point2) -> f64| {
        let [low, high] = chains
            .iter()
            .flatten()
            .map(coordinate)
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| {
                [low.min(value), high.max(value)]
            });
        high - low
    };
    let allowed = PARAMETER_JOIN_RATIO * extent(|point| point.u).max(extent(|point| point.v));
    let gap = |left: &Point2, right: &Point2| (left.u - right.u).hypot(left.v - right.v);
    let mut polygon = Vec::<Point2>::new();
    for chain in chains {
        let (first, last) = (chain.first()?, chain.last()?);
        let backward = match polygon.last() {
            None => reversed,
            Some(end) => {
                let backward = gap(end, last) < gap(end, first);
                if gap(end, if backward { last } else { first }) > allowed {
                    return None;
                }
                backward
            }
        };
        if backward {
            polygon.extend(chain.iter().rev());
        } else {
            polygon.extend(chain);
        }
    }
    (gap(polygon.last()?, polygon.first()?) <= allowed).then_some(polygon)
}

/// The sides of the closed `polygon`.
fn sides(polygon: &[Point2]) -> impl Iterator<Item = (Point2, Point2)> + '_ {
    polygon
        .iter()
        .copied()
        .zip(polygon.iter().copied().cycle().skip(1))
}

/// Twice the area that the closed `polygon` encloses.
fn doubled_area(polygon: &[Point2]) -> f64 {
    let Some(origin) = polygon.first().copied() else {
        return 0.0;
    };
    sides(polygon)
        .map(|(start, end)| {
            (start.u - origin.u) * (end.v - origin.v) - (start.v - origin.v) * (end.u - origin.u)
        })
        .sum::<f64>()
        .abs()
}

fn side_of(from: Point2, to: Point2, point: Point2) -> f64 {
    (to.u - from.u) * (point.v - from.v) - (to.v - from.v) * (point.u - from.u)
}

fn on_side(from: Point2, to: Point2, point: Point2) -> bool {
    side_of(from, to, point) == 0.0
        && (from.u.min(to.u)..=from.u.max(to.u)).contains(&point.u)
        && (from.v.min(to.v)..=from.v.max(to.v)).contains(&point.v)
}

fn inside(polygon: &[Point2], point: Point2) -> bool {
    sides(polygon)
        .filter(|(from, to)| {
            (from.v > point.v) != (to.v > point.v)
                && point.u < (to.u - from.u) * (point.v - from.v) / (to.v - from.v) + from.u
        })
        .count()
        % 2
        == 1
}

/// Whether every side of `other` lies in `polygon`, allowing boundary contact.
fn encloses(polygon: &[Point2], other: &[Point2]) -> bool {
    let mut has_interior = false;
    for (start, end) in sides(other) {
        for (from, to) in sides(polygon) {
            let across = |a: f64, b: f64| (a < 0.0 && b > 0.0) || (a > 0.0 && b < 0.0);
            if on_side(start, end, from) && from != start && from != end {
                return false;
            }
            if across(side_of(from, to, start), side_of(from, to, end))
                && across(side_of(start, end, from), side_of(start, end, to))
            {
                return false;
            }
        }
        let middle = Point2::new(start.u.midpoint(end.u), start.v.midpoint(end.v));
        for point in [start, middle] {
            if sides(polygon).any(|(from, to)| on_side(from, to, point)) {
                continue;
            }
            if !inside(polygon, point) {
                return false;
            }
            has_interior = true;
        }
    }
    has_interior
}

#[cfg(test)]
mod tests;
