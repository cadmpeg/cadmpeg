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
