// SPDX-License-Identifier: Apache-2.0
//! Geometry-backed boundary-role derivation shared by closed topology routes.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::LoopId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::FaceLoops;

const EPS_PLANAR_COORDINATE: f64 = 1.0e-10;
/// Fraction of the local length inside which an axial angle is undefined.
const EPS_AXIS_NEIGHBORHOOD: f64 = 1.0e-8;

/// Boundary points one planar face may state before its loops are left
/// unclassified. Segment intersection and containment are quadratic in them.
// resource-cap: MAX_PLANAR_BOUNDARY_POINTS = 4
pub(crate) const MAX_PLANAR_BOUNDARY_POINTS: usize = 4096;

pub(crate) fn strictly_inside_planar_polygon(
    point: Point2,
    polygon: &[Point2],
    tolerance: f64,
) -> bool {
    let mut inside = false;
    for (left, right) in polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
    {
        let edge_u = right.u - left.u;
        let edge_v = right.v - left.v;
        let point_u = point.u - left.u;
        let point_v = point.v - left.v;
        let edge_length = edge_u.hypot(edge_v);
        let cross = edge_u * point_v - edge_v * point_u;
        let dot = point_u * (point.u - right.u) + point_v * (point.v - right.v);
        if edge_length > 0.0
            && cross.abs() <= tolerance * edge_length
            && dot <= tolerance * tolerance
        {
            return false;
        }
        if (left.v > point.v) != (right.v > point.v) {
            let intersection = left.u + (point.v - left.v) * edge_u / (right.v - left.v);
            if intersection > point.u {
                inside = !inside;
            }
        }
    }
    inside
}

fn point_on_segment(point: Point2, left: Point2, right: Point2, tolerance: f64) -> bool {
    let edge_u = right.u - left.u;
    let edge_v = right.v - left.v;
    let point_u = point.u - left.u;
    let point_v = point.v - left.v;
    let edge_length = edge_u.hypot(edge_v);
    edge_length > 0.0
        && (edge_u * point_v - edge_v * point_u).abs() <= tolerance * edge_length
        && point_u * (point.u - right.u) + point_v * (point.v - right.v) <= tolerance * tolerance
}

pub(crate) fn segments_intersect_or_touch(
    left_start: Point2,
    left_end: Point2,
    right_start: Point2,
    right_end: Point2,
    tolerance: f64,
) -> bool {
    let min_u = left_start
        .u
        .min(left_end.u)
        .max(right_start.u.min(right_end.u) - tolerance);
    let max_u = left_start
        .u
        .max(left_end.u)
        .min(right_start.u.max(right_end.u) + tolerance);
    let min_v = left_start
        .v
        .min(left_end.v)
        .max(right_start.v.min(right_end.v) - tolerance);
    let max_v = left_start
        .v
        .max(left_end.v)
        .min(right_start.v.max(right_end.v) + tolerance);
    if min_u > max_u || min_v > max_v {
        return false;
    }
    if [
        (right_start, left_start, left_end),
        (right_end, left_start, left_end),
        (left_start, right_start, right_end),
        (left_end, right_start, right_end),
    ]
    .into_iter()
    .any(|(point, start, end)| point_on_segment(point, start, end, tolerance))
    {
        return true;
    }
    let orientation = |first: Point2, second: Point2, third: Point2| {
        (second.u - first.u) * (third.v - first.v) - (second.v - first.v) * (third.u - first.u)
    };
    let left_left = orientation(left_start, left_end, right_start);
    let left_right = orientation(left_start, left_end, right_end);
    let right_left = orientation(right_start, right_end, left_start);
    let right_right = orientation(right_start, right_end, left_end);
    ((left_left > tolerance && left_right < -tolerance)
        || (left_left < -tolerance && left_right > tolerance))
        && ((right_left > tolerance && right_right < -tolerance)
            || (right_left < -tolerance && right_right > tolerance))
}

fn polygon_boundaries_intersect(
    left: &[Point2],
    right: &[Point2],
    tolerance: f64,
    same_polygon: bool,
) -> bool {
    for (left_index, (&left_start, &left_end)) in left
        .iter()
        .zip(left.iter().cycle().skip(1))
        .take(left.len())
        .enumerate()
    {
        for (right_index, (&right_start, &right_end)) in right
            .iter()
            .zip(right.iter().cycle().skip(1))
            .take(right.len())
            .enumerate()
        {
            if same_polygon
                && (left_index == right_index
                    || (left_index + 1) % left.len() == right_index
                    || (right_index + 1) % right.len() == left_index)
            {
                continue;
            }
            if segments_intersect_or_touch(left_start, left_end, right_start, right_end, tolerance)
            {
                return true;
            }
        }
    }
    false
}

/// Classify complete planar boundary polygons by strict containment.
///
/// Each row pairs a loop id with the closed polygon of that boundary, so the
/// classification and the loop list are one value and cannot disagree in
/// length or order. A single boundary is the outer boundary by the face
/// invariant. Multiple boundaries are classified only when one unique largest
/// non-degenerate polygon strictly contains every other polygon. This
/// deliberately declines disjoint, touching, nested-hole, malformed, and
/// non-planar arrangements. A face past [`MAX_PLANAR_BOUNDARY_POINTS`] is
/// declined with a loss in `refusal`.
pub(crate) fn classify_planar_boundaries(
    surface: &SurfaceGeometry,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    if let [(single, _)] = rows {
        let id = single.clone();
        return Ok(FaceLoops::classified(id, Vec::new()));
    }
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
        return Ok(unspecified_rows(rows));
    };
    classify_plane_frame(plane, rows, refusal)
}

fn unspecified_rows(rows: &[(LoopId, Vec<Point3>)]) -> FaceLoops {
    let mut ids = Vec::new();
    for (id, _) in rows {
        ids.push(id.clone());
    }
    FaceLoops::unspecified(ids)
}

/// Classify outer and inner loops from the face carrier's chart.
///
/// A plane uses its frame. A cylinder or a cone uses unwrapped axial angle
/// and axial height. A sphere uses unwrapped longitude and latitude. A torus
/// uses unwrapped longitude and tube angle. A B-spline uses the projection
/// onto the plane normal to the summed boundary area vector. A loop that
/// turns a full period on a periodic chart axis stays unclassified, as do
/// disjoint, touching, nested, and near-equal polygons.
pub(crate) fn classify_surface_boundaries(
    surface: &SurfaceGeometry,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    if let [(single, _)] = rows {
        let id = single.clone();
        return Ok(FaceLoops::classified(id, Vec::new()));
    }
    let Some(solved) = surface.solved() else {
        return Ok(unspecified_rows(rows));
    };
    match solved {
        SolvedSurfaceGeometry::Plane(plane) => classify_plane_frame(plane, rows, refusal),
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            classify_axial(cylinder.origin().get(), cylinder.frame(), rows, refusal)
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            classify_axial(cone.origin().get(), cone.frame(), rows, refusal)
        }
        SolvedSurfaceGeometry::Sphere(sphere) => classify_sphere(sphere, rows, refusal),
        SolvedSurfaceGeometry::Torus(torus) => classify_torus(torus, rows, refusal),
        SolvedSurfaceGeometry::Nurbs(_) => classify_area_vector(rows, refusal),
        SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => Ok(unspecified_rows(rows)),
    }
}

fn classify_plane_frame(
    plane_surface: &cadmpeg_ir::geometry::analytic::PlaneSurface,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    let origin = plane_surface.origin().get();
    let u_axis = *plane_surface.frame().reference().as_raw();
    let v_axis = *plane_surface.frame().binormal().as_raw();
    let normal = *plane_surface.frame().axis().as_raw();
    let mut polygons = Vec::new();
    for (_, boundary) in rows {
        if boundary.len() < 3 {
            return Ok(unspecified_rows(rows));
        }
        let mut polygon = Vec::new();
        for point in boundary {
            let offset = point.vector_from(origin);
            let u = offset.dot(u_axis);
            let v = offset.dot(v_axis);
            let distance = offset.dot(normal);
            let scale = 1.0_f64.max(u.abs()).max(v.abs());
            if !u.is_finite()
                || !v.is_finite()
                || !distance.is_finite()
                || distance.abs() > EPS_PLANAR_COORDINATE * scale
            {
                return Ok(unspecified_rows(rows));
            }
            polygon.push(Point2::new(u, v));
        }
        polygons.push(polygon);
    }
    classify_polygons(rows, polygons, false, false, refusal)
}

fn classify_axial(
    origin: Point3,
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    let Some(polygons) = project_axial(origin, frame, rows) else {
        return Ok(unspecified_rows(rows));
    };
    classify_polygons(rows, polygons, true, false, refusal)
}

fn classify_sphere(
    sphere: &cadmpeg_ir::geometry::analytic::SphereSurface,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    let Some(polygons) = project_sphere(sphere.center().get(), sphere.frame(), rows) else {
        return Ok(unspecified_rows(rows));
    };
    classify_polygons(rows, polygons, true, false, refusal)
}

fn classify_torus(
    torus: &cadmpeg_ir::geometry::analytic::TorusSurface,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    let Some(polygons) = project_torus(
        torus.center().get(),
        torus.frame(),
        torus.major_radius().get(),
        rows,
    ) else {
        return Ok(unspecified_rows(rows));
    };
    classify_polygons(rows, polygons, true, true, refusal)
}

fn classify_area_vector(
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    let Some(polygons) = project_area_vector(rows) else {
        return Ok(unspecified_rows(rows));
    };
    classify_polygons(rows, polygons, false, false, refusal)
}

fn classify_polygons(
    rows: &[(LoopId, Vec<Point3>)],
    mut polygons: Vec<Vec<Point2>>,
    periodic_u: bool,
    periodic_v: bool,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<FaceLoops, CodecError> {
    let decline = || -> Result<FaceLoops, CodecError> { Ok(unspecified_rows(rows)) };
    let (coordinate_tolerance, area_tolerance, areas) = polygon_metrics(&polygons);
    if areas
        .iter()
        .any(|area| !area.is_finite() || area.abs() <= area_tolerance)
    {
        return decline();
    }
    let points = polygons.iter().map(Vec::len).sum::<usize>();
    if points > MAX_PLANAR_BOUNDARY_POINTS {
        if let Some((first_loop, _)) = rows.first() {
            refusal.push_planar_boundary_bounded(first_loop.as_str(), points);
        }
        return decline();
    }
    if periodic_u || periodic_v {
        if let Some(outer) = largest_abs(&areas) {
            align_periodic(&mut polygons, outer, periodic_u, periodic_v);
        }
    }
    let Some(outer) = unique_largest(&areas, area_tolerance) else {
        return decline();
    };
    if polygons_conflict(&polygons, coordinate_tolerance)
        || !holes_inside_outer(&polygons, outer, coordinate_tolerance)
        || !holes_are_separate(&polygons, outer, coordinate_tolerance)
    {
        return decline();
    }
    let Some((outer_id, _)) = rows.get(outer) else {
        return decline();
    };
    let mut inner = Vec::new();
    for (index, (id, _)) in rows.iter().enumerate() {
        if index != outer {
            inner.push(id.clone());
        }
    }
    Ok(FaceLoops::classified(outer_id.clone(), inner))
}

fn polygon_metrics(polygons: &[Vec<Point2>]) -> (f64, f64, Vec<f64>) {
    let coordinate_scale = polygons
        .iter()
        .flat_map(|polygon| polygon.iter())
        .flat_map(|point| [point.u.abs(), point.v.abs()])
        .fold(1.0, f64::max);
    let coordinate_tolerance = EPS_PLANAR_COORDINATE * coordinate_scale;
    let area_tolerance = coordinate_tolerance * coordinate_scale;
    let areas = polygons
        .iter()
        .map(|polygon| polygon_area(polygon))
        .collect();
    (coordinate_tolerance, area_tolerance, areas)
}

fn polygon_area(polygon: &[Point2]) -> f64 {
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .map(|(left, right)| left.u * right.v - right.u * left.v)
        .sum::<f64>()
        * 0.5
}

fn largest_abs(areas: &[f64]) -> Option<usize> {
    areas
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.abs().total_cmp(&right.abs()))
        .map(|(index, _)| index)
}

fn unique_largest(areas: &[f64], area_tolerance: f64) -> Option<usize> {
    let outer = largest_abs(areas)?;
    let outer_area = areas[outer].abs();
    let tied = areas
        .iter()
        .enumerate()
        .any(|(index, area)| index != outer && outer_area - area.abs() <= area_tolerance);
    (!tied).then_some(outer)
}

fn polygons_conflict(polygons: &[Vec<Point2>], tolerance: f64) -> bool {
    for (index, polygon) in polygons.iter().enumerate() {
        if polygon_boundaries_intersect(polygon, polygon, tolerance, true) {
            return true;
        }
        for other in polygons.iter().skip(index + 1) {
            if polygon_boundaries_intersect(polygon, other, tolerance, false) {
                return true;
            }
        }
    }
    false
}

fn holes_inside_outer(polygons: &[Vec<Point2>], outer: usize, tolerance: f64) -> bool {
    let Some(outer_polygon) = polygons.get(outer) else {
        return false;
    };
    for (index, polygon) in polygons.iter().enumerate() {
        if index == outer {
            continue;
        }
        for point in polygon {
            if !strictly_inside_planar_polygon(*point, outer_polygon, tolerance) {
                return false;
            }
        }
    }
    true
}

fn holes_are_separate(polygons: &[Vec<Point2>], outer: usize, tolerance: f64) -> bool {
    for (index, polygon) in polygons.iter().enumerate() {
        if index == outer {
            continue;
        }
        if hole_contains_another(polygons, outer, index, polygon, tolerance) {
            return false;
        }
    }
    true
}

fn hole_contains_another(
    polygons: &[Vec<Point2>],
    outer: usize,
    index: usize,
    polygon: &[Point2],
    tolerance: f64,
) -> bool {
    for (other_index, other) in polygons.iter().enumerate() {
        if other_index == outer || other_index == index {
            continue;
        }
        for point in polygon {
            if strictly_inside_planar_polygon(*point, other, tolerance) {
                return true;
            }
        }
    }
    false
}

fn align_periodic(polygons: &mut [Vec<Point2>], outer: usize, periodic_u: bool, periodic_v: bool) {
    let Some(outer_polygon) = polygons.get(outer) else {
        return;
    };
    let target = centroid(outer_polygon);
    let u_shifts: Vec<i32> = if periodic_u {
        (-2..=2).collect()
    } else {
        vec![0]
    };
    let v_shifts: Vec<i32> = if periodic_v {
        (-2..=2).collect()
    } else {
        vec![0]
    };
    for (index, polygon) in polygons.iter_mut().enumerate() {
        if index == outer {
            continue;
        }
        let mut best = polygon.clone();
        let mut best_distance = chart_distance(centroid(&best), target);
        for ku in &u_shifts {
            for kv in &v_shifts {
                if *ku == 0 && *kv == 0 {
                    continue;
                }
                let shifted = shift_chart(polygon, *ku, *kv);
                let distance = chart_distance(centroid(&shifted), target);
                if distance < best_distance {
                    best_distance = distance;
                    best = shifted;
                }
            }
        }
        *polygon = best;
    }
}

fn centroid(polygon: &[Point2]) -> Point2 {
    let Ok(count) = u32::try_from(polygon.len()) else {
        return Point2::new(0.0, 0.0);
    };
    if count == 0 {
        return Point2::new(0.0, 0.0);
    }
    let count = f64::from(count);
    let (u, v) = polygon
        .iter()
        .fold((0.0, 0.0), |(u, v), point| (u + point.u, v + point.v));
    Point2::new(u / count, v / count)
}

const fn chart_distance(left: Point2, right: Point2) -> f64 {
    let du = left.u - right.u;
    let dv = left.v - right.v;
    du * du + dv * dv
}

fn shift_chart(polygon: &[Point2], periods_u: i32, periods_v: i32) -> Vec<Point2> {
    let du = f64::from(periods_u) * std::f64::consts::TAU;
    let dv = f64::from(periods_v) * std::f64::consts::TAU;
    polygon
        .iter()
        .map(|point| Point2::new(point.u + du, point.v + dv))
        .collect()
}

fn project_axial(
    origin: Point3,
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
    rows: &[(LoopId, Vec<Point3>)],
) -> Option<Vec<Vec<Point2>>> {
    let (reference, binormal, axis) = frame_axes(frame);
    let mut polygons = Vec::new();
    for (_, boundary) in rows {
        if boundary.len() < 3 {
            return None;
        }
        let mut samples = Vec::new();
        let mut max_radial = 0.0_f64;
        for point in boundary {
            let offset = point.vector_from(origin);
            if !offset.is_finite() {
                return None;
            }
            let x = offset.dot(reference);
            let y = offset.dot(binormal);
            let radial = x.hypot(y);
            max_radial = max_radial.max(radial);
            samples.push((y.atan2(x), offset.dot(axis), radial));
        }
        let floor = EPS_AXIS_NEIGHBORHOOD * max_radial.max(1.0);
        let mut raw = Vec::new();
        let mut height = Vec::new();
        for (theta, axial, radial) in samples {
            if radial <= floor {
                return None;
            }
            raw.push(theta);
            height.push(axial);
        }
        let (angle, turn) = unwrap_angles(&raw);
        if turn.abs() > 0.5 {
            return None;
        }
        polygons.push(
            angle
                .into_iter()
                .zip(height)
                .map(|(u, v)| Point2::new(u, v))
                .collect(),
        );
    }
    Some(polygons)
}

fn project_sphere(
    center: Point3,
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
    rows: &[(LoopId, Vec<Point3>)],
) -> Option<Vec<Vec<Point2>>> {
    let (reference, binormal, axis) = frame_axes(frame);
    let mut polygons = Vec::new();
    for (_, boundary) in rows {
        if boundary.len() < 3 {
            return None;
        }
        let mut raw = Vec::new();
        let mut latitude = Vec::new();
        for point in boundary {
            let offset = point.vector_from(center);
            if !offset.is_finite() {
                return None;
            }
            let x = offset.dot(reference);
            let y = offset.dot(binormal);
            let radial = x.hypot(y);
            if radial <= EPS_AXIS_NEIGHBORHOOD * offset.norm().max(1.0) {
                return None;
            }
            raw.push(y.atan2(x));
            latitude.push(offset.dot(axis).atan2(radial));
        }
        let (angle, turn) = unwrap_angles(&raw);
        if turn.abs() > 0.5 {
            return None;
        }
        polygons.push(
            angle
                .into_iter()
                .zip(latitude)
                .map(|(u, v)| Point2::new(u, v))
                .collect(),
        );
    }
    Some(polygons)
}

fn project_torus(
    center: Point3,
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
    major_radius: f64,
    rows: &[(LoopId, Vec<Point3>)],
) -> Option<Vec<Vec<Point2>>> {
    let (reference, binormal, axis) = frame_axes(frame);
    let mut polygons = Vec::new();
    for (_, boundary) in rows {
        if boundary.len() < 3 {
            return None;
        }
        let mut longitude_raw = Vec::new();
        let mut tube_raw = Vec::new();
        for point in boundary {
            let offset = point.vector_from(center);
            if !offset.is_finite() {
                return None;
            }
            let x = offset.dot(reference);
            let y = offset.dot(binormal);
            let radial = x.hypot(y);
            if radial <= EPS_AXIS_NEIGHBORHOOD * major_radius.max(1.0) {
                return None;
            }
            longitude_raw.push(y.atan2(x));
            tube_raw.push(offset.dot(axis).atan2(radial - major_radius));
        }
        let (longitude, longitude_turn) = unwrap_angles(&longitude_raw);
        let (tube, tube_turn) = unwrap_angles(&tube_raw);
        if longitude_turn.abs() > 0.5 || tube_turn.abs() > 0.5 {
            return None;
        }
        polygons.push(
            longitude
                .into_iter()
                .zip(tube)
                .map(|(u, v)| Point2::new(u, v))
                .collect(),
        );
    }
    Some(polygons)
}

fn project_area_vector(rows: &[(LoopId, Vec<Point3>)]) -> Option<Vec<Vec<Point2>>> {
    let mut normal = Vector3::new(0.0, 0.0, 0.0);
    let mut sum = Vector3::new(0.0, 0.0, 0.0);
    let mut count = 0.0_f64;
    for (_, boundary) in rows {
        if boundary.len() < 3 {
            return None;
        }
        normal = add_vector(normal, boundary_area_vector(boundary)?);
        for point in boundary {
            if !point.x.is_finite() || !point.y.is_finite() || !point.z.is_finite() {
                return None;
            }
            sum = add_vector(sum, Vector3::new(point.x, point.y, point.z));
            count += 1.0;
        }
    }
    let normal = normal.unit()?;
    let origin = sum.scale(count.recip());
    let guide = if normal.z.abs() < 0.9 {
        Vector3::new(0.0, 0.0, 1.0)
    } else {
        Vector3::new(1.0, 0.0, 0.0)
    };
    let u_axis = normal.cross(guide).unit()?;
    let v_axis = normal.cross(u_axis);
    let mut polygons = Vec::new();
    for (_, boundary) in rows {
        let mut polygon = Vec::new();
        for point in boundary {
            let offset = point.vector_from(Point3::new(origin.x, origin.y, origin.z));
            polygon.push(Point2::new(offset.dot(u_axis), offset.dot(v_axis)));
        }
        polygons.push(polygon);
    }
    Some(polygons)
}

fn boundary_area_vector(points: &[Point3]) -> Option<Vector3> {
    let mut normal = Vector3::new(0.0, 0.0, 0.0);
    for (index, point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        normal = Vector3::new(
            normal.x + (point.y - next.y) * (point.z + next.z),
            normal.y + (point.z - next.z) * (point.x + next.x),
            normal.z + (point.x - next.x) * (point.y + next.y),
        );
    }
    normal.is_finite().then_some(normal)
}

fn add_vector(left: Vector3, right: Vector3) -> Vector3 {
    Vector3::new(left.x + right.x, left.y + right.y, left.z + right.z)
}

fn frame_axes(
    frame: &cadmpeg_ir::units::OrthonormalFrame3,
) -> (
    cadmpeg_ir::math::Vector3,
    cadmpeg_ir::math::Vector3,
    cadmpeg_ir::math::Vector3,
) {
    (
        *frame.reference().as_raw(),
        *frame.binormal().as_raw(),
        *frame.axis().as_raw(),
    )
}

fn unwrap_angles(raw: &[f64]) -> (Vec<f64>, f64) {
    let Some(first) = raw.first().copied() else {
        return (Vec::new(), 0.0);
    };
    let mut unwrapped = Vec::with_capacity(raw.len());
    let mut previous = first;
    unwrapped.push(previous);
    let mut turn = 0.0;
    for angle in raw.iter().skip(1).copied() {
        let delta = wrap_pi(angle - previous);
        turn += delta;
        previous += delta;
        unwrapped.push(previous);
    }
    turn += wrap_pi(first - previous);
    (unwrapped, turn)
}

const fn wrap_pi(delta: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let mut wrapped = delta % tau;
    if wrapped <= -std::f64::consts::PI {
        wrapped += tau;
    } else if wrapped > std::f64::consts::PI {
        wrapped -= tau;
    }
    wrapped
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::ids::LoopId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::FaceLoops;

    fn classify_planar_boundaries(
        surface: &SurfaceGeometry,
        rows: &[(cadmpeg_ir::ids::LoopId, Vec<Point3>)],
    ) -> FaceLoops {
        super::classify_planar_boundaries(surface, rows, &mut crate::nurbs::LaneRefusals::new())
            .expect("classify planar boundaries")
    }

    fn plane() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        ))
    }

    fn loop_id(index: usize) -> LoopId {
        LoopId::mint(format!("catia:test:loop#{index}")).expect("identity grammar")
    }

    fn square(min_u: f64, min_v: f64, max_u: f64, max_v: f64) -> Vec<Point3> {
        [
            [min_u, min_v, 0.0],
            [max_u, min_v, 0.0],
            [max_u, max_v, 0.0],
            [min_u, max_v, 0.0],
        ]
        .into_iter()
        .map(|[u, v, w]| Point3::new(u, v, w))
        .collect()
    }

    fn rows(boundaries: Vec<Vec<Point3>>) -> Vec<(LoopId, Vec<Point3>)> {
        boundaries
            .into_iter()
            .enumerate()
            .map(|(index, boundary)| (loop_id(index), boundary))
            .collect()
    }

    #[test]
    fn planar_boundaries_decline_an_off_plane_hole() {
        let outer = square(0.0, 0.0, 10.0, 10.0);
        let mut inner = square(2.0, 2.0, 3.0, 3.0);
        for point in &mut inner {
            point.z = 10.0;
        }
        assert_eq!(
            classify_planar_boundaries(&plane(), &rows(vec![outer, inner])),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn one_boundary_is_outer() {
        assert_eq!(
            classify_planar_boundaries(&plane(), &rows(vec![square(0.0, 0.0, 1.0, 1.0)])),
            FaceLoops::classified(loop_id(0), Vec::new())
        );
    }

    #[test]
    fn containment_classifies_outer_and_hole_independent_of_order() {
        assert_eq!(
            classify_planar_boundaries(
                &plane(),
                &rows(vec![square(1.0, 1.0, 3.0, 3.0), square(0.0, 0.0, 5.0, 5.0)])
            ),
            FaceLoops::classified(loop_id(1), vec![loop_id(0)])
        );
    }

    #[test]
    fn disjoint_boundaries_remain_unspecified() {
        assert_eq!(
            classify_planar_boundaries(
                &plane(),
                &rows(vec![square(0.0, 0.0, 1.0, 1.0), square(3.0, 0.0, 4.0, 1.0)])
            ),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn a_face_past_the_point_bound_stays_unclassified_with_a_loss() {
        let hole = square(-1.0, -1.0, 1.0, 1.0);
        let outer_points = u32::try_from(super::MAX_PLANAR_BOUNDARY_POINTS + 1 - hole.len())
            .expect("fixture point count");
        let outer = (0..outer_points)
            .map(|index| {
                let angle = std::f64::consts::TAU * f64::from(index) / f64::from(outer_points);
                Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), 0.0)
            })
            .collect();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert_eq!(
            super::classify_planar_boundaries(&plane(), &rows(vec![outer, hole]), &mut refusal)
                .expect("classify planar boundaries"),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
        let notes = refusal.take_notes();
        let [note] = notes.as_slice() else {
            panic!("one bounded planar face");
        };
        assert_eq!(
            note.code,
            crate::loss::CatiaLossCode::TopologyPlanarBoundaryBounded.kind()
        );
        assert!(note
            .message
            .contains("loop catia:test:loop#0 states 4097 boundary points"));
        assert!(note.message.contains("bound of 4096 points"));
    }

    #[test]
    fn classified_and_declined_faces_within_the_bound_state_no_loss() {
        let mut refusal = crate::nurbs::LaneRefusals::new();
        for boundaries in [
            vec![square(1.0, 1.0, 3.0, 3.0), square(0.0, 0.0, 5.0, 5.0)],
            vec![square(0.0, 0.0, 1.0, 1.0), square(3.0, 0.0, 4.0, 1.0)],
        ] {
            super::classify_planar_boundaries(&plane(), &rows(boundaries), &mut refusal)
                .expect("classify planar boundaries");
        }
        assert_eq!(refusal.note_count(), 0);
    }

    #[test]
    fn overlapping_or_nested_holes_remain_unspecified() {
        let outer = square(0.0, 0.0, 10.0, 10.0);
        let unspecified = FaceLoops::unspecified(vec![loop_id(0), loop_id(1), loop_id(2)]);
        assert_eq!(
            classify_planar_boundaries(
                &plane(),
                &rows(vec![
                    outer.clone(),
                    square(1.0, 1.0, 5.0, 5.0),
                    square(4.0, 4.0, 8.0, 8.0)
                ])
            ),
            unspecified
        );
        assert_eq!(
            classify_planar_boundaries(
                &plane(),
                &rows(vec![
                    outer,
                    square(1.0, 1.0, 9.0, 9.0),
                    square(2.0, 2.0, 3.0, 3.0)
                ])
            ),
            unspecified
        );
    }

    fn classify_surface(
        surface: &SurfaceGeometry,
        rows: &[(cadmpeg_ir::ids::LoopId, Vec<Point3>)],
    ) -> FaceLoops {
        super::classify_surface_boundaries(surface, rows, &mut crate::nurbs::LaneRefusals::new())
            .expect("classify surface boundaries")
    }

    fn cylinder() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("cylinder"),
        ))
    }

    fn cone() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
            cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
                1.0,
                0.4,
            )
            .expect("cone"),
        ))
    }

    fn sphere() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("sphere"),
        ))
    }

    fn torus() -> SurfaceGeometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
                1.0,
            )
            .expect("torus"),
        ))
    }

    fn nurbs() -> SurfaceGeometry {
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let surface = NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::Polynomial {
                rows: [0.0, 1.0]
                    .map(|u| vec![Point3::new(u, 0.0, 0.0), Point3::new(u, 1.0, 0.0)])
                    .to_vec(),
            },
            false,
        )
        .expect("spline");
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))
    }

    fn axial_rectangle(min_angle: f64, min_z: f64, max_angle: f64, max_z: f64) -> Vec<Point3> {
        [
            (min_angle, min_z),
            (max_angle, min_z),
            (max_angle, max_z),
            (min_angle, max_z),
        ]
        .into_iter()
        .map(|(angle, z)| Point3::new(angle.cos(), angle.sin(), z))
        .collect()
    }

    fn sphere_rectangle(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> Vec<Point3> {
        [
            (min_lon, min_lat),
            (max_lon, min_lat),
            (max_lon, max_lat),
            (min_lon, max_lat),
        ]
        .into_iter()
        .map(|(lon, lat)| {
            let radial = lat.cos();
            Point3::new(radial * lon.cos(), radial * lon.sin(), lat.sin())
        })
        .collect()
    }

    fn torus_rectangle(min_lon: f64, min_tube: f64, max_lon: f64, max_tube: f64) -> Vec<Point3> {
        let major = 5.0;
        let minor = 1.0;
        [
            (min_lon, min_tube),
            (max_lon, min_tube),
            (max_lon, max_tube),
            (min_lon, max_tube),
        ]
        .into_iter()
        .map(|(lon, tube)| {
            let radial = major + minor * tube.cos();
            Point3::new(radial * lon.cos(), radial * lon.sin(), minor * tube.sin())
        })
        .collect()
    }

    #[test]
    fn a_cylinder_hole_is_inner_in_the_axial_chart() {
        let rows = rows(vec![
            axial_rectangle(-1.0, 0.0, 1.0, 4.0),
            axial_rectangle(-0.2, 1.0, 0.2, 2.0),
        ]);
        assert_eq!(
            classify_surface(&cylinder(), &rows),
            FaceLoops::classified(loop_id(0), vec![loop_id(1)])
        );
    }

    #[test]
    fn a_cylinder_hole_across_the_branch_cut_is_inner() {
        let pi = std::f64::consts::PI;
        let rows = rows(vec![
            axial_rectangle(pi - 0.4, 0.0, pi + 0.4, 4.0),
            axial_rectangle(pi + 0.1, 1.0, pi + 0.25, 2.0),
        ]);
        assert_eq!(
            classify_surface(&cylinder(), &rows),
            FaceLoops::classified(loop_id(0), vec![loop_id(1)])
        );
    }

    #[test]
    fn a_loop_that_winds_the_cylinder_axis_stays_unclassified() {
        let ring = [0.0_f64, 1.2, 2.4, 3.6, 4.8, 6.0]
            .into_iter()
            .map(|angle| Point3::new(angle.cos(), angle.sin(), 1.0))
            .collect();
        let rows = rows(vec![ring, axial_rectangle(-0.2, 0.0, 0.2, 2.0)]);
        assert_eq!(
            classify_surface(&cylinder(), &rows),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn a_cylinder_boundary_through_the_axis_stays_unclassified() {
        let mut hole = axial_rectangle(-0.2, 1.0, 0.2, 2.0);
        hole[0] = Point3::new(0.0, 0.0, 1.0);
        let rows = rows(vec![axial_rectangle(-1.0, 0.0, 1.0, 4.0), hole]);
        assert_eq!(
            classify_surface(&cylinder(), &rows),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn a_cone_hole_is_inner_in_the_axial_chart() {
        let rows = rows(vec![
            axial_rectangle(-1.0, 0.0, 1.0, 4.0),
            axial_rectangle(-0.2, 1.0, 0.2, 2.0),
        ]);
        assert_eq!(
            classify_surface(&cone(), &rows),
            FaceLoops::classified(loop_id(0), vec![loop_id(1)])
        );
    }

    #[test]
    fn a_sphere_hole_is_inner_in_the_longitude_latitude_chart() {
        let rows = rows(vec![
            sphere_rectangle(-0.8, -0.4, 0.8, 0.4),
            sphere_rectangle(-0.2, -0.1, 0.2, 0.1),
        ]);
        assert_eq!(
            classify_surface(&sphere(), &rows),
            FaceLoops::classified(loop_id(0), vec![loop_id(1)])
        );
    }

    #[test]
    fn a_torus_hole_is_inner_in_the_longitude_tube_chart() {
        let rows = rows(vec![
            torus_rectangle(-0.6, -0.4, 0.6, 0.4),
            torus_rectangle(-0.2, -0.1, 0.2, 0.1),
        ]);
        assert_eq!(
            classify_surface(&torus(), &rows),
            FaceLoops::classified(loop_id(0), vec![loop_id(1)])
        );
    }

    #[test]
    fn a_spline_hole_is_inner_on_the_area_vector_plane() {
        let outer = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 4.0),
            Point3::new(4.0, 4.0, 4.0),
            Point3::new(0.0, 4.0, 0.0),
        ];
        let hole = vec![
            Point3::new(1.5, 1.0, 1.5),
            Point3::new(2.5, 1.0, 2.5),
            Point3::new(2.5, 2.0, 2.5),
            Point3::new(1.5, 2.0, 1.5),
        ];
        assert_eq!(
            classify_surface(&nurbs(), &rows(vec![outer, hole])),
            FaceLoops::classified(loop_id(0), vec![loop_id(1)])
        );
    }

    #[test]
    fn a_curved_face_stays_unclassified_on_the_planar_path() {
        let rows = rows(vec![
            axial_rectangle(-1.0, 0.0, 1.0, 4.0),
            axial_rectangle(-0.2, 1.0, 0.2, 2.0),
        ]);
        assert_eq!(
            classify_planar_boundaries(&cylinder(), &rows),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn a_plane_classified_from_the_surface_matches_the_planar_path() {
        let rows = rows(vec![square(1.0, 1.0, 3.0, 3.0), square(0.0, 0.0, 5.0, 5.0)]);
        assert_eq!(
            classify_surface(&plane(), &rows),
            classify_planar_boundaries(&plane(), &rows)
        );
        assert_eq!(
            classify_surface(&plane(), &rows),
            FaceLoops::classified(loop_id(1), vec![loop_id(0)])
        );
    }
}
