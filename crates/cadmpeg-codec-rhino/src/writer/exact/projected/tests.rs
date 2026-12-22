// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_4, TAU};

use cadmpeg_ir::math::{Point3, Vector3};

use super::super::{ArcAxis, Spline};
use super::{
    product, sign_changes, split, value, Built, Piece, Projection, Support,
    BREAK_PARAMETER_TOLERANCE, MAX_PROJECTED_PIECES,
};

const RADIUS: f64 = 10.0;
/// The slope of the test cone's radius along its axis.
const SLOPE: f64 = 0.25;

fn cylinder() -> Support {
    cone(0.0)
}

/// The support about the z axis of radius [`RADIUS`] at height zero whose
/// radius grows by `slope` per unit of height.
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

/// The cut of the cone of `slope` by the plane `z = height + tilt x` over
/// the angles `[lo, hi]`, as rational quadratic arcs of `spans` equal spans.
/// With `c = RADIUS + slope height` and `e = slope tilt`, its distance from
/// the axis at the angle `φ` is `c / (1 - e cos φ)`: over the homogeneous
/// unit arc `(C, S, W)`, its lanes are `c C`, `c S`,
/// `height (W - e C) + tilt c C` and `W - e C`.
fn cone_cut(slope: f64, height: f64, tilt: f64, spans: u32, [lo, hi]: [f64; 2]) -> Spline {
    let half = (hi - lo) / (2.0 * f64::from(spans));
    let (scale, eccentricity) = (RADIUS + slope * height, slope * tilt);
    let point = |angle: f64, weight: f64| {
        let (cos, sin) = (angle.cos(), angle.sin());
        let w = weight - eccentricity * cos;
        [scale * cos, scale * sin, height * w + tilt * scale * cos, w]
    };
    let mut knots = vec![lo; 3];
    let mut poles = Vec::new();
    for span in 0..spans {
        let start = lo + 2.0 * half * f64::from(span);
        poles.push(point(start, 1.0));
        poles.push(point(start + half, half.cos()));
        if span + 1 < spans {
            knots.extend([start + 2.0 * half; 2]);
        }
    }
    poles.push(point(hi, 1.0));
    knots.extend([hi; 3]);
    Spline {
        degree: 2,
        knots,
        poles,
        rational: true,
    }
}

/// `spline`, stated in the frame of `support`, in world coordinates.
fn placed(spline: Spline, support: &Support) -> Spline {
    let poles = spline
        .poles
        .iter()
        .map(|[x, y, z, w]| {
            std::array::from_fn(|lane| match lane {
                3 => *w,
                _ => {
                    let axis = |vector: Vector3| [vector.x, vector.y, vector.z][lane];
                    let origin = [support.origin.x, support.origin.y, support.origin.z][lane];
                    origin * w + axis(support.x) * x + axis(support.y) * y + axis(support.z) * z
                }
            })
        })
        .collect();
    Spline { poles, ..spline }
}

/// Checks that the pcurve of `edge` on `support` over the angles `angles`,
/// run through the support at each of 49 edge parameters, lands on the
/// edge within `1e-9`.
fn assert_on_support(edge: &Spline, support: &Support, angles: [f64; 2]) {
    let projection = Projection::new(edge, support, 1e-9).expect("a projection");
    let axis = ArcAxis::new(angles[0], angles[1], false).expect("an axis");
    let pcurve = projection.pcurve(angles, false).expect("a pcurve");
    assert_eq!(pcurve.domain(), edge.domain());
    assert!(pcurve.poles.iter().all(|pole| pole[3] > 0.0));
    let [lo, hi] = edge.domain();
    for step in 0..=48 {
        let parameter = lo + (hi - lo) * f64::from(step) / 48.0;
        let point = at(edge, parameter);
        let patch = at(&pcurve, parameter);
        let (angle, up) = (axis.analytic(patch[0] / patch[3]), patch[1] / patch[3]);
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

/// The cut of the cylinder by the plane `z = height + tilt x` over the
/// angles `[lo, hi]`, as rational quadratic arcs of `spans` equal spans.
fn tilted_arc(height: f64, tilt: f64, spans: u32, [lo, hi]: [f64; 2]) -> Spline {
    bulged_arc(height, tilt, spans, [lo, hi], 1.0)
}

/// [`tilted_arc`] with the middle control point of each arc moved away
/// from the axis by the factor `bulge`, which keeps the arc ends on the
/// cylinder and moves its middle off it.
fn bulged_arc(height: f64, tilt: f64, spans: u32, [lo, hi]: [f64; 2], bulge: f64) -> Spline {
    let half = (hi - lo) / (2.0 * f64::from(spans));
    let weight = half.cos();
    let point = |angle: f64, scale: f64, weight: f64| {
        let (x, y) = (RADIUS * angle.cos() * scale, RADIUS * angle.sin() * scale);
        [x * weight, y * weight, (height + tilt * x) * weight, weight]
    };
    let mut knots = vec![lo; 3];
    let mut poles = Vec::new();
    for span in 0..spans {
        let start = lo + 2.0 * half * f64::from(span);
        poles.push(point(start, 1.0, 1.0));
        poles.push(point(start + half, bulge / weight, weight));
        if span + 1 < spans {
            knots.extend([start + 2.0 * half; 2]);
        }
    }
    poles.push(point(hi, 1.0, 1.0));
    knots.extend([hi; 3]);
    Spline {
        degree: 2,
        knots,
        poles,
        rational: true,
    }
}

/// The homogeneous point of `spline` at `parameter`.
fn at(spline: &Spline, parameter: f64) -> [f64; 4] {
    let [lo, hi] = spline.domain();
    let mut knots = spline.knots.clone();
    knots.dedup();
    let index = knots
        .windows(2)
        .position(|pair| parameter <= pair[1])
        .unwrap_or(knots.len() - 2);
    let (from, to) = (knots[index].max(lo), knots[index + 1].min(hi));
    let piece = spline.clamped(from, to).expect("a knot span");
    value(&piece.poles, (parameter - from) / (to - from))
}

/// The B-spline basis function `index` of `degree` over `knots` at
/// `parameter`, from its recursive definition.
fn basis(knots: &[f64], index: usize, degree: usize, parameter: f64) -> f64 {
    if degree == 0 {
        return f64::from(knots[index] <= parameter && parameter < knots[index + 1]);
    }
    let ratio = |part: f64, width: f64| if width > 0.0 { part / width } else { 0.0 };
    let end = index + degree;
    ratio(parameter - knots[index], knots[end] - knots[index])
        * basis(knots, index, degree - 1, parameter)
        + ratio(
            knots[end + 1] - parameter,
            knots[end + 1] - knots[index + 1],
        ) * basis(knots, index + 1, degree - 1, parameter)
}

#[test]
fn a_clamped_range_keeps_the_points_of_the_spline() {
    for (degree, knots) in [
        (1, vec![0.0, 0.0, 0.3, 0.7, 1.0, 1.0]),
        (
            2,
            vec![0.0, 0.0, 0.0, 0.1, 0.4, 0.4, 0.45, 0.9, 1.0, 1.0, 1.0],
        ),
        (
            3,
            vec![
                0.0, 0.0, 0.0, 0.0, 0.2, 0.3, 0.3, 0.3, 0.55, 0.6, 0.6, 0.8, 1.0, 1.0, 1.0, 1.0,
            ],
        ),
        (3, (0..14).map(|knot| 0.1 * f64::from(knot)).collect()),
    ] {
        let poles = (0..knots.len() - degree - 1)
            .map(|index| {
                let at = f64::from(u32::try_from(index).expect("a small index"));
                [at.sin(), (1.3 * at).cos(), 0.7 * at, 1.0 + 0.1 * at.sin()]
            })
            .collect();
        let spline = Spline {
            degree,
            knots,
            poles,
            rational: true,
        };
        let [start, end] = spline.domain();
        let mut breaks = spline.knots.clone();
        breaks.retain(|knot| start <= *knot && *knot <= end);
        breaks.dedup();
        assert!(breaks.len() > 2);
        let middles: Vec<f64> = breaks
            .windows(2)
            .map(|pair| f64::midpoint(pair[0], pair[1]))
            .collect();
        breaks.extend(middles);
        breaks.sort_by(f64::total_cmp);
        let point = |spline: &Spline, parameter: f64| -> [f64; 4] {
            std::array::from_fn(|lane| {
                (0..spline.poles.len())
                    .map(|index| {
                        basis(&spline.knots, index, degree, parameter) * spline.poles[index][lane]
                    })
                    .sum()
            })
        };
        for (at, &lo) in breaks.iter().enumerate() {
            for &hi in &breaks[at + 1..] {
                let piece = spline.clamped(lo, hi).expect("a range of the domain");
                assert_eq!(piece.domain(), [lo, hi], "degree {degree}");
                for share in [0.0, 0.2, 0.5, 0.9] {
                    let parameter = lo + share * (hi - lo);
                    let (expected, found) = (point(&spline, parameter), point(&piece, parameter));
                    assert!(
                        (0..4).all(|lane| (expected[lane] - found[lane]).abs() <= 1e-12),
                        "degree {degree}, [{lo}, {hi}] at {parameter}: {found:?} for {expected:?}"
                    );
                }
            }
        }
    }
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
fn a_halved_polynomial_keeps_its_values() {
    let poles = [[1.0], [-2.0], [4.0], [0.5]];
    let (left, right) = split(&poles, 0.25);
    for fraction in [0.0, 0.5, 1.0] {
        assert!((value(&left, fraction)[0] - value(&poles, 0.25 * fraction)[0]).abs() < 1e-12);
        assert!(
            (value(&right, fraction)[0] - value(&poles, 0.25 + 0.75 * fraction)[0]).abs() < 1e-12
        );
    }
}

/// A cut of the cylinder by a tilted plane, over a whole turn in three
/// spans that do not meet the four arcs of the patch, has a pcurve at the
/// edge's own parameter that lands on the edge.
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
    let axis = ArcAxis::new(0.0, TAU, false).expect("an axis");
    let pcurve = projection.pcurve([0.0, TAU], false).expect("a pcurve");
    assert_eq!(pcurve.domain(), [0.0, TAU]);
    assert!(pcurve.poles.iter().all(|pole| pole[3] > 0.0));
    for step in 0..=48 {
        let parameter = TAU * f64::from(step) / 48.0;
        let point = at(&edge, parameter);
        let patch = at(&pcurve, parameter);
        let angle = axis.analytic(patch[0] / patch[3]);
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

/// A cut of the cone by a tilted plane over a whole turn in three spans
/// has a pcurve at the edge's own parameter whose image on the cone patch,
/// at its angle and height, lands on the edge.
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

/// On a cone whose apex lies above the edge, in a frame moved off the
/// world axes, the pcurve of a tilted cut lands on the edge.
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

/// A quadratic on the cone whose middle control point lies past the apex
/// while the curve stays on the near side: `x = a² - b²`, `y = 2ab`,
/// `z = (a² + b²) / SLOPE - RADIUS / SLOPE` with `a` from `1` to `-1/2`
/// and `b` from `0` to `√3/2`, which turns through 240 degrees. Its pieces
/// are halved until their control points lie on the near side.
#[test]
fn an_edge_whose_control_point_passes_the_apex_is_halved() {
    let apex = -RADIUS / SLOPE;
    let root = 0.75_f64.sqrt();
    let edge = Spline {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        poles: vec![
            [1.0, 0.0, apex + 1.0 / SLOPE, 1.0],
            [-0.5, root, apex - 0.5 / SLOPE, 1.0],
            [-0.5, -root, apex + 1.0 / SLOPE, 1.0],
        ],
        rational: false,
    };
    assert_on_support(&edge, &cone(SLOPE), [0.0, 240.0_f64.to_radians()]);
}

/// An edge that reaches the apex of the cone, or passes it, has no pcurve on
/// the cone's patch.
#[test]
fn an_edge_at_or_past_the_apex_is_refused() {
    let apex = -RADIUS / SLOPE;
    for end in [apex, apex - 1.0] {
        let edge = Spline {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            poles: vec![[RADIUS, 0.0, 0.0, 1.0], [RADIUS, 0.0, end, 1.0]],
            rational: false,
        };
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

/// A shifted projection keeps its heights and moves its angles by whole
/// turns.
#[test]
fn a_shift_moves_the_angles_by_whole_turns() {
    let edge = tilted_arc(5.0, 0.0, 1, [0.0, 1.0]);
    let mut projection = Projection::new(&edge, &cylinder(), 1e-9).expect("a projection");
    projection.shift(-1.0);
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
    let edge = Spline {
        degree: 1,
        knots: vec![0.0, 0.0, 1.0, 1.0],
        poles: vec![[-RADIUS, 0.0, 0.0, 1.0], [RADIUS, 0.0, 0.0, 1.0]],
        rational: false,
    };
    assert_eq!(
        Projection::new(&edge, &cylinder(), 1e-9).expect_err("a refusal"),
        "the edge has a piece that keeps a control polygon about or through the axis"
    );
}

fn built(axis: &ArcAxis) -> Built<'_> {
    Built {
        radius: 1.0,
        slope: 0.0,
        tolerance: f64::MAX,
        axis,
        joined: None,
        count: 0,
    }
}

/// A cubic whose denominator `1 + x` is positive on the piece, but whose
/// second and third control points give it negative Bernstein
/// coefficients, gets positive weights by halving.
#[test]
fn weights_that_are_not_positive_are_halved_until_they_are() {
    let axis = ArcAxis::new(-FRAC_PI_4, FRAC_PI_4, false).expect("an axis");
    let mut built = built(&axis);
    let poles = vec![
        [1.0, 0.0, 0.0, 1.0],
        [-1.5, 0.0, 0.0, 1.0],
        [-1.5, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    ];
    built
        .add(&poles, [0.0, 1.0], -FRAC_PI_4, 0)
        .expect("positive weights");
    assert!(built.count > 1, "{}", built.count);
    let pcurve = built.joined.expect("a pcurve");
    assert!(pcurve.poles.iter().all(|pole| pole[3] > 0.0));
    assert_eq!(pcurve.domain(), [0.0, 1.0]);
}

/// A denominator with a root on the piece never turns positive and is
/// refused.
#[test]
fn a_denominator_with_a_root_is_refused() {
    let axis = ArcAxis::new(-FRAC_PI_4, FRAC_PI_4, false).expect("an axis");
    let mut built = built(&axis);
    let poles = vec![
        [1.0, 0.0, 0.0, 1.0],
        [-3.0, 0.0, 0.0, 1.0],
        [-3.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
    ];
    let refusal = built
        .add(&poles, [0.0, 1.0], -FRAC_PI_4, 0)
        .expect_err("a refusal");
    assert_eq!(
        refusal,
        "the denominator of the projected pcurve keeps a weight that is not positive"
    );
}

/// An arc whose middle leaves the cylinder by more than the tolerance has
/// no pcurve.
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
    let edge = Spline {
        degree: 1,
        knots: vec![0.0, 0.0, 1.0, 1.0],
        poles: vec![[RADIUS, 0.0, 0.0, 1.0], [0.0, -RADIUS, 0.0, -1.0]],
        rational: true,
    };
    assert_eq!(
        Projection::new(&edge, &cylinder(), 1e-9).expect_err("a refusal"),
        "the edge has a weight that is not positive"
    );
}

/// A generator line in as many knot spans as the piece limit is refused
/// before any piece is built.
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
    let edge = Spline {
        degree: 1,
        knots,
        poles,
        rational: false,
    };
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
    let axis = ArcAxis::new(-FRAC_PI_4, FRAC_PI_4, false).expect("an axis");
    let mut built = built(&axis);
    built.count = MAX_PROJECTED_PIECES;
    let poles = [[1.0, 0.0, 0.0, 1.0], [1.0, 0.0, 1.0, 1.0]];
    assert_eq!(
        built
            .add(&poles, [0.0, 1.0], -FRAC_PI_4, 0)
            .expect_err("a refusal"),
        format!(
            "the projected pcurve needs more pieces than the writer's limit of {MAX_PROJECTED_PIECES}"
        )
    );
}

/// A piece at the angle 80 degrees, outside the arc from -45 to 45 degrees
/// that it is built in, maps past the end of that arc.
#[test]
fn a_piece_outside_its_arc_is_refused() {
    let axis = ArcAxis::new(-FRAC_PI_4, FRAC_PI_4, false).expect("an axis");
    let mut built = built(&axis);
    let angle = 80.0_f64.to_radians();
    let poles = [
        [angle.cos(), angle.sin(), 0.0, 1.0],
        [angle.cos(), angle.sin(), 1.0, 1.0],
    ];
    assert_eq!(
        built
            .add(&poles, [0.0, 1.0], -FRAC_PI_4, 0)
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
