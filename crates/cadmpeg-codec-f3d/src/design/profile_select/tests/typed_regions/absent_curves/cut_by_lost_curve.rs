// SPDX-License-Identifier: Apache-2.0
//! Stored rings that list some pieces of a curve that a lost curve cut.

use super::*;

/// The left part of the outline, whose Sketch lost `SECOND`. `DIVIDER` cuts the
/// lower side at x 10. `lower` has the pieces of this side that the ring lists.
fn bind_left_part(form: Form, lower: &[[u32; 2]], lost: [u32; 2], divider: bool) -> Bound {
    let segments = RECTANGLE
        .into_iter()
        .chain(divider.then_some((DIVIDER, (10.0, 0.0), (10.0, 10.0))))
        .collect::<Vec<_>>();
    let ring = lower
        .iter()
        .map(|piece| (BOTTOM, false, *piece))
        .chain([(SECOND, false, lost)])
        .chain(LEFT_PART.into_iter().skip(1))
        .filter(|(id, ..)| divider || *id != DIVIDER)
        .collect::<Vec<_>>();
    bind(Case {
        form,
        segments: &segments,
        loops: &[(true, &ring)],
        tracked: Vec::new(),
        profile: &[],
        ..Case::default()
    })
}

const LEFT_OUTLINE: [(u64, bool); 4] = [
    (BOTTOM, false),
    (DIVIDER, false),
    (TOP, false),
    (LEFT, false),
];

/// The lost curve ran along the lower side. It ended beside both ends of the
/// left part, or at one of them.
#[test]
fn pieces_that_a_lost_curve_cut_are_one_piece_without_it() {
    for form in [Form::Nested, Form::CurveSelection] {
        for lower in [&[[1, 4], [2, 4], [3, 4]][..], &[[1, 3], [2, 3]]] {
            let bound = bind_left_part(form, lower, [1, 1], true);
            assert_eq!(bound.outline(), bound.curves(&LEFT_OUTLINE));
            bound.assert_assumed("to have run along them", "without the curves {118}");
        }
    }
}

/// The outline of the picked part has half of the lower side.
#[test]
fn the_joined_piece_ends_at_the_curve_that_still_cuts() {
    let bound = bind_left_part(Form::Nested, &[[1, 3], [2, 3]], [1, 1], true);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        panic!("no regions: {:?}", bound.losses);
    };
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = regions.as_slice() else {
        panic!("not one trimmed region");
    };
    let lower = neutral_sketch_curve_id(&bound.sketch, BOTTOM, secondary(BOTTOM));
    let mut parts = outer_boundary.iter().filter(|use_| use_.entity == lower);
    let part = parts.next().unwrap();
    assert!(parts.next().is_none());
    let [from, to] = part.parameter_range.endpoints();
    let fractions = [from.min(to), from.max(to)];
    for (fraction, expected) in fractions.into_iter().zip([0.0, 0.5]) {
        assert!((fraction - expected).abs() < 1.0e-9, "{fractions:?}");
    }
}

/// The entries end at a cut that is gone, leave out a piece, count more cuts
/// than one curve makes, or name a lost curve that was cut itself.
#[test]
fn pieces_that_are_no_whole_piece_of_today_keep_the_native_profile() {
    let whole = [1, 1];
    for form in [Form::Nested, Form::CurveSelection] {
        for (lower, lost) in [
            (&[[2, 4], [3, 4]][..], whole),
            (&[[1, 4], [3, 4]], whole),
            (&[[1, 5], [2, 5], [3, 5], [4, 5]], whole),
            (&[[1, 3], [2, 3]], [1, 2]),
        ] {
            bind_left_part(form, lower, lost, true).assert_native();
        }
        bind_left_part(form, &[[1, 3], [2, 3]], whole, false).assert_native();
    }
}

/// The lost curve cut the upper right corner off the outline. It ran along no
/// other curve, and each side of the corner has a piece beside it.
#[test]
fn a_lost_side_that_cut_two_curves_keeps_the_native_profile() {
    let ring = [
        (BOTTOM, false, [1, 1]),
        (RIGHT, false, [1, 2]),
        (SECOND, false, [1, 1]),
        (TOP, false, [2, 2]),
        (LEFT, false, [1, 1]),
    ];
    for form in [Form::Nested, Form::CurveSelection] {
        bind(Case {
            form,
            loops: &[(true, &ring)],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
        .assert_native();
    }
}

/// The chord cut the arc between a piece of the ring and one off it, and it was
/// a side of the picked area.
#[test]
fn a_lost_chord_of_an_arc_keeps_the_native_profile() {
    let ring = [
        (BOTTOM, false, [1, 1]),
        (TOP, false, [1, 3]),
        (SECOND, false, [1, 1]),
        (RIGHT, false, [1, 1]),
    ];
    let bind_arc = |form, later: &[Segment]| {
        let sides: [Segment; 2] = [
            (BOTTOM, (0.0, 0.0), (10.0, 0.0)),
            (RIGHT, (0.0, 10.0), (0.0, 0.0)),
        ];
        bind(Case {
            form,
            segments: &[&sides[..], later].concat(),
            arcs: &[(TOP, (0.0, 0.0), 10.0, [0.0, PI])],
            loops: &[(true, &ring)],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
    };
    for form in [Form::Nested, Form::CurveSelection] {
        bind_arc(form, &[]).assert_native();
        bind_arc(form, &[(CUT, (6.0, 8.0), (0.0, 10.0))])
            .assert_assumed("later curves {121}", "{118}");
    }
}

/// Two lost sides cut the lower right corner off, and the sides beside them run
/// past it.
#[test]
fn two_lost_sides_at_a_corner_keep_the_native_profile() {
    let segments: [Segment; 4] = [
        (BOTTOM, (0.0, 0.0), (30.0, 0.0)),
        (RIGHT, (20.0, -5.0), (20.0, 10.0)),
        (TOP, (20.0, 10.0), (0.0, 10.0)),
        (LEFT, (0.0, 10.0), (0.0, 0.0)),
    ];
    let ring = [
        (BOTTOM, false, [1, 3]),
        (SECOND, false, [1, 1]),
        (CUT, false, [1, 1]),
        (RIGHT, false, [3, 3]),
        (TOP, false, [1, 1]),
        (LEFT, false, [1, 1]),
    ];
    for form in [Form::Nested, Form::CurveSelection] {
        bind(Case {
            form,
            segments: &segments,
            loops: &[(true, &ring)],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        })
        .assert_native();
    }
}

/// Two lost curves cut the lower side one after the other, or one of them cut
/// the upper side.
#[test]
fn each_lost_curve_has_its_own_cuts() {
    let segments = [&RECTANGLE[..], &[(DIVIDER, (10.0, 0.0), (10.0, 10.0))]].concat();
    let lower = |pieces: u32| (1..pieces).map(move |piece| (BOTTOM, false, [piece, pieces]));
    let lost = [(SECOND, false, [1, 1]), (CUT, false, [1, 1])];
    let sides = [(DIVIDER, false, [1, 1]), (LEFT, false, [1, 1])];
    let upper = |pieces: u32| (2..=pieces).map(move |piece| (TOP, false, [piece, pieces]));
    for (below, above) in [(6, 2), (4, 4)] {
        let ring = lower(below)
            .chain(upper(above))
            .chain(lost)
            .chain(sides)
            .collect::<Vec<Stored>>();
        let bound = bind(Case {
            segments: &segments,
            loops: &[(true, &ring)],
            tracked: Vec::new(),
            profile: &[],
            ..Case::default()
        });
        assert_eq!(bound.outline(), bound.curves(&LEFT_OUTLINE));
        bound.assert_assumed("to have run along them", "without the curves {118, 121}");
    }
}
