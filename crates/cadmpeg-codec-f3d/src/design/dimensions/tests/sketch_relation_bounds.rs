// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit tests for concentric arc separation, linear-tolerance angle
//! matching, midpoint and NURBS symmetry relations, spatial state-zero owner
//! roles, and clamped NURBS/ellipse offset endpoint frames.

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

use crate::design::dimensions::{
    concentric_circle_separation, counted_role_relation_at_tolerance,
    ellipse_nurbs_offset_frame_distance, line_angle_matches_at_tolerance,
    nurbs_offset_frame_distance_relaxed, reflected_geometry_matches_at_tolerance,
    spatial_state_zero_group_relation,
};
use crate::design::sketches::{
    SketchConstraintDefinition, SketchEntity, SketchGeometry, SpatialSketchConstraintDefinition,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::records::sketch_relations::SketchConstraintKind;
use cadmpeg_ir::design::stated_relation::SketchLocus;

const TEST_TOL: f64 = 1.0e-5;

fn sketch_id() -> SketchId {
    SketchId::mint("synthetic:test:id#sketch-relation-bounds").unwrap()
}

fn spatial_sketch_id() -> SpatialSketchId {
    SpatialSketchId::mint("synthetic:test:id#spatial-relation-bounds").unwrap()
}

fn entity(name: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch_id(),
        geometry,
    )
}

fn spatial_entity(name: &str, geometry: SpatialSketchGeometry) -> SpatialSketchEntity {
    SpatialSketchEntity::new(
        SpatialSketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        spatial_sketch_id(),
        geometry,
    )
}

fn cubic_nurbs(points: Vec<Point2>, weights: Option<Vec<f64>>) -> PcurveNurbs {
    PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points,
        weights,
        false,
    )
    .unwrap()
}

#[test]
fn concentric_separation_accepts_overlapping_arcs_and_rejects_disjoint() {
    let circle = entity(
        "circle",
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(20.0).unwrap()).unwrap(),
    );
    let inner_arc = entity(
        "inner-arc",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(15.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(1.0).unwrap(),
        )
        .unwrap(),
    );
    let outer_overlap = entity(
        "outer-overlap",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(20.0).unwrap(),
            Angle::new(0.5).unwrap(),
            Angle::new(1.5).unwrap(),
        )
        .unwrap(),
    );
    let outer_disjoint = entity(
        "outer-disjoint",
        SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(20.0).unwrap(),
            Angle::new(2.0).unwrap(),
            Angle::new(3.0).unwrap(),
        )
        .unwrap(),
    );

    assert!(concentric_circle_separation(
        &circle, &inner_arc, 5.0, TEST_TOL
    ));
    assert!(concentric_circle_separation(
        &inner_arc,
        &outer_overlap,
        5.0,
        TEST_TOL
    ));
    assert!(!concentric_circle_separation(
        &inner_arc,
        &outer_disjoint,
        5.0,
        TEST_TOL
    ));
    assert!(!concentric_circle_separation(
        &inner_arc,
        &outer_overlap,
        4.0,
        TEST_TOL
    ));
}

#[test]
fn line_angle_tolerance_scales_with_linear_tolerance_and_caps() {
    let expected = 40.0_f64.to_radians();
    let base = entity(
        "base",
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.5, 0.0)).unwrap(),
    );
    let tiny_drift = expected + 2.0e-7;
    let slightly_off = entity(
        "slightly-off",
        SketchGeometry::line(
            Point2::new(0.0, 0.0),
            Point2::new(1.5 * tiny_drift.cos(), 1.5 * tiny_drift.sin()),
        )
        .unwrap(),
    );
    let large_drift = expected + 2.0e-4;
    let far_off = entity(
        "far-off",
        SketchGeometry::line(
            Point2::new(0.0, 0.0),
            Point2::new(1.5 * large_drift.cos(), 1.5 * large_drift.sin()),
        )
        .unwrap(),
    );

    assert!(line_angle_matches_at_tolerance(
        &base.geometry,
        &slightly_off.geometry,
        expected,
        TEST_TOL
    ));
    assert!(!line_angle_matches_at_tolerance(
        &base.geometry,
        &slightly_off.geometry,
        expected,
        0.0
    ));
    assert!(!line_angle_matches_at_tolerance(
        &base.geometry,
        &far_off.geometry,
        expected,
        TEST_TOL
    ));
}

#[test]
fn midpoint_owner_role_checks_line_midpoint_within_linear_tolerance() {
    let line = entity(
        "mid-line",
        SketchGeometry::line(Point2::new(-10.0, 4.0), Point2::new(10.0, 4.0)).unwrap(),
    );
    let mid = entity(
        "mid-point",
        SketchGeometry::point(Point2::new(0.0, 4.0 + 2.0e-8)).unwrap(),
    );
    let off = entity(
        "off-point",
        SketchGeometry::point(Point2::new(0.0, 4.0 + 1.0e-3)).unwrap(),
    );
    let circle = entity(
        "mid-circle",
        SketchGeometry::circle(Point2::new(0.0, 4.0), Length::new(10.0).unwrap()).unwrap(),
    );

    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&mid, &line],
            &[SketchConstraintKind::Midpoint],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Midpoint {
            point: SketchLocus::Entity(mid.id().clone()),
            entity: line.id().clone(),
        })
    );
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&line, &mid],
            &[SketchConstraintKind::Midpoint],
            TEST_TOL,
        ),
        Some(SketchConstraintDefinition::Midpoint {
            point: SketchLocus::Entity(mid.id().clone()),
            entity: line.id().clone(),
        })
    );
    assert!(counted_role_relation_at_tolerance(
        &[&off, &line],
        &[SketchConstraintKind::Midpoint],
        TEST_TOL,
    )
    .is_none());
    assert!(counted_role_relation_at_tolerance(
        &[&mid, &circle],
        &[SketchConstraintKind::Midpoint],
        TEST_TOL,
    )
    .is_none());
}

#[test]
fn reflected_nurbs_matches_forward_and_reversed_poles_and_rejects_mismatches() {
    let axis_start = Point2::new(0.0, 0.0);
    let axis_end = Point2::new(0.0, 10.0);
    let first = SketchGeometry::Curve(PlanarCurve::Nurbs(cubic_nurbs(
        vec![
            Point2::new(2.0, 0.0),
            Point2::new(4.0, 2.0),
            Point2::new(5.0, 6.0),
            Point2::new(3.0, 8.0),
        ],
        None,
    )));
    let mirrored_forward = SketchGeometry::Curve(PlanarCurve::Nurbs(cubic_nurbs(
        vec![
            Point2::new(-2.0, 0.0),
            Point2::new(-4.0, 2.0),
            Point2::new(-5.0, 6.0),
            Point2::new(-3.0, 8.0),
        ],
        None,
    )));
    let mirrored_reversed = SketchGeometry::Curve(PlanarCurve::Nurbs(cubic_nurbs(
        vec![
            Point2::new(-3.0, 8.0),
            Point2::new(-5.0, 6.0),
            Point2::new(-4.0, 2.0),
            Point2::new(-2.0, 0.0),
        ],
        None,
    )));
    let weighted_mismatch = SketchGeometry::Curve(PlanarCurve::Nurbs(cubic_nurbs(
        vec![
            Point2::new(-2.0, 0.0),
            Point2::new(-4.0, 2.0),
            Point2::new(-5.0, 6.0),
            Point2::new(-3.0, 8.0),
        ],
        Some(vec![1.0, 2.0, 1.0, 1.0]),
    )));
    let shifted_pole = SketchGeometry::Curve(PlanarCurve::Nurbs(cubic_nurbs(
        vec![
            Point2::new(-2.0, 0.0),
            Point2::new(-4.0, 2.0),
            Point2::new(-5.0, 6.0),
            Point2::new(-3.1, 8.0),
        ],
        None,
    )));

    assert!(reflected_geometry_matches_at_tolerance(
        &first,
        &mirrored_forward,
        &axis_start,
        &axis_end,
        TEST_TOL
    ));
    assert!(reflected_geometry_matches_at_tolerance(
        &first,
        &mirrored_reversed,
        &axis_start,
        &axis_end,
        TEST_TOL
    ));
    assert!(!reflected_geometry_matches_at_tolerance(
        &first,
        &weighted_mismatch,
        &axis_start,
        &axis_end,
        TEST_TOL
    ));
    assert!(!reflected_geometry_matches_at_tolerance(
        &first,
        &shifted_pole,
        &axis_start,
        &axis_end,
        TEST_TOL
    ));
}

#[test]
fn a_mirror_image_run_backwards_has_the_knots_reflected() {
    let spline = |knots: [f64; 7], poles: [[f64; 2]; 4]| {
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
                2,
                knots.to_vec(),
                cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::Polynomial {
                    points: poles.map(|[u, v]| Point2::new(u, v)).to_vec(),
                },
                false,
            )
            .unwrap(),
        ))
    };
    let uneven = [0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0];
    let reflected = [0.0, 0.0, 0.0, 2.0, 3.0, 3.0, 3.0];
    let first = spline(uneven, [[2.0, 0.0], [4.0, 2.0], [5.0, 6.0], [3.0, 8.0]]);
    let backwards = [[-3.0, 8.0], [-5.0, 6.0], [-4.0, 2.0], [-2.0, 0.0]];
    let mirrors = |second: &SketchGeometry| {
        reflected_geometry_matches_at_tolerance(
            &first,
            second,
            &Point2::new(0.0, 0.0),
            &Point2::new(0.0, 10.0),
            TEST_TOL,
        )
    };
    assert!(mirrors(&spline(reflected, backwards)));
    assert!(!mirrors(&spline(uneven, backwards)));
}

#[test]
fn spatial_state_zero_accepts_coincident_points_and_concentric_circles() {
    let p1 = spatial_entity(
        "p1",
        SpatialSketchGeometry::point(Point3::new(1.0, 2.0, 3.0)).unwrap(),
    );
    let p2 = spatial_entity(
        "p2",
        SpatialSketchGeometry::point(Point3::new(1.0, 2.0, 3.0 + 1.0e-7)).unwrap(),
    );
    let p_far = spatial_entity(
        "p-far",
        SpatialSketchGeometry::point(Point3::new(1.0, 2.0, 3.1)).unwrap(),
    );
    let c1 = spatial_entity(
        "c1",
        SpatialSketchGeometry::circle(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(10.0).unwrap(),
        )
        .unwrap(),
    );
    let c2 = spatial_entity(
        "c2",
        SpatialSketchGeometry::circle(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(8.0).unwrap(),
        )
        .unwrap(),
    );
    let c_tilted = spatial_entity(
        "c-tilted",
        SpatialSketchGeometry::circle(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(8.0).unwrap(),
        )
        .unwrap(),
    );

    assert_eq!(
        spatial_state_zero_group_relation(&p1, &p2, 0x1, TEST_TOL),
        Some(SpatialSketchConstraintDefinition::Coincident {
            first: p1.id().clone(),
            second: p2.id().clone(),
        })
    );
    assert!(spatial_state_zero_group_relation(&p1, &p_far, 0x1, TEST_TOL).is_none());
    assert_eq!(
        spatial_state_zero_group_relation(&c1, &c2, 0x4, TEST_TOL),
        Some(SpatialSketchConstraintDefinition::Concentric {
            first: c1.id().clone(),
            second: c2.id().clone(),
        })
    );
    assert!(spatial_state_zero_group_relation(&c1, &c_tilted, 0x4, TEST_TOL).is_none());
    assert!(spatial_state_zero_group_relation(&p1, &p2, 0x40, TEST_TOL).is_none());
}

#[test]
fn nurbs_and_ellipse_offset_endpoint_frames_cover_closed_quantized_and_ellipse_pairs() {
    // Closed clamped cubic loop and its inward offset preserve traversal order.
    let closed_src = cubic_nurbs(
        vec![
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(-10.0, 10.0),
            Point2::new(10.0, 0.0),
        ],
        None,
    );
    let closed_res = cubic_nurbs(
        vec![
            Point2::new(8.0, 0.0),
            Point2::new(8.0, 10.0),
            Point2::new(-8.0, 10.0),
            Point2::new(8.0, 0.0),
        ],
        None,
    );
    // Use matched smooth seam (parallel start and end tangents along +v).
    let smooth_src = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        vec![
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 5.0),
            Point2::new(0.0, 10.0),
            Point2::new(10.0, -5.0),
            Point2::new(10.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    let smooth_res = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0],
        vec![
            Point2::new(8.0, 0.0),
            Point2::new(8.0, 5.0),
            Point2::new(0.0, 8.0),
            Point2::new(8.0, -5.0),
            Point2::new(8.0, 0.0),
        ],
        None,
        false,
    )
    .unwrap();
    assert_eq!(
        nurbs_offset_frame_distance_relaxed(&smooth_src, &smooth_res, TEST_TOL)
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(2.0)
    );
    // Non-smooth seam is rejected.
    assert!(nurbs_offset_frame_distance_relaxed(&closed_src, &closed_res, TEST_TOL).is_none());

    // Short-span quantized endpoint tangent (~5e-8 cross on span 0.1).
    let q_src = cubic_nurbs(
        vec![
            Point2::new(0.0, 0.0),
            Point2::new(0.1, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(1.1, 0.0),
        ],
        None,
    );
    let q_res = cubic_nurbs(
        vec![
            Point2::new(0.0, 2.0),
            Point2::new(0.1, 2.0 + 5.0e-9),
            Point2::new(1.0, 2.0),
            Point2::new(1.1, 2.0),
        ],
        None,
    );
    let q_bad = cubic_nurbs(
        vec![
            Point2::new(0.0, 2.0),
            Point2::new(0.1, 2.0 + 1.0e-4),
            Point2::new(1.0, 2.0),
            Point2::new(1.1, 2.0),
        ],
        None,
    );
    assert!(
        nurbs_offset_frame_distance_relaxed(&q_src, &q_res, TEST_TOL)
            .is_some_and(|v| (v.get() - 2.0).abs() <= TEST_TOL)
    );
    assert!(nurbs_offset_frame_distance_relaxed(&q_src, &q_bad, TEST_TOL).is_none());

    // Trimmed ellipse quarter-arc (t in [0, pi/2]) offset outward by 3.0.
    let center = FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap();
    let major = UnitVector2::new([1.0, 0.0]).unwrap();
    let radii = [
        PositiveLength::try_from(Length::new(10.0).unwrap()).unwrap(),
        PositiveLength::try_from(Length::new(6.0).unwrap()).unwrap(),
    ];
    let range = [
        Angle::new(0.0).unwrap(),
        Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
    ];
    let ellipse_res = cubic_nurbs(
        vec![
            Point2::new(13.0, 0.0),
            Point2::new(13.0, 4.0),
            Point2::new(4.0, 9.0),
            Point2::new(0.0, 9.0),
        ],
        None,
    );
    let ellipse_bad = cubic_nurbs(
        vec![
            Point2::new(13.0, 0.0),
            Point2::new(13.0, 4.0),
            Point2::new(4.0, 10.0),
            Point2::new(0.0, 10.0),
        ],
        None,
    );
    assert!(ellipse_nurbs_offset_frame_distance(
        center,
        major,
        radii,
        range,
        &ellipse_res,
        TEST_TOL
    )
    .is_some_and(|v| (v.get() + 3.0).abs() <= TEST_TOL));
    assert!(ellipse_nurbs_offset_frame_distance(
        center,
        major,
        radii,
        range,
        &ellipse_bad,
        TEST_TOL
    )
    .is_none());
}

#[test]
fn mirrored_lines_and_arcs_match_within_the_given_tolerance() {
    let point = |u: f64, v: f64| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let line = |start: FinitePoint2, end: FinitePoint2| {
        SketchGeometry::Curve(PlanarCurve::Line { start, end })
    };
    let arc = |center: FinitePoint2, start: f64, end: f64| {
        SketchGeometry::Curve(PlanarCurve::Arc {
            center,
            radius: PositiveLength::new(5.0).unwrap(),
            start: Angle::new(start).unwrap(),
            end: Angle::new(end).unwrap(),
        })
    };
    let mirrors = |first: &SketchGeometry, second: &SketchGeometry, linear_tolerance: f64| {
        reflected_geometry_matches_at_tolerance(
            first,
            second,
            &Point2::new(0.0, 0.0),
            &Point2::new(0.0, 10.0),
            linear_tolerance,
        )
    };
    let near = -10.000_000_5;
    let first = line(point(10.0, 0.0), point(10.0, 20.0));
    let second = line(point(near, 0.0), point(near, 20.0));
    assert!(mirrors(&first, &second, 1.0e-6));
    assert!(!mirrors(&first, &second, 1.0e-7));
    let first = arc(point(10.0, 0.0), 0.0, 1.0);
    let second = arc(
        point(near, 0.0),
        std::f64::consts::PI - 1.0,
        std::f64::consts::PI,
    );
    assert!(mirrors(&first, &second, 1.0e-6));
    assert!(!mirrors(&first, &second, 1.0e-7));
}

#[test]
fn a_half_circle_with_its_ends_on_the_axis_mirrors_the_other_half_only() {
    use std::f64::consts::PI;
    let half = |start: f64, end: f64| {
        SketchGeometry::Curve(PlanarCurve::Arc {
            center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
            radius: PositiveLength::new(1.0).unwrap(),
            start: Angle::new(start).unwrap(),
            end: Angle::new(end).unwrap(),
        })
    };
    let mirrors = |first: &SketchGeometry, second: &SketchGeometry| {
        reflected_geometry_matches_at_tolerance(
            first,
            second,
            &Point2::new(-1.0, 0.0),
            &Point2::new(1.0, 0.0),
            0.0,
        )
    };
    assert!(mirrors(&half(0.0, PI), &half(PI, 2.0 * PI)));
    assert!(!mirrors(&half(0.0, PI), &half(0.0, PI)));
}
