// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit tests for concentric arc separation, linear-tolerance angle
//! matching, midpoint and NURBS symmetry relations, spatial state-zero owner
//! roles.

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use crate::design::dimensions::{
    concentric_circle_separation, counted_role_relation_at_tolerance, line_angle_matches,
    reflected_geometry_matches_at_tolerance, spatial_state_zero_group_relation,
    state_zero_group_relation,
};
use crate::design::sketches::{
    SketchConstraintDefinition, SketchEntity, SketchGeometry, SpatialSketchConstraintDefinition,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::design::solved_relation::{shapes_meet, solved_holds};
use cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, SketchRelation};
use cadmpeg_ir::design::sketch_measure::Shape;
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

    assert!(line_angle_matches(
        &base.geometry,
        &slightly_off.geometry,
        expected,
        TEST_TOL
    ));
    assert!(!line_angle_matches(
        &base.geometry,
        &slightly_off.geometry,
        expected,
        0.0
    ));
    assert!(!line_angle_matches(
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

#[test]
fn lines_of_lengths_within_the_linear_tolerance_are_equal() {
    let lines = [("first", 10.0), ("second", 10.000_01)].map(|(name, length)| {
        entity(
            name,
            SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(length, 0.0)).unwrap(),
        )
    });
    assert_eq!(
        counted_role_relation_at_tolerance(
            &[&lines[0], &lines[1]],
            &[SketchConstraintKind::Equal],
            1.0e-4,
        ),
        Some(SketchConstraintDefinition::Equal {
            first: lines[0].id().clone(),
            second: lines[1].id().clone(),
        })
    );
}

#[test]
fn circles_and_lines_within_the_linear_tolerance_are_coradial_and_collinear() {
    let circles = [("inner", 2.0), ("outer", 2.000_01)].map(|(name, radius)| {
        entity(
            name,
            SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap()).unwrap(),
        )
    });
    assert_eq!(
        state_zero_group_relation(&[&circles[0], &circles[1]], 0, 1.0e-4),
        Some(SketchConstraintDefinition::Coradial {
            first: circles[0].id().clone(),
            second: circles[1].id().clone(),
        })
    );
    let lines = [("first", 0.0, 0.0), ("second", 6.0, 1.0e-5)].map(|(name, u, v)| {
        entity(
            name,
            SketchGeometry::line(Point2::new(u, v), Point2::new(u + 5.0, v)).unwrap(),
        )
    });
    assert_eq!(
        state_zero_group_relation(&[&lines[0], &lines[1]], 0, 1.0e-4),
        Some(SketchConstraintDefinition::Collinear {
            first: lines[0].id().clone(),
            second: lines[1].id().clone(),
        })
    );
}

#[test]
fn short_lines_are_not_parallel_beyond_the_limit_of_a_direction() {
    let lines = [("first", 0.0), ("second", 5.0e-4_f64)].map(|(name, angle)| {
        entity(
            name,
            SketchGeometry::line(
                Point2::new(0.0, 0.0),
                Point2::new(0.1 * angle.cos(), 0.1 * angle.sin()),
            )
            .unwrap(),
        )
    });
    let relation = SketchRelation::<Planar>::Parallel {
        a: Operand::Entity(lines[0].id().clone()),
        b: Operand::Entity(lines[1].id().clone()),
    };
    let shape = |operand: &Operand<Planar>| {
        let line = lines
            .iter()
            .find(|line| *operand == Operand::Entity(line.id().clone()))?;
        line.geometry.curve().and_then(Shape::of_planar)
    };
    assert!(!solved_holds(&relation, shape, 1.0e-4));
}

#[test]
fn a_direction_is_known_beyond_its_ends_within_one_limit() {
    let holds_at = |length: f64, off: f64| {
        let line = Shape::segment([0.0, 0.0], [length, 0.0]).expect("segment");
        shapes_meet(Shape::point([10.0, off]), line, 1.0e-6)
    };
    // 2e-6 / 1 mm is below the limit of 1e-4 rad.
    assert!(holds_at(1.0, 1.5e-5));
    assert!(!holds_at(1.0, 3.0e-5));
    // 2e-6 / 0.01 mm is 2e-4 rad, above the limit.
    assert!(holds_at(0.01, 0.5e-3));
    assert!(!holds_at(0.01, 1.5e-3));
}
