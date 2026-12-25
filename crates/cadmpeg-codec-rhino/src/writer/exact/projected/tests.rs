// SPDX-License-Identifier: Apache-2.0

use crate::test_support::quadratic_arc;
use std::f64::consts::{FRAC_PI_4, TAU};

use cadmpeg_ir::math::{Point3, Vector3};

use super::super::conic_arcs;
use super::super::tests::stated;
use super::{
    product, sign_changes, value, Built, HomogeneousSpline, Piece, Projection, Support,
    BREAK_PARAMETER_TOLERANCE, MAX_PROJECTED_PIECES,
};

const RADIUS: f64 = 10.0;
const SLOPE: f64 = 0.25;

fn cylinder() -> Support {
    cone(0.0)
}

fn cone(slope: f64) -> Support {
    Support {
        origin: Point3::new(0.0, 0.0, 0.0),
        x: Vector3::new(1.0, 0.0, 0.0),
        y: Vector3::new(0.0, 1.0, 0.0),
        z: Vector3::new(0.0, 0.0, 1.0),
        radius: RADIUS,
        slope,
    }
}

fn cone_cut(
    slope: f64,
    height: f64,
    tilt: f64,
    spans: u32,
    [lo, hi]: [f64; 2],
) -> HomogeneousSpline {
    let (scale, eccentricity) = (RADIUS + slope * height, slope * tilt);
    let point = |angle: f64, weight: f64| {
        let (cos, sin) = (angle.cos(), angle.sin());
        let w = weight - eccentricity * cos;
        [scale * cos, scale * sin, height * w + tilt * scale * cos, w]
    };
    let (knots, poles) = quadratic_arc(spans, [lo, hi], |angle, middle| {
        point(angle, middle.unwrap_or(1.0))
    });
    HomogeneousSpline::new(2, knots, poles, true).expect("a spline of arcs")
}

fn placed(mut spline: HomogeneousSpline, support: &Support) -> HomogeneousSpline {
    for pole in spline.poles_mut() {
        let [x, y, z, w] = *pole;
        *pole = std::array::from_fn(|lane| match lane {
            3 => w,
            _ => {
                let axis = |vector: Vector3| [vector.x, vector.y, vector.z][lane];
                let origin = [support.origin.x, support.origin.y, support.origin.z][lane];
                origin * w + axis(support.x) * x + axis(support.y) * y + axis(support.z) * z
            }
        });
    }
    spline
}

fn assert_on_support(edge: &HomogeneousSpline, support: &Support, angles: [f64; 2]) {
    let projection = Projection::new(edge, support, 1e-9).expect("a projection");
    let arcs = conic_arcs(angles, false).expect("arcs");
    let pcurve = projection.pcurve(angles, false).expect("a pcurve");
    assert_eq!(pcurve.domain(), edge.domain());
    assert!(pcurve.poles().iter().all(|pole| pole[3] > 0.0));
    let [lo, hi] = edge.domain();
    for step in 0..=48 {
        let parameter = lo + (hi - lo) * f64::from(step) / 48.0;
        let point = at(edge, parameter);
        let patch = at(&pcurve, parameter);
        let (angle, up) = (
            stated(arcs, false, patch[0] / patch[3]),
            patch[1] / patch[3],
        );
        let radius = support.radius + support.slope * up;
        let on_support = |lane: usize| {
            let axis = |vector: Vector3| [vector.x, vector.y, vector.z][lane];
            [support.origin.x, support.origin.y, support.origin.z][lane]
                + radius * (angle.cos() * axis(support.x) + angle.sin() * axis(support.y))
                + up * axis(support.z)
        };
        let miss = Vector3::new(
            point[0] / point[3] - on_support(0),
            point[1] / point[3] - on_support(1),
            point[2] / point[3] - on_support(2),
        )
        .norm();
        assert!(miss < 1e-9, "{parameter}: {miss}");
    }
}

fn tilted_arc(height: f64, tilt: f64, spans: u32, [lo, hi]: [f64; 2]) -> HomogeneousSpline {
    bulged_arc(height, tilt, spans, [lo, hi], 1.0)
}

fn bulged_arc(
    height: f64,
    tilt: f64,
    spans: u32,
    [lo, hi]: [f64; 2],
    bulge: f64,
) -> HomogeneousSpline {
    let point = |angle: f64, scale: f64, weight: f64| {
        let (x, y) = (RADIUS * angle.cos() * scale, RADIUS * angle.sin() * scale);
        [x * weight, y * weight, (height + tilt * x) * weight, weight]
    };
    let (knots, poles) = quadratic_arc(spans, [lo, hi], |angle, middle| match middle {
        Some(weight) => point(angle, bulge / weight, weight),
        None => point(angle, 1.0, 1.0),
    });
    HomogeneousSpline::new(2, knots, poles, true).expect("a spline of arcs")
}

fn at(spline: &HomogeneousSpline, parameter: f64) -> [f64; 4] {
    let spans = spline.bezier_spans().expect("knot spans");
    let span = spans
        .iter()
        .find(|span| parameter <= span.domain[1])
        .unwrap_or(&spans[spans.len() - 1]);
    let [from, to] = span.domain;
    value(&span.controls, (parameter - from) / (to - from))
}

fn polynomial(roots: &[f64]) -> Vec<f64> {
    roots.iter().fold(vec![1.0], |coefficients, root| {
        product(&coefficients, &[-root, 1.0 - root])
    })
}

#[test]
fn a_crossing_is_found_within_the_break_tolerance() {
    let mut roots = Vec::new();
    sign_changes(&polynomial(&[0.3]), [0.0, 1.0], &mut roots).expect("roots");
    assert_eq!(roots.len(), 1);
    assert!(
        (roots[0] - 0.3).abs() <= BREAK_PARAMETER_TOLERANCE,
        "{roots:?}"
    );
}

#[test]
fn two_crossings_in_one_piece_are_both_found() {
    let mut roots = Vec::new();
    sign_changes(&polynomial(&[0.2, 0.7]), [0.0, 1.0], &mut roots).expect("roots");
    roots.sort_by(f64::total_cmp);
    assert_eq!(roots.len(), 2, "{roots:?}");
    assert!(
        (roots[0] - 0.2).abs() <= BREAK_PARAMETER_TOLERANCE,
        "{roots:?}"
    );
    assert!(
        (roots[1] - 0.7).abs() <= BREAK_PARAMETER_TOLERANCE,
        "{roots:?}"
    );
}

#[test]
fn a_tilted_cut_maps_onto_the_patch_parameters() {
    let edge = tilted_arc(5.0, 0.3, 3, [0.0, TAU]);
    let projection = Projection::new(&edge, &cylinder(), 1e-9).expect("a projection");
    let [start, end] = projection.ends();
    assert!(
        start.u.abs() < 1e-12 && (end.u - TAU).abs() < 1e-9,
        "{start:?} {end:?}"
    );
    assert!((start.v - 8.0).abs() < 1e-12 && (end.v - 8.0).abs() < 1e-12);
    let arcs = conic_arcs([0.0, TAU], false).expect("arcs");
    let pcurve = projection.pcurve([0.0, TAU], false).expect("a pcurve");
    assert_eq!(pcurve.domain(), [0.0, TAU]);
    assert!(pcurve.poles().iter().all(|pole| pole[3] > 0.0));
    for step in 0..=48 {
        let parameter = TAU * f64::from(step) / 48.0;
        let point = at(&edge, parameter);
        let patch = at(&pcurve, parameter);
        let angle = stated(arcs, false, patch[0] / patch[3]);
        let turn = (point[1] / point[3]).atan2(point[0] / point[3]) - angle;
        assert!(
            (turn - (turn / TAU).round() * TAU).abs() < 1e-9,
            "{parameter}: {angle} against {turn}"
        );
        assert!(
            (patch[1] / patch[3] - point[2] / point[3]).abs() < 1e-9,
            "{parameter}"
        );
    }
}

#[test]
fn a_tilted_cut_of_a_cone_maps_onto_the_patch_parameters() {
    let (height, tilt) = (5.0, 0.3);
    let edge = cone_cut(SLOPE, height, tilt, 3, [0.0, TAU]);
    let projection = Projection::new(&edge, &cone(SLOPE), 1e-9).expect("a projection");
    let near = (RADIUS + SLOPE * height) / (1.0 - SLOPE * tilt);
    let [start, end] = projection.ends();
    assert!(
        start.u.abs() < 1e-12 && (end.u - TAU).abs() < 1e-9,
        "{start:?} {end:?}"
    );
    assert!(
        (start.v - (height + tilt * near)).abs() < 1e-12,
        "{start:?}"
    );
    assert_on_support(&edge, &cone(SLOPE), [0.0, TAU]);
}

#[test]
fn a_cut_below_the_apex_in_a_moved_frame_maps_onto_the_patch_parameters() {
    let support = Support {
        origin: Point3::new(3.0, -2.0, 7.0),
        x: Vector3::new(0.0, 1.0, 0.0),
        y: Vector3::new(0.0, 0.0, 1.0),
        z: Vector3::new(1.0, 0.0, 0.0),
        ..cone(-SLOPE)
    };
    let edge = placed(cone_cut(-SLOPE, 5.0, 0.3, 3, [0.0, TAU]), &support);
    assert_on_support(&edge, &support, [0.0, TAU]);
}

#[test]
fn an_edge_whose_control_point_passes_the_apex_is_halved() {
    let apex = -RADIUS / SLOPE;
    let root = 0.75_f64.sqrt();
    let edge = HomogeneousSpline::new(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            [1.0, 0.0, apex + 1.0 / SLOPE, 1.0],
            [-0.5, root, apex - 0.5 / SLOPE, 1.0],
            [-0.5, -root, apex + 1.0 / SLOPE, 1.0],
        ],
        false,
    )
    .expect("a spline");
    assert_on_support(&edge, &cone(SLOPE), [0.0, 240.0_f64.to_radians()]);
}

#[test]
fn an_edge_at_or_past_the_apex_is_refused() {
    let apex = -RADIUS / SLOPE;
    for end in [apex, apex - 1.0] {
        let edge = HomogeneousSpline::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![[RADIUS, 0.0, 0.0, 1.0], [RADIUS, 0.0, end, 1.0]],
            false,
        )
        .expect("a spline");
        assert_eq!(
            Projection::new(&edge, &cone(SLOPE), 1e-9).expect_err("a refusal"),
            "the edge has a piece that keeps a control point at or past the apex of its cone",
            "{end}"
        );
    }
}

#[test]
fn a_reversed_use_runs_the_pcurve_backward() {
    let edge = tilted_arc(5.0, 0.3, 1, [0.0, 2.0 * FRAC_PI_4]);
    let projection = Projection::new(&edge, &cylinder(), 1e-9).expect("a projection");
    let forward = projection
        .pcurve([0.0, 2.0 * FRAC_PI_4], false)
        .expect("a pcurve");
    let backward = projection
        .pcurve([0.0, 2.0 * FRAC_PI_4], true)
        .expect("a pcurve");
    let [lo, hi] = forward.domain();
    for fraction in [0.0, 0.3, 1.0] {
        let ahead = at(&forward, lo + (hi - lo) * fraction);
        let behind = at(&backward, hi - (hi - lo) * fraction);
        for lane in 0..2 {
            assert!((ahead[lane] / ahead[3] - behind[lane] / behind[3]).abs() < 1e-12);
        }
    }
}

#[test]
fn a_shift_moves_the_angles_by_whole_turns() {
    let edge = tilted_arc(5.0, 0.0, 1, [0.0, 1.0]);
    let mut projection = Projection::new(&edge, &cylinder(), 1e-9).expect("a projection");
    projection.shift(-std::f64::consts::TAU);
    let [start, end] = projection.ends();
    assert!((start.u + TAU).abs() < 1e-12 && (end.u - 1.0 + TAU).abs() < 1e-12);
    let (u, v) = projection.hull();
    assert!(
        u[0] <= start.u && u[1] >= end.u && v.iter().all(|height| (height - 5.0).abs() < 1e-12),
        "{u:?} {v:?}"
    );
}

#[test]
fn an_edge_through_the_axis_is_refused() {
    let edge = HomogeneousSpline::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![[-RADIUS, 0.0, 0.0, 1.0], [RADIUS, 0.0, 0.0, 1.0]],
        false,
    )
    .expect("a spline");
    assert_eq!(
        Projection::new(&edge, &cylinder(), 1e-9).expect_err("a refusal"),
        "the edge has a piece that keeps a control polygon about or through the axis"
    );
}

fn built() -> Built {
    Built {
        radius: 1.0,
        slope: 0.0,
        tolerance: f64::MAX,
        joined: None,
        count: 0,
    }
}

/// A cubic whose denominator `1 + x` is positive on the piece, but whose
/// second and third control points give it negative Bernstein
/// coefficients, gets positive weights by halving.
#[test]
fn weights_that_are_not_positive_are_halved_until_they_are() {
    let mut built = built();
    let poles = vec![
        [1.0, 0.0, 0.0, 1.0],
        [-1.5, 0.0, 0.0, 1.0],
        [-1.5, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    ];
    built
        .add(&poles, [0.0, 1.0], [-FRAC_PI_4, FRAC_PI_4], 0)
        .expect("positive weights");
    assert!(built.count > 1, "{}", built.count);
    let pcurve = built.joined.expect("a pcurve");
    assert!(pcurve.poles().iter().all(|pole| pole[3] > 0.0));
    assert_eq!(pcurve.domain(), [0.0, 1.0]);
}

#[test]
fn a_denominator_with_a_root_is_refused() {
    let mut built = built();
    let poles = vec![
        [1.0, 0.0, 0.0, 1.0],
        [-3.0, 0.0, 0.0, 1.0],
        [-3.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    ];
    let refusal = built
        .add(&poles, [0.0, 1.0], [-FRAC_PI_4, FRAC_PI_4], 0)
        .expect_err("a refusal");
    assert_eq!(
        refusal,
        "the denominator of the projected pcurve keeps a weight that is not positive"
    );
}

#[test]
fn an_edge_off_the_cylinder_is_refused() {
    let edge = bulged_arc(5.0, 0.3, 1, [0.0, 2.0 * FRAC_PI_4], 1.01);
    let projection = Projection::new(&edge, &cylinder(), 1e-6).expect("a projection");
    let refusal = projection
        .pcurve([0.0, 2.0 * FRAC_PI_4], false)
        .expect_err("a refusal");
    let (miss, parameter) = refusal
        .strip_prefix("the projected pcurve misses its edge by ")
        .and_then(|rest| rest.split_once(" at the edge parameter "))
        .expect("the reason names the miss and the edge parameter");
    assert!(miss.parse::<f64>().expect("a distance") > 1e-6, "{refusal}");
    assert_eq!(parameter, (2.0 * FRAC_PI_4 * 0.25).to_string(), "{refusal}");
}

#[test]
fn an_edge_with_a_weight_that_is_not_positive_is_refused() {
    let edge = HomogeneousSpline::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![[RADIUS, 0.0, 0.0, 1.0], [0.0, -RADIUS, 0.0, -1.0]],
        true,
    )
    .expect("a spline");
    assert_eq!(
        Projection::new(&edge, &cylinder(), 1e-9).expect_err("a refusal"),
        "the edge has a weight that is not positive"
    );
}

#[test]
fn an_edge_with_as_many_knot_spans_as_the_limit_is_refused() {
    let spans = MAX_PROJECTED_PIECES;
    let knots = std::iter::once(0.0)
        .chain((0..=spans).map(|index| f64::from(u32::try_from(index).expect("a small count"))))
        .chain(std::iter::once(f64::from(
            u32::try_from(spans).expect("a small count"),
        )))
        .collect::<Vec<_>>();
    let poles = (0..=spans)
        .map(|index| {
            let height = f64::from(u32::try_from(index).expect("a small count"));
            [RADIUS, 0.0, height, 1.0]
        })
        .collect();
    let edge = HomogeneousSpline::new(1, knots, poles, false).expect("a spline");
    assert_eq!(
        Projection::new(&edge, &cylinder(), 1e-9).expect_err("a refusal"),
        format!(
            "the edge has {MAX_PROJECTED_PIECES} knot spans, and the writer takes fewer than {MAX_PROJECTED_PIECES}"
        )
    );
}

#[test]
fn an_edge_past_the_piece_limit_is_refused() {
    let piece = Piece {
        domain: [0.0, 1.0],
        poles: vec![[RADIUS, 0.0, 0.0, 1.0], [RADIUS, 0.0, 1.0, 1.0]],
        start: 0.0,
        sweep: [0.0, 0.0],
        end: 0.0,
    };
    let mut projection = Projection {
        pieces: vec![piece.clone(); MAX_PROJECTED_PIECES],
        radius: RADIUS,
        slope: 0.0,
        tolerance: 1e-9,
    };
    assert_eq!(
        projection
            .fit(piece.poles, piece.domain, 0.0, 0)
            .expect_err("a refusal"),
        format!("the edge needs more pieces than the writer's limit of {MAX_PROJECTED_PIECES}")
    );
}

#[test]
fn crossings_past_the_piece_limit_are_refused() {
    let mut roots = vec![0.5; MAX_PROJECTED_PIECES];
    assert_eq!(
        sign_changes(&polynomial(&[0.3]), [0.0, 1.0], &mut roots).expect_err("a refusal"),
        format!(
            "the edge crosses the arcs of its surface more than the writer's limit of {MAX_PROJECTED_PIECES} times"
        )
    );
}

#[test]
fn a_pcurve_past_the_piece_limit_is_refused() {
    let mut built = built();
    built.count = MAX_PROJECTED_PIECES;
    let poles = [[1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0]];
    assert_eq!(
        built
            .add(&poles, [0.0, 1.0], [-FRAC_PI_4, FRAC_PI_4], 0)
            .expect_err("a refusal"),
        format!(
            "the projected pcurve needs more pieces than the writer's limit of {MAX_PROJECTED_PIECES}"
        )
    );
}

#[test]
fn a_piece_outside_its_arc_is_refused() {
    let mut built = built();
    let angle = 80.0_f64.to_radians();
    let poles = [
        [angle.cos(), angle.sin(), 0.0, 1.0],
        [angle.cos(), angle.sin(), 1.0, 1.0],
    ];
    assert_eq!(
        built
            .add(&poles, [0.0, 1.0], [-FRAC_PI_4, FRAC_PI_4], 0)
            .expect_err("a refusal"),
        "the projected pcurve leaves its arc at the edge parameter 0"
    );
}

#[test]
fn a_projection_without_pieces_is_refused() {
    let projection = Projection {
        pieces: Vec::new(),
        radius: RADIUS,
        slope: 0.0,
        tolerance: 1e-9,
    };
    assert_eq!(
        projection.pcurve([0.0, 1.0], false).expect_err("a refusal"),
        "the edge has no piece"
    );
}

#[test]
fn an_angular_interval_past_one_turn_is_refused() {
    let edge = tilted_arc(5.0, 0.3, 1, [0.0, 1.0]);
    let projection = Projection::new(&edge, &cylinder(), 1e-9).expect("a projection");
    assert_eq!(
        projection.pcurve([0.0, 7.0], false).expect_err("a refusal"),
        "the angular range [0, 7] exceeds one revolution"
    );
}
