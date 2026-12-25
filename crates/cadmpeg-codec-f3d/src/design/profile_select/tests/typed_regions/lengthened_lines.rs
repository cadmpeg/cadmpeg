// SPDX-License-Identifier: Apache-2.0
//! Stored rings of an Extrude of which a line was lengthened after the pick.

use super::ring_before_cap::{bind, line, Bound, Member, SEGMENTS};
use super::*;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_ir::report::loss::LossNote;

/// The profile loop of the rectangle of `SEGMENTS`.
const LOOP: [u64; 4] = [103, 106, 109, 112];

/// The curves around the part left of the divider 115, which ended at 109.
const LEFT_PART: [Member; 4] = [
    (103, 0, [1, 2]),
    (115, 0, [1, 1]),
    (109, 0, [2, 2]),
    (112, 0, [1, 1]),
];

/// The rectangle with its divider between `start` and `end`.
fn divided(start: (f64, f64), end: (f64, f64)) -> [(u64, SketchGeometry); 6] {
    SEGMENTS.map(|(id, from, to)| {
        let ends = if id == 115 { (start, end) } else { (from, to) };
        (id, line(ends.0, ends.1))
    })
}

/// The curves around the one region of the profile, each with its parameter
/// interval.
fn region(bound: &Bound) -> Option<Vec<(String, [f64; 2])>> {
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &bound.profile else {
        return None;
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one region: {regions:?}");
    };
    assert!(hole_boundaries.is_empty());
    Some(
        outer_boundary
            .iter()
            .map(|use_| {
                (
                    use_.entity.as_str().to_owned(),
                    use_.parameter_range.endpoints(),
                )
            })
            .collect(),
    )
}

fn holds(losses: &[LossNote], code: F3dLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.kind())
}

/// The part of the divider that bounds the region, as its lower and upper end.
fn divider_part(bound: &Bound) -> Option<[f64; 2]> {
    let id = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), 115, 0);
    let boundary = region(bound)?;
    let ends = boundary
        .iter()
        .filter(|(entity, _)| entity == id.as_str())
        .flat_map(|(_, ends)| *ends)
        .collect::<Vec<_>>();
    Some([
        ends.iter().copied().fold(f64::INFINITY, f64::min),
        ends.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    ])
}

#[test]
fn a_line_lengthened_past_a_corner_keeps_its_part_of_the_ring() {
    for (start, end, part) in [
        ((2.0, 0.0), (2.0, 6.0), [0.0, 0.5]),
        ((2.0, -3.0), (2.0, 3.0), [0.5, 1.0]),
        ((2.0, -3.0), (2.0, 6.0), [1.0 / 3.0, 2.0 / 3.0]),
    ] {
        let bound = bind(&divided(start, end), &LOOP, &LEFT_PART, false);
        let [low, high] = divider_part(&bound).unwrap_or_else(|| panic!("{:?}", bound.losses));
        assert!((low - part[0]).abs() < 1.0e-9 && (high - part[1]).abs() < 1.0e-9);
        assert!(bound.inferred);
        assert_eq!(
            bound
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::FeatureProfileLengthenedLineAssumed.kind()]
        );
    }
}

/// The count of the divider has one more piece than the line, or one less with
/// two free ends, so the divider is not a lengthened line. The other entries of
/// the ring end at two points of the divider, and one piece of it joins them.
#[test]
fn a_piece_count_that_free_ends_do_not_account_for_is_that_of_a_changed_line() {
    for (start, pieces, part) in [
        ((2.0, 0.0), [1, 3], [0.0, 0.5]),
        ((2.0, 0.0), [2, 3], [0.0, 0.5]),
        ((2.0, -3.0), [1, 2], [1.0 / 3.0, 2.0 / 3.0]),
    ] {
        let mut ring = LEFT_PART;
        ring[1].2 = pieces;
        let bound = bind(&divided(start, (2.0, 6.0)), &LOOP, &ring, false);
        let [low, high] = divider_part(&bound).unwrap_or_else(|| panic!("{:?}", bound.losses));
        assert!((low - part[0]).abs() < 1.0e-9 && (high - part[1]).abs() < 1.0e-9);
        assert!(bound.inferred);
        assert_eq!(
            bound
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::FeatureProfileChangedCurveAssumed.kind()]
        );
    }
}

/// The bottom side also has another piece count, so half of the curves of the
/// ring were changed.
#[test]
fn piece_counts_of_half_of_the_curves_keep_the_native_pick() {
    let mut ring = LEFT_PART;
    ring[0].2 = [1, 3];
    ring[1].2 = [1, 3];
    let bound = bind(&divided((2.0, 0.0), (2.0, 6.0)), &LOOP, &ring, false);
    assert_eq!(region(&bound), None);
    assert!(!holds(
        &bound.losses,
        F3dLossCode::FeatureProfileChangedCurveAssumed
    ));
}

#[test]
fn a_cap_of_the_state_after_it_comes_before_a_lengthened_line() {
    let bound = bind(&divided((2.0, 0.0), (2.0, 6.0)), &LOOP, &LEFT_PART, true);
    assert!(holds(
        &bound.losses,
        F3dLossCode::FeatureProfileAfterStateCapAssumed
    ));
    assert!(!holds(
        &bound.losses,
        F3dLossCode::FeatureProfileLengthenedLineAssumed
    ));
}

/// Bind `ring` in a Sketch of two pairs of coincident circles and the lines 205
/// and 206 from their centre to `ends`, which are past the outer pair.
fn sector(ends: [(f64, f64); 2], ring: &[Member]) -> Bound {
    let circle = |radius: f64| {
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap()).unwrap()
    };
    let shapes = [
        (201, circle(10.0)),
        (202, circle(10.0)),
        (203, circle(5.0)),
        (204, circle(5.0)),
        (205, line((0.0, 0.0), ends[0])),
        (206, line((0.0, 0.0), ends[1])),
    ];
    bind(&shapes, &[201], ring, false)
}

/// The ends of two lines around angle zero.
const AROUND_ZERO: [(f64, f64); 2] = [(16.0, -12.0), (16.0, 12.0)];

/// The ring of the part between the circles that holds angle zero. Each circle
/// counts one piece more than its two nodes give, and its piece 1 holds angle
/// zero. The members of two coincident circles name one piece.
const SECTOR: [Member; 6] = [
    (201, 0, [1, 3]),
    (202, 0, [1, 3]),
    (206, 1, [2, 2]),
    (205, 0, [2, 2]),
    (203, 1, [1, 3]),
    (204, 1, [1, 3]),
];

/// The region of `bound` has an arc of each pair of circles, which reaches
/// `half` to both sides of the angle `middle`.
fn assert_sector(bound: &Bound, middle: f64, half: f64) {
    let boundary = region(bound).unwrap_or_else(|| panic!("{:?}", bound.losses));
    let circles = boundary
        .iter()
        .filter(|(_, [from, to])| (to - from).abs() > 0.5)
        .map(|(_, [from, to])| (from.min(*to), from.max(*to)))
        .collect::<Vec<_>>();
    assert_eq!(circles.len(), 2, "{boundary:?}");
    for (from, to) in circles {
        let turn = f64::midpoint(from, to) - middle;
        assert!((to - from - 2.0 * half).abs() < 1.0e-9, "{boundary:?}");
        assert!((turn.cos() - 1.0).abs() < 1.0e-9, "{boundary:?}");
    }
    assert!(holds(
        &bound.losses,
        F3dLossCode::FeatureProfileLengthenedLineAssumed
    ));
    assert!(holds(
        &bound.losses,
        F3dLossCode::FeatureProfileCoincidentDirectionAssumed
    ));
}

#[test]
fn lengthened_lines_bound_a_part_between_two_pairs_of_coincident_circles() {
    let bound = sector(AROUND_ZERO, &SECTOR);
    assert_sector(&bound, 0.0, 0.6_f64.asin());
    assert!(holds(
        &bound.losses,
        F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed
    ));
}

/// Piece 2 of 3 between two nodes above the centre has the same ends with a
/// further node at angle zero and with one at angle pi, so the reading does not
/// need the node at angle pi.
#[test]
fn a_circle_piece_that_a_node_at_angle_zero_explains_assumes_no_node_at_pi() {
    let mut ring = SECTOR;
    for index in [0, 1, 4, 5] {
        ring[index].2 = [2, 3];
    }
    let bound = sector([(16.0, 12.0), (-16.0, 12.0)], &ring);
    assert_sector(&bound, std::f64::consts::FRAC_PI_2, 0.8_f64.asin());
    assert!(!holds(
        &bound.losses,
        F3dLossCode::FeatureProfileCoincidentCirclePieceAssumed
    ));
}

/// The lines run in the other direction, or the circles name a piece that ends
/// at the assumed node, so the ring does not close.
#[test]
fn a_ring_of_lengthened_lines_that_does_not_close_keeps_the_native_pick() {
    let mut turned = SECTOR;
    turned[2].1 = 0;
    turned[3].1 = 1;
    let mut other_piece = SECTOR;
    for index in [0, 1, 4, 5] {
        other_piece[index].2 = [2, 3];
    }
    for members in [turned, other_piece] {
        let bound = sector(AROUND_ZERO, &members);
        assert_eq!(region(&bound), None);
        assert!(!holds(
            &bound.losses,
            F3dLossCode::FeatureProfileLengthenedLineAssumed
        ));
    }
}
