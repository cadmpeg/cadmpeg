// SPDX-License-Identifier: Apache-2.0
//! Stored rings that list some pieces of a curve that a lost curve cut.

use super::*;

/// The Sketch lost `SECOND`, which ran along the lower side below the left part
/// from x 2 to x 6. It cut that side at both ends, and `DIVIDER` cuts it at
/// x 10. `lower` has the ordinals that the ring of the left part lists.
fn bind_left_part(form: Form, lower: &[u32], divider: bool) -> Bound {
    let segments = RECTANGLE
        .into_iter()
        .chain(divider.then_some((DIVIDER, (10.0, 0.0), (10.0, 10.0))))
        .collect::<Vec<_>>();
    let ring = lower
        .iter()
        .map(|ordinal| (BOTTOM, false, [*ordinal, 4]))
        .chain([(SECOND, false, [1, 1])])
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

#[test]
fn pieces_that_a_lost_curve_cut_bound_the_ring_with_the_piece_of_today() {
    for form in [Form::Nested, Form::CurveSelection] {
        for lower in [&[1, 2, 3][..], &[1, 3]] {
            let bound = bind_left_part(form, lower, true);
            let expected = [
                (BOTTOM, false),
                (DIVIDER, false),
                (TOP, false),
                (LEFT, false),
            ];
            assert_eq!(bound.outline(), bound.curves(&expected));
            bound.assert_assumed("with pieces of today", "without the curves {118}");
        }
    }
}

/// The outline of the picked part has half of the lower side.
#[test]
fn the_piece_of_today_ends_at_the_curve_that_still_cuts() {
    let bound = bind_left_part(Form::Nested, &[1, 2, 3], true);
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

#[test]
fn a_ring_that_needs_an_unlisted_side_keeps_the_native_profile() {
    for form in [Form::Nested, Form::CurveSelection] {
        bind_left_part(form, &[1, 2, 3], false).assert_native();
    }
}
