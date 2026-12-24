// SPDX-License-Identifier: Apache-2.0
//! Disjoint planar face regions.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3};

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

#[derive(Clone, Copy)]
enum RegionEdge {
    Segment { start: [f64; 2], end: [f64; 2] },
    Arc(CircularArc),
}

struct OuterRegion {
    edges: Vec<RegionEdge>,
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
    let middle = [arc.midpoint[0] - center[0], arc.midpoint[1] - center[1]];
    let radial = [point[0] - center[0], point[1] - center[1]];
    let orientation = reference[0]
        .mul_add(middle[1], -reference[1] * middle[0])
        .signum();
    let sine = orientation * reference[0].mul_add(radial[1], -reference[1] * radial[0]);
    let cosine = reference[0].mul_add(radial[0], reference[1] * radial[1]);
    if orientation == 0.0 || !sine.is_finite() || !cosine.is_finite() {
        return true;
    }
    sine.atan2(cosine).rem_euclid(std::f64::consts::TAU) <= arc.span + EPS_REGION
}

fn segment_arc_crosses(start: [f64; 2], end: [f64; 2], arc: &CircularArc) -> bool {
    let circle = arc.circle;
    let delta = [end[0] - start[0], end[1] - start[1]];
    let length_squared = delta[0].mul_add(delta[0], delta[1] * delta[1]);
    if !length_squared.is_finite() || length_squared <= 0.0 {
        return true;
    }
    let to_center = [circle.0[0] - start[0], circle.0[1] - start[1]];
    let projection = (to_center[0] * delta[0] + to_center[1] * delta[1]) / length_squared;
    let closest = [
        start[0] + projection * delta[0] - circle.0[0],
        start[1] + projection * delta[1] - circle.0[1],
    ];
    let residual = circle.1 * circle.1 - closest[0].mul_add(closest[0], closest[1] * closest[1]);
    let scale = circle.1.max(length_squared.sqrt()).max(1.0);
    if !projection.is_finite() || !residual.is_finite() {
        return true;
    }
    if residual < -EPS_REGION * scale * scale {
        return false;
    }
    let half = (residual.max(0.0) / length_squared).sqrt();
    [projection - half, projection + half].into_iter().any(|t| {
        if !(-EPS_REGION..=1.0 + EPS_REGION).contains(&t) {
            return false;
        }
        let point = [start[0] + t * delta[0], start[1] + t * delta[1]];
        if arc
            .endpoints
            .iter()
            .any(|allowed| parameter_points_agree(point, *allowed))
        {
            return false;
        }
        arc_contains(arc, point)
    })
}

fn arcs_cross(first: &CircularArc, second: &CircularArc) -> bool {
    let (a, ar) = first.circle;
    let (b, br) = second.circle;
    let delta = [b[0] - a[0], b[1] - a[1]];
    let distance = delta[0].hypot(delta[1]);
    let tolerance = EPS_REGION * ar.max(br).max(distance).max(1.0);
    if !distance.is_finite() {
        return true;
    }
    if distance <= tolerance {
        return (ar - br).abs() <= tolerance;
    }
    if distance > ar + br + tolerance || distance + ar.min(br) + tolerance < ar.max(br) {
        return false;
    }
    let along = (ar * ar - br * br + distance * distance) / (2.0 * distance);
    let height_squared = ar * ar - along * along;
    if !along.is_finite() || !height_squared.is_finite() {
        return true;
    }
    if height_squared < -tolerance * ar.max(1.0) {
        return false;
    }
    let unit = [delta[0] / distance, delta[1] / distance];
    let base = [a[0] + along * unit[0], a[1] + along * unit[1]];
    let height = height_squared.max(0.0).sqrt();
    [-1.0, 1.0].into_iter().any(|sign| {
        let point = [
            base[0] - sign * height * unit[1],
            base[1] + sign * height * unit[0],
        ];
        let shared_endpoint = first.endpoints.iter().any(|a| {
            parameter_points_agree(point, *a)
                && second
                    .endpoints
                    .iter()
                    .any(|b| parameter_points_agree(point, *b))
        });
        !shared_endpoint && arc_contains(first, point) && arc_contains(second, point)
    })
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
    simple_polygon(polygon).then_some(())?;
    let mut bounds = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for point in polygon {
        for axis in 0..2 {
            bounds[0][axis] = bounds[0][axis].min(point[axis]);
            bounds[1][axis] = bounds[1][axis].max(point[axis]);
        }
    }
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
                edges.push(RegionEdge::Segment {
                    start: polygon[index],
                    end: polygon[next],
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
                ((parameter_points_agree(first, polygon[index])
                    && parameter_points_agree(last, polygon[next]))
                    || (parameter_points_agree(last, polygon[index])
                        && parameter_points_agree(first, polygon[next])))
                .then_some(())?;
                let middle = project(start.midpoint(end))?;
                let center = cadmpeg_ir::eval::analytic_surface_parameters(surface, center)?.get();
                let carrier = ([center.u, center.v], circle.radius().get());
                let bounded_arc = CircularArc {
                    circle: carrier,
                    endpoints: [first, last],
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
                edges.push(RegionEdge::Arc(bounded_arc));
            }
            _ => return None,
        }
    }
    Some(OuterRegion { edges, bounds })
}

fn point_arc_distance(point: [f64; 2], arc: &CircularArc) -> f64 {
    let center = arc.circle.0;
    let distance = (point[0] - center[0]).hypot(point[1] - center[1]);
    if !distance.is_finite() {
        return f64::NAN;
    }
    if arc_contains(arc, point) {
        (distance - arc.circle.1).abs()
    } else {
        let endpoint_distance =
            |endpoint: [f64; 2]| (point[0] - endpoint[0]).hypot(point[1] - endpoint[1]);
        endpoint_distance(arc.endpoints[0]).min(endpoint_distance(arc.endpoints[1]))
    }
}

fn region_point_inside(region: &OuterRegion, point: [f64; 2]) -> Option<bool> {
    if point.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let mut vertices = Vec::new();
    for edge in &region.edges {
        match edge {
            RegionEdge::Segment { start, end } => {
                vertices.push(*start);
                vertices.push(*end);
            }
            RegionEdge::Arc(arc) => {
                vertices.push(arc.endpoints[0]);
                vertices.push(arc.endpoints[1]);
            }
        }
    }
    let scale = vertices
        .iter()
        .flatten()
        .chain(point.iter())
        .map(|value| value.abs())
        .fold(1.0_f64, f64::max);
    let tolerance = EPS_REGION * scale;
    let avoid_tolerance = tolerance * 1024.0;
    let direction = (0..32).find_map(|index| {
        let angle = 0.314_159_265_358_979_3 + f64::from(index) * 0.754_877_666_246_631_6;
        let direction = [angle.cos(), angle.sin()];
        vertices
            .iter()
            .all(|vertex| {
                let delta = [vertex[0] - point[0], vertex[1] - point[1]];
                (direction[0] * delta[1] - direction[1] * delta[0]).abs() > avoid_tolerance
            })
            .then_some(direction)
    })?;
    let mut crossings = 0_usize;
    for edge in &region.edges {
        match edge {
            RegionEdge::Segment { start, end } => {
                let delta = [end[0] - start[0], end[1] - start[1]];
                let denominator = direction[0] * delta[1] - direction[1] * delta[0];
                if !denominator.is_finite() || denominator == 0.0 {
                    continue;
                }
                let offset = [start[0] - point[0], start[1] - point[1]];
                let along = (offset[0] * delta[1] - offset[1] * delta[0]) / denominator;
                let segment = (offset[0] * direction[1] - offset[1] * direction[0]) / denominator;
                if along > 0.0 && segment > 0.0 && segment < 1.0 {
                    crossings += 1;
                }
            }
            RegionEdge::Arc(arc) => {
                let offset = [point[0] - arc.circle.0[0], point[1] - arc.circle.0[1]];
                let projection = offset[0] * direction[0] + offset[1] * direction[1];
                let constant =
                    offset[0] * offset[0] + offset[1] * offset[1] - arc.circle.1 * arc.circle.1;
                let discriminant = projection * projection - constant;
                if !discriminant.is_finite() || discriminant <= 0.0 {
                    continue;
                }
                let root = discriminant.sqrt();
                if root <= tolerance {
                    continue;
                }
                for along in [-projection - root, -projection + root] {
                    if along <= 0.0 {
                        continue;
                    }
                    let candidate = [
                        point[0] + along * direction[0],
                        point[1] + along * direction[1],
                    ];
                    if arc_contains(arc, candidate) {
                        crossings += 1;
                    }
                }
            }
        }
    }
    Some(crossings % 2 == 1)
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
            RegionEdge::Segment { start, end } => [start[0], start[1], end[0], end[1]],
            RegionEdge::Arc(arc) => [
                arc.circle.0[0] + arc.circle.1,
                arc.circle.0[1] + arc.circle.1,
                arc.circle.0[0] - arc.circle.1,
                arc.circle.0[1] - arc.circle.1,
            ],
        })
        .chain([center[0], center[1], radius])
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    let margin = radius + EPS_REGION * scale;
    let Some(finite_center) =
        cadmpeg_ir::units::FinitePoint2::new(Point2::new(center[0], center[1]))
    else {
        return false;
    };
    let clear = region.edges.iter().all(|edge| match edge {
        RegionEdge::Segment { start, end } => {
            let [Some(first), Some(second)] = [*start, *end]
                .map(|point| cadmpeg_ir::units::FinitePoint2::new(Point2::new(point[0], point[1])))
            else {
                return false;
            };
            cadmpeg_ir::math::planar::point_segment_distance(finite_center, first, second) > margin
        }
        RegionEdge::Arc(arc) => point_arc_distance(center, arc) > margin,
    });
    clear && region_point_inside(region, center) == Some(true)
}

fn chord_arc_outer_region(polygon: &[[f64; 2]], conservative: &[[f64; 2]]) -> Option<OuterRegion> {
    crate::decode::sweep::revolution_cap::convex_polygon_contains_circles(polygon, &[])
        .then_some(())?;
    let mut bounds = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for point in conservative {
        for axis in 0..2 {
            bounds[0][axis] = bounds[0][axis].min(point[axis]);
            bounds[1][axis] = bounds[1][axis].max(point[axis]);
        }
    }
    let edges = polygon
        .iter()
        .enumerate()
        .map(|(index, point)| RegionEdge::Segment {
            start: *point,
            end: polygon[(index + 1) % polygon.len()],
        })
        .collect();
    Some(OuterRegion { edges, bounds })
}

/// Splits a planar face whose simple loop polygons are pairwise disjoint into
/// one region per loop. Curved edges follow their stored two-chart samples.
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

fn group_planar_polygons(polygons: &[Vec<[f64; 2]>], nested_only: bool) -> Option<Vec<Vec<usize>>> {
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
    if nested_only {
        if !has_nested_same_sign {
            return None;
        }
    } else if has_containment {
        return None;
    }
    if !has_containment {
        return Some((0..count).map(|index| vec![index]).collect());
    }
    let same_sign = |index: usize| areas[index].signum() == outer_sign;
    let outer_indices: Vec<usize> = (0..count).filter(|index| same_sign(*index)).collect();
    if outer_indices.is_empty() {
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
        return Ok(None);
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
