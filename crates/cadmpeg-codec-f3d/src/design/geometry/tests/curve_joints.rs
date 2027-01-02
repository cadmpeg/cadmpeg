// SPDX-License-Identifier: Apache-2.0
//! Curves that lie on one carrier or meet at one joint, up to rounding.

use std::f64::consts::{FRAC_PI_2, PI};

use super::super::elliptical_arcs::EllipticalArcs;
use super::super::{ArrangementMode, PointGrid};
use super::*;
use crate::design::test_support::sketch_with_loops;

const TOLERANCE: f64 = 1.0e-6;

fn sketch_id() -> SketchId {
    SketchId::mint("synthetic:test:id#joints").unwrap()
}

fn line(name: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity {
    line_entity(
        &sketch_id(),
        &format!("synthetic:test:id#{name}"),
        start,
        end,
    )
}

fn entity(name: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch_id(),
        geometry,
    )
}

fn arc(name: &str, center: (f64, f64), radius: f64, [start, end]: [f64; 2]) -> SketchEntity {
    entity(
        name,
        SketchGeometry::arc(
            Point2::new(center.0, center.1),
            Length::new(radius).unwrap(),
            Angle::new(start).unwrap(),
            Angle::new(end).unwrap(),
        )
        .unwrap(),
    )
}

fn face_count(entities: &[SketchEntity], work: &ProfileGeometryWork) -> Option<usize> {
    crate::test_support::with_decode_context(|ctx| {
        super::super::sketch_arrangement_faces_with_nodes(
            &sketch_with_loops(sketch_id(), &[]),
            entities,
            TOLERANCE,
            work,
            ctx,
            PointGrid::new(TOLERANCE),
            (ArrangementMode::AllCurves, EllipticalArcs::Edges),
        )
    })
    .unwrap()
    .map(|faces| faces.len())
}

/// The number of faces when the crossings of the curves are nodes too.
fn crossed_face_count(entities: &[SketchEntity]) -> Option<usize> {
    crate::test_support::with_decode_context(|ctx| {
        super::super::curve_arrangement_faces(
            &sketch_with_loops(sketch_id(), &[]),
            entities,
            TOLERANCE,
            &local_profile_work(),
            ctx,
            true,
        )
    })
    .unwrap()
    .map(|faces| faces.len())
}

#[test]
fn two_arcs_of_one_circle_up_to_rounding_meet_only_at_their_ends() {
    for (center, radius) in [((0.0, 0.0), 10.0 + 1.0e-12), ((1.0e-13, 0.0), 10.0)] {
        let entities = [
            arc("upper", (0.0, 0.0), 10.0, [0.0, PI]),
            arc("lower", center, radius, [PI, 2.0 * PI]),
            line("chord", (-10.0, 0.0), (10.0, 0.0)),
        ];
        assert_eq!(face_count(&entities, &local_profile_work()), Some(2));
    }
}

#[test]
fn overlapping_arcs_of_one_circle_up_to_rounding_meet() {
    let quarter = |center: (f64, f64), radius: f64| PlanarSegment::Arc {
        center: Point2::new(center.0, center.1),
        radius: positive_radius(radius),
        start_angle: 0.0,
        end_angle: FRAC_PI_2,
    };
    for (center, radius) in [
        ((1.0e-13, 0.0), 10.0),
        ((0.0, 0.0), 10.0 + 1.0e-12),
        ((1.0e-12, 0.0), 10.0 + 1.0e-11),
    ] {
        assert!(super::super::boundary_segments_intersect(
            &quarter((0.0, 0.0), 10.0),
            &quarter(center, radius),
            1.0e-6,
        ));
    }
}

/// The line runs beside the top of the arc, or cuts a sliver off it there. The
/// end of the arc and the cut are two nodes.
#[test]
fn a_line_that_cuts_a_sliver_off_an_arc_divides_the_area_beside_it() {
    for height in [5.0e-9, -5.0e-9] {
        for turn in [0.0, FRAC_PI_2, PI, -FRAC_PI_2] {
            let (sin, cos) = turn.sin_cos();
            let at = |u: f64, v: f64| (u * cos - v * sin, u * sin + v * cos);
            let entities = [
                line("bottom", at(-3.0, -2.0), at(3.0, -2.0)),
                line("right", at(3.0, -2.0), at(3.0, 1.0)),
                line("top", at(3.0, 1.0), at(-3.0, 1.0)),
                line("left", at(-3.0, 1.0), at(-3.0, -2.0)),
                line("middle", at(-3.0, height), at(3.0, height)),
                arc("round", at(0.0, -1.0), 1.0, [FRAC_PI_2 + turn, PI + turn]),
                line("post", at(-1.0, -1.0), at(-1.0, -2.0)),
            ];
            assert_eq!(crossed_face_count(&entities), Some(3), "{height} {turn}");
        }
    }
}

#[test]
fn a_joint_holds_a_crossing_as_far_from_it_as_two_welded_ends() {
    let entities = [
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (0.0, 0.9e-6), (10.0, -6.9)),
        line("c", (10.0, 0.0), (10.0, -6.9)),
    ];
    assert_eq!(face_count(&entities, &local_profile_work()), Some(1));
}

#[test]
fn loops_and_faces_join_a_chain_of_near_ends_in_one_node() {
    let entities = [
        line("a", (0.0, 0.0), (0.0, 5.0)),
        line("b", (1.6e-6, 0.0), (5.0, 5.0)),
        line("c", (0.8e-6, 0.0), (5.0, 0.0)),
        line("d", (0.0, 5.0), (5.0, 5.0)),
        line("e", (5.0, 5.0), (5.0, 0.0)),
    ];
    let loops = crate::test_support::with_decode_context(|ctx| {
        closed_sketch_profiles(ctx, &sketch_id(), &entities, TOLERANCE)
    })
    .unwrap();
    assert_eq!(loops.len(), 2);
    assert_eq!(face_count(&entities, &local_profile_work()), Some(2));
}

/// An arch over a base, and a stem from the base to the knot in the middle of
/// the arch. The stem ends a rounding error before or after the knot.
#[test]
fn a_line_that_ends_beside_a_knot_of_a_spline_divides_the_region_under_it() {
    let arch = || {
        entity(
            "arch",
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                PcurveNurbs::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
                    [(1.0, 0.0), (4.0, 5.0), (9.0, 5.0), (12.0, 0.0)]
                        .map(|(u, v)| Point2::new(u, v))
                        .to_vec(),
                    None,
                    false,
                )
                .unwrap(),
            )),
        )
    };
    for middle in [6.5, 6.5 - 8.0e-15, 6.5 + 8.0e-15] {
        let entities = [
            arch(),
            line("base", (1.0, 0.0), (12.0, 0.0)),
            line("stem", (middle, 0.0), (middle, 5.0)),
        ];
        assert_eq!(
            face_count(&entities, &local_profile_work()),
            Some(2),
            "{middle:?}"
        );
    }
}

#[test]
fn far_apart_curves_cost_no_pair_work() {
    let entities = (0..300)
        .map(|index| {
            let at = 10.0 * f64::from(index);
            line(&format!("line-{index}"), (at, 0.0), (at + 1.0, 0.0))
        })
        .collect::<Vec<_>>();
    let work = ProfileGeometryWork::with_arrangement_work(50_000);
    let nodes = super::super::arrangement_intersection_nodes(
        &sketch_with_loops(sketch_id(), &[]),
        &entities,
        (false, EllipticalArcs::Edges),
        TOLERANCE,
        &work,
    );
    assert!(nodes.is_some_and(|nodes| nodes.points().is_empty()));
    assert!(!work.skipped());
    let curves = entities.iter().collect::<Vec<_>>();
    assert_eq!(
        super::super::detached_curves(&curves, TOLERANCE, &work),
        Some(vec![true; 300])
    );
}

#[test]
fn the_curves_beside_the_largest_group_lie_apart() {
    let corner = [
        line("a", (0.0, 0.0), (4.0, 0.0)),
        line("b", (4.0, 0.0), (4.0, 3.0)),
        line("c", (4.0, 3.0), (0.0, 3.0)),
    ];
    let away = [
        line("d", (10.0, 0.0), (14.0, 0.0)),
        line("e", (14.0, 0.0), (14.0, 3.0)),
        line("f", (0.0, 9.0), (4.0, 9.0)),
    ];
    let detached = |curves: &[&SketchEntity]| {
        super::super::detached_curves(curves, TOLERANCE, &ProfileGeometryWork::new())
    };
    let [bottom, right, top] = corner.each_ref();
    let [far, beside_far, above] = away.each_ref();
    assert_eq!(
        detached(&[bottom, far, right, above, beside_far, top]),
        Some(vec![false, true, false, true, true, false])
    );
    assert_eq!(
        detached(&[bottom, right, far, beside_far, above]),
        Some(vec![false, false, false, false, true])
    );
}

#[test]
fn a_boundary_use_holds_only_the_points_of_its_own_part() {
    let whole = line("whole", (0.0, 0.0), (10.0, 0.0));
    let spline = entity(
        "spline",
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)],
                None,
                false,
            )
            .unwrap(),
        )),
    );
    for (curve, range, point, held) in [
        (&whole, [0.5, 1.0], Point2::new(2.0, 0.0), false),
        (&whole, [0.0, 0.5], Point2::new(2.0, 0.0), true),
        (&whole, [0.5, 1.0], Point2::new(5.0 - 5.0e-7, 0.0), true),
        (&spline, [0.5, 1.0], Point2::new(2.0, 0.0), false),
        (&spline, [0.0, 0.5], Point2::new(2.0, 0.0), true),
    ] {
        assert_eq!(
            super::super::point_on_profile_boundary_use(
                point,
                &forward_boundary_use(curve.id().clone(), range),
                curve,
                TOLERANCE,
            ),
            held,
            "{} {range:?} {point:?}",
            curve.id()
        );
    }
}

#[test]
fn an_arc_use_holds_the_points_past_its_ends_within_the_tolerance() {
    let round = arc("round", (0.0, 0.0), 10.0, [0.0, 0.1]);
    let past = |angle: f64| Point2::new(10.0 * angle.cos(), 10.0 * angle.sin());
    for (range, point, held) in [
        ([0.0, 0.1], past(0.1 + 0.5e-7), true),
        ([0.0, 0.1], past(-0.5e-7), true),
        ([0.0, 0.05], past(0.05 + 3.0e-7), false),
    ] {
        assert_eq!(
            super::super::point_on_profile_boundary_use(
                point,
                &forward_boundary_use(round.id().clone(), range),
                &round,
                TOLERANCE,
            ),
            held,
            "{range:?} {point:?}"
        );
    }
}

#[test]
fn a_spline_without_speed_at_a_joint_is_not_a_straight_line_there() {
    let spline = entity(
        "slow",
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                [(0.0, 0.0), (0.0, 0.0), (1.0, 0.0), (2.0, 1.0)]
                    .map(|(u, v)| Point2::new(u, v))
                    .to_vec(),
                None,
                false,
            )
            .unwrap(),
        )),
    );
    let entities = [
        spline,
        arc("left", (0.0, 5.0), 5.0, [-FRAC_PI_2, 0.0]),
        line("back", (0.0, 0.0), (-1.0, 0.0)),
    ];
    let edge = |entity: usize, range: [f64; 2], polyline: &[(f64, f64)]| {
        super::super::SketchArrangementEdge {
            nodes: [0, entity + 1],
            boundary: forward_boundary_use(entities[entity].id().clone(), range),
            entity,
            polyline: polyline.iter().map(|(u, v)| Point2::new(*u, *v)).collect(),
            coincident: Vec::new(),
        }
    };
    let departures = [
        edge(0, [0.0, 1.0], &[(0.0, 0.0), (0.1, 0.01)]),
        edge(1, [-FRAC_PI_2, 0.0], &[(0.0, 0.0), (0.1, 0.001)]),
        edge(2, [0.0, 1.0], &[(0.0, 0.0), (-1.0, 0.0)]),
    ]
    .map(|edge| super::super::arrangement_departure(&edge, false, &entities).unwrap());
    assert!(!super::super::order_departures(
        &mut [0, 1, 2],
        &departures,
        TOLERANCE
    ));
}

#[test]
fn a_face_far_from_the_origin_takes_its_side_from_the_curves_and_not_their_chords() {
    // Far from the origin the arc is flattened to two chords, which lie
    // inside the spline that the arc goes around.
    let left = 1.0e8;
    let radius = |sagitta: f64| (25.0 + sagitta * sagitta) / (2.0 * sagitta);
    let inner = radius(0.5);
    let poles = (0..=32)
        .map(|index| {
            let u = 10.0 * f64::from(index) / 32.0;
            let v = 0.5 - inner + (inner * inner - (u - 5.0) * (u - 5.0)).sqrt();
            Point2::new(left + u, if index % 32 == 0 { 0.0 } else { v })
        })
        .collect::<Vec<_>>();
    let mut knots = vec![0.0, 0.0, 1.0e-4];
    knots.extend((2..32).map(|index| f64::from(index) / 32.0));
    knots.extend([1.0, 1.0]);
    let outer = radius(0.6);
    let start = (outer - 0.6).atan2(5.0);
    let entities = [
        entity(
            "lower",
            SketchGeometry::Curve(PlanarCurve::Nurbs(
                PcurveNurbs::from_lanes(1, knots, poles, None, false).unwrap(),
            )),
        ),
        arc(
            "upper",
            (left + 5.0, 0.6 - outer),
            outer,
            [start, PI - start],
        ),
    ];
    let faces = crate::test_support::with_decode_context(|ctx| {
        super::super::sketch_arrangement_faces_with_nodes(
            &sketch_with_loops(sketch_id(), &[]),
            &entities,
            TOLERANCE,
            &local_profile_work(),
            ctx,
            PointGrid::new(TOLERANCE),
            (ArrangementMode::AllCurves, EllipticalArcs::Edges),
        )
    })
    .unwrap()
    .unwrap();
    assert_eq!(faces.len(), 1);
    assert!(faces[0].ring.boundary.iter().all(|use_| !use_.reversed));
}
