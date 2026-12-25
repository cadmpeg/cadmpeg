// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use super::*;
use crate::design::options::NativeOptions;
use crate::scalar::{Angle, PositiveLength};
use crate::units::{FinitePoint2, UnitVector2};

mod faces;

/// The arrangement of `sketch()`.
fn arrange(entities: &[SketchEntity<Planar>]) -> Arrangement {
    Arrangement::new(entities, &sketch()).expect("arrangement")
}

/// The region of the trimmed `outer` ring and `holes` among `entities`.
fn region_of(
    entities: &[SketchEntity<Planar>],
    outer: &[Stored],
    holes: &[Vec<Stored>],
) -> Projected<SketchRegion> {
    arrange(entities).region(outer, holes)
}

/// Agreement of two parameters that the same arithmetic reaches.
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
        id: entity_id(key),
        sketch: sketch(),
        definition: EntityDefinition::Free(curve),
        roles: Vec::new(),
        construction: Some(false),
        centerline: None,
        native: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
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

/// A trimmed use.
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

/// The entity keys and fragments of a ring, in order.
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

/// A square of side 10 from the origin, counterclockwise, cut by a vertical
/// line at u = 5 that runs 5 below and above it.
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
    // The cut line leaves the square at u = 0 and u = 10 of its length 20, so
    // its parameters are 5/20 and 15/20 and it has three pieces.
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
    // The right half runs the cut line downwards.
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
    // The chord meets the circle at u = 8 and u = -8, v = 6, at the angles
    // atan(6/8) and pi - atan(6/8). Its length is 24, so its cut parameters
    // are 4/24 and 20/24.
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
    // A quarter arc from angle 0 to pi/2 of radius 10, crossed by the line
    // u = v at angle pi/4.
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
    // A square of side 10 with a spur that rises from the middle of the
    // bottom edge and ends inside the square.
    let mut entities = square_and_cut();
    entities.truncate(4);
    entities.push(line("spur", (5.0, 0.0), (5.0, 4.0)));
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[0.5]);
    // The spur's far end is free, so it cuts nothing else, and the spur has
    // no cut: the edge's own end is excluded.
    assert!(arrangement.cuts(1).expect("cuts").is_empty());
    assert!(arrangement.cuts(4).expect("cuts").is_empty());
}

#[test]
fn a_use_that_ends_between_cut_points_is_refused() {
    let entities = square_and_cut();
    let arrangement = arrange(&entities);
    assert!(arrangement.cover(0, [0.0, 0.25]).is_err());
    assert!(arrangement.cover(0, [0.25, 0.5]).is_err());
    // A circle use between two cut points is refused as well.
    let entities = vec![
        circle("round", (0.0, 0.0), 10.0),
        line("chord", (-12.0, 6.0), (12.0, 6.0)),
    ];
    let arrangement = arrange(&entities);
    assert!(arrangement.cover(0, [0.0, 1.0]).is_err());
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

/// A strip along the u axis from 5 to 15 and 5 high, with posts at both
/// ends and a spur that rises from the long edge between them.
/// The direction of a use and the ends of its piece.
type Traversal = (Option<bool>, Option<[(f64, f64); 2]>);

/// The direction and the ends of each use of a ring, in order.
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
    // The left half runs the same piece of the cut line upwards.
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
    // A whole closed curve states neither.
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

/// The strip as a clockwise ring: up one post, across the lid, down the
/// other post, and back along the base.
fn clockwise_strip() -> Vec<Stored> {
    vec![
        stored("post_a", [0.0, 1.0], false),
        stored("lid", [0.0, 1.0], false),
        stored("post_b", [0.0, 1.0], true),
        stored("base", [0.25, 0.75], true),
    ]
}

#[test]
fn a_reversed_use_emits_its_pieces_in_descending_order() {
    let entities = strip();
    let arrangement = arrange(&entities);
    // The base is cut at u = 5, 10 and 15 of its length 20.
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
    // A counterclockwise hole is reversed to clockwise in the same way.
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
    // A circle that nothing touches, and a circle that one line ends on.
    let entities = vec![
        circle("free", (0.0, 0.0), 10.0),
        circle("touched", (50.0, 0.0), 10.0),
        line("spur", (40.0, 0.0), (45.0, 0.0)),
    ];
    let arrangement = arrange(&entities);
    assert!(arrangement.cuts(0).expect("cuts").is_empty());
    // One cut point leaves one piece that starts and ends at the cut.
    assert_cuts(arrangement.cuts(1).expect("cuts"), &[PI]);
    for key in ["free", "touched"] {
        let ring = arrangement
            .ring(&[stored(key, [0.0, TAU], false)], false)
            .expect("circle");
        assert_eq!(shape(&ring), expected(&[(key, None)]));
    }
    // A reversed whole circle is a clockwise ring, which the outer ring
    // turns round.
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
    // The unread curve itself cannot be a boundary use.
    assert!(arrangement
        .ring(&[stored("spline", [0.0, 1.0], false)], false)
        .is_err());
    // The same curve as construction geometry cuts nothing.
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

/// A periodic curve, which is not read, with poles at the two points.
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
    // Semi-axes 4 and 2 with the major axis along v reach 2 along u and 4
    // along v.
    let value = ellipse("e", (1.0, 2.0), (4.0, 2.0), PI / 2.0);
    let Kind::Curve(curve) = Curve::of(
        ArrangedEntity::from(&value).curve.as_deref(),
        Nearness::new(0.0),
    ) else {
        panic!("ellipse curve");
    };
    let found = curve.bounds();
    for (actual, wanted) in [
        (found.low.u, -1.0),
        (found.low.v, -2.0),
        (found.high.u, 3.0),
        (found.high.v, 6.0),
    ] {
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
    // An unread curve far from the square is ignored; one inside it, and one
    // that only reaches the square's edge within the tolerance, cut it.
    assert!(region(unread_segment("far", (95.0, 97.0), (105.0, 103.0))));
    assert!(!region(unread_segment("inside", (3.0, 4.0), (7.0, 6.0))));
    assert!(!region(unread_segment("near", (-6.0, 4.0), (-1.0e-6, 6.0))));
}

#[test]
fn a_line_ending_within_the_end_tolerance_does_not_cut_the_line_it_ends_on() {
    // The second line ends 1.5e-5 short of the first line's end: inside the
    // tolerance that matches stored ends, so the two ends are one point.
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
    // A use that is only the sliver at the end has no piece.
    assert!(arrangement.cover(0, [1.0 - near / 10.0, 1.0]).is_err());
}

#[test]
fn a_stored_end_matches_the_nearest_bound() {
    // The second line ends 3e-5 short of the first line's end, which is a
    // cut. A stored end 1.2e-5 short of the line end is within the matching
    // tolerance of both bounds and is nearer the end.
    let entities = vec![
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (10.0 - 3.0e-5, 0.0), (10.0 - 3.0e-5, 5.0)),
    ];
    let arrangement = arrange(&entities);
    assert_cuts(arrangement.cuts(0).expect("cuts"), &[1.0 - 3.0e-6]);
    // The stored end is the line's end, so the use covers the whole line.
    let whole = arrangement
        .cover(0, [0.0, 1.0 - 1.2e-6])
        .expect("whole line");
    assert_eq!(fragments(&whole), vec![None]);
    // Nearer the cut than the end, the same stored end is the cut.
    let pieces = arrangement
        .cover(0, [0.0, 1.0 - 2.5e-6])
        .expect("first piece");
    assert_eq!(fragments(&pieces), vec![Some(Fragment::of(0, 2))]);
}

#[test]
fn a_tangent_contact_is_a_cut_of_both_curves() {
    // The line y = 10 touches the circle of radius 10 at its top, angle
    // pi / 2, and the line's middle.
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
    // The line u = 0 cuts both circles at the angles pi / 2 and 3 pi / 2.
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

#[test]
fn a_line_and_an_arc_cut_a_sector_into_fragments() {
    // The sector between the u axis and the line u = v, bounded by the
    // quarter arc of radius 10. The line leaves the arc at angle pi / 4.
    let entities = vec![
        line("axis", (0.0, 0.0), (10.0, 0.0)),
        arc("bend", (0.0, 0.0), 10.0, 0.0, PI / 2.0),
        line("slant", (0.0, 0.0), (10.0, 10.0)),
    ];
    let arrangement = arrange(&entities);
    // The slant has length 10 sqrt 2 and meets the arc 10 along it.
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
fn two_arcs_cut_a_lens_from_each_other() {
    // Circles of radius 10 about the origin and about (10, 0) meet at
    // (5, +-5 sqrt 3). The lens is the right arc of the first, from -pi/3 to
    // pi/3, and the left arc of the second, from 2 pi/3 to 4 pi/3.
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
    // The same circles whole. Angles run from the u axis, so the first
    // circle's cuts are pi/3 and 5 pi/3 and the second's 2 pi/3 and 4 pi/3.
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
    // The lens: the second circle from 2 pi/3 to 4 pi/3, then the first from
    // 5 pi/3 through angle 0 to pi/3.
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
    // An arc from 5 pi/3 to 7 pi/3 crosses angle 0 as parameter TAU. The u
    // axis line meets it there, and the lower wedge is the first piece.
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
        // Two lines that start on the circle 1e-8 and 1.5e-6 radians below
        // angle 0, which is 1e-7 and 1.5e-5 millimetres along it.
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
    // The strip of `strip` inside a square, as a hole.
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
    // The left side is missing: the top ends at (0, 10) and the bottom starts
    // at the origin.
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
fn a_cache_builds_one_arrangement_per_sketch() {
    let entities = square_and_cut();
    let cache = Arrangements::default();
    let first = cache.get(&entities, &sketch()).expect("first");
    let second = cache.get(&entities, &sketch()).expect("second");
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn a_trimmed_region_maps_onto_whole_pieces() {
    let entities = square_and_cut();
    let outer = [
        stored("bottom", [0.0, 0.5], false),
        stored("cut", [0.25, 0.75], false),
        stored("top", [0.5, 1.0], false),
        stored("left", [0.0, 1.0], false),
    ];
    let region = region_of(&entities, &outer, NO_HOLES).expect("region");
    assert_eq!(region.outer.len(), 4);
    assert!(region.holes.is_empty());
    // A use that ends away from a cut point refuses the region.
    let bad = [stored("bottom", [0.0, 0.25], false)];
    assert!(region_of(&entities, &bad, NO_HOLES).is_err());
}

#[test]
fn circle_ring_joins_seam_uses_before_cut_mapping() {
    let entities = [circle("included", (0.0, 0.0), 2.0)];
    let arrangement = Arrangement::new(&entities, &sketch()).unwrap();
    for reversed in [false, true] {
        let mut ring = vec![
            stored("included", [0.3, 0.3 + PI], reversed),
            stored("included", [0.3 + PI, 0.3 + TAU], reversed),
        ];
        if reversed {
            ring.reverse();
        }
        assert_eq!(
            shape(&arrangement.ring(&ring, true).unwrap()),
            vec![("included".to_owned(), None)]
        );
    }
    let incomplete = [stored("included", [0.3, 0.3 + PI], false)];
    assert_eq!(
        arrangement.ring(&incomplete, true).unwrap_err(),
        "a trimmed boundary use does not start and end at cut points"
    );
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
        assert!(arrangement.ring(&ring, false).is_err());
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
    // Seam-split uses of a whole ellipse collapse to one whole use.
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
        let Kind::Curve(curve) = Curve::of(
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
        // Stored clockwise; flipped to counterclockwise outer ring.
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
    // Extending upper chord is split at -8 and +8 along [-15, 15].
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
    // Rotated ellipse centered at (2, 1) with radii (8, 4) rotated by pi/4.
    let angle = PI / 4.0;
    let oval = ellipse("oval", (2.0, 1.0), (8.0, 4.0), angle);
    let Kind::Curve(curve) = Curve::of(
        ArrangedEntity::from(&oval).curve.as_deref(),
        Nearness::new(0.0),
    ) else {
        panic!("ellipse");
    };
    let touch = curve.point_at(0.0);
    // Tangent direction at t = 0 is perp(major) = (-sin angle, cos angle).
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

    // A curve that is not read refuses the ellipse that its box overlaps.
    let ellipse_nurbs = [
        ellipse("e", (0.0, 0.0), (10.0, 5.0), 0.0),
        unread_segment("nurbs", (0.0, 0.0), (2.0, 2.0)),
    ];
    let arr_en = arrange(&ellipse_nurbs);
    assert_eq!(arr_en.cuts(0).unwrap_err(), UNREAD_CURVE);
}

/// Agreement of a parameter that a crossing found by subdivision gives.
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
    // Of u * u / 100 + v * v / 25 = 1 and (u - 6) * (u - 6) + v * v = 36, the
    // sum without v is 3 u * u - 48 u + 100 = 0. Its other root is off the
    // ellipse.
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
    // They meet at u = 0, a third of the major radius from either center.
    let arrangement = arrange(&[
        ellipse("e1", (-2.0, 0.0), (6.0, 4.0), 0.0),
        ellipse("e2", (2.0, 0.0), (6.0, 4.0), 0.0),
    ]);
    let near = (1.0_f64 / 3.0).acos();
    assert_found(arrangement.cuts(0), &[near, TAU - near]);
    assert_found(arrangement.cuts(1), &[PI - near, PI + near]);
}

/// The parabola v = u * u / 10 from u = -10 to u = 10. Its parameter runs from
/// 0 to 1 with u.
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
    // The line meets the parabola at u = -5 and u = 5.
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
    // It was stored clockwise.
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
    // A stored end away from the cuts names no piece.
    assert!(arrangement.cover(0, [0.25, 0.7]).is_err());
}

#[test]
fn a_spline_and_a_circle_cut_each_other() {
    // On v = u * u / 10 the circle of radius 5 holds u with
    // u * u + u * u * u * u / 100 = 25.
    let arrangement = arrange(&[parabola("bend"), circle("round", (0.0, 0.0), 5.0)]);
    let u = (50.0 * (2.0_f64.sqrt() - 1.0)).sqrt();
    assert_found(arrangement.cuts(0), &[0.5 - u / 20.0, 0.5 + u / 20.0]);
    let angle = (u * u / 10.0).atan2(u);
    assert_found(arrangement.cuts(1), &[angle, PI - angle]);
}

#[test]
fn a_coarser_tolerance_joins_what_the_default_keeps_apart() {
    // The second line stops 6e-5 short of the first.
    let drawn = [
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (5.0, 6.0e-5), (5.0, 5.0)),
    ];
    assert_cuts(arrange(&drawn).cuts(0).expect("cuts"), &[]);
    let coarse = Arrangement::within(&drawn, &sketch(), 1.0e-4).expect("arrangement");
    assert_cuts(coarse.cuts(0).expect("cuts"), &[0.5]);
    // A finer tolerance than the default is the default.
    let near = [
        line("a", (0.0, 0.0), (10.0, 0.0)),
        line("b", (5.0, 6.0e-6), (5.0, 5.0)),
    ];
    let fine = Arrangement::within(&near, &sketch(), 1.0e-9).expect("arrangement");
    assert_cuts(fine.cuts(0).expect("cuts"), &[0.5]);
}

#[test]
fn a_ring_through_one_point_twice_names_both_whole_circles() {
    // A circle that touches a larger one from inside at angle 0 of both.
    let arrangement = arrange(&[
        circle("large", (0.0, 0.0), 10.0),
        circle("small", (5.0, 0.0), 5.0),
    ]);
    let crescent = [
        // The larger circle in two uses that no cut divides.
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
    // The ring starts and ends inside the bottom line, at no cut.
    assert_eq!(
        ring([[0.0, 0.3], [0.3, 1.0]]),
        Ok(expected(&[
            ("bottom", None),
            ("right", None),
            ("top", None),
            ("left", None),
        ]))
    );
    // Uses with a gap or an overlap between them are not one.
    assert!(ring([[0.0, 0.3], [0.4, 1.0]]).is_err());
    assert!(ring([[0.0, 0.4], [0.3, 1.0]]).is_err());
}

/// A line along the bottom of a bow that dips 5e-6 below it, and the sides
/// that join their ends.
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
    // The stored intervals end at the crossings.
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
    // An end beyond the crossing is at no cut.
    let beyond = [
        stored("base", [0.0, 0.5 - 1.1 * along], false),
        stored("bow", [low, -FRAC_PI_2 - about], true),
        stored("left", [0.0, 1.0], false),
    ];
    assert!(shape_of(&beyond).is_err());
    // Nothing lies between the crossings.
    let between = [
        stored("base", [0.5 - along, 0.5 + along], true),
        stored("bow", [-FRAC_PI_2 - about, -FRAC_PI_2 + about], false),
    ];
    assert!(shape_of(&between).is_err());
}

#[test]
fn a_closed_curve_between_the_crossings_of_one_cut_is_whole() {
    // A circle or an ellipse that another curve cuts off by 1e-8 or less, with
    // the crossings on both.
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
    // The line crosses the circle of the arc 3e-5 on each side of the arc's
    // start.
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
        // Inside the box of the arc and off both curves.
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
    // The two circles stay within the tolerance of each other for millimetres
    // about (-10, 0), and make one cut there.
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
    // The arc ends 1.7 mm before the chord.
    assert_eq!(
        ring(half - 0.17),
        Err("a trimmed boundary ring does not close")
    );
}
