// SPDX-License-Identifier: Apache-2.0
use super::{extremes, Side};
use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use std::f64::consts::PI;

const TOLERANCE: f64 = 1.0e-9;
const MAJOR: f64 = 8.0;
const MINOR: f64 = 3.0;
const RADII: [f64; 2] = [MAJOR, MINOR];
/// The radii of a torus that meets itself on its axis.
const WIDE_TUBE: [f64; 2] = [3.0, 4.0];
const STEPS: u32 = 80;

/// The axis and the reference direction of a torus about (5, -3, 10).
type Axes = [Vector3; 2];

fn level() -> Axes {
    [Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)]
}

fn slanted() -> Axes {
    [Vector3::new(0.6, 0.0, 0.8), Vector3::new(0.0, 1.0, 0.0)]
}

fn center() -> Point3 {
    Point3::new(5.0, -3.0, 10.0)
}

fn torus(axes: Axes, minor: f64) -> TorusSurface {
    torus_of([MAJOR, minor], axes)
}

fn torus_of([major, minor]: [f64; 2], [axis, reference]: Axes) -> TorusSurface {
    TorusSurface::try_new(center(), axis, reference, major, minor).unwrap()
}

fn radial([axis, reference]: Axes, turn: f64) -> Vector3 {
    reference.scale(turn.cos()) + axis.cross(reference).scale(turn.sin())
}

fn point([major, minor]: [f64; 2], axes: Axes, turn: f64, tube: f64) -> Point3 {
    center()
        .translated(radial(axes, turn), major + minor * tube.cos())
        .translated(axes[0], minor * tube.sin())
}

/// The four arcs around the patch over `turn` and `tube`, counterclockwise
/// about the normal out of the tube, or against it.
fn sides(axes: Axes, turn: [f64; 2], tube: [f64; 2], is_reversed: bool) -> Vec<Side> {
    sides_of(RADII, axes, [turn, tube], is_reversed)
}

fn sides_of(
    radii: [f64; 2],
    axes: Axes,
    [turn, tube]: [[f64; 2]; 2],
    is_reversed: bool,
) -> Vec<Side> {
    let [major, minor] = radii;
    let about = |at: f64| {
        let middle = center().translated(axes[0], minor * at.sin());
        CircleCurve::try_new(middle, axes[0], axes[1], major + minor * at.cos()).unwrap()
    };
    let around = |at: f64| {
        let out = radial(axes, at);
        let middle = center().translated(out, major);
        CircleCurve::try_new(middle, out.cross(axes[0]), out, minor).unwrap()
    };
    let corner = |i: usize, k: usize| point(radii, axes, turn[i], tube[k]);
    let ends = [
        (about(tube[0]), turn, [corner(0, 0), corner(1, 0)]),
        (around(turn[1]), tube, [corner(1, 0), corner(1, 1)]),
        (about(tube[1]), turn, [corner(1, 1), corner(0, 1)]),
        (around(turn[0]), tube, [corner(0, 1), corner(0, 0)]),
    ];
    ends.into_iter()
        .map(|(circle, range, ends)| {
            Side::of(&circle, range, ends[usize::from(is_reversed)]).unwrap()
        })
        .collect()
}

fn spread([low, high]: [f64; 2]) -> impl Iterator<Item = f64> {
    (0..=STEPS).map(move |step| low + (high - low) * f64::from(step) / f64::from(STEPS))
}

fn bounds(points: impl IntoIterator<Item = Point3>) -> [[f64; 3]; 2] {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in points {
        for (index, value) in <[f64; 3]>::from(point).into_iter().enumerate() {
            low[index] = low[index].min(value);
            high[index] = high[index].max(value);
        }
    }
    [low, high]
}

fn assert_bounds(radii: [f64; 2], axes: Axes, turn: [f64; 2], tube: [f64; 2]) {
    let grid = |turns: Vec<f64>, tubes: Vec<f64>| {
        turns
            .into_iter()
            .flat_map(move |turn| {
                let at = tubes.clone().into_iter();
                at.map(move |tube| point(radii, axes, turn, tube))
            })
            .collect::<Vec<_>>()
    };
    let patch = bounds(grid(spread(turn).collect(), spread(tube).collect()));
    let mut points = grid(turn.to_vec(), spread(tube).collect());
    points.extend(grid(spread(turn).collect(), tube.to_vec()));
    let sides = sides_of(radii, axes, [turn, tube], false);
    points.extend(extremes(&torus_of(radii, axes), Sense::Forward, &sides).unwrap());
    let stated = bounds(points);
    for index in 0..3 {
        let low = patch[0][index] - stated[0][index];
        let high = stated[1][index] - patch[1][index];
        for beyond in [low, high] {
            assert!(
                (-TOLERANCE..=0.05).contains(&beyond),
                "{turn:?} {tube:?} coordinate {index}: {beyond}"
            );
        }
    }
}

#[test]
fn a_patch_lies_in_the_box_of_its_sides_and_its_extreme_points() {
    for axes in [level(), slanted()] {
        for turn in [[PI, 2.0 * PI], [0.3, 1.2], [-2.0, 2.5]] {
            for tube in [[PI, 1.5 * PI], [-0.7, 0.9], [0.5, 4.0], [-2.5, 2.5]] {
                assert_bounds(RADII, axes, turn, tube);
            }
        }
    }
}

#[test]
fn a_patch_off_the_axis_of_a_torus_that_meets_itself_has_its_own_box() {
    for axes in [level(), slanted()] {
        for turn in [[0.3, 1.2], [-2.0, 2.5]] {
            for tube in [[0.0, 0.5 * PI], [-0.7, 0.9], [0.5, 2.2]] {
                assert_bounds(WIDE_TUBE, axes, turn, tube);
            }
        }
    }
}

#[test]
fn a_patch_through_the_axis_of_a_torus_states_no_points() {
    let sides = sides_of(WIDE_TUBE, level(), [[0.3, 1.2], [0.9, 3.9]], false);
    assert!(extremes(&torus_of(WIDE_TUBE, level()), Sense::Forward, &sides).is_none());
}

/// The patch lies between the center circle of the torus and its inner side,
/// so its box does not reach the outer side.
#[test]
fn a_patch_on_the_inner_side_adds_no_point_of_the_outer_side() {
    let sides = sides(level(), [PI, 2.0 * PI], [PI, 1.5 * PI], false);
    let points = extremes(&torus(level(), MINOR), Sense::Forward, &sides).unwrap();
    assert!(!points.is_empty());
    let [low, high] = bounds(points);
    assert!(low[1] >= -3.0 - MAJOR - TOLERANCE, "{low:?}");
    assert!((low[2] - (10.0 - MINOR)).abs() <= TOLERANCE, "{low:?}");
    assert!(high[2] <= 10.0 + TOLERANCE, "{high:?}");
}

#[test]
fn a_loop_that_leaves_the_patch_out_states_no_points() {
    let (turn, tube) = ([0.3, 1.2], [PI, 1.5 * PI]);
    for (is_reversed, sense, is_patch) in [
        (false, Sense::Forward, true),
        (true, Sense::Reversed, true),
        (false, Sense::Reversed, false),
        (true, Sense::Forward, false),
    ] {
        let sides = sides(level(), turn, tube, is_reversed);
        for minor in [MINOR, -MINOR] {
            let points = extremes(&torus(level(), minor), sense, &sides);
            assert_eq!(points.is_some(), is_patch, "{is_reversed} {sense:?}");
        }
    }
}

#[test]
fn sides_that_do_not_close_a_patch_state_no_points() {
    let (turn, tube) = ([0.3, 1.2], [PI, 1.5 * PI]);
    let around = |turn, tube| sides(level(), turn, tube, false);
    let shown = |sides: &[Side]| extremes(&torus(level(), MINOR), Sense::Forward, sides).is_some();
    let whole = around(turn, tube);
    assert!(shown(&whole));
    assert!(!shown(&whole[..3]));
    for (index, foreign) in [
        (1, around([0.3, 1.1], tube)),
        (2, around(turn, [PI, 1.6 * PI])),
    ] {
        let mut mixed = around(turn, tube);
        mixed[index] = foreign.into_iter().nth(index).unwrap();
        assert!(!shown(&mixed), "{index}");
    }
    let wide = torus(level(), MINOR + 0.5);
    assert!(extremes(&wide, Sense::Forward, &whole).is_none());
}

#[test]
fn a_whole_circle_and_a_foreign_start_are_no_side() {
    let [axis, reference] = level();
    let circle = CircleCurve::try_new(center(), axis, reference, MAJOR).unwrap();
    let start = Point3::new(13.0, -3.0, 10.0);
    assert!(Side::of(&circle, [0.0, 2.0], start).is_some());
    assert!(Side::of(&circle, [0.0, 2.0 * PI], start).is_none());
    assert!(Side::of(&circle, [0.5, 2.0], start).is_none());
}
