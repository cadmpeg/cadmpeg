// SPDX-License-Identifier: Apache-2.0
//! Later curves in the places of the curves that a stored ring lost.

use super::*;

const AT_RIGHT: Segment = (SECOND, (20.0, 0.0), (20.0, 10.0));

fn without(lost: &[u64], later: &[Segment]) -> Vec<Segment> {
    RECTANGLE
        .into_iter()
        .filter(|(id, ..)| !lost.contains(id))
        .chain(later.iter().copied())
        .collect()
}

fn bind_ring(form: Form, segments: &[Segment], ring: &[Stored]) -> Bound {
    bind(Case {
        form,
        segments,
        loops: &[(true, ring)],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    })
}

#[test]
fn a_later_curve_takes_the_place_of_a_lost_side() {
    let (_, start, end) = AT_RIGHT;
    for form in [Form::Nested, Form::CurveSelection] {
        for (later, reversed) in [(AT_RIGHT, false), ((SECOND, end, start), true)] {
            let bound = bind_ring(form, &without(&[RIGHT], &[later]), &OUTLINE);
            let expected = [
                (BOTTOM, false),
                (SECOND, reversed),
                (TOP, false),
                (LEFT, false),
            ];
            assert_eq!(bound.outline(), bound.curves(&expected));
            bound.assert_assumed("later curves {118}", "{106}");
        }
    }
}

#[test]
fn a_curve_that_does_not_fit_the_ring_takes_no_place() {
    let (_, start, end) = AT_RIGHT;
    let earlier: &[Segment] = &[(LEFT - 1, start, end)];
    let beside: &[Segment] = &[(SECOND, (25.0, 0.0), (25.0, 10.0))];
    let short: &[Segment] = &[(SECOND, start, (20.0, 5.0))];
    let divides_a_side: &[Segment] = &[(SECOND, (15.0, 0.0), (15.0, 10.0))];
    let two: &[Segment] = &[AT_RIGHT, (CUT, start, end)];
    for form in [Form::Nested, Form::CurveSelection] {
        for later in [earlier, beside, short, divides_a_side, two] {
            bind_ring(form, &without(&[RIGHT], later), &OUTLINE).assert_native();
        }
    }
}

#[test]
fn each_lost_curve_needs_a_later_curve_of_its_own() {
    let at_left: Segment = (CUT, (0.0, 10.0), (0.0, 0.0));
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind_ring(
            form,
            &without(&[RIGHT, LEFT], &[AT_RIGHT, at_left]),
            &OUTLINE,
        );
        let expected = [(BOTTOM, false), (SECOND, false), (TOP, false), (CUT, false)];
        assert_eq!(bound.outline(), bound.curves(&expected));
        bound.assert_assumed("later curves {118, 121}", "{106, 112}");
        bind_ring(form, &without(&[RIGHT, LEFT], &[AT_RIGHT]), &OUTLINE).assert_native();
    }
}

/// Two later lines stand for one lost side, and one later line for two.
#[test]
fn a_chain_of_later_curves_closes_the_gap_of_lost_curves() {
    let corner = (25.0, 5.0);
    let below: Segment = (SECOND, (20.0, 0.0), corner);
    let above: Segment = (CUT, (20.0, 10.0), corner);
    let diagonal: Segment = (SECOND, (20.0, 0.0), (0.0, 10.0));
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind_ring(form, &without(&[RIGHT], &[below, above]), &OUTLINE);
        let expected = [
            (BOTTOM, false),
            (SECOND, false),
            (CUT, true),
            (TOP, false),
            (LEFT, false),
        ];
        assert_eq!(bound.outline(), bound.curves(&expected));
        bound.assert_assumed("later curves {118, 121}", "{106}");

        let bound = bind_ring(form, &without(&[RIGHT, TOP], &[diagonal]), &OUTLINE);
        let expected = [(BOTTOM, false), (SECOND, false), (LEFT, false)];
        assert_eq!(bound.outline(), bound.curves(&expected));
        bound.assert_assumed("later curves {118}", "{106, 109}");
    }
}

/// The ring also names a line that lies within one of the later lines.
#[test]
fn a_held_curve_along_a_chain_of_later_curves_bounds_nothing() {
    let rest: Segment = (DIVIDER, (20.0, 2.0), (20.0, 3.0));
    let below: Segment = (SECOND, (20.0, 0.0), (20.0, 7.0));
    let above: Segment = (CUT, (20.0, 7.0), (20.0, 10.0));
    let ring = [&OUTLINE[..], &[(DIVIDER, false, [1, 1])]].concat();
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind_ring(form, &without(&[RIGHT], &[rest, below, above]), &ring);
        let expected = [
            (BOTTOM, false),
            (SECOND, false),
            (CUT, false),
            (TOP, false),
            (LEFT, false),
        ];
        assert_eq!(bound.outline(), bound.curves(&expected));
        bound.assert_assumed("later curves {118, 121}", "{106}");
    }
}

#[test]
fn a_chain_that_does_not_end_on_the_ring_closes_no_gap() {
    let corner = (25.0, 5.0);
    let below: Segment = (SECOND, (20.0, 0.0), corner);
    for end in [(25.0, 12.0), (22.0, 10.0)] {
        let segments = without(&[RIGHT], &[below, (CUT, corner, end)]);
        for form in [Form::Nested, Form::CurveSelection] {
            bind_ring(form, &segments, &OUTLINE).assert_native();
        }
    }
}

/// The left part takes the first of two pieces of its lost lower side. A line
/// that runs the other way has its first piece under the right part.
#[test]
fn a_later_curve_keeps_the_piece_that_the_entry_names() {
    let divider: Segment = (DIVIDER, (10.0, 0.0), (10.0, 10.0));
    let forward: Segment = (SECOND, (0.0, 0.0), (20.0, 0.0));
    let backward: Segment = (SECOND, (20.0, 0.0), (0.0, 0.0));
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind_ring(form, &without(&[BOTTOM], &[divider, forward]), &LEFT_PART);
        let expected = [
            (SECOND, false),
            (DIVIDER, false),
            (TOP, false),
            (LEFT, false),
        ];
        assert_eq!(bound.outline(), bound.curves(&expected));
        bound.assert_assumed("later curves {118}", "{103}");
        bind_ring(form, &without(&[BOTTOM], &[divider, backward]), &LEFT_PART).assert_native();
    }
}

/// Both parts name the lost lower side.
#[test]
fn one_later_curve_stands_for_a_lost_curve_in_all_rings() {
    let divider: Segment = (DIVIDER, (10.0, 0.0), (10.0, 10.0));
    let whole: Segment = (SECOND, (0.0, 0.0), (20.0, 0.0));
    let under_left: Segment = (SECOND, (0.0, 0.0), (15.0, 0.0));
    let under_right: Segment = (CUT, (5.0, 0.0), (20.0, 0.0));
    let right = right_part((DIVIDER, true, [1, 1]));
    let bound = |later: &[Segment]| {
        bind(Case {
            segments: &without(&[BOTTOM], &[&[divider][..], later].concat()),
            second: &right,
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
    };
    let read = bound(&[whole]);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &read.profile else {
        panic!("no regions: {:?}", read.losses);
    };
    assert_eq!(regions.as_slice().len(), 2);
    read.assert_assumed("later curves {118}", "{103}");
    bound(&[under_left, under_right]).assert_native();
}

/// The two parts lie on the two sides of one later line.
#[test]
fn a_later_curve_stands_for_one_lost_curve_in_one_direction() {
    let segments = without(&[], &[(CUT, (10.0, 0.0), (10.0, 10.0))]);
    let bound = |divider: Stored| {
        bind(Case {
            segments: &segments,
            second: &right_part(divider),
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
    };
    bound((DIVIDER, true, [1, 1])).assert_assumed("later curves {121}", "{115}");
    bound((DIVIDER, false, [1, 1])).assert_native();
    bound((SECOND, true, [1, 1])).assert_native();
}

#[test]
fn a_later_curve_decides_between_two_tracked_curves() {
    let mut tracked = grown();
    tracked.push(track(SECOND, BOTTOM, TOP));
    let segments = without(&[], &[(SECOND, (15.0, 0.0), (15.0, 10.0))]);
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind(Case {
            form,
            segments: &segments,
            tracked: tracked.clone(),
            ..Case::default()
        });
        let expected = [
            (BOTTOM, false),
            (SECOND, false),
            (TOP, false),
            (LEFT, false),
        ];
        assert_eq!(bound.outline(), bound.curves(&expected));
        bound.assert_assumed("later curves {118}", "{115}");
    }
}

const OLD_RING: [Stored; 3] = [(P, false, [1, 1]), (Q, false, [1, 1]), (X, true, [1, 1])];
const HOLE_RADIUS: f64 = 2.0;
const TRIANGLE: [Segment; 3] = [
    (Y, (0.0, 0.0), (30.0, 0.0)),
    (Y2, (0.0, 30.0), (0.0, 0.0)),
    (Y2 + 1, (0.0, 30.0), (30.0, 0.0)),
];

/// The Sketch holds the round hole of the pick and lost its three outer sides.
fn bind_outline(form: Form, later: &[Segment], ring: &[Stored], hole: &[Stored]) -> Bound {
    let hole_ring = [(false, hole)];
    let holes = if hole.is_empty() {
        &[][..]
    } else {
        &hole_ring[..]
    };
    bind(Case {
        form,
        segments: later,
        arcs: &[
            (BOTTOM, (8.0, 8.0), HOLE_RADIUS, [0.0, PI]),
            (TOP, (8.0, 8.0), HOLE_RADIUS, [PI, TAU]),
        ],
        loops: &[&[(true, ring)][..], holes].concat(),
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    })
}

const ROUND_HOLE: [Stored; 2] = [(BOTTOM, true, [1, 1]), (TOP, true, [1, 1])];

#[test]
fn a_later_loop_takes_the_place_of_a_lost_outline_around_a_hole() {
    for form in [Form::Nested, Form::CurveSelection] {
        let bound = bind_outline(form, &TRIANGLE, &OLD_RING, &ROUND_HOLE);
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile
        else {
            panic!("no regions: {:?}", bound.losses);
        };
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("not one trimmed region");
        };
        let mut outline = outer_boundary
            .iter()
            .map(|use_| (use_.entity.clone(), use_.reversed))
            .collect::<Vec<_>>();
        outline.sort();
        let expected = [(Y, false), (Y2, false), (Y2 + 1, true)];
        assert_eq!(outline, bound.curves(&expected));
        assert_eq!(hole_boundaries.len(), 1);
        bound.assert_assumed("later curves {304, 305, 306}", "{301, 302, 303}");
    }
}

/// The hole ring lists two arcs of one place for its upper half.
#[test]
fn a_later_loop_encloses_a_hole_with_coincident_curves() {
    let upper = (8.0, 8.0);
    let bound = bind(Case {
        segments: &TRIANGLE,
        arcs: &[
            (BOTTOM, upper, HOLE_RADIUS, [0.0, PI]),
            (RIGHT, upper, HOLE_RADIUS, [0.0, PI]),
            (TOP, upper, HOLE_RADIUS, [PI, TAU]),
        ],
        loops: &[
            (true, &OLD_RING),
            (
                false,
                &[
                    (BOTTOM, true, [1, 1]),
                    (RIGHT, true, [1, 1]),
                    (TOP, true, [1, 1]),
                ],
            ),
        ],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    });
    assert!(matches!(
        &bound.profile,
        ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
    ));
    let codes = bound.losses.iter().map(|loss| loss.code.clone());
    assert_eq!(
        codes.collect::<BTreeSet<_>>(),
        BTreeSet::from([
            F3dLossCode::FeatureProfileRegionIdentitiesStale.kind(),
            F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind(),
        ])
    );
}

#[test]
fn a_later_loop_with_another_number_of_curves_takes_no_part() {
    let far = square([Y + 10, Y + 11, Y + 12, Y + 13], (100.0, 0.0), 30.0);
    let later = [&TRIANGLE[..], &far].concat();
    bind_outline(Form::Nested, &later, &OLD_RING, &ROUND_HOLE)
        .assert_assumed("later curves {304, 305, 306}", "{301, 302, 303}");
}

/// The square lies next to the hole, inside the later triangle.
#[test]
fn a_later_curve_inside_the_later_loop_keeps_the_native_profile() {
    let near = square([Y + 10, Y + 11, Y + 12, Y + 13], (0.0, 0.0), 20.0);
    let around: [Segment; 3] = [
        (Y, (-20.0, -20.0), (80.0, -20.0)),
        (Y2, (80.0, -20.0), (-20.0, 80.0)),
        (Y2 + 1, (-20.0, 80.0), (-20.0, -20.0)),
    ];
    let crossing: Segment = (Y + 10, (-40.0, 25.0), (60.0, 25.0));
    for later in [&near[..], &[crossing]] {
        let segments = [&around[..], later].concat();
        bind_outline(Form::Nested, &segments, &OLD_RING, &ROUND_HOLE).assert_native();
    }
    bind_outline(Form::Nested, &around, &OLD_RING, &ROUND_HOLE)
        .assert_assumed("later curves {304, 305, 306}", "{301, 302, 303}");
}

#[test]
fn a_later_loop_can_run_clockwise() {
    let clockwise = TRIANGLE.map(|(id, from, to)| (id, to, from));
    let bound = bind_outline(Form::Nested, &clockwise, &OLD_RING, &ROUND_HOLE);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. }) = &bound.profile else {
        panic!("no regions: {:?}", bound.losses);
    };
    bound.assert_assumed("later curves {304, 305, 306}", "{301, 302, 303}");
}

/// The Sketch lost the hole and holds the outline.
#[test]
fn a_later_loop_takes_no_place_of_a_lost_hole() {
    let outline = square([BOTTOM, RIGHT, TOP, LEFT], (-10.0, -10.0), 60.0);
    let segments = [&outline[..], &TRIANGLE].concat();
    let bound = bind(Case {
        segments: &segments,
        loops: &[(true, &OUTLINE), (false, &OLD_RING)],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    });
    bound.assert_native();
}

/// The unread curve can be the later outline too.
#[test]
fn an_unread_later_curve_leaves_the_outline_open() {
    let bound = bind(Case {
        segments: &TRIANGLE,
        arcs: &[
            (BOTTOM, (8.0, 8.0), HOLE_RADIUS, [0.0, PI]),
            (TOP, (8.0, 8.0), HOLE_RADIUS, [PI, TAU]),
        ],
        unread: Some(Y2 + 2),
        loops: &[(true, &OLD_RING), (false, &ROUND_HOLE)],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    });
    bound.assert_native();
}

#[test]
fn a_later_loop_that_does_not_fit_the_lost_outline_takes_no_place() {
    let [first, second, third] = TRIANGLE;
    let open = [first, second, (third.0, (0.0, 29.0), (30.0, 0.0))];
    let branch = [
        first,
        second,
        third,
        (SECOND + 200, (30.0, 0.0), (40.0, 5.0)),
    ];
    let shift = |(id, (a, b), (c, d)): Segment, by: f64| (id, (a + by, b), (c + by, d));
    let beside = TRIANGLE.map(|side| shift(side, 40.0));
    let again = TRIANGLE.map(|(id, from, to)| shift((id + 10, from, to), 40.0));
    let two = [TRIANGLE, again].concat();
    let square = square([Y, Y2, Y2 + 1, Y2 + 2], (0.0, 0.0), 30.0);
    let part = [OLD_RING[0], OLD_RING[1], (X, true, [1, 2])];
    let long = [&OLD_RING[..], &[(P - 1, false, [1, 1])]].concat();
    for form in [Form::Nested, Form::CurveSelection] {
        for later in [&open[..], &branch, &beside, &two, &square] {
            bind_outline(form, later, &OLD_RING, &ROUND_HOLE).assert_native();
        }
        for ring in [&part[..], &long] {
            bind_outline(form, &TRIANGLE, ring, &ROUND_HOLE).assert_native();
        }
        bind_outline(form, &TRIANGLE, &OLD_RING, &[]).assert_native();
    }
}
