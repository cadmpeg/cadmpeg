// SPDX-License-Identifier: Apache-2.0
//! Winding of a sampled Type 144 boundary: closure, degeneracy, and the
//! support's oriented normal.

use std::f64::consts::TAU;

use cadmpeg_ir::geometry::analytic::{CylinderSurface, TorusSurface};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::Sense;

use crate::test_support::with_service_context;

use super::{
    closed_parameter_area, model_loop_winding, pcurve_extremes, strip_windings,
    support_oriented_area, support_turn, turn_of, unwrap_periodic_parameter_image,
    winding_from_area, BoundaryWinding, Extremes, SignedArea, Turn, Turning,
    BOUNDARY_AREA_DEGENERATE_FRACTION, PARAMETER_RING_CLOSURE_FRACTION,
};

const SQUARE: [[f64; 2]; 5] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]];

fn bilinear_patch(u_periodic: bool, normal_reversed: bool) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 3.0, 3.0], u_periodic),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                    vec![Point3::new(3.0, 0.0, 0.0), Point3::new(3.0, 1.0, 0.0)],
                ],
                None,
            ),
            normal_reversed,
        )
        .expect("bilinear patch"),
    )
}

fn square_with_gap(axis: usize, gap: f64) -> Vec<[f64; 2]> {
    let mut points = SQUARE.to_vec();
    points[4][axis] += gap;
    points
}

fn area(twice: f64, extent: f64) -> SignedArea {
    SignedArea { twice, extent }
}

#[test]
fn an_ordinary_gap_closes_the_image_and_a_larger_one_does_not() {
    let below = 0.5 * PARAMETER_RING_CLOSURE_FRACTION;
    let above = 2.0 * PARAMETER_RING_CLOSURE_FRACTION;
    let extent = 2.0_f64.sqrt();
    for axis in 0..2 {
        let closed = closed_parameter_area(&square_with_gap(axis, below * extent), [None, None]);
        assert!(closed.is_some_and(|area| area.twice > 0.0));
        assert!(
            closed_parameter_area(&square_with_gap(axis, above * extent), [None, None]).is_none()
        );
    }
    let periods = [Some(TAU), None];
    assert!(closed_parameter_area(&square_with_gap(0, below * TAU), periods).is_some());
    assert!(closed_parameter_area(&square_with_gap(0, above * TAU), periods).is_none());
}

#[test]
fn a_seam_crossing_image_does_not_close_on_a_periodic_axis() {
    let mut boundary: Vec<[f64; 2]> = (0..=64)
        .map(|step| {
            let fraction = f64::from(step) / 64.0;
            [TAU * fraction, 1000.0 * fraction]
        })
        .collect();
    boundary.extend([[TAU, 500.0], [TAU, 0.0]]);
    assert!(closed_parameter_area(&boundary, [None, None]).is_some());
    assert!(closed_parameter_area(&boundary, [Some(TAU), None]).is_none());
    assert_eq!(
        winding_from_area(closed_parameter_area(&boundary, [Some(TAU), None]), true),
        BoundaryWinding::Unresolved(
            "it has no closed parameter-space image and no planar model-space image"
        )
    );
}

#[test]
fn an_area_at_the_degenerate_fraction_has_no_winding() {
    let extent = 10.0;
    let threshold = BOUNDARY_AREA_DEGENERATE_FRACTION * extent * extent;
    for twice in [threshold, -threshold, 0.0] {
        assert!(matches!(
            winding_from_area(Some(area(twice, extent)), true),
            BoundaryWinding::Unresolved(_)
        ));
    }
    assert_eq!(
        winding_from_area(Some(area(2.0 * threshold, extent)), true),
        BoundaryWinding::Kept
    );
    assert_eq!(
        winding_from_area(Some(area(-2.0 * threshold, extent)), true),
        BoundaryWinding::Reversed
    );
}

/// On a NURBS support whose oriented normal is opposite `Pu × Pv`, a
/// counterclockwise parameter-space image runs clockwise about the normal.
#[test]
fn a_reversed_nurbs_normal_inverts_the_parameter_area() {
    assert_eq!(
        support_oriented_area(2.0, &bilinear_patch(false, false)),
        2.0
    );
    assert_eq!(
        support_oriented_area(2.0, &bilinear_patch(false, true)),
        -2.0
    );
    let image = closed_parameter_area(&SQUARE, [None, None]).expect("the square closes");
    let reversed = support_oriented_area(image.twice, &bilinear_patch(false, true));
    assert_eq!(
        winding_from_area(Some(area(reversed, image.extent)), true),
        BoundaryWinding::Reversed
    );
}

fn turning_line(axis: usize, level: f64, turns: f64) -> Vec<[f64; 2]> {
    (0..=64)
        .map(|step| {
            let mut point = [level; 2];
            point[axis] = TAU * turns * f64::from(step) / 64.0;
            point
        })
        .collect()
}

fn turning(
    position: usize,
    outer: bool,
    axis: usize,
    forward: bool,
    [lowest, highest]: [f64; 2],
) -> Turning {
    Turning {
        position,
        outer,
        turn: Turn { axis, forward },
        extremes: Extremes {
            lowest: [lowest; 2],
            highest: [highest; 2],
        },
    }
}

const SUPPORT_RESOLUTION: f64 = 1.0e-6;

fn closed_ring_patch() -> SolvedSurfaceGeometry {
    let ring = [[1.0, 0.0], [-0.5, 1.0], [-0.5, -1.0], [1.0, 0.0]];
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                ring.iter()
                    .map(|[x, y]| vec![Point3::new(*x, *y, 0.0), Point3::new(*x, *y, 1.0)])
                    .collect(),
                None,
            ),
            false,
        )
        .expect("closed ring patch"),
    )
}

#[test]
fn a_support_turns_only_around_its_one_closed_axis() {
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, reference, 2.0).expect("cylinder"),
    );
    let torus = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(origin, axis, reference, 5.0, 1.0).expect("torus"),
    );
    let whole = [Some([0.0, 3.0]), Some([0.0, 1.0])];
    with_service_context(b"", |ctx| {
        let turn = |support: &SolvedSurfaceGeometry, stated: [Option<[f64; 2]>; 2]| {
            support_turn(support, stated, SUPPORT_RESOLUTION, ctx).expect("the closure evaluates")
        };
        assert_eq!(turn(&cylinder, [None, None]), Some((0, TAU)));
        assert_eq!(turn(&torus, [None, None]), None);
        let placement = cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 3.0],
        ])
        .expect("translation");
        let placed = PlacedSurface::try_new(Box::new(cylinder.clone()), placement).expect("placed");
        assert_eq!(
            turn(&SolvedSurfaceGeometry::Transformed(placed), [None, None]),
            Some((0, TAU))
        );
        assert_eq!(turn(&bilinear_patch(false, false), whole), None);
        assert_eq!(turn(&closed_ring_patch(), whole), Some((0, 3.0)));
        assert_eq!(
            turn(&closed_ring_patch(), [Some([0.0, 2.0]), Some([0.0, 1.0])]),
            None
        );
        assert_eq!(turn(&closed_ring_patch(), [None, None]), None);
        let ring =
            PlacedSurface::try_new(Box::new(closed_ring_patch()), placement).expect("placed");
        assert_eq!(
            turn(&SolvedSurfaceGeometry::Transformed(ring), whole),
            Some((0, 3.0))
        );
    });
}

#[test]
fn an_image_whose_ends_lie_one_turn_apart_turns_once() {
    let forward = turn_of(&turning_line(0, 2.0, 1.0), 0, TAU).expect("a turn");
    assert_eq!((forward.axis, forward.forward), (0, true));
    let backward = turn_of(&turning_line(0, 2.0, -1.0), 0, TAU).expect("a turn");
    assert_eq!((backward.axis, backward.forward), (0, false));
    for turns in [2.0, 0.5] {
        assert!(turn_of(&turning_line(0, 2.0, turns), 0, TAU).is_none());
    }
    let mut rising = turning_line(0, 2.0, 1.0);
    rising.last_mut().expect("an end")[1] += 1.0;
    assert!(turn_of(&rising, 0, TAU).is_none());
    let meridian = turn_of(&turning_line(1, 2.0, 1.0), 1, TAU).expect("a turn");
    assert_eq!((meridian.axis, meridian.forward), (1, true));
}

/// The points at eight equal steps of each side of the counterclockwise
/// rectangle over `u` in `[-0.2, 0.2]` and `v` in `[1, 2]`, stated in
/// `[0, 2π]` from `(2π, 2)` along its upper side and split at the seam.
fn seam_split_hole_from_its_upper_edge() -> Vec<[f64; 2]> {
    let side = |from: [f64; 2], to: [f64; 2]| {
        (0..=8).map(move |step| {
            let t = f64::from(step) / 8.0;
            [
                from[0] + t * (to[0] - from[0]),
                from[1] + t * (to[1] - from[1]),
            ]
        })
    };
    side([TAU, 2.0], [TAU - 0.2, 2.0])
        .chain(side([TAU - 0.2, 2.0], [TAU - 0.2, 1.0]))
        .chain(side([TAU - 0.2, 1.0], [TAU, 1.0]))
        .chain(side([0.0, 1.0], [0.2, 1.0]))
        .chain(side([0.2, 1.0], [0.2, 2.0]))
        .chain(side([0.2, 2.0], [0.0, 2.0]))
        .collect()
}

#[test]
fn a_boundary_split_at_the_seam_does_not_turn() {
    assert!(turn_of(&seam_split_hole_from_its_upper_edge(), 0, TAU).is_none());
}

#[test]
fn periodic_seam_jump_in_parameter_image_unwraps_to_closed_area() {
    let unwrapped =
        unwrap_periodic_parameter_image(&seam_split_hole_from_its_upper_edge(), [Some(TAU), None])
            .expect("seam-split loop unwraps across periodic axis");
    let area = closed_parameter_area(&unwrapped, [Some(TAU), None])
        .expect("unwrapped seam-split loop closes");
    assert!(
        (area.twice - 0.8).abs() < 1.0e-9,
        "expected twice signed area 0.8 for CCW [-0.2,0.2]x[1,2], got {}",
        area.twice
    );
    // Smooth turning loop has no integer-period discontinuity -> does not unwrap.
    assert!(
        unwrap_periodic_parameter_image(&turning_line(0, 2.0, 1.0), [Some(TAU), None]).is_none()
    );
}

fn degree_one(vertices: &[[f64; 2]], parameters: &[f64]) -> (PcurveGeometry, [f64; 2]) {
    let (first, last) = (parameters[0], parameters[parameters.len() - 1]);
    let mut knots = vec![first];
    knots.extend_from_slice(parameters);
    knots.push(last);
    curve(1, knots, vertices, None, [first, last])
}

fn curve(
    degree: u32,
    knots: Vec<f64>,
    vertices: &[[f64; 2]],
    weights: Option<Vec<f64>>,
    range: [f64; 2],
) -> (PcurveGeometry, [f64; 2]) {
    let nurbs = PcurveNurbs::from_lanes(
        degree,
        knots,
        vertices
            .iter()
            .map(|&[u, v]| Point2::new(u, v))
            .collect::<Vec<_>>(),
        weights,
        false,
    )
    .expect("a parameter curve");
    (PcurveGeometry::Nurbs { nurbs }, range)
}

fn extremes_of((geometry, range): &(PcurveGeometry, [f64; 2]), axis: usize) -> Extremes {
    pcurve_extremes(geometry, *range, axis).expect("the curve has extremes")
}

fn sampled(corners: &[[f64; 2]], closing: f64) -> Vec<[f64; 2]> {
    let mut ends = corners.to_vec();
    ends.push([corners[0][0] + closing, corners[0][1]]);
    let mut points = vec![ends[0]];
    for pair in ends.windows(2) {
        for step in 1..=8 {
            let t = f64::from(step) / 8.0;
            points.push([
                pair[0][0] + t * (pair[1][0] - pair[0][0]),
                pair[0][1] + t * (pair[1][1] - pair[0][1]),
            ]);
        }
    }
    points
}

#[test]
fn two_disjoint_rings_are_ordered_by_their_lowest_and_highest_points() {
    let mut lower = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 4.0]];
    let mut upper = vec![[TAU, 8.0], [5.2, 8.0], [5.2, 4.0]];
    for finger in 0..12 {
        let (a, b) = (
            0.1f64.mul_add(f64::from(finger), 1.05),
            (-0.1f64).mul_add(f64::from(finger), 5.15),
        );
        lower.extend([[a, 4.0], [a, 7.0], [a + 0.05, 7.0], [a + 0.05, 4.0]]);
        upper.extend([[b, 4.0], [b, 1.0], [b - 0.05, 1.0], [b - 0.05, 4.0]]);
    }
    lower.extend([[2.4, 4.0], [2.4, 0.0]]);
    upper.extend([[3.8, 4.0], [3.8, 8.0]]);
    let turns = [(lower, TAU, true), (upper, -TAU, false)].map(|(corners, closing, outer)| {
        let mut vertices = corners.clone();
        vertices.push([corners[0][0] + closing, corners[0][1]]);
        let parameters = std::iter::successors(Some(0.0), |parameter| Some(parameter + 1.0))
            .take(vertices.len())
            .collect::<Vec<_>>();
        Turning {
            position: usize::from(!outer),
            outer,
            turn: turn_of(&sampled(&corners, closing), 0, TAU).expect("a turn"),
            extremes: extremes_of(&degree_one(&vertices, &parameters), 1),
        }
    });
    assert_eq!(
        turns.map(|turning| turning.extremes),
        [[0.0, 7.0], [1.0, 8.0]].map(|[lowest, highest]| Extremes {
            lowest: [lowest; 2],
            highest: [highest; 2],
        })
    );
    assert_eq!(
        strip_windings(&turns, false),
        [(0, BoundaryWinding::Kept), (1, BoundaryWinding::Kept)]
    );
}

#[test]
fn two_turning_boundaries_keep_the_strip_between_them_on_their_left() {
    let along_u = [
        turning(0, true, 0, true, [0.0, 0.0]),
        turning(1, false, 0, true, [1.0, 1.0]),
    ];
    assert_eq!(
        strip_windings(&along_u, false),
        [(0, BoundaryWinding::Kept), (1, BoundaryWinding::Reversed)]
    );
    assert_eq!(
        strip_windings(&along_u, true),
        [(0, BoundaryWinding::Reversed), (1, BoundaryWinding::Kept)]
    );
    let upper_first = [
        turning(0, true, 0, false, [1.0, 1.0]),
        turning(1, false, 0, true, [0.0, 0.0]),
    ];
    assert_eq!(
        strip_windings(&upper_first, false),
        [(1, BoundaryWinding::Kept), (0, BoundaryWinding::Kept)]
    );
    let along_v = [
        turning(0, false, 1, true, [0.0, 0.0]),
        turning(1, true, 1, true, [1.0, 1.0]),
    ];
    assert_eq!(
        strip_windings(&along_v, false),
        [(0, BoundaryWinding::Reversed), (1, BoundaryWinding::Kept)]
    );
}

#[test]
fn turning_boundaries_that_bound_no_one_strip_have_no_winding() {
    let lower = turning(0, true, 0, true, [0.0, 0.0]);
    assert!(strip_windings(&[lower], false).is_empty());
    assert!(strip_windings(
        &[
            lower,
            turning(1, false, 0, true, [1.0, 1.0]),
            turning(2, false, 0, true, [2.0, 2.0]),
        ],
        false
    )
    .is_empty());
    assert!(strip_windings(&[lower, turning(1, false, 0, false, [0.0, 0.0])], false).is_empty());
}

#[test]
fn rings_that_are_not_both_lower_and_higher_have_no_winding() {
    let crossing = [
        turning(0, true, 0, true, [0.0, 5.0]),
        turning(1, false, 0, true, [1.0, 4.0]),
    ];
    assert!(strip_windings(&crossing, false).is_empty());
    let touching = [
        turning(0, true, 0, true, [0.0, 4.0]),
        turning(1, false, 0, true, [0.0, 5.0]),
    ];
    assert!(strip_windings(&touching, false).is_empty());
}

#[test]
fn ring_extremes_include_the_spans_between_samples() {
    let knot = |sample: f64| sample / 64.0;
    let lower = degree_one(
        &[
            [0.0, 5.0],
            [1.0, 5.0],
            [1.1, 0.0],
            [1.2, 5.0],
            [3.0, 5.0],
            [3.1, 15.0],
            [3.2, 5.0],
            [TAU, 5.0],
        ],
        &[
            0.0,
            knot(10.2),
            knot(10.5),
            knot(10.8),
            knot(29.0),
            knot(30.0),
            knot(31.0),
            1.0,
        ],
    );
    let upper = degree_one(
        &[
            [0.0, 6.0],
            [1.08, 6.0],
            [1.1, 1.0],
            [1.12, 6.0],
            [2.9, 6.0],
            [3.1, 20.0],
            [3.3, 6.0],
            [TAU, 6.0],
        ],
        &[
            0.0,
            knot(20.0),
            knot(21.0),
            knot(22.0),
            knot(40.2),
            knot(40.5),
            knot(40.8),
            1.0,
        ],
    );
    let turns = [(&lower, true), (&upper, false)].map(|(ring, outer)| Turning {
        position: usize::from(!outer),
        outer,
        turn: Turn {
            axis: 0,
            forward: true,
        },
        extremes: extremes_of(ring, 1),
    });
    assert_eq!(
        turns.map(|turning| turning.extremes),
        [[0.0, 15.0], [1.0, 20.0]].map(|[lowest, highest]| Extremes {
            lowest: [lowest; 2],
            highest: [highest; 2],
        })
    );
    assert_eq!(
        strip_windings(&turns, false),
        [(0, BoundaryWinding::Kept), (1, BoundaryWinding::Reversed)]
    );
}

const ARC_EXTREME_AGREEMENT: f64 = 1.0e-12;

#[test]
fn a_circular_arc_has_its_exact_extremes() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let arc = curve(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        &[[half, -half], [std::f64::consts::SQRT_2, 0.0], [half, half]],
        Some(vec![1.0, half, 1.0]),
        [0.0, 1.0],
    );
    for (axis, [lowest, highest]) in [(0, [half, 1.0]), (1, [-half, half])] {
        let extremes = extremes_of(&arc, axis);
        for (bound, exact) in extremes
            .lowest
            .into_iter()
            .map(|bound| (bound, lowest))
            .chain(extremes.highest.into_iter().map(|bound| (bound, highest)))
        {
            assert!(
                (bound - exact).abs() <= ARC_EXTREME_AGREEMENT,
                "{extremes:?}"
            );
        }
    }
}

#[test]
fn a_ring_of_degree_three_is_ordered_only_beyond_its_control_hull() {
    let cubic = curve(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        &[
            [0.0, 0.0],
            [TAU / 3.0, 4.0],
            [2.0 * TAU / 3.0, 4.0],
            [TAU, 0.0],
        ],
        None,
        [0.0, 1.0],
    );
    let lower = extremes_of(&cubic, 1);
    assert_eq!(
        lower,
        Extremes {
            lowest: [0.0, 0.0],
            highest: [3.0, 4.0],
        }
    );
    let rings = |level: f64| {
        [
            Turning {
                position: 0,
                outer: true,
                turn: Turn {
                    axis: 0,
                    forward: true,
                },
                extremes: lower,
            },
            turning(1, false, 0, false, [level, level]),
        ]
    };
    assert!(strip_windings(&rings(3.5), false).is_empty());
    assert_eq!(
        strip_windings(&rings(5.0), false),
        [(0, BoundaryWinding::Kept), (1, BoundaryWinding::Kept)]
    );
}

const SHAPE_SAMPLES: u32 = 1024;

const SHAPE_SAMPLE_AGREEMENT: f64 = 1.0e-5;

const SHAPE_ROUNDING: f64 = 1.0e-12;

#[test]
fn the_extremes_of_each_knot_shape_with_and_without_weights_contain_the_curve() {
    type KnotShape = (&'static str, u32, Vec<f64>, Vec<f64>, Vec<f64>, [f64; 2]);
    let shapes: Vec<KnotShape> = vec![
        (
            "clamped",
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.5, 0.9, 0.1],
            vec![1.0, 2.0, 0.5],
            [0.0, 1.0],
        ),
        (
            "unclamped end",
            2,
            vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
            vec![0.5, 0.9, 0.1],
            vec![1.0, 2.0, 0.5],
            [0.0, 1.0],
        ),
        (
            "unclamped start",
            2,
            vec![-2.0, -1.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.1, 0.9, 0.5],
            vec![0.5, 2.0, 1.0],
            [0.0, 1.0],
        ),
        (
            "unclamped both ends",
            2,
            vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            vec![0.1, 0.9, 0.2],
            vec![0.5, 3.0, 1.0],
            [2.0, 3.0],
        ),
        (
            "interior knot above the degree",
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            vec![0.5, 0.9, 0.1, 0.3, -0.4, 0.6],
            vec![1.0, 2.0, 0.5, 1.0, 3.0, 0.5],
            [0.0, 2.0],
        ),
        (
            "range end on a knot",
            2,
            vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            vec![0.5, 0.9, 0.1, 0.8],
            vec![1.0, 0.5, 2.0, 1.0],
            [1.0, 2.0],
        ),
        (
            "range inside a span",
            2,
            vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
            vec![0.5, 0.9, 0.1],
            vec![1.0, 0.25, 2.0],
            [0.25, 0.75],
        ),
        (
            "degree one, range ends inside spans",
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.5, 0.9, 0.1],
            vec![1.0, 2.0, 0.5],
            [0.5, 1.5],
        ),
        (
            "cubic, unclamped both ends",
            3,
            vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
            vec![0.2, 1.0, -0.6, 0.4],
            vec![0.5, 2.0, 1.0, 3.0],
            [3.0, 4.0],
        ),
        (
            "cubic, interior knot above the degree",
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
            vec![0.2, 1.0, -0.6, 0.4, 0.4, -0.2, 0.3, 0.7],
            vec![1.0, 2.0, 0.5, 1.0, 1.5, 3.0, 0.5, 1.0],
            [0.0, 2.0],
        ),
        (
            "cubic, range end on a knot",
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0],
            vec![0.2, 1.0, -0.6, 0.4, 0.9, -0.2, 0.3],
            vec![1.0, 0.5, 2.0, 1.0, 3.0, 0.5, 1.0],
            [1.0, 2.5],
        ),
    ];
    for (name, degree, knots, v, weights, range) in shapes {
        let vertices = v
            .iter()
            .enumerate()
            .map(|(index, v)| [f64::from(u32::try_from(index).expect("a pole index")), *v])
            .collect::<Vec<_>>();
        for (form, weights) in [("polynomial", None), ("rational", Some(weights))] {
            let shape = curve(degree, knots.clone(), &vertices, weights, range);
            let [low, high] = with_service_context(b"", |ctx| {
                (0..=SHAPE_SAMPLES).fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], step| {
                    let parameter = (range[1] - range[0])
                        .mul_add(f64::from(step) / f64::from(SHAPE_SAMPLES), range[0]);
                    let point = cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &shape.0, parameter),
                    )
                    .expect("the curve evaluates")
                    .expect("the point is finite");
                    [low.min(point.v), high.max(point.v)]
                })
            });
            let extremes = extremes_of(&shape, 1);
            let context =
                format!("{name}, {form}: {extremes:?} against the sampled [{low}, {high}]");
            assert!(
                extremes.lowest[0] <= low + SHAPE_ROUNDING
                    && high - SHAPE_ROUNDING <= extremes.highest[1],
                "outer ends exclude the curve; {context}"
            );
            assert!(
                low - SHAPE_SAMPLE_AGREEMENT <= extremes.lowest[1]
                    && extremes.highest[0] <= high + SHAPE_SAMPLE_AGREEMENT,
                "inner ends exclude the curve; {context}"
            );
            if degree <= 2 {
                for (bound, sampled) in extremes
                    .lowest
                    .into_iter()
                    .map(|bound| (bound, low))
                    .chain(extremes.highest.into_iter().map(|bound| (bound, high)))
                {
                    assert!(
                        (bound - sampled).abs() <= SHAPE_SAMPLE_AGREEMENT,
                        "an end is not the exact extreme; {context}"
                    );
                }
            }
        }
    }
}

/// The closed polyline through `corners`, parameterized by corner position.
fn polyline(corners: &[Point3]) -> (CurveGeometry, [f64; 2]) {
    let last = f64::from(u32::try_from(corners.len() - 1).unwrap());
    let mut knots = vec![0.0];
    knots.extend((0..corners.len()).map(|index| f64::from(u32::try_from(index).unwrap())));
    knots.push(last);
    let curve =
        NurbsCurve::from_lanes(1, knots, corners.to_vec(), None, false).expect("polyline carrier");
    (
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        [0.0, last],
    )
}

fn loop_winding(
    corners: &[Point3],
    sense: Sense,
    outer: bool,
    support: &SolvedSurfaceGeometry,
) -> BoundaryWinding {
    let (curve, range) = polyline(corners);
    with_service_context(&[], |ctx| {
        model_loop_winding(&[(&curve, range, sense)], outer, support, 1.0e-3, ctx)
            .expect("the loop evaluates")
    })
}

#[test]
fn a_model_loop_winds_about_the_normal_of_an_open_spline_support() {
    let square = [
        Point3::new(0.5, 0.25, 0.0),
        Point3::new(2.5, 0.25, 0.0),
        Point3::new(2.5, 0.75, 0.0),
        Point3::new(0.5, 0.75, 0.0),
        Point3::new(0.5, 0.25, 0.0),
    ];
    let (up, down) = (bilinear_patch(false, false), bilinear_patch(false, true));
    let winding = |sense, outer, support| loop_winding(&square, sense, outer, support);

    assert_eq!(winding(Sense::Forward, true, &up), BoundaryWinding::Kept);
    assert_eq!(
        winding(Sense::Reversed, true, &up),
        BoundaryWinding::Reversed
    );
    assert_eq!(
        winding(Sense::Forward, false, &up),
        BoundaryWinding::Reversed
    );
    assert_eq!(
        winding(Sense::Forward, true, &down),
        BoundaryWinding::Reversed
    );
}

#[test]
fn a_model_loop_winds_on_a_placed_support_as_on_its_carrier() {
    let carriers = [
        bilinear_patch(false, false),
        SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        ),
    ];
    let square = [
        [0.5, 0.25],
        [2.5, 0.25],
        [2.5, 0.75],
        [0.5, 0.75],
        [0.5, 0.25],
    ];
    // A translation, and a mirror in x. The mirror reverses the loop and the
    // normal of the placed surface together.
    for side in [1.0, -1.0] {
        let placement = cadmpeg_ir::transform::Transform::affine([
            [side, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 3.0],
        ])
        .expect("placement");
        let corners = square.map(|[x, y]| Point3::new(side * x + 1.0, y + 2.0, 3.0));
        for carrier in &carriers {
            let placed =
                PlacedSurface::try_new(Box::new(carrier.clone()), placement).expect("placed");
            let placed = SolvedSurfaceGeometry::Transformed(placed);
            assert_eq!(
                loop_winding(&corners, Sense::Forward, true, &placed),
                BoundaryWinding::Kept
            );
        }
    }
}

#[test]
fn a_model_loop_apart_from_its_support_winds_while_its_area_is_plain() {
    let up = bilinear_patch(false, false);
    // The first loop is 2.06 across, so the fit bound is near 0.0041.
    let rectangle = |width: f64, lift: f64| {
        let corner = |x, y| Point3::new(x, y, lift);
        loop_winding(
            &[
                corner(0.5, 0.25),
                corner(2.5, 0.25),
                corner(2.5, 0.25 + width),
                corner(0.5, 0.25 + width),
                corner(0.5, 0.25),
            ],
            Sense::Forward,
            true,
            &up,
        )
    };
    assert_eq!(rectangle(0.5, 0.003), BoundaryWinding::Kept);
    assert!(matches!(
        rectangle(0.5, 0.005),
        BoundaryWinding::Unresolved(_)
    ));
    // The distance times the perimeter covers the area of the thin loop.
    assert_eq!(rectangle(0.005, 0.0), BoundaryWinding::Kept);
    assert!(matches!(
        rectangle(0.005, 0.003),
        BoundaryWinding::Unresolved(_)
    ));
}

/// A square tube along `z`, closed on `u`, whose ends have the half widths
/// `ends`.
fn tube(ends: [f64; 2]) -> SolvedSurfaceGeometry {
    let row = |x: f64, y: f64| {
        vec![
            Point3::new(x * ends[0], y * ends[0], 0.0),
            Point3::new(x * ends[1], y * ends[1], 4.0),
        ]
    };
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    row(-1.0, -1.0),
                    row(1.0, -1.0),
                    row(1.0, 1.0),
                    row(-1.0, 1.0),
                    row(-1.0, -1.0),
                ],
                None,
            ),
            false,
        )
        .expect("tube"),
    )
}

#[test]
fn a_model_loop_on_a_closed_spline_winds_unless_both_ends_are_points() {
    // On the side y = -1 of the tube, with x along u and z along v.
    let square = [
        Point3::new(-0.5, -1.0, 1.0),
        Point3::new(0.5, -1.0, 1.0),
        Point3::new(0.5, -1.0, 3.0),
        Point3::new(-0.5, -1.0, 3.0),
        Point3::new(-0.5, -1.0, 1.0),
    ];
    assert_eq!(
        loop_winding(&square, Sense::Forward, true, &tube([1.0, 1.0])),
        BoundaryWinding::Kept
    );
    assert_eq!(
        loop_winding(&square, Sense::Reversed, true, &tube([1.0, 1.0])),
        BoundaryWinding::Reversed
    );

    let spindle = SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0], false),
            NurbsSurfaceLanes::new(
                [
                    [-1.0, -1.0],
                    [1.0, -1.0],
                    [1.0, 1.0],
                    [-1.0, 1.0],
                    [-1.0, -1.0],
                ]
                .map(|[x, y]| {
                    vec![
                        Point3::new(0.0, 0.0, -1.0),
                        Point3::new(x, y, 0.0),
                        Point3::new(x, y, 4.0),
                        Point3::new(0.0, 0.0, 5.0),
                    ]
                })
                .to_vec(),
                None,
            ),
            false,
        )
        .expect("spindle"),
    );
    assert!(matches!(
        loop_winding(&square, Sense::Forward, true, &spindle),
        BoundaryWinding::Unresolved(_)
    ));
}

#[test]
fn a_model_loop_on_a_support_that_closes_on_itself_has_no_winding() {
    let torus = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
            1.0,
        )
        .expect("torus"),
    );
    let triangle = [
        Point3::new(11.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 1.0),
        Point3::new(0.0, 11.0, 0.0),
        Point3::new(11.0, 0.0, 0.0),
    ];
    assert!(matches!(
        loop_winding(&triangle, Sense::Forward, true, &torus),
        BoundaryWinding::Unresolved(_)
    ));
}

#[test]
fn affine_nurbs_plane_matches_general_nurbs_foot_and_loop_winding() {
    use super::AffineNurbsPlane;

    // Clamped cubic (3x3) flat planar NURBS over [2, 8] x [-1, 5] in z = 3.0 plane.
    let u_knots = vec![2.0, 2.0, 2.0, 2.0, 8.0, 8.0, 8.0, 8.0];
    let v_knots = vec![-1.0, -1.0, -1.0, -1.0, 5.0, 5.0, 5.0, 5.0];
    let u_grev = [2.0, 4.0, 6.0, 8.0];
    let v_grev = [-1.0, 1.0, 3.0, 5.0];
    let poles: Vec<Vec<Point3>> = u_grev
        .iter()
        .map(|&u| {
            v_grev
                .iter()
                .map(|&v| Point3::new(1.5 + 2.0 * u - 0.5 * v, -3.0 + 0.5 * u + 1.5 * v, 3.0))
                .collect()
        })
        .collect();
    let cubic_flat = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, u_knots.clone(), false),
        NurbsSurfaceAxis::new(3, v_knots.clone(), false),
        NurbsSurfaceLanes::new(poles.clone(), None),
        false,
    )
    .expect("cubic flat");
    let affine = AffineNurbsPlane::try_from(&cubic_flat).expect("recognized as affine plane");
    assert!(affine.is_open_at_resolution(1.0e-6));

    // Curved cubic NURBS must NOT be recognized as affine plane.
    let mut curved_poles = poles.clone();
    curved_poles[1][1] = Point3::new(
        curved_poles[1][1].x,
        curved_poles[1][1].y,
        curved_poles[1][1].z + 0.25,
    );
    let cubic_curved = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, u_knots, false),
        NurbsSurfaceAxis::new(3, v_knots, false),
        NurbsSurfaceLanes::new(curved_poles, None),
        false,
    )
    .expect("cubic curved");
    assert!(AffineNurbsPlane::try_from(&cubic_curved).is_none());

    // Compare foot() against general nurbs_surface_parameter_and_point_near_point on
    // interior, boundary, and out-of-domain points.
    let probes = [
        affine.eval(3.2, 0.7),
        affine.eval(2.0, 2.5),
        affine.eval(8.0, 5.0),
        Point3::new(affine.eval(5.0, 2.0).x, affine.eval(5.0, 2.0).y, 3.05),
        Point3::new(affine.eval(10.0, 2.0).x, affine.eval(10.0, 2.0).y, 3.0),
    ];
    with_service_context(&[], |ctx| {
        for point in probes {
            let (fast_uv, fast_dist) = affine.foot(point);
            let (ref_uv, ref_pt) = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                &cubic_flat,
                point,
                None,
            )
            .expect("eval")
            .expect("foot");
            assert!(
                (fast_uv[0] - ref_uv.u).abs() < 1.0e-9,
                "{fast_uv:?} vs {ref_uv:?}"
            );
            assert!(
                (fast_uv[1] - ref_uv.v).abs() < 1.0e-9,
                "{fast_uv:?} vs {ref_uv:?}"
            );
            assert!((fast_dist - ref_pt.get().distance(point)).abs() < 1.0e-9);
        }
    });

    // Verify model_loop_winding for both normal_reversed = false and true.
    let ring = [
        affine.eval(3.0, 0.0),
        affine.eval(7.0, 0.0),
        affine.eval(7.0, 4.0),
        affine.eval(3.0, 4.0),
        affine.eval(3.0, 0.0),
    ];
    let normal_forward = SolvedSurfaceGeometry::Nurbs(cubic_flat.clone());
    assert_eq!(
        loop_winding(&ring, Sense::Forward, true, &normal_forward),
        BoundaryWinding::Kept
    );
    assert_eq!(
        loop_winding(&ring, Sense::Reversed, true, &normal_forward),
        BoundaryWinding::Reversed
    );
    let cubic_flat_rev = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(3, cubic_flat.u_knots().as_slice().to_vec(), false),
        NurbsSurfaceAxis::new(3, cubic_flat.v_knots().as_slice().to_vec(), false),
        NurbsSurfaceLanes::new(poles, None),
        true,
    )
    .expect("cubic flat reversed");
    let normal_rev = SolvedSurfaceGeometry::Nurbs(cubic_flat_rev);
    assert_eq!(
        loop_winding(&ring, Sense::Forward, true, &normal_rev),
        BoundaryWinding::Reversed
    );
    assert_eq!(
        loop_winding(&ring, Sense::Reversed, true, &normal_rev),
        BoundaryWinding::Kept
    );

    // Curved micro-patch must NOT be misclassified as an affine plane.
    let micro_curved = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(0.0, 0.5e-12, 0.0),
                    Point3::new(0.0, 1.0e-12, 0.0),
                ],
                vec![
                    Point3::new(0.5e-12, 0.0, 0.0),
                    Point3::new(0.5e-12, 0.5e-12, 0.9e-12),
                    Point3::new(0.5e-12, 1.0e-12, 0.0),
                ],
                vec![
                    Point3::new(1.0e-12, 0.0, 0.0),
                    Point3::new(1.0e-12, 0.5e-12, 0.0),
                    Point3::new(1.0e-12, 1.0e-12, 0.0),
                ],
            ],
            None,
        ),
        false,
    )
    .expect("micro curved");
    assert!(AffineNurbsPlane::try_from(&micro_curved).is_none());

    // Large knot offset must retain full precision via (u0, v0)-anchored evaluation.
    let big_u0 = 1.0e10;
    let big_v0 = -2.0e10;
    let shifted_flat = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![big_u0, big_u0, big_u0 + 2.0, big_u0 + 2.0], false),
        NurbsSurfaceAxis::new(1, vec![big_v0, big_v0, big_v0 + 4.0, big_v0 + 4.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 4.0, 0.0)],
                vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 4.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("shifted flat");
    let shifted_affine = AffineNurbsPlane::try_from(&shifted_flat).expect("shifted affine");
    let (uv, dist) = shifted_affine.foot(Point3::new(0.75, 2.25, 0.0));
    assert!((uv[0] - (big_u0 + 0.75)).abs() < 1.0e-12);
    assert!((uv[1] - (big_v0 + 2.25)).abs() < 1.0e-12);
    assert!(dist < 1.0e-12);
}

#[test]
fn parameter_image_samples_short_knot_spans_inside_a_composite_pcurve() {
    use super::super::BoundaryItem;
    use super::{
        nurbs_span_parameters, parameter_image, winding_from_area, BOUNDARY_WINDING_SAMPLES,
    };
    use cadmpeg_ir::ids::EdgeId;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier};

    // A closed linear pcurve whose first edge spans [0.0, 1.0] and whose
    // remaining two edges span only [1.0, 1.001], mimicking a Type 102
    // composite curve combining mismatched parameter lengths.
    let make_loop = |reverse: bool| {
        let mut points = vec![
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(0.5, 1.0),
            Point2::new(0.0, 0.0),
        ];
        if reverse {
            points.reverse();
        }
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0005, 1.001, 1.001],
                points,
                None,
                false,
            )
            .expect("composite pcurve"),
        };
        let start = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();
        vec![BoundaryItem {
            model_curve: None,
            sense: Sense::Forward,
            parameter_curves_authoritative: true,
            source_edge: Edge::new(
                EdgeId::mint("iges:model:edge#D1:0:0").expect("edge id"),
                EdgeCarrier::Free,
            ),
            start,
            end: start,
            pcurves: vec![(pcurve, [0.0, 1.001])],
            pcurve_direction: super::super::PcurveDirection::Traversal,
        }]
    };

    // Verify knot-span sampling visits both tiny spans past 1.0.
    let params = nurbs_span_parameters(
        &[0.0, 0.0, 1.0, 1.0005, 1.001, 1.001],
        [0.0, 1.001],
        BOUNDARY_WINDING_SAMPLES,
    );
    assert!(params.iter().any(|&t| t > 1.0 && t < 1.0005));
    assert!(params.iter().any(|&t| t > 1.0005 && t < 1.001));

    let ccw_area = with_service_context(&[], |ctx| {
        let image = parameter_image(&make_loop(false), ctx)
            .expect("image decode")
            .expect("image points");
        closed_parameter_area(&image, [None, None]).expect("closed area")
    });
    assert!(!ccw_area.degenerate(), "area must not alias to zero");
    assert!((ccw_area.twice - 1.0).abs() < 1.0e-9);
    assert_eq!(
        winding_from_area(Some(ccw_area), true),
        BoundaryWinding::Kept
    );

    let cw_area = with_service_context(&[], |ctx| {
        let image = parameter_image(&make_loop(true), ctx)
            .expect("image decode")
            .expect("image points");
        closed_parameter_area(&image, [None, None]).expect("closed area")
    });
    assert!(!cw_area.degenerate());
    assert!((cw_area.twice + 1.0).abs() < 1.0e-9);
    assert_eq!(
        winding_from_area(Some(cw_area), true),
        BoundaryWinding::Reversed
    );

    // Negative case: a genuinely collinear multi-span loop stays degenerate.
    let collinear = {
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0005, 1.001, 1.001],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.5, 0.0),
                    Point2::new(0.0, 0.0),
                ],
                None,
                false,
            )
            .expect("collinear pcurve"),
        };
        let start = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();
        vec![BoundaryItem {
            model_curve: None,
            sense: Sense::Forward,
            parameter_curves_authoritative: true,
            source_edge: Edge::new(
                EdgeId::mint("iges:model:edge#D1:0:0").expect("edge id"),
                EdgeCarrier::Free,
            ),
            start,
            end: start,
            pcurves: vec![(pcurve, [0.0, 1.001])],
            pcurve_direction: super::super::PcurveDirection::Traversal,
        }]
    };
    let deg_area = with_service_context(&[], |ctx| {
        let image = parameter_image(&collinear, ctx)
            .expect("image decode")
            .expect("image points");
        closed_parameter_area(&image, [None, None]).expect("closed area")
    });
    assert!(deg_area.degenerate());
    assert!(matches!(
        winding_from_area(Some(deg_area), true),
        BoundaryWinding::Unresolved("it encloses no area at the sampling resolution")
    ));
}

#[test]
fn recovered_uv_domain_span_uses_nurbs_knots_instead_of_narrower_stated_range() {
    use super::{invert_model_points_on_solved, unwrap_recovered_uv, AffineNurbsPlane};

    // A bilinear patch with knot domain [0, 1] x [0, 1] whose stated record
    // bounds are much narrower ([0, 0.05] x [0, 1]).
    let patch = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("unit nurbs");
    let solved = SolvedSurfaceGeometry::Nurbs(patch.clone());
    let stated = [Some([0.0, 0.05]), Some([0.0, 1.0])];
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.1, 0.0, 0.0),
        Point3::new(0.2, 0.0, 0.0),
    ];
    let affine = AffineNurbsPlane::try_from(&patch);
    for affine_opt in [affine.as_ref(), None] {
        let (image, _) = with_service_context(&[], |ctx| {
            invert_model_points_on_solved(&points, &solved, stated, 1.0e-6, affine_opt, ctx)
                .expect("invert")
                .expect("inverted image")
        });
        assert!(
            image.domain_spans[0].is_some_and(|span| (span - 1.0).abs() < 1.0e-12),
            "expected knot domain span 1.0, got {:?}",
            image.domain_spans
        );
        // Step Δu = 0.1 exceeds 0.5 * 0.05 = 0.025 but is well under 0.5 * 1.0.
        assert!(unwrap_recovered_uv(image.points, [None, None], image.domain_spans).is_some());
    }
    // Negative case: a true jump > 0.5 * 1.0 is still rejected.
    assert!(unwrap_recovered_uv(
        vec![[0.0, 0.0], [0.6, 0.0]],
        [None, None],
        [Some(1.0), Some(1.0)]
    )
    .is_none());
}

#[test]
fn nurbs_span_parameters_covers_entire_range_for_many_spans() {
    use super::{nurbs_span_parameters, BOUNDARY_WINDING_SAMPLES};

    // 229 spans (> 128): must use 1 step per span rather than clamping at 4
    // and truncating mid-curve at MAX_CURVED_SAMPLES.
    let knots_229: Vec<f64> = (0..=229_u32).map(f64::from).collect();
    let params_229 = nurbs_span_parameters(&knots_229, [0.0, 229.0], BOUNDARY_WINDING_SAMPLES);
    assert_eq!(params_229.len(), 230);
    assert_eq!(params_229.first().copied(), Some(0.0));
    assert_eq!(params_229.last().copied(), Some(229.0));
    assert!(params_229
        .windows(2)
        .all(|w| (w[1] - w[0] - 1.0).abs() < 1.0e-12));

    // 600 spans (>= MAX_CURVED_SAMPLES = 512): must stride evenly from start to end.
    let knots_600: Vec<f64> = (0..=600_u32).map(f64::from).collect();
    let params_600 = nurbs_span_parameters(&knots_600, [0.0, 600.0], BOUNDARY_WINDING_SAMPLES);
    assert_eq!(params_600.len(), 513);
    assert_eq!(params_600.first().copied(), Some(0.0));
    assert_eq!(params_600.last().copied(), Some(600.0));
    assert!(params_600
        .windows(2)
        .all(|w| w[1] > w[0] && w[1] - w[0] <= 2.0));
}

fn revolved_unit_sphere(normal_reversed: bool) -> SolvedSurfaceGeometry {
    use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let semicircle = NurbsCurve::from_lanes(
        2,
        vec![
            0.0,
            0.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
            std::f64::consts::PI,
            std::f64::consts::PI,
        ],
        vec![
            Point3::new(0.0, 0.0, 1.0),
            Point3::new(1.0, 0.0, 1.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, -1.0),
            Point3::new(0.0, 0.0, -1.0),
        ],
        Some(vec![1.0, half, 1.0, half, 1.0]),
        false,
    )
    .expect("semicircle");
    let turn = RationalArc::circular([0.0, TAU], [0.0, TAU]).expect("full turn");
    let axis = cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).expect("z");
    let mut sphere =
        NurbsSurface::revolved(&semicircle, Point3::new(0.0, 0.0, 0.0), axis, turn, true)
            .expect("revolved sphere");
    if normal_reversed {
        sphere = NurbsSurface::new(
            NurbsSurfaceAxis::new(
                sphere.u_degree(),
                sphere.u_knots().to_vec(),
                sphere.u_periodic(),
            ),
            NurbsSurfaceAxis::new(
                sphere.v_degree(),
                sphere.v_knots().to_vec(),
                sphere.v_periodic(),
            ),
            cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::from_lanes(
                sphere
                    .control_grid()
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(cadmpeg_ir::scalar::FinitePoint3::get)
                            .collect()
                    })
                    .collect(),
                sphere.weights().map(|rows| {
                    rows.into_iter()
                        .map(|row| {
                            row.into_iter()
                                .map(cadmpeg_ir::scalar::NonZeroReal::get)
                                .collect()
                        })
                        .collect()
                }),
            )
            .expect("poles"),
            true,
        )
        .expect("reversed sphere");
    }
    SolvedSurfaceGeometry::Nurbs(sphere)
}

fn sphere_point(u: f64, v: f64) -> Point3 {
    Point3::new(u.sin() * v.cos(), u.sin() * v.sin(), u.cos())
}

/// The sides u = 0 and u = 1 of this patch differ by the cubic in v with the
/// roots 0.25, 0.5 and 0.75, so they meet at those places only.
#[test]
fn an_offset_of_an_open_surface_has_no_period_where_samples_of_its_sides_meet() {
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, ProceduralSurface, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::scalar::FiniteReal;

    let bulge = [-0.093_75, 13.0 / 96.0, -13.0 / 96.0, 0.093_75];
    let column = |u: f64, lift: f64| -> Vec<Point3> {
        (0..4)
            .map(|k| {
                let v = f64::from(k) / 3.0;
                Point3::new(u, v, lift * bulge[usize::try_from(k).unwrap()])
            })
            .collect()
    };
    let patch = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![column(0.0, 0.0), column(1.0, 0.0), column(0.0, 1.0)],
            None,
        ),
        false,
    )
    .expect("open patch");
    let base = SurfaceId::try_from("iges:model:surface#D1").unwrap();
    let offset = SurfaceId::try_from("iges:model:surface#D3").unwrap();
    let construction = ProceduralSurfaceId::mint("iges:model:procedural_surface#D3").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        base.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(patch)),
    ));
    let geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    ir.geometry
        .surfaces
        .push(Surface::new(offset.clone(), geometry.clone()));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            base,
            // Small, so that the offset sides meet where the base sides do.
            FiniteReal::new(1.0e-9).unwrap(),
        )),
        None,
    ));
    let index = ModelIndex::new_model_only(&ir);
    let support = super::TrimmedSupport {
        index: &index,
        surface_id: &offset,
        geometry: &geometry,
        stated: [Some([0.0, 1.0]), Some([0.0, 1.0])],
        resolution: 1.0e-3,
        fit_tolerance: 1.0e-3,
    };
    let axes = with_service_context(b"", |ctx| super::support_closed_axes(&support, ctx));
    assert_eq!(axes.unwrap(), [None, None]);
}

/// The closed axes of an offset of `base` at a distance that no seam gap shows,
/// over the stated range `u` by [0, 1].
fn offset_closed_axes(base_geometry: SolvedSurfaceGeometry, u: [f64; 2]) -> [Option<f64>; 2] {
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, ProceduralSurface, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::scalar::FiniteReal;

    let base = SurfaceId::try_from("iges:model:surface#D1").unwrap();
    let offset = SurfaceId::try_from("iges:model:surface#D3").unwrap();
    let construction = ProceduralSurfaceId::mint("iges:model:procedural_surface#D3").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        base.clone(),
        SurfaceGeometry::Solved(base_geometry),
    ));
    let geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    ir.geometry
        .surfaces
        .push(Surface::new(offset.clone(), geometry.clone()));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            base,
            FiniteReal::new(0.5).unwrap(),
        )),
        None,
    ));
    let index = ModelIndex::new_model_only(&ir);
    let support = super::TrimmedSupport {
        index: &index,
        surface_id: &offset,
        geometry: &geometry,
        stated: [Some(u), Some([0.0, 1.0])],
        resolution: 1.0e-3,
        fit_tolerance: 1.0e-3,
    };
    with_service_context(b"", |ctx| super::support_closed_axes(&support, ctx)).unwrap()
}

/// The base closes along u. Its two sides have one normal at v = 0.25, 0.5 and
/// 0.75, and different normals between those places.
#[test]
fn an_offset_of_a_surface_with_a_crease_at_its_seam_has_no_period() {
    let column = |x: f64, z: f64, bend: f64| {
        (0..=8)
            .map(|row| {
                let height = if row % 2 == 1 { z + bend } else { z };
                Point3::new(x, f64::from(row) / 8.0, height)
            })
            .collect::<Vec<_>>()
    };
    let mut v_knots = vec![0.0];
    v_knots.extend((0..=8).map(|row| f64::from(row) / 8.0));
    v_knots.push(1.0);
    let tube = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, v_knots, false),
        NurbsSurfaceLanes::new(
            vec![
                column(0.0, 0.0, 0.0),
                column(1.0, 0.0, 0.3),
                column(0.0, 1.0, 0.0),
                column(-1.0, 0.0, 0.0),
                column(0.0, 0.0, 0.0),
            ],
            None,
        ),
        false,
    )
    .expect("closed tube");
    let axes = offset_closed_axes(SolvedSurfaceGeometry::Nurbs(tube), [0.0, 1.0]);
    assert_eq!(axes, [None, None]);
}

/// Half a turn of an analytic base does not close: its sides are read.
#[test]
fn an_offset_of_half_a_cylinder_has_no_period() {
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("cylinder"),
    );
    let axes = offset_closed_axes(cylinder, [0.0, std::f64::consts::PI]);
    assert_eq!(axes, [None, None]);
}

/// A full revolution that has no spline form keeps the period that its sides
/// show.
#[test]
fn a_full_revolution_without_a_solved_form_keeps_its_period() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, Curve, CurveGeometry, ProceduralSurface,
        SolvedCurveGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    let directrix = CurveId::mint("iges:model:curve#D1").unwrap();
    let surface = SurfaceId::try_from("iges:model:surface#D3").unwrap();
    let construction = ProceduralSurfaceId::mint("iges:model:procedural_surface#D3").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0))
                .expect("a line"),
        )),
    ));
    let geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    ir.geometry
        .surfaces
        .push(Surface::new(surface.clone(), geometry.clone()));
    let revolution = RevolutionSurfaceConstruction::try_new(
        directrix,
        (
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            UnitVector3::Z_AXIS,
        ),
        [0.0, TAU],
        None,
        None,
        false,
        None,
    )
    .expect("a full revolution");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Revolution(revolution),
        None,
    ));
    let index = ModelIndex::new_model_only(&ir);
    let support = super::TrimmedSupport {
        index: &index,
        surface_id: &surface,
        geometry: &geometry,
        stated: [Some([0.0, 1.0]), Some([0.0, TAU])],
        resolution: 1.0e-3,
        fit_tolerance: 1.0e-3,
    };
    let axes = with_service_context(b"", |ctx| super::support_closed_axes(&support, ctx));
    assert_eq!(axes.unwrap().into_iter().flatten().count(), 1);
}

#[test]
fn degenerate_pole_recovered_area_orients_spherical_triangles_and_rejects_ambiguous_loops() {
    use super::degenerate_pole_recovered_area;
    use super::TrimmedSupport;
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::index::ModelIndex;

    let build_support = || {
        let surface_id = crate::ids::surface(&crate::ids::Stem::directory(1_u32));
        (
            surface_id,
            [Some([0.0, std::f64::consts::PI]), Some([0.0, TAU])],
        )
    };

    let sample_triangle = |u_pole: f64, u_mid: f64, v0: f64, v1: f64, rotate: usize| {
        let mut pts = Vec::new();
        let steps = 8;
        // Pole -> (u_mid, v0)
        for s in 0..steps {
            let t = f64::from(s) / f64::from(steps);
            pts.push(sphere_point(u_pole + t * (u_mid - u_pole), v0));
        }
        // (u_mid, v0) -> (u_mid, v1)
        for s in 0..steps {
            let t = f64::from(s) / f64::from(steps);
            pts.push(sphere_point(u_mid, v0 + t * (v1 - v0)));
        }
        // (u_mid, v1) -> Pole
        for s in 0..steps {
            let t = f64::from(s) / f64::from(steps);
            pts.push(sphere_point(u_mid + t * (u_pole - u_mid), v1));
        }
        let len = pts.len();
        pts.rotate_left(rotate % len);
        let first = pts[0];
        pts.push(first);
        pts
    };

    let sphere = revolved_unit_sphere(false);
    let geom = SurfaceGeometry::Solved(sphere.clone());
    let empty_ir = cadmpeg_ir::CadIr::empty();
    let index = ModelIndex::new_model_only(&empty_ir);
    let (surface_id, stated) = build_support();
    let support = TrimmedSupport {
        index: &index,
        surface_id: &surface_id,
        geometry: &geom,
        stated,
        resolution: 1.0e-3,
        fit_tolerance: 1.0e-3,
    };

    with_service_context(&[], |ctx| {
        let eval_area = |pts: &[Point3], raw_override: Option<Vec<[f64; 2]>>| {
            let raw_uvs = raw_override.unwrap_or_else(|| {
                super::invert_model_points_on_solved(pts, &sphere, stated, 1.0e-3, None, ctx)
                    .expect("invert")
                    .expect("on sphere")
                    .0
                    .points
            });
            degenerate_pole_recovered_area(
                pts,
                &raw_uvs,
                [None, Some(TAU)],
                [Some(std::f64::consts::PI), Some(TAU)],
                &support,
                ctx,
            )
            .expect("evaluate")
        };

        // North pole visited in the middle of the loop (rotate = 12), spanning
        // > pi/2 across the seam v = 0 / 2*pi.
        let north_ccw = sample_triangle(0.0, 0.3, -0.5, 1.5, 12);
        let area_ccw = eval_area(&north_ccw, None).expect("north CCW resolves");
        assert!(
            area_ccw.twice > 0.0,
            "expected CCW positive, got {}",
            area_ccw.twice
        );
        assert_eq!(
            winding_from_area(Some(area_ccw), true),
            BoundaryWinding::Kept
        );

        // Reversed traversal around the same triangle gives negative area.
        let mut north_cw = north_ccw.clone();
        north_cw.reverse();
        let area_cw = eval_area(&north_cw, None).expect("north CW resolves");
        assert!(
            area_cw.twice < 0.0,
            "expected CW negative, got {}",
            area_cw.twice
        );
        assert_eq!(
            winding_from_area(Some(area_cw), true),
            BoundaryWinding::Reversed
        );

        // South pole at the start/end of the loop (rotate = 0).
        let south_ccw = sample_triangle(
            std::f64::consts::PI,
            std::f64::consts::PI - 0.3,
            0.2,
            1.2,
            0,
        );
        let area_south = eval_area(&south_ccw, None).expect("south pole resolves");
        assert!(
            area_south.twice < 0.0,
            "expected CW in (u,v) at south pole, got {}",
            area_south.twice
        );

        // Reversed normal flips signed area orientation.
        let reversed_sphere = revolved_unit_sphere(true);
        assert_eq!(
            support_oriented_area(area_ccw.twice, &reversed_sphere),
            -area_ccw.twice
        );

        // Negative: open 3D loop does not close.
        let mut open = north_ccw.clone();
        open.pop();
        open.push(sphere_point(0.5, 2.0));
        assert!(eval_area(&open, None).is_none());

        // Negative: lune visiting both north and south poles has 2 pole visits.
        let mut lune = Vec::new();
        for s in 0..8 {
            lune.push(sphere_point(std::f64::consts::PI * f64::from(s) / 8.0, 0.0));
        }
        for s in 0..8 {
            lune.push(sphere_point(
                std::f64::consts::PI * (1.0 - f64::from(s) / 8.0),
                1.0,
            ));
        }
        let lune_first = lune[0];
        lune.push(lune_first);
        assert!(eval_area(&lune, None).is_none());

        // Negative: surface with no collapsed pole (closed cylinder ring) rejects.
        let cyl_geom = SurfaceGeometry::Solved(closed_ring_patch());
        let cyl_support = TrimmedSupport {
            index: &index,
            surface_id: &surface_id,
            geometry: &cyl_geom,
            stated: [Some([0.0, 3.0]), Some([0.0, 1.0])],
            resolution: 1.0e-3,
            fit_tolerance: 1.0e-3,
        };
        let dummy_uvs = vec![[0.0, 0.0]; north_ccw.len()];
        assert!(degenerate_pole_recovered_area(
            &north_ccw,
            &dummy_uvs,
            [Some(3.0), None],
            [Some(3.0), Some(1.0)],
            &cyl_support,
            ctx,
        )
        .expect("cyl eval")
        .is_none());

        // Negative: multi-turn non-pole arc (> 2*pi) stays unresolved.
        let mut multi_turn_pts = vec![sphere_point(0.0, 0.0)];
        let mut multi_turn_uvs = vec![[0.0, 0.0]];
        for s in 0..=40 {
            let v = 3.0 * std::f64::consts::PI * f64::from(s) / 40.0;
            multi_turn_pts.push(sphere_point(0.3, v));
            multi_turn_uvs.push([0.3, v.rem_euclid(TAU)]);
        }
        let multi_turn_first = multi_turn_pts[0];
        multi_turn_pts.push(multi_turn_first);
        multi_turn_uvs.push([0.0, 0.0]);
        assert!(eval_area(&multi_turn_pts, Some(multi_turn_uvs)).is_none());
    });
}

#[test]
fn invert_model_points_escapes_degenerate_pole_and_rejects_off_surface_point() {
    let sphere = revolved_unit_sphere(false);
    let stated = [Some([0.0, std::f64::consts::PI]), Some([0.0, TAU])];
    with_service_context(&[], |ctx| {
        // Points stepping directly off the north pole along an azimuth where
        // the singular pole seed can pick an orthogonal meridian.
        let near_pole = [
            sphere_point(0.0, 0.0),
            sphere_point(0.015, 0.22),
            sphere_point(0.03, 0.22),
            sphere_point(0.015, 4.712),
            sphere_point(0.0, 0.0),
        ];
        let (image, apart) =
            super::invert_model_points_on_solved(&near_pole, &sphere, stated, 1.0e-3, None, ctx)
                .expect("invert")
                .expect("pole retry recovers near-pole points");
        assert_eq!(image.points.len(), near_pole.len());
        assert!(apart <= 1.0e-3, "expected within tolerance, got {apart}");
        // Negative: genuinely off-surface point is still rejected.
        let off_surface = [Point3::new(0.0, 0.0, 1.05)];
        assert!(super::invert_model_points_on_solved(
            &off_surface,
            &sphere,
            stated,
            1.0e-3,
            None,
            ctx,
        )
        .expect("invert")
        .is_none());
    });
}

#[test]
fn a_stationary_parameter_does_not_depend_on_the_scale_of_the_homogeneous_net() {
    for scale in [1.0, 1.0e170, 1.0e-170] {
        let net = [
            [0.0, 0.0, 0.0, scale],
            [scale, 0.0, 0.0, scale],
            [0.0, 0.0, 0.0, scale],
        ];
        let found: Vec<f64> = super::quadratic_stationary(&net, 0)
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(found, [0.5], "{scale}");
    }
}

#[test]
fn model_points_on_a_placed_support_invert_to_the_carrier_parameters() {
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::index::ModelIndex;

    let cylinder = SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("cylinder"),
    );
    let placement = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 20.0],
        [0.0, 0.0, 1.0, 30.0],
    ])
    .expect("placement");
    let placed = PlacedSurface::try_new(Box::new(cylinder), placement).expect("placed");
    let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed));
    let surface = SurfaceId::try_from("iges:model:surface#D1").unwrap();
    let ir = cadmpeg_ir::CadIr::empty();
    let index = ModelIndex::new_model_only(&ir);
    let support = super::TrimmedSupport {
        index: &index,
        surface_id: &surface,
        geometry: &geometry,
        stated: [None, Some([0.0, 5.0])],
        resolution: 1.0e-3,
        fit_tolerance: 1.0e-3,
    };
    let points = [Point3::new(12.0, 20.0, 31.0), Point3::new(10.0, 22.0, 34.0)];
    let image = with_service_context(b"", |ctx| {
        super::invert_model_points_on_surface(&points, &support, ctx)
    })
    .expect("within budget")
    .expect("points on the placed cylinder");
    for (actual, expected) in image
        .points
        .iter()
        .zip([[0.0, 1.0], [std::f64::consts::FRAC_PI_2, 4.0]])
    {
        assert!((actual[0] - expected[0]).abs() < 1.0e-12);
        assert!((actual[1] - expected[1]).abs() < 1.0e-12);
    }
}
