// SPDX-License-Identifier: Apache-2.0
//! Disjoint planar face regions.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::planar::segment::{loop_winding, PlanarSegment};
use cadmpeg_ir::math::planar::{
    circle_intersections, circle_touch, line_circle_intersections, line_circle_touch,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;

use crate::decode::analytic::pcurves::{unique_oriented_native_pcurve, NativePcurveCandidates};
use crate::decode::uniqueness::exactly_one;
use crate::topology::HalfEdgeId;

use super::{
    bounded_planar_circle_loop_parameters, parameter_points_agree, vectors_are_parallel,
    NativeCurveEvidence,
};
use crate::decode::analytic::carriers::{
    polygon_strictly_contains, polygon_strictly_contains_polygon,
};

const EPS_REGION: f64 = 1.0e-9;

type Circle = ([f64; 2], f64);

#[derive(Clone, Copy)]
struct CircularArc {
    circle: Circle,
    endpoints: [[f64; 2]; 2],
    midpoint: [f64; 2],
    span: f64,
}

struct OuterRegion {
    edges: Vec<PlanarSegment>,
    bounds: [[f64; 2]; 2],
}

struct ProjectedRing {
    polygon: Vec<[f64; 2]>,
    world: Vec<[Point3; 2]>,
}

fn projected_ring(
    lp: &crate::topology::Loop,
    surface: &SurfaceGeometry,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<ProjectedRing> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
        return None;
    };
    let normal = plane.frame().axis().as_raw();
    let origin = plane.origin().get();
    let mut polygon = Vec::new();
    let mut world = Vec::new();
    let mut projected = Vec::new();
    for edge in lp.half_edges() {
        let binding = incidence.get(edge)?;
        let mut segment = [Point3::new(0.0, 0.0, 0.0); 2];
        let mut uv = [[0.0; 2]; 2];
        for ((point, param), vertex) in segment
            .iter_mut()
            .zip(&mut uv)
            .zip([binding.start_vertex_id, binding.end_vertex_id?])
        {
            *point = Point3::from(*vertices.get(&vertex.get())?);
            let delta = point.vector_from(origin);
            (delta.dot(*normal).abs() <= EPS_REGION * delta.norm().max(1.0)).then_some(())?;
            let value = cadmpeg_ir::eval::analytic_surface_parameters(surface, *point)?.get();
            *param = [value.u, value.v];
        }
        polygon.push(uv[0]);
        projected.push(uv);
        world.push(segment);
    }
    if projected.iter().enumerate().any(|(index, segment)| {
        !parameter_points_agree(segment[1], projected[(index + 1) % projected.len()][0])
    }) {
        return None;
    }
    Some(ProjectedRing { polygon, world })
}

impl CircularArc {
    fn turn(&self) -> f64 {
        let center = self.circle.0;
        let [first, middle] = [self.endpoints[0], self.midpoint]
            .map(|point| [point[0] - center[0], point[1] - center[1]]);
        first[0].mul_add(middle[1], -first[1] * middle[0]).signum()
    }

    fn segment(&self, radius: PositiveLength) -> PlanarSegment {
        let center = self.circle.0;
        let start = (self.endpoints[0][1] - center[1]).atan2(self.endpoints[0][0] - center[0]);
        PlanarSegment::Arc {
            center: point2(center),
            radius,
            start_angle: start,
            end_angle: start + self.turn() * self.span,
        }
    }
}

fn arc_contains(arc: &CircularArc, point: [f64; 2]) -> bool {
    if arc
        .endpoints
        .iter()
        .any(|end| parameter_points_agree(point, *end))
    {
        return true;
    }
    let center = arc.circle.0;
    let reference = [
        arc.endpoints[0][0] - center[0],
        arc.endpoints[0][1] - center[1],
    ];
    let radial = [point[0] - center[0], point[1] - center[1]];
    let orientation = arc.turn();
    let sine = orientation * reference[0].mul_add(radial[1], -reference[1] * radial[0]);
    let cosine = reference[0].mul_add(radial[0], reference[1] * radial[1]);
    if orientation == 0.0 || !sine.is_finite() || !cosine.is_finite() {
        return true;
    }
    sine.atan2(cosine).rem_euclid(std::f64::consts::TAU) <= arc.span + EPS_REGION
}

fn segment_arc_crosses(start: [f64; 2], end: [f64; 2], arc: &CircularArc) -> bool {
    let (center, radius) = arc.circle;
    let length = (end[0] - start[0]).hypot(end[1] - start[1]);
    if !length.is_finite() || length <= 0.0 {
        return true;
    }
    let scale = radius.max(length).max(1.0);
    let contact = EPS_REGION * scale * scale / (2.0 * radius);
    let dir = [(end[0] - start[0]) / length, (end[1] - start[1]) / length];
    let rel = [center[0] - start[0], center[1] - start[1]];
    let perp = (rel[0] * dir[1] - rel[1] * dir[0]).abs();
    if (perp - radius).abs() <= contact {
        let foot_t = (rel[0] * dir[0] + rel[1] * dir[1]) / length;
        let foot = [
            start[0] + foot_t * (end[0] - start[0]),
            start[1] + foot_t * (end[1] - start[1]),
        ];
        let tangent_span = (2.0 * radius * contact).sqrt().max(EPS_REGION * scale);
        let shared_tangent_endpoint = [start, end].into_iter().any(|seg_end| {
            arc.endpoints.iter().any(|arc_end| {
                parameter_points_agree(seg_end, *arc_end)
                    && (foot[0] - seg_end[0]).hypot(foot[1] - seg_end[1]) <= tangent_span
            })
        });
        if shared_tangent_endpoint {
            return false;
        }
    }
    let [start, end, center] = [start, end, center].map(point2);
    let crosses = |(parameter, point): (FiniteReal, FinitePoint2)| {
        let point = coordinates(point);
        (-EPS_REGION..=1.0 + EPS_REGION).contains(&parameter.get())
            && !arc
                .endpoints
                .iter()
                .any(|allowed| parameter_points_agree(point, *allowed))
            && arc_contains(arc, point)
    };
    line_circle_intersections(start, end, center, radius).map_or_else(
        || line_circle_touch(start, end, center, radius, contact).is_some_and(crosses),
        |crossings| crossings.into_iter().any(crosses),
    )
}

fn strict_arc_contains(arc: &CircularArc, point: [f64; 2]) -> bool {
    if arc
        .endpoints
        .iter()
        .any(|end| parameter_points_agree(point, *end))
    {
        return false;
    }
    let center = arc.circle.0;
    let reference = [
        arc.endpoints[0][0] - center[0],
        arc.endpoints[0][1] - center[1],
    ];
    let radial = [point[0] - center[0], point[1] - center[1]];
    let orientation = arc.turn();
    let sine = orientation * reference[0].mul_add(radial[1], -reference[1] * radial[0]);
    let cosine = reference[0].mul_add(radial[0], reference[1] * radial[1]);
    if orientation == 0.0 || !sine.is_finite() || !cosine.is_finite() {
        return true;
    }
    let angle = sine.atan2(cosine).rem_euclid(std::f64::consts::TAU);
    angle > EPS_REGION && angle < arc.span - EPS_REGION
}

fn arcs_cross(first: &CircularArc, second: &CircularArc) -> bool {
    let (a, ar) = first.circle;
    let (b, br) = second.circle;
    let distance = (b[0] - a[0]).hypot(b[1] - a[1]);
    let tolerance = EPS_REGION * ar.max(br).max(distance).max(1.0);
    if !distance.is_finite() {
        return true;
    }
    if distance <= tolerance {
        if (ar - br).abs() > tolerance {
            return false;
        }
        return parameter_points_agree(first.midpoint, second.midpoint)
            || strict_arc_contains(first, second.midpoint)
            || strict_arc_contains(second, first.midpoint)
            || second
                .endpoints
                .iter()
                .any(|endpoint| strict_arc_contains(first, *endpoint))
            || first
                .endpoints
                .iter()
                .any(|endpoint| strict_arc_contains(second, *endpoint));
    }
    let shared_endpoint = |point: [f64; 2]| {
        [first, second].iter().all(|arc| {
            arc.endpoints
                .iter()
                .any(|end| parameter_points_agree(point, *end))
        })
    };
    let [a, b] = [a, b].map(point2);
    let Some(crossings) = circle_intersections(a, ar, b, br) else {
        return true;
    };
    let touch = crossings
        .iter()
        .all(Option::is_none)
        .then(|| circle_touch(a, ar, b, br, tolerance))
        .flatten();
    crossings
        .into_iter()
        .chain([touch])
        .flatten()
        .map(coordinates)
        .any(|point| {
            !shared_endpoint(point) && arc_contains(first, point) && arc_contains(second, point)
        })
}

fn point2([u, v]: [f64; 2]) -> Point2 {
    Point2::new(u, v)
}

fn coordinates(point: FinitePoint2) -> [f64; 2] {
    let Point2 { u, v } = point.get();
    [u, v]
}

pub(super) fn simple_polygon(polygon: &[[f64; 2]]) -> bool {
    if polygon.len() < 3 || polygon.iter().flatten().any(|value| !value.is_finite()) {
        return false;
    }
    let scale = polygon
        .iter()
        .flatten()
        .map(|value| value.abs())
        .fold(1.0, f64::max);
    let tolerance = EPS_REGION * scale;
    for i in 0..polygon.len() {
        let a = Point2::new(polygon[i][0], polygon[i][1]);
        let b = Point2::new(
            polygon[(i + 1) % polygon.len()][0],
            polygon[(i + 1) % polygon.len()][1],
        );
        let length = (b.u - a.u).hypot(b.v - a.v);
        if !length.is_finite() || length <= tolerance {
            return false;
        }
        let c = Point2::new(
            polygon[(i + 2) % polygon.len()][0],
            polygon[(i + 2) % polygon.len()][1],
        );
        let first = [b.u - a.u, b.v - a.v];
        let second = [c.u - b.u, c.v - b.v];
        let turn = first[0] * second[1] - first[1] * second[0];
        let along = first[0] * second[0] + first[1] * second[1];
        if !turn.is_finite()
            || !along.is_finite()
            || (turn.abs() <= tolerance * first[0].hypot(first[1]).max(second[0].hypot(second[1]))
                && along < 0.0)
        {
            return false;
        }
        for j in i + 1..polygon.len() {
            if j == i + 1 || (i == 0 && j + 1 == polygon.len()) {
                continue;
            }
            let c = Point2::new(polygon[j][0], polygon[j][1]);
            let d = Point2::new(
                polygon[(j + 1) % polygon.len()][0],
                polygon[(j + 1) % polygon.len()][1],
            );
            if cadmpeg_ir::math::planar::segments_intersect(a, b, c, d, tolerance) {
                return false;
            }
        }
    }
    true
}

fn outer_region(
    lp: &crate::topology::Loop,
    surface: &SurfaceGeometry,
    polygon: &[[f64; 2]],
    world: &[[Point3; 2]],
    evidence: NativeCurveEvidence<'_>,
) -> Option<OuterRegion> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
        return None;
    };
    let two_arc_loop = polygon.len() == 2;
    if two_arc_loop {
        (!parameter_points_agree(polygon[0], polygon[1])).then_some(())?;
    } else {
        simple_polygon(polygon).then_some(())?;
    }
    let mut bounds = cadmpeg_ir::math::planar::bounds(polygon);
    let edge_curves: Vec<_> = lp
        .half_edges()
        .iter()
        .map(|half_edge| evidence.model_curve(half_edge.curve_id))
        .collect::<Option<_>>()?;
    let mut edges = Vec::with_capacity(polygon.len());
    let mut arcs = Vec::new();
    for (index, curve) in edge_curves.iter().enumerate() {
        let geometry = evidence.source_carriers.curve_geometry(curve);
        match geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                let origin = line.origin().get();
                let direction = *line.direction().as_raw();
                for point in world[index] {
                    let delta = point.vector_from(origin);
                    (delta.cross(direction).norm() <= EPS_REGION * delta.norm().max(1.0))
                        .then_some(())?;
                }
                let next = (index + 1) % polygon.len();
                edges.push(PlanarSegment::Line {
                    start: point2(polygon[index]),
                    end: point2(polygon[next]),
                });
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                let normal = plane.frame().axis().as_raw();
                let center = circle.center().get();
                let delta = center.vector_from(plane.origin().get());
                (vectors_are_parallel(*circle.frame().axis().as_raw(), *normal)
                    && delta.dot(*normal).abs() <= EPS_REGION * delta.norm().max(1.0))
                .then_some(())?;
                let [start, end] = curve.parameter_range?.endpoints();
                let span = (end - start).abs();
                (span > EPS_REGION && span < std::f64::consts::TAU - EPS_REGION).then_some(())?;
                let reference = circle.frame().reference().as_raw();
                let transverse = circle.frame().axis().as_raw().cross(*reference);
                let project = |angle: f64| {
                    let radial = reference.scale(angle.cos()) + transverse.scale(angle.sin());
                    let point = center.translated(radial, circle.radius().get());
                    let uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
                    Some([uv.u, uv.v])
                };
                let first = project(start)?;
                let last = project(end)?;
                let next = (index + 1) % polygon.len();
                let runs = |from, to| {
                    parameter_points_agree(from, polygon[index])
                        && parameter_points_agree(to, polygon[next])
                };
                let endpoints = if runs(first, last) {
                    [first, last]
                } else {
                    runs(last, first).then_some([last, first])?
                };
                let middle = project(start.midpoint(end))?;
                let center = cadmpeg_ir::eval::analytic_surface_parameters(surface, center)?.get();
                let carrier = ([center.u, center.v], circle.radius().get());
                let bounded_arc = CircularArc {
                    circle: carrier,
                    endpoints,
                    midpoint: middle,
                    span,
                };
                arcs.iter()
                    .all(|previous| !arcs_cross(previous, &bounded_arc))
                    .then_some(())?;
                for (other, point) in polygon.iter().enumerate() {
                    if other == index
                        || matches!(
                            evidence.source_carriers.curve_geometry(edge_curves[other]),
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
                        )
                    {
                        continue;
                    }
                    let after = (other + 1) % polygon.len();
                    if segment_arc_crosses(*point, polygon[after], &bounded_arc) {
                        return None;
                    }
                }
                let [lower, upper] = &mut bounds;
                for point in [first, last] {
                    for axis in 0..2 {
                        lower[axis] = lower[axis].min(point[axis]);
                        upper[axis] = upper[axis].max(point[axis]);
                    }
                }
                for direction in [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]] {
                    let point = [
                        carrier.0[0] + carrier.1 * direction[0],
                        carrier.0[1] + carrier.1 * direction[1],
                    ];
                    if arc_contains(&bounded_arc, point) {
                        for axis in 0..2 {
                            lower[axis] = lower[axis].min(point[axis]);
                            upper[axis] = upper[axis].max(point[axis]);
                        }
                    }
                }
                arcs.push(bounded_arc);
                edges.push(bounded_arc.segment(circle.radius()));
            }
            _ => return None,
        }
    }
    if two_arc_loop {
        if arcs.len() != 2 || parameter_points_agree(arcs[0].midpoint, arcs[1].midpoint) {
            return None;
        }
        let probe = [
            0.5 * (arcs[0].midpoint[0] + arcs[1].midpoint[0]),
            0.5 * (arcs[0].midpoint[1] + arcs[1].midpoint[1]),
        ];
        if parameter_points_agree(probe, arcs[0].midpoint)
            || parameter_points_agree(probe, arcs[1].midpoint)
        {
            return None;
        }
    }
    Some(OuterRegion { edges, bounds })
}

fn region_strictly_contains_circle(region: &OuterRegion, circle: Circle) -> bool {
    let (center, radius) = circle;
    if center.iter().any(|value| !value.is_finite()) || !radius.is_finite() || radius <= 0.0 {
        return false;
    }
    let scale = region
        .edges
        .iter()
        .flat_map(|edge| match edge {
            PlanarSegment::Line { start, end } => [start.u, start.v, end.u, end.v],
            PlanarSegment::Arc { center, radius, .. } => [
                center.u + radius.get(),
                center.v + radius.get(),
                center.u - radius.get(),
                center.v - radius.get(),
            ],
        })
        .chain([center[0], center[1], radius])
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    let margin = radius + EPS_REGION * scale;
    let center = point2(center);
    region
        .edges
        .iter()
        .all(|edge| edge.distance(center) > margin)
        && loop_winding(center, region.edges.iter().copied()) != 0
}

fn chord_arc_outer_region(polygon: &[[f64; 2]], conservative: &[[f64; 2]]) -> Option<OuterRegion> {
    crate::decode::sweep::revolution_cap::convex_polygon_contains_circles(polygon, &[])
        .then_some(())?;
    let bounds = cadmpeg_ir::math::planar::bounds(conservative);
    let edges = polygon
        .iter()
        .enumerate()
        .map(|(index, point)| PlanarSegment::Line {
            start: point2(*point),
            end: point2(polygon[(index + 1) % polygon.len()]),
        })
        .collect();
    Some(OuterRegion { edges, bounds })
}

pub(super) fn disjoint_planar_regions<'a>(
    two_chart_pcurves: &[crate::curve::TwoChartPcurveSamples],
    loops: &[&'a crate::topology::Loop],
    face: (u32, &SurfaceGeometry),
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<Vec<Vec<&'a crate::topology::Loop>>> {
    planar_regions(two_chart_pcurves, loops, face, incidence, vertices, false)
}

/// Splits a planar face that carries a nested loop with the same winding as
/// its outer loop into independent regions.
pub(super) fn nested_planar_regions<'a>(
    two_chart_pcurves: &[crate::curve::TwoChartPcurveSamples],
    loops: &[&'a crate::topology::Loop],
    face: (u32, &SurfaceGeometry),
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    vertices: &BTreeMap<u32, [f64; 3]>,
) -> Option<Vec<Vec<&'a crate::topology::Loop>>> {
    planar_regions(two_chart_pcurves, loops, face, incidence, vertices, true)
}

fn planar_regions<'a>(
    two_chart_pcurves: &[crate::curve::TwoChartPcurveSamples],
    loops: &[&'a crate::topology::Loop],
    face: (u32, &SurfaceGeometry),
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    vertices: &BTreeMap<u32, [f64; 3]>,
    nested_only: bool,
) -> Option<Vec<Vec<&'a crate::topology::Loop>>> {
    let (face_id, surface) = face;
    if !matches!(
        surface,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ) || loops.len() < 2
    {
        return None;
    }
    let project = |point: [f64; 3]| -> Option<[f64; 2]> {
        let value =
            cadmpeg_ir::eval::analytic_surface_parameters(surface, Point3::from(point))?.get();
        Some([value.u, value.v])
    };
    let mut polygons = Vec::with_capacity(loops.len());
    for lp in loops {
        let mut polygon: Vec<[f64; 2]> = Vec::new();
        for edge in lp.half_edges() {
            let binding = incidence.get(edge)?;
            let start_id = binding.start_vertex_id.get();
            let end_id = binding.end_vertex_id.map(std::num::NonZero::get)?;
            let start = project(*vertices.get(&start_id)?)?;
            let end = project(*vertices.get(&end_id)?)?;
            polygon.push(start);
            let samples = two_chart_pcurves
                .iter()
                .filter(|record| record.curve_id == edge.curve_id)
                .filter_map(|record| {
                    let slot = record.faces.iter().position(|face| *face == face_id)?;
                    Some(
                        record
                            .samples
                            .iter()
                            .map(|sample| sample[slot])
                            .collect::<Vec<_>>(),
                    )
                })
                .find(|samples| {
                    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
                        return false;
                    };
                    samples.len() >= 2
                        && ((parameter_points_agree(*first, start)
                            && parameter_points_agree(*last, end))
                            || (parameter_points_agree(*first, end)
                                && parameter_points_agree(*last, start)))
                });
            if let Some(mut samples) = samples {
                if parameter_points_agree(samples[0], end) {
                    samples.reverse();
                }
                polygon.extend_from_slice(&samples[1..samples.len() - 1]);
            }
        }
        if !simple_polygon(&polygon) {
            return None;
        }
        polygons.push(polygon);
    }
    let groups = group_planar_polygons(&polygons, nested_only)?;
    Some(
        groups
            .into_iter()
            .map(|group| group.into_iter().map(|index| loops[index]).collect())
            .collect(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PointSide {
    Inside,
    Outside,
    Boundary,
}

fn polygon_point_side(polygon: &[[f64; 2]], point: [f64; 2]) -> PointSide {
    let scale = polygon
        .iter()
        .chain(std::iter::once(&point))
        .flatten()
        .map(|value| value.abs())
        .fold(1.0_f64, f64::max);
    let tolerance = EPS_REGION * scale;
    for (index, start) in polygon.iter().enumerate() {
        let end = polygon[(index + 1) % polygon.len()];
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let length = dx.hypot(dy);
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        let cross = ((point[0] - start[0]) * dy - (point[1] - start[1]) * dx).abs();
        let along = (point[0] - start[0]) * dx + (point[1] - start[1]) * dy;
        if cross <= tolerance * length
            && along >= -tolerance * length
            && along <= length * length + tolerance * length
        {
            return PointSide::Boundary;
        }
    }
    if polygon_strictly_contains(polygon, point) {
        PointSide::Inside
    } else {
        PointSide::Outside
    }
}

fn unshared_points_and_midpoints(polygon: &[[f64; 2]], other: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut points = Vec::new();
    for (index, point) in polygon.iter().enumerate() {
        if !other
            .iter()
            .any(|other| parameter_points_agree(*point, *other))
        {
            points.push(*point);
        }
        let next = polygon[(index + 1) % polygon.len()];
        points.push([0.5 * (point[0] + next[0]), 0.5 * (point[1] + next[1])]);
    }
    points
}

fn uniform_side(points: &[[f64; 2]], polygon: &[[f64; 2]]) -> Option<PointSide> {
    let mut side = None;
    for point in points {
        let current = polygon_point_side(polygon, *point);
        if current == PointSide::Boundary {
            return None;
        }
        if side.is_some_and(|previous| previous != current) {
            return None;
        }
        side = Some(current);
    }
    side
}

enum TouchingRelation {
    Disjoint,
    FirstContainsSecond,
    SecondContainsFirst,
}

fn touching_relation(first: &[[f64; 2]], second: &[[f64; 2]]) -> Option<TouchingRelation> {
    let first_points = unshared_points_and_midpoints(first, second);
    let second_points = unshared_points_and_midpoints(second, first);
    let first_side = uniform_side(&first_points, second)?;
    let second_side = uniform_side(&second_points, first)?;
    match (first_side, second_side) {
        (PointSide::Inside, PointSide::Outside) => Some(TouchingRelation::SecondContainsFirst),
        (PointSide::Outside, PointSide::Inside) => Some(TouchingRelation::FirstContainsSecond),
        (PointSide::Outside, PointSide::Outside) => Some(TouchingRelation::Disjoint),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PolygonGroupMode {
    NestedOnly,
    DisjointOnly,
    MultiRegion,
}

pub(super) fn group_parameter_polygons(polygons: &[Vec<[f64; 2]>]) -> Option<Vec<Vec<usize>>> {
    group_planar_polygons_with_mode(polygons, PolygonGroupMode::MultiRegion)
}

fn group_planar_polygons(polygons: &[Vec<[f64; 2]>], nested_only: bool) -> Option<Vec<Vec<usize>>> {
    let mode = if nested_only {
        PolygonGroupMode::NestedOnly
    } else {
        PolygonGroupMode::DisjointOnly
    };
    group_planar_polygons_with_mode(polygons, mode)
}

fn group_planar_polygons_with_mode(
    polygons: &[Vec<[f64; 2]>],
    mode: PolygonGroupMode,
) -> Option<Vec<Vec<usize>>> {
    let signed_area = |polygon: &[[f64; 2]]| -> f64 {
        let mut sum = 0.0;
        for (index, point) in polygon.iter().enumerate() {
            let next = polygon[(index + 1) % polygon.len()];
            sum += point[0] * next[1] - point[1] * next[0];
        }
        0.5 * sum
    };
    let areas: Vec<f64> = polygons
        .iter()
        .map(|polygon| signed_area(polygon))
        .collect();
    let outer_sign = areas
        .iter()
        .copied()
        .max_by(|first, second| first.abs().total_cmp(&second.abs()))?
        .signum();
    if outer_sign == 0.0 {
        return None;
    }
    let count = polygons.len();
    let mut contains = vec![vec![false; polygons.len()]; polygons.len()];
    let mut has_containment = false;
    for (index, first) in polygons.iter().enumerate() {
        for (other, second) in polygons.iter().enumerate().skip(index + 1) {
            let shared_vertex = first.iter().any(|point| {
                second
                    .iter()
                    .any(|candidate| parameter_points_agree(*point, *candidate))
            });
            if shared_vertex {
                match touching_relation(first, second)? {
                    TouchingRelation::Disjoint => {}
                    TouchingRelation::FirstContainsSecond => {
                        has_containment = true;
                        contains[index][other] = true;
                    }
                    TouchingRelation::SecondContainsFirst => {
                        has_containment = true;
                        contains[other][index] = true;
                    }
                }
            } else {
                let first_contains = polygon_strictly_contains_polygon(first, second);
                let second_contains = polygon_strictly_contains_polygon(second, first);
                if first_contains || second_contains {
                    has_containment = true;
                    if first_contains {
                        contains[index][other] = true;
                    }
                    if second_contains {
                        contains[other][index] = true;
                    }
                    continue;
                }
            }
            let scale = first
                .iter()
                .chain(second)
                .flatten()
                .map(|value| value.abs())
                .fold(1.0_f64, f64::max);
            let tolerance = EPS_REGION * scale;
            for (first_index, a) in first.iter().enumerate() {
                let a = *a;
                let b = first[(first_index + 1) % first.len()];
                for (second_index, c) in second.iter().enumerate() {
                    let c = *c;
                    let d = second[(second_index + 1) % second.len()];
                    let shared_endpoint = [a, b].iter().any(|first| {
                        parameter_points_agree(*first, c) || parameter_points_agree(*first, d)
                    }) || [c, d].iter().any(|second| {
                        parameter_points_agree(*second, a) || parameter_points_agree(*second, b)
                    });
                    if shared_endpoint {
                        continue;
                    }
                    let [a, b, c, d] = [a, b, c, d].map(|point| Point2::new(point[0], point[1]));
                    if cadmpeg_ir::math::planar::segments_intersect(a, b, c, d, tolerance) {
                        return None;
                    }
                }
            }
        }
    }
    let mut has_nested_same_sign = false;
    for inner in 0..count {
        for container in 0..count {
            if !contains[container][inner] || areas[container].signum() != areas[inner].signum() {
                continue;
            }
            let opposite_between = (0..count).any(|between| {
                between != container
                    && between != inner
                    && contains[container][between]
                    && contains[between][inner]
                    && areas[between].signum() != areas[inner].signum()
            });
            if !opposite_between {
                return None;
            }
            has_nested_same_sign = true;
        }
    }
    match mode {
        PolygonGroupMode::NestedOnly => {
            if !has_nested_same_sign {
                return None;
            }
        }
        PolygonGroupMode::DisjointOnly => {
            if has_containment {
                return None;
            }
        }
        PolygonGroupMode::MultiRegion => {}
    }
    if !has_containment {
        return Some((0..count).map(|index| vec![index]).collect());
    }
    let same_sign = |index: usize| areas[index].signum() == outer_sign;
    let outer_indices: Vec<usize> = (0..count).filter(|index| same_sign(*index)).collect();
    if outer_indices.is_empty()
        || (mode == PolygonGroupMode::MultiRegion && outer_indices.len() < 2)
    {
        return None;
    }
    let mut groups: Vec<Vec<usize>> = outer_indices.iter().map(|index| vec![*index]).collect();
    for index in (0..count).filter(|index| !same_sign(*index)) {
        let mut owner: Option<(f64, usize)> = None;
        for (group, &outer) in outer_indices.iter().enumerate() {
            if contains[outer][index] && owner.is_none_or(|(area, _)| areas[outer].abs() < area) {
                owner = Some((areas[outer].abs(), group));
            }
        }
        let (_, group) = owner?;
        groups[group].push(index);
    }
    groups.sort_by_key(|group| group[0]);
    Some(groups)
}

fn partition_circle_regions<'a>(
    circles: &[(&'a crate::topology::Loop, Circle)],
) -> Option<Vec<Vec<&'a crate::topology::Loop>>> {
    let count = circles.len();
    if count < 2 {
        return None;
    }
    let mut contains = vec![vec![false; circles.len()]; circles.len()];
    for i in 0..count {
        let (ci, ri) = circles[i].1;
        if ci.iter().any(|v| !v.is_finite()) || !ri.is_finite() || ri <= 0.0 {
            return None;
        }
        for j in (i + 1)..count {
            let (cj, rj) = circles[j].1;
            let distance = (cj[0] - ci[0]).hypot(cj[1] - ci[1]);
            let scale = ri.max(rj).max(distance).max(1.0);
            let tol = EPS_REGION * scale;
            if !distance.is_finite() {
                return None;
            }
            if distance > ri + rj + tol {
                continue;
            }
            if ri > rj + distance + tol {
                contains[i][j] = true;
            } else if rj > ri + distance + tol {
                contains[j][i] = true;
            } else {
                return None;
            }
        }
    }
    let depths: Vec<usize> = (0..count)
        .map(|i| (0..count).filter(|&k| contains[k][i]).count())
        .collect();
    let outer_indices: Vec<usize> = (0..count)
        .filter(|&i| depths[i].is_multiple_of(2))
        .collect();
    if outer_indices.len() < 2 {
        return None;
    }
    let mut groups: Vec<Vec<&'a crate::topology::Loop>> =
        outer_indices.iter().map(|&i| vec![circles[i].0]).collect();
    for i in (0..count).filter(|&i| !depths[i].is_multiple_of(2)) {
        let mut owner: Option<(f64, usize)> = None;
        for (group_idx, &outer) in outer_indices.iter().enumerate() {
            if contains[outer][i]
                && depths[outer] + 1 == depths[i]
                && owner.is_none_or(|(r, _)| circles[outer].1 .1 < r)
            {
                owner = Some((circles[outer].1 .1, group_idx));
            }
        }
        let (_, group_idx) = owner?;
        groups[group_idx].push(circles[i].0);
    }
    groups.sort_by_key(|group| group[0].half_edges()[0]);
    Some(groups)
}

pub(super) fn partition<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    loops: &[&'a crate::topology::Loop],
    face: (u32, &SurfaceGeometry),
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    vertices: &BTreeMap<u32, [f64; 3]>,
    pcurves: &NativePcurveCandidates,
    evidence: NativeCurveEvidence<'_>,
) -> Result<Option<Vec<Vec<&'a crate::topology::Loop>>>, cadmpeg_core::CodecError> {
    let mut outer = Vec::new();
    let mut holes = Vec::new();
    for lp in loops {
        let Some(ProjectedRing { polygon, world }) =
            projected_ring(lp, face.1, incidence, vertices)
        else {
            return Ok(None);
        };
        let mut oriented_segments = Vec::new();
        for (index, edge) in lp.half_edges().iter().enumerate() {
            let Some(candidates) = pcurves.get(&(edge.curve_id, face.0)) else {
                continue;
            };
            let points = world[index].map(Into::into);
            let Some(selection) = unique_oriented_native_pcurve(ctx, face.1, candidates, points)?
            else {
                return Ok(None);
            };
            if !parameter_points_agree(selection.endpoints[0], polygon[index])
                || !parameter_points_agree(
                    selection.endpoints[1],
                    polygon[(index + 1) % polygon.len()],
                )
            {
                return Ok(None);
            }
            oriented_segments.push(selection.endpoints);
        }
        if polygon.len() == 2 {
            if let Some(circle) =
                bounded_planar_circle_loop_parameters(lp, &polygon, face.1, evidence)
            {
                holes.push((*lp, circle));
                continue;
            }
            if let Some(region) = outer_region(lp, face.1, &polygon, &world, evidence) {
                outer.push((*lp, region));
                continue;
            }
            let world_segments: Vec<_> = world
                .iter()
                .map(|segment| segment.map(|point| [point.x, point.y, point.z]))
                .collect();
            let pcurve_segments =
                (oriented_segments.len() == 2).then_some(oriented_segments.as_slice());
            let Some(chord_arc) = super::proved_chord_arc_loop(
                lp,
                face.1,
                pcurve_segments,
                &world_segments,
                evidence,
            ) else {
                return Ok(None);
            };
            let Some(region) =
                chord_arc_outer_region(&chord_arc.inscribed, &chord_arc.circumscribed)
            else {
                return Ok(None);
            };
            outer.push((*lp, region));
        } else {
            let Some(region) = outer_region(lp, face.1, &polygon, &world, evidence) else {
                return Ok(None);
            };
            outer.push((*lp, region));
        }
    }
    if outer.is_empty() {
        return Ok(partition_circle_regions(&holes));
    }
    for (index, (_, first)) in outer.iter().enumerate() {
        for (_, second) in outer.iter().skip(index + 1) {
            let scale = first
                .bounds
                .iter()
                .flatten()
                .chain(second.bounds.iter().flatten())
                .map(|x| x.abs())
                .fold(1.0, f64::max);
            if !(0..2).any(|axis| {
                first.bounds[1][axis] + EPS_REGION * scale < second.bounds[0][axis]
                    || second.bounds[1][axis] + EPS_REGION * scale < first.bounds[0][axis]
            }) {
                return Ok(None);
            }
        }
    }
    let mut groups: Vec<_> = outer.iter().map(|(lp, _)| vec![*lp]).collect();
    let mut assigned: Vec<Vec<Circle>> = outer.iter().map(|_| Vec::new()).collect();
    for (lp, circle) in holes {
        let Some(index) =
            exactly_one(outer.iter().enumerate().filter_map(|(index, (_, region))| {
                region_strictly_contains_circle(region, circle).then_some(index)
            }))
        else {
            return Ok(None);
        };
        if assigned[index].iter().any(|previous| {
            let distance = (previous.0[0] - circle.0[0]).hypot(previous.0[1] - circle.0[1]);
            distance <= previous.1 + circle.1 + EPS_REGION * previous.1.max(circle.1).max(1.0)
        }) {
            return Ok(None);
        }
        assigned[index].push(circle);
        groups[index].push(lp);
    }
    groups.sort_by_key(|group| group[0].half_edges()[0]);
    Ok(Some(groups))
}

#[cfg(test)]
mod tests;
