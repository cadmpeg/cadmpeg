// SPDX-License-Identifier: Apache-2.0
//! Geometry-backed boundary-role derivation shared by closed topology routes.

use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::period::{nearest_turn, whole_periods};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::rings::{loop_crosses_itself, polygon_sides};
use cadmpeg_ir::numeric::planar::{align_polygons_periodic, holes_nest_once, polygon_is_simple};

const EPS_PLANAR_COORDINATE: f64 = 1.0e-10;
const EPS_AXIS_NEIGHBORHOOD: f64 = 1.0e-8;
const PLANAR_SOURCE_ROUNDOFF_FACTOR: f64 = 3.0;
const PLANAR_CURVE_FIT_TOLERANCE_MM: f64 = 0.002;

// resource-cap: MAX_PLANAR_BOUNDARY_POINTS = 4
pub(crate) const MAX_PLANAR_BOUNDARY_POINTS: usize = 16384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OuterBoundary {
    At(usize),
    Unstated,
    Bounded(usize),
}

pub(crate) fn outer_boundary(
    surface: &SurfaceGeometry,
    boundaries: &[impl AsRef<[Point3]>],
) -> OuterBoundary {
    if boundaries.len() == 1 {
        return match surface.solved() {
            Some(SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_)) => {
                OuterBoundary::Unstated
            }
            Some(SolvedSurfaceGeometry::Nurbs(nurbs))
                if nurbs.u_periodic() && nurbs.v_periodic() =>
            {
                OuterBoundary::Unstated
            }
            _ => OuterBoundary::At(0),
        };
    }
    let (polygons, periodic) = match surface.solved() {
        Some(SolvedSurfaceGeometry::Plane(plane)) => (project_plane(plane, boundaries), false),
        Some(SolvedSurfaceGeometry::Cylinder(cylinder)) => (
            project_axial(cylinder.origin().get(), cylinder.frame(), boundaries),
            true,
        ),
        Some(SolvedSurfaceGeometry::Cone(cone)) => (
            project_axial(cone.origin().get(), cone.frame(), boundaries),
            true,
        ),
        _ => return OuterBoundary::Unstated,
    };
    polygons.map_or(OuterBoundary::Unstated, |polygons| {
        outer_polygon(polygons, periodic)
    })
}

/// `point` moved onto `plane`, when it leaves the plane by no more than the
/// rounding of the stored binary32 coordinates or the fit of a stored curve.
pub(crate) fn project_source_point(point: Point3, plane: &PlaneSurface) -> Option<Point3> {
    let origin = plane.origin().get();
    let normal = *plane.frame().axis().as_raw();
    let distance = point.vector_from(origin).dot(normal);
    let scale = [point.x, point.y, point.z, origin.x, origin.y, origin.z]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
    let tolerance = (PLANAR_SOURCE_ROUNDOFF_FACTOR * f64::from(f32::EPSILON) * scale)
        .max(PLANAR_CURVE_FIT_TOLERANCE_MM);
    (distance.abs() <= tolerance).then(|| point.translated(normal, -distance))
}

fn project_plane(
    plane: &PlaneSurface,
    boundaries: &[impl AsRef<[Point3]>],
) -> Option<Vec<Vec<Point2>>> {
    let origin = plane.origin().get();
    let u_axis = *plane.frame().reference().as_raw();
    let v_axis = *plane.frame().binormal().as_raw();
    let normal = *plane.frame().axis().as_raw();
    let project = |point: &Point3| {
        let offset = point.vector_from(origin);
        let u = offset.dot(u_axis);
        let v = offset.dot(v_axis);
        let distance = offset.dot(normal);
        let scale = 1.0_f64.max(u.abs()).max(v.abs());
        (u.is_finite()
            && v.is_finite()
            && distance.is_finite()
            && distance.abs() <= EPS_PLANAR_COORDINATE * scale)
            .then(|| Point2::new(u, v))
    };
    boundaries
        .iter()
        .map(|boundary| {
            let boundary = boundary.as_ref();
            if boundary.len() < 3 {
                return None;
            }
            boundary.iter().map(project).collect()
        })
        .collect()
}

fn outer_polygon(mut polygons: Vec<Vec<Point2>>, periodic_u: bool) -> OuterBoundary {
    let (coordinate_tolerance, area_tolerance, areas) = polygon_metrics(&polygons);
    if areas
        .iter()
        .any(|area| !area.is_finite() || area.abs() <= area_tolerance)
    {
        return OuterBoundary::Unstated;
    }
    let points = polygons.iter().map(Vec::len).sum::<usize>();
    if points > MAX_PLANAR_BOUNDARY_POINTS {
        return OuterBoundary::Bounded(points);
    }
    if periodic_u
        && largest_abs(&areas).is_some_and(|outer| {
            align_polygons_periodic(&mut polygons, outer, [Some(std::f64::consts::TAU), None])
                .is_err()
        })
    {
        return OuterBoundary::Unstated;
    }
    match unique_largest(&areas, area_tolerance) {
        Some(outer)
            if polygons
                .iter()
                .all(|own| polygon_is_simple(own, coordinate_tolerance))
                && holes_nest_once(&polygons, outer, coordinate_tolerance) =>
        {
            OuterBoundary::At(outer)
        }
        _ => OuterBoundary::Unstated,
    }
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
    cadmpeg_ir::numeric::planar::polygon_area_twice(polygon)
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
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

/// Whether the holes `polygons[1..]` lie inside the outer boundary
/// `polygons[0]`, apart from one another. A polygon that crosses itself
/// decides no containment, so the holes are not refused there.
pub(crate) fn holes_lie_inside(mut polygons: Vec<Vec<Point2>>, periods: [Option<f64>; 2]) -> bool {
    if align_polygons_periodic(&mut polygons, 0, periods).is_err() {
        return false;
    }
    let (tolerance, _, _) = polygon_metrics(&polygons);
    holes_nest_once(&polygons, 0, tolerance)
        || polygons
            .iter()
            .any(|polygon| loop_crosses_itself(&polygon_sides(polygon), tolerance))
}

fn project_axial(
    origin: Point3,
    frame: &cadmpeg_ir::scalar::OrthonormalFrame3,
    boundaries: &[impl AsRef<[Point3]>],
) -> Option<Vec<Vec<Point2>>> {
    let (reference, binormal, axis) = frame_axes(frame);
    let mut polygons = Vec::new();
    for boundary in boundaries {
        let boundary = boundary.as_ref();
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
        if turn.abs() > std::f64::consts::PI {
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

fn frame_axes(
    frame: &cadmpeg_ir::scalar::OrthonormalFrame3,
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
    let mut unwrapped: Vec<f64> = Vec::with_capacity(raw.len());
    for angle in raw.iter().copied() {
        let near = unwrapped.last().copied().unwrap_or(angle);
        unwrapped.push(nearest_turn(angle, near, std::f64::consts::TAU));
    }
    let turn = match (unwrapped.first(), unwrapped.last()) {
        (Some(first), Some(last)) => whole_periods(last - first, std::f64::consts::TAU),
        _ => 0.0,
    };
    (unwrapped, turn)
}

#[cfg(test)]
mod tests {
    use super::{outer_boundary, OuterBoundary};
    use crate::test_support::test_geometry;
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::ids::LoopId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::FaceLoops;

    fn classify_surface(
        surface: &SurfaceGeometry,
        rows: &[(cadmpeg_ir::ids::LoopId, Vec<Point3>)],
    ) -> FaceLoops {
        crate::families::standard::decode::classify_surface_boundaries(
            surface,
            rows,
            &mut crate::nurbs::LaneRefusals::new(),
        )
    }

    fn plane() -> SurfaceGeometry {
        test_geometry::xy_plane(Point3::new(0.0, 0.0, 0.0))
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
            classify_surface(&plane(), &rows(vec![outer, inner])),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn containment_classifies_outer_and_hole_independent_of_order() {
        assert_eq!(
            classify_surface(
                &plane(),
                &rows(vec![square(1.0, 1.0, 3.0, 3.0), square(0.0, 0.0, 5.0, 5.0)])
            ),
            FaceLoops::classified(loop_id(1), vec![loop_id(0)])
        );
    }

    #[test]
    fn disjoint_boundaries_remain_unspecified() {
        assert_eq!(
            classify_surface(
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
            crate::families::standard::decode::classify_surface_boundaries(
                &plane(),
                &rows(vec![outer, hole]),
                &mut refusal
            ),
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
        assert!(note.message.contains(&format!(
            "loop catia:test:loop#0 states {} boundary points",
            super::MAX_PLANAR_BOUNDARY_POINTS + 1
        )));
        assert!(note.message.contains(&format!(
            "bound of {} points",
            super::MAX_PLANAR_BOUNDARY_POINTS
        )));
    }

    #[test]
    fn a_bounded_cylinder_face_is_not_reported_as_a_planar_face() {
        let cylinder = test_geometry::cylinder_surface(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        );
        let patch =
            |angle: f64, height: f64| Point3::new(10.0 * angle.cos(), 10.0 * angle.sin(), height);
        let along = u32::try_from(super::MAX_PLANAR_BOUNDARY_POINTS).expect("fixture point count");
        let outer = (0..along)
            .map(|index| patch(f64::from(index) / f64::from(along), 0.0))
            .chain([patch(1.0, 10.0), patch(0.0, 10.0)])
            .collect();
        let hole = vec![patch(0.4, 4.0), patch(0.6, 4.0), patch(0.5, 6.0)];
        let mut refusal = crate::nurbs::LaneRefusals::new();
        crate::families::standard::decode::classify_surface_boundaries(
            &cylinder,
            &rows(vec![outer, hole]),
            &mut refusal,
        );
        let [note] = &refusal.take_notes()[..] else {
            panic!("one bounded face");
        };
        assert!(!note.message.contains("planar"), "{}", note.message);
    }

    #[test]
    fn a_large_face_above_4096_points_classifies_outer_and_hole() {
        let hole = square(-1.0, -1.0, 1.0, 1.0);
        let outer_points = 5_000u32;
        let outer = (0..outer_points)
            .map(|index| {
                let angle = std::f64::consts::TAU * f64::from(index) / f64::from(outer_points);
                let radius = if index % 2 == 0 { 10.0 } else { 8.5 };
                Point3::new(radius * angle.cos(), radius * angle.sin(), 0.0)
            })
            .collect();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert_eq!(
            crate::families::standard::decode::classify_surface_boundaries(
                &plane(),
                &rows(vec![hole, outer]),
                &mut refusal
            ),
            FaceLoops::classified(loop_id(1), vec![loop_id(0)])
        );
        assert_eq!(refusal.note_count(), 0);
    }

    #[test]
    fn sweep_line_catches_crossing_and_self_intersecting_boundaries() {
        let outer = square(0.0, 0.0, 10.0, 10.0);
        let crossing_hole = square(5.0, 2.0, 12.0, 8.0);
        assert_eq!(
            classify_surface(&plane(), &rows(vec![outer, crossing_hole])),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
        let bowtie = [
            [0.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
        ]
        .into_iter()
        .map(|[x, y, z]| Point3::new(x, y, z))
        .collect();
        assert_eq!(
            classify_surface(&plane(), &rows(vec![bowtie, square(1.0, 1.0, 2.0, 2.0)])),
            FaceLoops::unspecified(vec![loop_id(0), loop_id(1)])
        );
    }

    #[test]
    fn classified_and_declined_faces_within_the_bound_state_no_loss() {
        let mut refusal = crate::nurbs::LaneRefusals::new();
        for boundaries in [
            vec![square(1.0, 1.0, 3.0, 3.0), square(0.0, 0.0, 5.0, 5.0)],
            vec![square(0.0, 0.0, 1.0, 1.0), square(3.0, 0.0, 4.0, 1.0)],
        ] {
            crate::families::standard::decode::classify_surface_boundaries(
                &plane(),
                &rows(boundaries),
                &mut refusal,
            );
        }
        assert_eq!(refusal.note_count(), 0);
    }

    #[test]
    fn overlapping_or_nested_holes_remain_unspecified() {
        let outer = square(0.0, 0.0, 10.0, 10.0);
        let unspecified = FaceLoops::unspecified(vec![loop_id(0), loop_id(1), loop_id(2)]);
        assert_eq!(
            classify_surface(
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
            classify_surface(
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

    #[test]
    fn holes_of_a_trimmed_chart_lie_apart_inside_the_outer_ring() {
        const TAU: f64 = std::f64::consts::TAU;
        let ring = |[u0, v0, u1, v1]: [f64; 4]| {
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]
                .map(cadmpeg_ir::math::Point2::from)
                .to_vec()
        };
        let outer = [0.0, 0.0, 3.0, 3.0];
        let small = [1.5, 1.5, 1.7, 1.7];
        let shifted = [1.0 + TAU, 1.0, 2.0 + TAU, 2.0];
        for (rings, expected) in [
            (vec![outer], true),
            (vec![outer, [1.0, 1.0, 2.0, 2.0]], true),
            (vec![outer, shifted], true),
            (vec![outer, shifted, small], false),
            (
                vec![outer, [1.0, 1.0, 2.0, 2.0], [2.2, 1.0, 2.8, 2.0]],
                true,
            ),
            (vec![outer, [4.0, 1.0, 5.0, 2.0]], false),
            (vec![outer, [1.0, 0.0, 2.0, 1.0]], false),
            (vec![outer, [2.0, 1.0, 4.0, 2.0]], false),
        ] {
            let polygons = rings.iter().copied().map(ring).collect();
            let inside = super::holes_lie_inside(polygons, [Some(TAU), None]);
            assert_eq!(inside, expected, "{rings:?}");
        }
    }

    fn cylinder() -> SurfaceGeometry {
        SurfaceGeometry::Solved(cadmpeg_test_support::model::z_cylinder(1.0))
    }

    fn cone() -> SurfaceGeometry {
        SurfaceGeometry::Solved(cadmpeg_test_support::model::z_cone(1.0, 1.0, 0.4))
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
    fn single_loop_on_closed_surface_stays_unstated() {
        let frame = cadmpeg_ir::scalar::OrthonormalFrame3::completing(
            cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))
                .expect("x"),
            cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0))
                .expect("y"),
        )
        .expect("frame");
        let sphere = SurfaceGeometry::Solved(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::new(
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("center"),
                frame,
                cadmpeg_ir::scalar::NonZeroLength::new(5.0).expect("radius"),
            ),
        ));
        let loop_pts: Vec<_> = [0.0_f64, 1.5, 3.0, 4.5]
            .into_iter()
            .map(|a| Point3::new(5.0 * a.cos(), 5.0 * a.sin(), 0.0))
            .collect();
        assert_eq!(
            outer_boundary(&sphere, &[loop_pts]),
            OuterBoundary::Unstated
        );
    }

    #[test]
    fn polygon_area_keeps_precision_far_from_origin() {
        let origin = 1.0e7_f64;
        let side = 1.0e-3_f64;
        let mut square = [
            super::Point2::new(origin, origin),
            super::Point2::new(origin + side, origin),
            super::Point2::new(origin + side, origin + side),
            super::Point2::new(origin, origin + side),
        ];
        let area = super::polygon_area(&square);
        assert!(area > 0.0 && (area - 1.0e-6).abs() < 1.0e-9, "got {area}");
        square.reverse();
        let reversed = super::polygon_area(&square);
        assert!(
            reversed < 0.0 && (reversed + 1.0e-6).abs() < 1.0e-9,
            "got {reversed}"
        );
    }

    #[test]
    fn an_outline_that_crosses_itself_refuses_no_hole() {
        let p = |[u, v]: [f64; 2]| super::Point2::new(u, v);
        let bow = [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 6.0]].map(p);
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(p);
        let outside = [[20.0, 0.0], [22.0, 0.0], [22.0, 2.0], [20.0, 2.0]].map(p);
        let holes_of = |outer: &[super::Point2]| {
            super::holes_lie_inside(vec![outer.to_vec(), outside.to_vec()], [None, None])
        };
        assert!(!holes_of(&square));
        assert!(holes_of(&bow));
    }

    #[test]
    fn holes_lie_inside_checks_helical_and_dense_tail_periodic_loops() {
        const TAU: f64 = std::f64::consts::TAU;
        let p = |[u, v]: [f64; 2]| super::Point2::new(u, v);
        let ribbon = vec![p([0.0, 0.0]), p([2.0, 0.0]), p([7.0, 5.0]), p([5.0, 5.0])];
        let hole = vec![
            p([0.2, 0.05]),
            p([0.4, 0.05]),
            p([0.4, 0.15]),
            p([0.2, 0.15]),
        ];
        assert!(super::holes_lie_inside(
            vec![ribbon, hole],
            [Some(TAU), None]
        ));

        let mut dense = vec![p([0.0, 0.0]), p([5.0, 0.0]), p([5.0, 5.0])];
        for i in 0..20 {
            dense.push(p([4.9 + f64::from(i) * 0.001, 4.9]));
        }
        dense.push(p([0.0, 5.0]));
        let tail_hole = vec![p([0.2, 0.2]), p([0.5, 0.2]), p([0.5, 0.5]), p([0.2, 0.5])];
        assert!(super::holes_lie_inside(
            vec![dense, tail_hole],
            [Some(TAU), None]
        ));
    }
}
