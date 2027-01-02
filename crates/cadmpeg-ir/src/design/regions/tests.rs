// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use super::*;
use crate::design::ops::sketch::EntityDefinition;
use crate::geometry::pcurve::PcurveNurbs;
use crate::scalar::{Angle, PositiveLength};
use crate::scalar::{FinitePoint2, UnitVector2};

mod faces;

fn arrange(entities: &[SketchEntity<Planar>]) -> Arrangement {
    Arrangement::new(entities, &sketch()).expect("arrangement")
}

fn region_of(
    entities: &[SketchEntity<Planar>],
    outer: &[Stored],
    holes: &[Vec<Stored>],
) -> Projected<SketchRegion> {
    arrange(entities).region(outer, holes)
}

const EPS_TEST_PARAMETER: f64 = 1.0e-9;

fn fragments(pieces: &[Covered]) -> Vec<Option<Fragment>> {
    pieces.iter().map(|piece| piece.fragment).collect()
}

fn assert_cuts(actual: &[f64], expected: &[f64]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{actual:?} against {expected:?}"
    );
    for (found, wanted) in actual.iter().zip(expected) {
        assert!(
            (found - wanted).abs() <= EPS_TEST_PARAMETER,
            "{found} against {wanted}"
        );
    }
}

fn sketch() -> SketchId {
    SketchId::mint("inventor:design:sketch#synthetic").expect("sketch")
}

fn entity_id(key: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("inventor:design:entity#{key}")).expect("entity")
}

fn entity(key: &str, curve: PlanarCurve) -> SketchEntity<Planar> {
    SketchEntity {
        construction: Some(false),
        ..SketchEntity::new(entity_id(key), sketch(), EntityDefinition::Free(curve))
    }
}

fn point(at: (f64, f64)) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(at.0, at.1)).expect("point")
}

fn radius(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("radius")
}

fn line(key: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity<Planar> {
    let (start, end) = (point(start), point(end));
    entity(key, PlanarCurve::Line { start, end })
}

fn circle(key: &str, center: (f64, f64), size: f64) -> SketchEntity<Planar> {
    entity(
        key,
        PlanarCurve::Circle {
            center: point(center),
            radius: radius(size),
        },
    )
}

fn arc(key: &str, center: (f64, f64), size: f64, from: f64, to: f64) -> SketchEntity<Planar> {
    entity(
        key,
        PlanarCurve::Arc {
            center: point(center),
            radius: radius(size),
            start: Angle::new(from).expect("angle"),
            end: Angle::new(to).expect("angle"),
        },
    )
}

fn construction(mut value: SketchEntity<Planar>) -> SketchEntity<Planar> {
    value.construction = Some(true);
    value
}

struct Stored {
    entity: SketchEntityId,
    range: [f64; 2],
    reversed: bool,
}

impl<'a> From<&'a Stored> for TrimmedUse<'a> {
    fn from(usage: &'a Stored) -> Self {
        Self {
            entity: &usage.entity,
            interval: usage.range,
            reversed: usage.reversed,
        }
    }
}

const NO_HOLES: &[Vec<Stored>] = &[];

fn stored(key: &str, range: [f64; 2], reversed: bool) -> Stored {
    Stored {
        entity: entity_id(key),
        range,
        reversed,
    }
}

fn shape(ring: &[BoundaryUse]) -> Vec<(String, Option<(u32, u32)>)> {
    ring.iter()
        .map(|usage| {
            (
                usage
                    .entity
                    .as_str()
                    .rsplit('#')
                    .next()
                    .expect("key")
                    .to_owned(),
                usage.fragment.map(|piece| (piece.index, piece.count)),
            )
        })
        .collect()
}

fn expected(rows: &[(&str, Option<(u32, u32)>)]) -> Vec<(String, Option<(u32, u32)>)> {
    rows.iter()
        .map(|(key, piece)| ((*key).to_owned(), *piece))
        .collect()
}

fn square_and_cut() -> Vec<SketchEntity<Planar>> {
    vec![
        line("bottom", (0.0, 0.0), (10.0, 0.0)),
        line("right", (10.0, 0.0), (10.0, 10.0)),
        line("top", (10.0, 10.0), (0.0, 10.0)),
        line("left", (0.0, 10.0), (0.0, 0.0)),
        line("cut", (5.0, -5.0), (5.0, 15.0)),
    ]
}

#[test]
fn a_crossing_line_cuts_a_rectangle_into_two_regions_of_fragments() {
    let entities = square_and_cut();
    let arrangement = arrange(&entities);
    let left = arrangement
        .region(
            &[
                stored("bottom", [0.0, 0.5], false),
                stored("cut", [0.25, 0.75], false),
                stored("top", [0.5, 1.0], false),
                stored("left", [0.0, 1.0], false),
            ],
            NO_HOLES,
        )
        .expect("left half");
    assert_eq!(
        shape(&left.outer),
        expected(&[
            ("bottom", Some((0, 2))),
            ("cut", Some((1, 3))),
            ("top", Some((1, 2))),
            ("left", None),
        ])
    );
    let right = arrangement
        .region(
            &[
                stored("bottom", [0.5, 1.0], false),
                stored("right", [0.0, 1.0], false),
                stored("top", [0.0, 0.5], false),
                stored("cut", [0.25, 0.75], true),
            ],
            NO_HOLES,
        )
        .expect("right half");
    assert_eq!(
        shape(&right.outer),
        expected(&[
            ("bottom", Some((1, 2))),
            ("right", None),
            ("top", Some((0, 2))),
            ("cut", Some((1, 3))),
        ])
    );
}

#[test]
fn a_chord_cuts_a_circle_from_the_first_cut_at_or_after_angle_zero() {
    let entities = vec![
        circle("round", (0.0, 0.0), 10.0),
        line("chord", (-12.0, 6.0), (12.0, 6.0)),
    ];
    let arrangement = arrange(&entities);
    let low = (6.0_f64).atan2(8.0);
    let high = PI - low;
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[low, high]);
    let above = arrangement
        .region(
            &[
                stored("round", [low, high], false),
                stored("chord", [4.0 / 24.0, 20.0 / 24.0], false),
            ],
            NO_HOLES,
        )
        .expect("upper part");
    assert_eq!(
        shape(&above.outer),
        expected(&[("round", Some((0, 2))), ("chord", Some((1, 3)))])
    );
    let below = arrangement
        .region(
            &[
                stored("round", [high, low + TAU], false),
                stored("chord", [4.0 / 24.0, 20.0 / 24.0], true),
            ],
            NO_HOLES,
        )
        .expect("lower part");
    assert_eq!(
        shape(&below.outer),
        expected(&[("round", Some((1, 2))), ("chord", Some((1, 3)))])
    );
}

#[test]
fn an_arc_is_cut_in_its_stored_direction() {
    let entities = vec![
        arc("bend", (0.0, 0.0), 10.0, 0.0, PI / 2.0),
        line("slant", (0.0, 0.0), (10.0, 10.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[PI / 4.0]);
    let pieces = arrangement.cover(0, [0.0, PI / 4.0]).expect("first piece");
    assert_eq!(fragments(&pieces), vec![Some(Fragment::of(0, 2))]);
}

#[test]
fn the_end_of_another_curve_on_an_edge_is_a_cut() {
    let mut entities = square_and_cut();
    entities.truncate(4);
    entities.push(line("spur", (5.0, 0.0), (5.0, 4.0)));
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.5]);
    assert!(arrangement.cuts(1).expect("cuts").is_empty());
    assert!(arrangement.cuts(4).expect("cuts").is_empty());
}

#[test]
fn a_use_that_ends_between_cut_points_is_refused() {
    let unmatched = "a trimmed boundary use does not start and end at cut points";
    let entities = square_and_cut();
    let arrangement = arrange(&entities);
    assert_eq!(arrangement.cover(0, [0.0, 0.25]), Err(unmatched));
    assert_eq!(arrangement.cover(0, [0.25, 0.5]), Err(unmatched));
    let entities = vec![
        circle("round", (0.0, 0.0), 10.0),
        line("chord", (-12.0, 6.0), (12.0, 6.0)),
    ];
    let arrangement = arrange(&entities);
    assert_eq!(arrangement.cover(0, [0.0, 1.0]), Err(unmatched));
}

#[test]
fn a_construction_curve_cuts_nothing_and_cannot_be_used() {
    let mut entities = square_and_cut();
    entities[4] = construction(entities[4].clone());
    let arrangement = arrange(&entities);
    assert!(arrangement.cuts(0).expect("cuts").is_empty());
    let whole = arrangement
        .region(
            &[
                stored("bottom", [0.0, 1.0], false),
                stored("right", [0.0, 1.0], false),
                stored("top", [0.0, 1.0], false),
                stored("left", [0.0, 1.0], false),
            ],
            NO_HOLES,
        )
        .expect("square");
    assert_eq!(
        shape(&whole.outer),
        expected(&[
            ("bottom", None),
            ("right", None),
            ("top", None),
            ("left", None)
        ])
    );
    assert!(arrangement
        .ring(&[stored("cut", [0.0, 1.0], false)], false)
        .is_err());
}

type Traversal = (Option<bool>, Option<[(f64, f64); 2]>);

fn traversal(ring: &[BoundaryUse]) -> Vec<Traversal> {
    ring.iter()
        .map(|usage| {
            let ends = usage
                .fragment
                .and_then(|fragment| fragment.ends)
                .map(|ends| ends.map(|end| (end.get().u, end.get().v)));
            (usage.reversed, ends)
        })
        .collect()
}

#[track_caller]
fn assert_traversal(actual: &[Traversal], expected: &[Traversal]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.0, expected.0, "{actual:?}");
        match (actual.1, expected.1) {
            (None, None) => {}
            (Some(actual), Some(expected)) => {
                for (end, wanted) in actual.iter().zip(expected) {
                    assert!(
                        (end.0 - wanted.0).abs() <= EPS_TEST_PARAMETER
                            && (end.1 - wanted.1).abs() <= EPS_TEST_PARAMETER,
                        "{actual:?} is not {expected:?}"
                    );
                }
            }
            _ => panic!("{actual:?} is not {expected:?}"),
        }
    }
}

#[test]
fn a_ring_states_the_direction_of_each_use_and_the_ends_of_each_piece() {
    let entities = square_and_cut();
    let arrangement = arrange(&entities);
    let right = arrangement
        .region(
            &[
                stored("bottom", [0.5, 1.0], false),
                stored("right", [0.0, 1.0], false),
                stored("top", [0.0, 0.5], false),
                stored("cut", [0.25, 0.75], true),
            ],
            NO_HOLES,
        )
        .expect("right half");
    assert_traversal(
        &traversal(&right.outer),
        &[
            (Some(false), Some([(5.0, 0.0), (10.0, 0.0)])),
            (Some(false), None),
            (Some(false), Some([(10.0, 10.0), (5.0, 10.0)])),
            (Some(true), Some([(5.0, 0.0), (5.0, 10.0)])),
        ],
    );
    let left = arrangement
        .region(
            &[
                stored("bottom", [0.0, 0.5], false),
                stored("cut", [0.25, 0.75], false),
                stored("top", [0.5, 1.0], false),
                stored("left", [0.0, 1.0], false),
            ],
            NO_HOLES,
        )
        .expect("left half");
    assert_eq!(
        traversal(&left.outer)[1],
        (Some(false), traversal(&right.outer)[3].1)
    );
    let circle = arrange(&[circle("free", (0.0, 0.0), 10.0)])
        .ring(&[stored("free", [0.0, TAU], false)], false)
        .expect("circle");
    assert_eq!(traversal(&circle), vec![(None, None)]);
}

fn strip() -> Vec<SketchEntity<Planar>> {
    vec![
        line("base", (0.0, 0.0), (20.0, 0.0)),
        line("post_a", (5.0, 0.0), (5.0, 5.0)),
        line("post_b", (15.0, 0.0), (15.0, 5.0)),
        line("lid", (5.0, 5.0), (15.0, 5.0)),
        line("spur", (10.0, 0.0), (10.0, 3.0)),
    ]
}

fn clockwise_strip() -> Vec<Stored> {
    vec![
        stored("post_a", [0.0, 1.0], false),
        stored("lid", [0.0, 1.0], false),
        stored("post_b", [0.0, 1.0], true),
        stored("base", [0.25, 0.75], true),
    ]
}

#[test]
fn the_pieces_of_a_curve_join_at_its_cuts() {
    let mut entities = strip();
    entities.push(circle("disc", (30.0, 0.0), 2.0));
    let arrangement = arrange(&entities);
    let ends = |key: &str| {
        arrangement
            .piece_ends(&entity_id(key))
            .expect("pieces")
            .into_iter()
            .map(|ends| ends.map(|end| (end.u, end.v)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ends("base"),
        [(0.0, 5.0), (5.0, 10.0), (10.0, 15.0), (15.0, 20.0)]
            .map(|(start, end)| [(start, 0.0), (end, 0.0)])
    );
    let [[start, end]] = ends("disc")[..] else {
        panic!("one piece")
    };
    assert!((start.0 - end.0).hypot(start.1 - end.1) <= EPS_TEST_PARAMETER);
    assert!(arrangement.piece_ends(&entity_id("absent")).is_err());
}

#[test]
fn a_reversed_use_emits_its_pieces_in_descending_order() {
    let entities = strip();
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.25, 0.5, 0.75]);
    let ring = arrangement
        .ring(&clockwise_strip(), true)
        .expect("hole ring keeps its direction");
    assert_eq!(
        shape(&ring),
        expected(&[
            ("post_a", None),
            ("lid", None),
            ("post_b", None),
            ("base", Some((2, 4))),
            ("base", Some((1, 4))),
        ])
    );
}

#[test]
fn an_outer_ring_stored_clockwise_is_reversed_to_counterclockwise() {
    let entities = strip();
    let arrangement = arrange(&entities);
    let ring = arrangement
        .ring(&clockwise_strip(), false)
        .expect("outer ring");
    assert_eq!(
        shape(&ring),
        expected(&[
            ("base", Some((1, 4))),
            ("base", Some((2, 4))),
            ("post_b", None),
            ("lid", None),
            ("post_a", None),
        ])
    );
    let counterclockwise = [
        stored("base", [0.25, 0.75], false),
        stored("post_b", [0.0, 1.0], false),
        stored("lid", [0.0, 1.0], true),
        stored("post_a", [0.0, 1.0], true),
    ];
    let hole = arrangement
        .ring(&counterclockwise, true)
        .expect("hole ring");
    assert_eq!(
        shape(&hole),
        shape(&ring).into_iter().rev().collect::<Vec<_>>()
    );
}

#[test]
fn a_whole_closed_curve_carries_no_fragment() {
    let entities = vec![
        circle("free", (0.0, 0.0), 10.0),
        circle("touched", (50.0, 0.0), 10.0),
        line("spur", (40.0, 0.0), (45.0, 0.0)),
    ];
    let arrangement = arrange(&entities);
    assert!(arrangement.cuts(0).expect("cuts").is_empty());
    assert_cuts(arrangement.cuts(1).expect("cuts"), &[PI]);
    for key in ["free", "touched"] {
        let ring = arrangement
            .ring(&[stored(key, [0.0, TAU], false)], false)
            .expect("circle");
        assert_eq!(shape(&ring), expected(&[(key, None)]));
    }
    let ring = arrangement
        .ring(&[stored("free", [0.0, TAU], true)], false)
        .expect("circle");
    assert_eq!(shape(&ring), expected(&[("free", None)]));
    assert!(arrangement
        .ring(&[stored("touched", [0.0, 1.0], false)], false)
        .is_err());
}

#[test]
fn an_arc_whose_ends_differ_by_a_whole_turn_is_the_whole_circle() {
    for from in [0.0, 0.1, 0.7] {
        let mut entities = vec![
            arc("whole", (0.0, 0.0), 10.0, from, from + TAU),
            elliptical_arc("oval", (50.0, 0.0), (8.0, 5.0), 0.0, from, from + TAU),
        ];
        entities.push(line("cut", (0.0, -10.0), (0.0, 10.0)));
        let arrangement = arrange(&entities);
        assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.5 * PI, 1.5 * PI]);
        assert!(arrangement.cuts(1).expect("cuts").is_empty());
    }
}

#[test]
fn a_curve_of_unknown_extent_refuses_every_used_curve() {
    let mut entities = square_and_cut();
    entities.push(entity(
        "spline",
        PlanarCurve::InfiniteLine {
            through: point((100.0, 0.0)),
            direction: UnitVector2::new([0.0, 1.0]).expect("direction"),
        },
    ));
    let arrangement = arrange(&entities);
    assert!(arrangement.cuts(0).is_err());
    assert!(arrangement
        .ring(&[stored("spline", [0.0, 1.0], false)], false)
        .is_err());
    let last = entities.len() - 1;
    entities[last] = construction(entities[last].clone());
    let arrangement = arrange(&entities);
    assert_eq!(arrangement.cuts(0).expect("cuts").len(), 1);
}

fn ellipse(key: &str, center: (f64, f64), radii: (f64, f64), angle: f64) -> SketchEntity<Planar> {
    entity(
        key,
        PlanarCurve::Ellipse {
            center: point(center),
            major: UnitVector2::new([angle.cos(), angle.sin()]).expect("axis"),
            radii: [radius(radii.0), radius(radii.1)],
            range: None,
        },
    )
}

fn elliptical_arc(
    key: &str,
    center: (f64, f64),
    radii: (f64, f64),
    angle: f64,
    from: f64,
    to: f64,
) -> SketchEntity<Planar> {
    entity(
        key,
        PlanarCurve::Ellipse {
            center: point(center),
            major: UnitVector2::new([angle.cos(), angle.sin()]).expect("axis"),
            radii: [radius(radii.0), radius(radii.1)],
            range: Some([
                Angle::new(from).expect("angle"),
                Angle::new(to).expect("angle"),
            ]),
        },
    )
}

fn unread_segment(key: &str, start: (f64, f64), end: (f64, f64)) -> SketchEntity<Planar> {
    entity(
        key,
        PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                1,
                vec![0.0, 1.0, 2.0, 3.0],
                vec![point(start).get(), point(end).get()],
                None,
                true,
            )
            .expect("polyline"),
        ),
    )
}

#[test]
fn an_ellipse_box_follows_its_major_axis() {
    let value = ellipse("e", (1.0, 2.0), (4.0, 2.0), PI / 2.0);
    let Kind::Curve(_, [low, high]) = Curve::of(
        ArrangedEntity::from(&value).curve.as_deref(),
        Nearness::new(0.0),
    ) else {
        panic!("ellipse curve");
    };
    for (actual, wanted) in [(low.u, -1.0), (low.v, -2.0), (high.u, 3.0), (high.v, 6.0)] {
        assert!(
            (actual - wanted).abs() <= EPS_TEST_PARAMETER,
            "{actual} against {wanted}"
        );
    }
}

#[test]
fn an_unread_curve_cuts_only_the_curves_its_box_can_reach() {
    let region = |extra: SketchEntity<Planar>| {
        let mut entities = square_and_cut();
        entities.push(extra);
        region_of(
            &entities,
            &[
                stored("bottom", [0.0, 0.5], false),
                stored("cut", [0.25, 0.75], false),
                stored("top", [0.5, 1.0], false),
                stored("left", [0.0, 1.0], false),
            ],
            NO_HOLES,
        )
        .is_ok()
    };
    assert!(region(unread_segment("far", (95.0, 97.0), (105.0, 103.0))));
    assert!(!region(unread_segment("inside", (3.0, 4.0), (7.0, 6.0))));
    assert!(!region(unread_segment("near", (-6.0, 4.0), (-1.0e-6, 6.0))));
}

#[test]
fn a_line_ending_within_the_end_tolerance_does_not_cut_the_line_it_ends_on() {
    let near = 1.5e-5;
    let entities = vec![
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (10.0 - near, 0.0), (10.0 - near, 5.0)),
    ];
    let arrangement = arrange(&entities);
    assert!(arrangement.cuts(0).expect("cuts").is_empty());
    let whole = arrangement.cover(0, [0.0, 1.0]).expect("whole line");
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].fragment, None);
    assert!(arrangement.cover(0, [1.0 - near / 10.0, 1.0]).is_err());
}

#[test]
fn a_stored_end_matches_the_nearest_bound() {
    let entities = vec![
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (10.0 - 3.0e-5, 0.0), (10.0 - 3.0e-5, 5.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[1.0 - 3.0e-6]);
    let whole = arrangement
        .cover(0, [0.0, 1.0 - 1.2e-6])
        .expect("whole line");
    assert_eq!(fragments(&whole), vec![None]);
    let pieces = arrangement
        .cover(0, [0.0, 1.0 - 2.5e-6])
        .expect("first piece");
    assert_eq!(fragments(&pieces), vec![Some(Fragment::of(0, 2))]);
}

#[test]
fn a_tangent_contact_is_a_cut_of_both_curves() {
    let entities = vec![
        circle("round", (0.0, 0.0), 10.0),
        line("tangent", (-5.0, 10.0), (5.0, 10.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[PI / 2.0]);
    assert_cuts(arrangement.cuts(1).expect("cuts"), &[0.5]);
}

#[test]
fn circles_whose_centers_differ_by_rounding_do_not_cut_each_other() {
    let entities = vec![
        circle("round", (0.0, 0.0), 10.0),
        circle("again", (3.0e-16, 4.0e-16), 10.0),
        line("across", (0.0, -15.0), (0.0, 15.0)),
    ];
    let arrangement = arrange(&entities);
    for circle in 0..2 {
        assert_cuts(
            arrangement.cuts(circle).expect("cuts"),
            &[PI / 2.0, 3.0 * PI / 2.0],
        );
    }
}

#[test]
fn collinear_overlapping_lines_cut_each_other_at_the_ends_of_the_overlap() {
    let entities = vec![
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (5.0, 0.0), (15.0, 0.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.5]);
    assert_cuts(arrangement.cuts(1).expect("cuts"), &[0.5]);
}

/// A line that lies on another one within the cut tolerance, at a small angle to it, has no
/// crossing with it: the two meet along their length, and only the end of the overlap cuts.
#[test]
fn lines_that_run_along_each_other_at_a_small_angle_cut_only_at_their_ends() {
    const OFF: f64 = 1.0e-9;
    let entities = vec![
        line("long", (-30.0, 0.0), (220.0, 0.0)),
        line("short", (0.0, OFF), (220.0, -OFF)),
        line("left", (-30.0, 0.0), (-30.0, 100.0)),
        line("inner", (0.0, OFF), (0.0, 100.0)),
        line("right", (220.0, 0.0), (220.0, 100.0)),
        line("top", (220.0, 100.0), (-30.0, 100.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[30.0 / 250.0]);
    assert_cuts(arrangement.cuts(1).expect("cuts"), &[]);
    let faces = arrangement.faces().expect("faces");
    assert_eq!(faces.faces().len(), 2);
}

#[test]
fn a_line_and_an_arc_cut_a_sector_into_fragments() {
    let entities = vec![
        line("axis", (0.0, 0.0), (10.0, 0.0)),
        arc("bend", (0.0, 0.0), 10.0, 0.0, PI / 2.0),
        line("slant", (0.0, 0.0), (10.0, 10.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(2).expect("cuts"), &[FRAC_1_SQRT_2]);
    let sector = arrangement
        .region(
            &[
                stored("axis", [0.0, 1.0], false),
                stored("bend", [0.0, PI / 4.0], false),
                stored("slant", [0.0, FRAC_1_SQRT_2], true),
            ],
            NO_HOLES,
        )
        .expect("sector");
    assert_eq!(
        shape(&sector.outer),
        expected(&[
            ("axis", None),
            ("bend", Some((0, 2))),
            ("slant", Some((0, 2))),
        ])
    );
}

#[test]
fn a_line_cuts_an_arc_that_crosses_the_zero_angle() {
    let half = 0.9_f64.acos();
    let entities = vec![
        arc("bend", (0.0, 0.0), 10.0, 5.0, 1.0),
        line("cut", (9.0, -20.0), (9.0, 20.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(
        arrangement.cuts(0).expect("cuts"),
        &[TAU - half, TAU + half],
    );
}

#[test]
fn two_arcs_cut_a_lens_from_each_other() {
    let entities = vec![
        arc("right", (0.0, 0.0), 10.0, -PI / 2.0, PI / 2.0),
        arc("left", (10.0, 0.0), 10.0, PI / 2.0, 3.0 * PI / 2.0),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[-PI / 3.0, PI / 3.0]);
    assert_cuts(
        arrangement.cuts(1).expect("cuts"),
        &[2.0 * PI / 3.0, 4.0 * PI / 3.0],
    );
    let lens = arrangement
        .region(
            &[
                stored("left", [2.0 * PI / 3.0, 4.0 * PI / 3.0], false),
                stored("right", [-PI / 3.0, PI / 3.0], false),
            ],
            NO_HOLES,
        )
        .expect("lens");
    assert_eq!(
        shape(&lens.outer),
        expected(&[("left", Some((1, 3))), ("right", Some((1, 3)))])
    );
}

#[test]
fn two_circles_cut_a_lens_from_each_other() {
    let entities = vec![
        circle("first", (0.0, 0.0), 10.0),
        circle("second", (10.0, 0.0), 10.0),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(
        arrangement.cuts(0).expect("cuts"),
        &[PI / 3.0, 5.0 * PI / 3.0],
    );
    assert_cuts(
        arrangement.cuts(1).expect("cuts"),
        &[2.0 * PI / 3.0, 4.0 * PI / 3.0],
    );
    let lens = arrangement
        .region(
            &[
                stored("second", [2.0 * PI / 3.0, 4.0 * PI / 3.0], false),
                stored("first", [5.0 * PI / 3.0, PI / 3.0 + TAU], false),
            ],
            NO_HOLES,
        )
        .expect("lens");
    assert_eq!(
        shape(&lens.outer),
        expected(&[("second", Some((0, 2))), ("first", Some((1, 2)))])
    );
}

#[test]
fn an_arc_across_angle_zero_is_cut_in_its_stored_direction() {
    let entities = vec![
        line("spoke", (0.0, 0.0), polar_pair(10.0, 5.0 * PI / 3.0)),
        arc("bend", (0.0, 0.0), 10.0, 5.0 * PI / 3.0, 7.0 * PI / 3.0),
        line("axis", (0.0, 0.0), (20.0, 0.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(1).expect("cuts"), &[TAU]);
    assert_cuts(arrangement.cuts(2).expect("cuts"), &[0.5]);
    let upper = arrangement
        .cover(1, [TAU, 7.0 * PI / 3.0])
        .expect("second piece");
    assert_eq!(fragments(&upper), vec![Some(Fragment::of(1, 2))]);
    let wedge = arrangement
        .region(
            &[
                stored("spoke", [0.0, 1.0], false),
                stored("bend", [5.0 * PI / 3.0, TAU], false),
                stored("axis", [0.0, 0.5], true),
            ],
            NO_HOLES,
        )
        .expect("wedge");
    assert_eq!(
        shape(&wedge.outer),
        expected(&[
            ("spoke", None),
            ("bend", Some((0, 2))),
            ("axis", Some((0, 2))),
        ])
    );
}

fn polar_pair(radius: f64, angle: f64) -> (f64, f64) {
    (radius * angle.cos(), radius * angle.sin())
}

#[test]
fn a_cut_at_angle_zero_is_one_cut_whether_it_is_just_above_or_just_below() {
    let below = |key: &str, back: f64| {
        line(
            key,
            polar_pair(10.0, -back),
            (polar_pair(10.0, -back).0 + 5.0, -5.0),
        )
    };
    let entities = vec![
        circle("round", (0.0, 0.0), 10.0),
        line("axis", (-20.0, 0.0), (20.0, 0.0)),
        below("near", 1.0e-8),
        below("nearer", 1.5e-6),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.0, PI]);
    let upper = arrangement.cover(0, [0.0, PI]).expect("upper half");
    assert_eq!(fragments(&upper), vec![Some(Fragment::of(0, 2))]);
    let lower = arrangement.cover(0, [PI, TAU]).expect("lower half");
    assert_eq!(fragments(&lower), vec![Some(Fragment::of(1, 2))]);
}

#[test]
fn a_hole_ring_carries_fragments() {
    let mut entities = strip();
    entities.extend([
        line("o_bottom", (-5.0, -5.0), (25.0, -5.0)),
        line("o_right", (25.0, -5.0), (25.0, 15.0)),
        line("o_top", (25.0, 15.0), (-5.0, 15.0)),
        line("o_left", (-5.0, 15.0), (-5.0, -5.0)),
    ]);
    let region = region_of(
        &entities,
        &[
            stored("o_bottom", [0.0, 1.0], false),
            stored("o_right", [0.0, 1.0], false),
            stored("o_top", [0.0, 1.0], false),
            stored("o_left", [0.0, 1.0], false),
        ],
        &[clockwise_strip()],
    )
    .expect("region");
    assert_eq!(region.outer.len(), 4);
    let [hole] = region.holes.as_slice() else {
        panic!("one hole");
    };
    assert_eq!(
        shape(hole),
        expected(&[
            ("post_a", None),
            ("lid", None),
            ("post_b", None),
            ("base", Some((2, 4))),
            ("base", Some((1, 4))),
        ])
    );
}

#[test]
fn a_ring_that_does_not_close_is_refused() {
    let entities = square_and_cut();
    let arrangement = arrange(&entities);
    let result = arrangement.ring(
        &[
            stored("bottom", [0.0, 0.5], false),
            stored("cut", [0.25, 0.75], false),
            stored("top", [0.5, 1.0], false),
        ],
        false,
    );
    assert_eq!(result.err(), Some("a trimmed boundary ring does not close"));
}

#[test]
fn a_sketch_past_the_curve_cap_is_refused() {
    let lines = |count: usize| -> Vec<SketchEntity<Planar>> {
        (0..count)
            .map(|at| {
                let from = f64::from(u32::try_from(at).expect("count")) * 3.0;
                line(&format!("l{at}"), (from, 0.0), (from + 1.0, 0.0))
            })
            .collect()
    };
    assert!(Arrangement::new(&lines(MAX_SKETCH_CURVES), &sketch()).is_ok());
    assert!(Arrangement::new(&lines(MAX_SKETCH_CURVES + 1), &sketch()).is_err());
}

#[test]
fn circular_boundary_can_have_more_than_two_uses_and_cross_the_list_start() {
    let arrangement = arrange(&[circle("circle", (0.0, 0.0), 1.0)]);
    for reversed in [false, true] {
        let mut ring = vec![
            stored("circle", [0.0, FRAC_PI_2], reversed),
            stored("circle", [FRAC_PI_2, PI], reversed),
            stored("circle", [PI, TAU], reversed),
        ];
        if reversed {
            ring.reverse();
        }
        ring.rotate_left(1);
        assert_eq!(
            arrangement.ring(&ring, false).map(|ring| shape(&ring)),
            Ok(expected(&[("circle", None)]))
        );
    }
}

#[test]
fn gaps_overlaps_repeated_turns_and_wrong_traversal_are_no_whole_circle() {
    let arrangement = arrange(&[circle("circle", (0.0, 0.0), 1.0)]);
    let along = |range: [f64; 2]| stored("circle", range, false);
    for ring in [
        vec![along([0.0, PI]), along([PI + 0.1, TAU])],
        vec![along([0.0, PI + 0.1]), along([PI, TAU])],
        vec![along([0.0, TAU]), along([0.0, TAU])],
        vec![along([0.0, PI]), stored("circle", [PI, TAU], true)],
        vec![
            along([0.0, FRAC_PI_2]),
            along([PI, TAU]),
            along([FRAC_PI_2, PI]),
        ],
    ] {
        assert_eq!(
            arrangement.ring(&ring, false),
            Err("a trimmed boundary use does not start and end at cut points")
        );
    }
}

#[test]
fn whole_ellipses_keep_outer_and_hole_uses_across_seams() {
    let entities = [
        ellipse("outer", (10.0, 10.0), (9.0, 6.0), FRAC_PI_2),
        ellipse("inner", (10.0, 10.0), (3.0, 2.0), FRAC_PI_2),
    ];
    let arrangement = arrange(&entities);
    let region = arrangement
        .region(
            &[stored("outer", [0.0, TAU], false)],
            &[vec![stored("inner", [0.0, TAU], true)]],
        )
        .expect("concentric ellipse region");
    assert_eq!(shape(&region.outer), expected(&[("outer", None)]));
    assert_eq!(shape(&region.holes[0]), expected(&[("inner", None)]));
    let split = arrangement
        .ring(
            &[
                stored("outer", [0.4, 0.4 + PI], false),
                stored("outer", [0.4 + PI, 0.4 + TAU], false),
            ],
            false,
        )
        .expect("seam-split whole ellipse");
    assert_eq!(shape(&split), expected(&[("outer", None)]));
}

#[test]
fn elliptical_arc_and_closing_chord_keep_interval_and_orient_ccw() {
    for (from, to, shift) in [(0.0, 4.0, 0.0), (5.0, 1.0, 0.0), (5.0, 1.0, -TAU)] {
        let a = 6.0;
        let b = 2.0;
        let angle = 0.4;
        let center = (3.0, -2.0);
        let arc_entity = elliptical_arc("arc", center, (a, b), angle, from, to);
        let Kind::Curve(curve, _) = Curve::of(
            ArrangedEntity::from(&arc_entity).curve.as_deref(),
            Nearness::new(0.0),
        ) else {
            panic!("elliptical arc");
        };
        let [start, end] = curve.ends().expect("open ends");
        let entities = [
            arc_entity,
            line("chord", (end.u, end.v), (start.u, start.v)),
        ];
        let arrangement = arrange(&entities);
        let [d0, d1] = curve.domain();
        let region = arrangement
            .region(
                &[
                    stored("arc", [d0 + shift, d1 + shift], true),
                    stored("chord", [0.0, 1.0], true),
                ],
                NO_HOLES,
            )
            .expect("elliptical arc with chord");
        assert_eq!(
            shape(&region.outer),
            expected(&[("chord", None), ("arc", None)])
        );
        assert_eq!(
            region.outer.iter().map(|u| u.reversed).collect::<Vec<_>>(),
            vec![Some(false), Some(false)]
        );
    }
}

#[test]
fn lines_cut_an_ellipse_across_the_parameter_seam_and_split_extending_chords() {
    let entities = [
        ellipse("oval", (0.0, 0.0), (10.0, 5.0), 0.0),
        line("upper", (-15.0, 3.0), (15.0, 3.0)),
        line("lower", (-8.0, -3.0), (8.0, -3.0)),
    ];
    let arrangement = arrange(&entities);
    let t1 = 0.8_f64.acos();
    let t2 = PI - t1;
    let t3 = PI + t1;
    let t4 = TAU - t1;
    assert_cuts(arrangement.cuts(0).expect("oval cuts"), &[t1, t2, t3, t4]);
    assert_cuts(
        arrangement.cuts(1).expect("upper cuts"),
        &[7.0 / 30.0, 23.0 / 30.0],
    );
    assert!(arrangement.cuts(2).expect("lower cuts").is_empty());

    let middle = arrangement
        .region(
            &[
                stored("oval", [t2, t3], false),
                stored("lower", [0.0, 1.0], false),
                stored("oval", [t4, t1 + TAU], false),
                stored("upper", [7.0 / 30.0, 23.0 / 30.0], true),
            ],
            NO_HOLES,
        )
        .expect("middle band");
    assert_eq!(
        shape(&middle.outer),
        expected(&[
            ("oval", Some((1, 4))),
            ("lower", None),
            ("oval", Some((3, 4))),
            ("upper", Some((1, 3))),
        ])
    );
    assert_traversal(
        &traversal(&middle.outer),
        &[
            (Some(false), Some([(-8.0, 3.0), (-8.0, -3.0)])),
            (Some(false), None),
            (Some(false), Some([(8.0, -3.0), (8.0, 3.0)])),
            (Some(true), Some([(-8.0, 3.0), (8.0, 3.0)])),
        ],
    );
}

#[test]
fn a_tangent_line_cuts_a_rotated_ellipse_and_an_outside_line_does_not() {
    let angle = PI / 4.0;
    let oval = ellipse("oval", (2.0, 1.0), (8.0, 4.0), angle);
    let Kind::Curve(curve, _) = Curve::of(
        ArrangedEntity::from(&oval).curve.as_deref(),
        Nearness::new(0.0),
    ) else {
        panic!("ellipse");
    };
    let touch = curve.point_at(0.0);
    let tx = -angle.sin();
    let ty = angle.cos();
    let entities = [
        oval,
        line(
            "tangent",
            (touch.u - 5.0 * tx, touch.v - 5.0 * ty),
            (touch.u + 5.0 * tx, touch.v + 5.0 * ty),
        ),
        line("outside", (20.0, -10.0), (20.0, 10.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("oval cuts"), &[0.0]);
    assert_cuts(arrangement.cuts(1).expect("tangent cuts"), &[0.5]);
    assert!(arrangement.cuts(2).expect("outside cuts").is_empty());
}

#[test]
fn an_elliptical_arc_and_a_line_cut_each_other() {
    let entities = [
        elliptical_arc("arc", (0.0, 0.0), (10.0, 5.0), 0.0, 0.0, PI),
        line("bisector", (0.0, -2.0), (0.0, 8.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("arc cuts"), &[FRAC_PI_2]);
    assert_cuts(arrangement.cuts(1).expect("line cuts"), &[0.7]);

    let ellipse_nurbs = [
        ellipse("e", (0.0, 0.0), (10.0, 5.0), 0.0),
        unread_segment("nurbs", (0.0, 0.0), (2.0, 2.0)),
    ];
    let arr_en = arrange(&ellipse_nurbs);
    assert_eq!(arr_en.cuts(0).unwrap_err(), UNREAD_CURVE);
}

const EPS_TEST_FOUND: f64 = 1.0e-6;

#[track_caller]
fn assert_found(actual: Projected<&[f64]>, expected: &[f64]) {
    let actual = actual.expect("cuts");
    assert_eq!(
        actual.len(),
        expected.len(),
        "{actual:?} is not {expected:?}"
    );
    for (found, wanted) in actual.iter().zip(expected) {
        assert!(
            (found - wanted).abs() <= EPS_TEST_FOUND,
            "{actual:?} is not {expected:?}"
        );
    }
}

#[test]
fn an_ellipse_and_a_circle_cut_each_other() {
    let arrangement = arrange(&[
        ellipse("e", (0.0, 0.0), (10.0, 5.0), 0.0),
        circle("c", (6.0, 0.0), 6.0),
    ]);
    let u = (48.0 - 1104.0_f64.sqrt()) / 6.0;
    let v = (u * (12.0 - u)).sqrt();
    let on_ellipse = (u / 10.0).acos();
    let on_circle = v.atan2(u - 6.0);
    assert_found(arrangement.cuts(0), &[on_ellipse, TAU - on_ellipse]);
    assert_found(arrangement.cuts(1), &[on_circle, TAU - on_circle]);
    let lens = arrangement
        .region(
            &[
                stored("e", [TAU - on_ellipse, TAU + on_ellipse], false),
                stored("c", [on_circle, TAU - on_circle], false),
            ],
            NO_HOLES,
        )
        .expect("lens");
    assert_eq!(
        shape(&lens.outer),
        expected(&[("e", Some((1, 2))), ("c", Some((0, 2)))])
    );
}

#[test]
fn two_ellipses_cut_each_other() {
    let arrangement = arrange(&[
        ellipse("e1", (-2.0, 0.0), (6.0, 4.0), 0.0),
        ellipse("e2", (2.0, 0.0), (6.0, 4.0), 0.0),
    ]);
    let near = (1.0_f64 / 3.0).acos();
    assert_found(arrangement.cuts(0), &[near, TAU - near]);
    assert_found(arrangement.cuts(1), &[PI - near, PI + near]);
}

fn parabola(key: &str) -> SketchEntity<Planar> {
    entity(
        key,
        PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                [(-10.0, 10.0), (0.0, -10.0), (10.0, 10.0)]
                    .map(|at| point(at).get())
                    .to_vec(),
                None,
                false,
            )
            .expect("parabola"),
        ),
    )
}

#[test]
fn a_spline_and_a_line_cut_a_region_from_each_other() {
    let arrangement = arrange(&[parabola("bend"), line("lid", (-10.0, 2.5), (10.0, 2.5))]);
    assert_found(arrangement.cuts(0), &[0.25, 0.75]);
    assert_found(arrangement.cuts(1), &[0.25, 0.75]);
    let segment = arrangement
        .region(
            &[
                stored("lid", [0.25, 0.75], false),
                stored("bend", [0.25, 0.75], true),
            ],
            NO_HOLES,
        )
        .expect("parabolic segment");
    assert_eq!(
        shape(&segment.outer),
        expected(&[("bend", Some((1, 3))), ("lid", Some((1, 3)))])
    );
    assert_eq!(
        segment
            .outer
            .iter()
            .map(|usage| usage.reversed)
            .collect::<Vec<_>>(),
        vec![Some(false), Some(true)]
    );
    assert!(arrangement.cover(0, [0.25, 0.7]).is_err());
}

#[test]
fn a_spline_and_a_circle_cut_each_other() {
    let arrangement = arrange(&[parabola("bend"), circle("round", (0.0, 0.0), 5.0)]);
    let u = (50.0 * (2.0_f64.sqrt() - 1.0)).sqrt();
    assert_found(arrangement.cuts(0), &[0.5 - u / 20.0, 0.5 + u / 20.0]);
    let angle = (u * u / 10.0).atan2(u);
    assert_found(arrangement.cuts(1), &[angle, PI - angle]);
}

#[test]
fn a_coarser_tolerance_joins_what_the_default_keeps_apart() {
    let drawn = [
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (5.0, 6.0e-5), (5.0, 5.0)),
    ];
    assert_cuts(arrange(&drawn).cuts(0).expect("cuts"), &[]);
    let coarse = Arrangement::within(&drawn, &sketch(), 1.0e-4).expect("arrangement");
    assert_cuts(coarse.cuts(0).expect("cuts"), &[0.5]);
    let near = [
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (5.0, 6.0e-6), (5.0, 5.0)),
    ];
    let fine = Arrangement::within(&near, &sketch(), 1.0e-9).expect("arrangement");
    assert_cuts(fine.cuts(0).expect("cuts"), &[0.5]);
}

#[test]
fn a_ring_through_one_point_twice_names_both_whole_circles() {
    let arrangement = arrange(&[
        circle("large", (0.0, 0.0), 10.0),
        circle("small", (5.0, 0.0), 5.0),
    ]);
    let crescent = [
        stored("large", [PI, TAU], false),
        stored("small", [0.0, TAU], true),
        stored("large", [0.0, PI], false),
    ];
    let region = arrangement.region(&crescent, NO_HOLES).expect("crescent");
    assert_eq!(
        shape(&region.outer),
        expected(&[("large", None), ("small", None)])
    );
    assert_eq!(
        region
            .outer
            .iter()
            .map(|usage| usage.reversed)
            .collect::<Vec<_>>(),
        vec![Some(false), Some(true)]
    );
}

#[test]
fn uses_that_run_on_along_a_line_are_one() {
    let mut entities = square_and_cut();
    entities.truncate(4);
    let arrangement = arrange(&entities);
    let ring = |bottom: [[f64; 2]; 2]| {
        let [first, second] = bottom.map(|range| stored("bottom", range, false));
        let uses = [
            second,
            stored("right", [0.0, 1.0], false),
            stored("top", [0.0, 1.0], false),
            stored("left", [0.0, 1.0], false),
            first,
        ];
        arrangement.ring(&uses, false).map(|ring| shape(&ring))
    };
    assert_eq!(
        ring([[0.0, 0.3], [0.3, 1.0]]),
        Ok(expected(&[
            ("bottom", None),
            ("right", None),
            ("top", None),
            ("left", None),
        ]))
    );
    assert!(ring([[0.0, 0.3], [0.4, 1.0]]).is_err());
    assert!(ring([[0.0, 0.4], [0.3, 1.0]]).is_err());
}

fn bow_and_base() -> (Vec<SketchEntity<Planar>>, [f64; 2], f64) {
    let (size, depth) = (50.0, 5.0e-6);
    let center = (0.0, size - depth);
    let half = 0.2_f64.asin();
    let span = [-FRAC_PI_2 - half, -FRAC_PI_2 + half];
    let height = center.1 + size * span[0].sin();
    let entities = vec![
        line("base", (-10.0, 0.0), (10.0, 0.0)),
        arc("bow", center, size, span[0], span[1]),
        line("left", (-10.0, height), (-10.0, 0.0)),
        line("right", (10.0, 0.0), (10.0, height)),
    ];
    (entities, span, (2.0 * size * depth).sqrt())
}

#[test]
fn curves_within_the_tolerance_between_two_crossings_make_one_cut() {
    let (entities, [low, high], reach) = bow_and_base();
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("base cuts"), &[0.5]);
    assert_cuts(arrangement.cuts(1).expect("bow cuts"), &[-FRAC_PI_2]);
    let (along, about) = (reach / 20.0, reach / 50.0);
    let west = [
        stored("base", [0.0, 0.5 - along], false),
        stored("bow", [low, -FRAC_PI_2 - about], true),
        stored("left", [0.0, 1.0], false),
    ];
    let east = [
        stored("base", [0.5 + along, 1.0], false),
        stored("right", [0.0, 1.0], false),
        stored("bow", [-FRAC_PI_2 + about, high], true),
    ];
    let shape_of = |ring: &[Stored]| arrangement.ring(ring, false).map(|ring| shape(&ring));
    assert_eq!(
        shape_of(&west),
        Ok(expected(&[
            ("base", Some((0, 2))),
            ("bow", Some((0, 2))),
            ("left", None),
        ]))
    );
    assert_eq!(
        shape_of(&east),
        Ok(expected(&[
            ("base", Some((1, 2))),
            ("right", None),
            ("bow", Some((1, 2))),
        ]))
    );
    let beyond = [
        stored("base", [0.0, 0.5 - 1.1 * along], false),
        stored("bow", [low, -FRAC_PI_2 - about], true),
        stored("left", [0.0, 1.0], false),
    ];
    assert!(shape_of(&beyond).is_err());
    let between = [
        stored("base", [0.5 - along, 0.5 + along], true),
        stored("bow", [-FRAC_PI_2 - about, -FRAC_PI_2 + about], false),
    ];
    assert!(shape_of(&between).is_err());
}

#[test]
fn a_closed_curve_between_the_crossings_of_one_cut_is_whole() {
    let round = |half: f64| [FRAC_PI_2 + half, FRAC_PI_2 + TAU - half];
    let chord = |half: f64| [0.5 - half / 20.0, 0.5 + half / 20.0];
    let circle_half = (2.0 * 5.0 * 4.0e-9_f64).sqrt();
    let oval_half = (2.0 * 1.0e-8 / 4.0_f64).sqrt();
    let lens_half = (20.0 * 3.0e-9_f64).sqrt();
    let cases = [
        (
            circle("closed", (0.0, 0.0), 5.0),
            line("other", (-10.0, 5.0 - 4.0e-9), (10.0, 5.0 - 4.0e-9)),
            round(circle_half / 5.0),
            stored("other", chord(circle_half), true),
        ),
        (
            ellipse("closed", (0.0, 0.0), (8.0, 4.0), 0.0),
            line("other", (-10.0, 4.0 - 1.0e-8), (10.0, 4.0 - 1.0e-8)),
            round(oval_half),
            stored("other", chord(8.0 * oval_half), true),
        ),
        (
            circle("closed", (5.0 + 3.0e-9, 0.0), 5.0),
            circle("other", (0.0, 0.0), 10.0),
            [lens_half / 5.0, TAU - lens_half / 5.0],
            stored("other", [-lens_half / 10.0, lens_half / 10.0], false),
        ),
    ];
    for (closed, other, interval, sliver) in cases {
        let arrangement = arrange(&[closed, other]);
        assert_eq!(arrangement.cuts(0).expect("cuts").len(), 1);
        let ring = [stored("closed", interval, false), sliver];
        assert_eq!(
            arrangement.ring(&ring, false),
            Ok(vec![BoundaryUse::whole(entity_id("closed"))])
        );
    }
}

#[test]
fn a_crossing_beside_the_end_of_a_curve_is_that_end() {
    let reach = 3.0e-5;
    let depth = reach * reach / 40.0;
    let arrangement = arrange(&[
        arc("arc", (0.0, 0.0), 20.0, 0.0, 1.0),
        line("line", (20.0 - depth, -5.0), (20.0 - depth, 5.0)),
    ]);
    assert!(arrangement.cuts(0).expect("cuts").is_empty());
    let whole = arrangement
        .cover(0, [reach / 20.0, 1.0])
        .expect("whole arc");
    assert_eq!(fragments(&whole), vec![None]);
}

/// A line that starts at the top of the circle and rises less than the cut
/// tolerance over its length has the foot of the circle center beside its end.
#[test]
fn a_line_that_leaves_a_circle_at_its_end_cuts_the_circle_at_that_end() {
    for side in [-6.0, 6.0] {
        let arrangement = arrange(&[
            line("top", (0.0, 2.0), (side, 2.000_008)),
            line("bottom", (side, -2.0), (0.0, -2.0)),
            circle("round", (0.0, 0.0), 2.0),
        ]);
        assert_cuts(
            arrangement.cuts(2).expect("cuts"),
            &[FRAC_PI_2, 3.0 * FRAC_PI_2],
        );
    }
}

#[test]
fn a_line_that_leaves_a_circle_at_angle_zero_cuts_it_at_the_line_end() {
    for rise in [-6.0, 6.0] {
        let arrangement = arrange(&[
            line("right", (2.0, 0.0), (2.000_008, rise)),
            line("across", (-3.0, 0.0), (-2.0, 0.0)),
            circle("round", (0.0, 0.0), 2.0),
        ]);
        assert_cuts(arrangement.cuts(2).expect("cuts"), &[0.0, PI]);
    }
}

#[test]
fn a_line_that_passes_a_circle_cuts_it_where_they_touch() {
    let arrangement = arrange(&[
        line("top", (1.0, 2.0), (-6.0, 2.0)),
        line("bottom", (-6.0, -2.0), (0.0, -2.0)),
        circle("round", (0.0, 0.0), 2.0),
    ]);
    assert_cuts(
        arrangement.cuts(2).expect("cuts"),
        &[FRAC_PI_2, 3.0 * FRAC_PI_2],
    );
}

#[test]
fn a_line_no_longer_than_the_tolerance_cuts_only_a_curve_it_lies_on() {
    let half_disc = [
        stored("bow", [0.0, PI], false),
        stored("chord", [0.0, 1.0], false),
    ];
    let with = |at: (f64, f64), length: f64| {
        let entities = [
            arc("bow", (0.0, 0.0), 1.0, 0.0, PI),
            line("chord", (-1.0, 0.0), (1.0, 0.0)),
            line("short", at, (at.0 + length, at.1)),
        ];
        region_of(&entities, &half_disc, NO_HOLES).map(|region| shape(&region.outer))
    };
    for length in [0.0, 1.0e-6] {
        assert_eq!(
            with((0.8, 0.8), length),
            Ok(expected(&[("bow", None), ("chord", None)]))
        );
    }
    let entities = [
        line("chord", (-1.0, 0.0), (1.0, 0.0)),
        line("short", (0.5, 0.0), (0.5, 1.0e-6)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.75]);
    assert!(arrangement
        .ring(&[stored("short", [0.0, 1.0], false)], false)
        .is_err());
}

#[test]
fn stored_ends_that_do_not_meet_are_refused_where_curves_run_together() {
    let arrangement = arrange(&[
        circle("round", (0.0, 0.0), 10.0),
        circle("beside", (1.5e-5, 0.0), 10.0 + 1.0e-5),
        line("chord", (-8.0, 6.0), (-8.0, -6.0)),
    ]);
    let ring = |half: f64| {
        arrangement
            .ring(
                &[
                    stored("round", [-half, half], false),
                    stored("chord", [0.0, 1.0], false),
                ],
                false,
            )
            .map(|ring| ring.len())
    };
    let half = 6.0_f64.atan2(-8.0);
    assert!(ring(half).is_ok());
    assert_eq!(
        ring(half - 0.17),
        Err("a trimmed boundary ring does not close")
    );
}

#[test]
fn pieces_that_leave_a_joint_with_one_heading_are_not_ordered() {
    // The arc leaves (0, 0) upwards, as the line does, and its turn over the
    // probed length, half the stub, is below the resolution of its centre.
    const RADIUS: f64 = 1.0e18;
    const SWEEP: f64 = 1.0e-7;
    let end = (-RADIUS + RADIUS * SWEEP.cos(), RADIUS * SWEEP.sin());
    let top = (0.0, end.1);
    let entities = [
        line("straight", (0.0, 0.0), top),
        arc("bent", (-RADIUS, 0.0), RADIUS, 0.0, SWEEP),
        line("closing", end, top),
        line("stub", (0.0, 0.0), (1.0, 0.0)),
    ];
    let mut reversed = entities.clone();
    reversed.swap(0, 1);
    for entities in [entities, reversed] {
        assert_eq!(
            arrange(&entities).faces().err(),
            Some("two pieces of curves leave a joint in an order that is not told")
        );
    }
}

#[test]
fn an_unsolved_frame_entity_does_not_block_sketch_regions() {
    let mut entities = vec![
        line("bottom", (0.0, 0.0), (10.0, 0.0)),
        line("right", (10.0, 0.0), (10.0, 10.0)),
        line("top", (10.0, 10.0), (0.0, 10.0)),
        line("left", (0.0, 10.0), (0.0, 0.0)),
    ];
    entities.push(SketchEntity::new(
        entity_id("origin_frame"),
        sketch(),
        EntityDefinition::Defined {
            form: Box::new(crate::design::ops::sketch::EntityForm::Frame),
            solved: None,
        },
    ));
    let outer = [
        stored("bottom", [0.0, 1.0], false),
        stored("right", [0.0, 1.0], false),
        stored("top", [0.0, 1.0], false),
        stored("left", [0.0, 1.0], false),
    ];
    assert!(region_of(&entities, &outer, NO_HOLES).is_ok());
}

#[test]
fn projected_spatial_point_is_point_role_and_not_region_curve() {
    use crate::design::ops::sketch::SpatialCurve;
    use crate::math::Point3;
    use crate::scalar::FinitePoint3;
    let point_3d = entity(
        "projected_point",
        PlanarCurve::Spatial(SpatialCurve::Point(
            FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("point3"),
        )),
    );
    assert_eq!(ArrangedEntity::from(&point_3d).role(), EntityRole::Point);
}
