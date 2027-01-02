// SPDX-License-Identifier: Apache-2.0
//! Regions without work for the step that the stored rings pick or leave out.

use super::{
    block, body, lines, names, regions_by, unread, AsmHistoricalTopology, SketchProfileRegion,
    Undecided, UNREAD,
};
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::ring_names::RingNames;
use crate::design::sketches::SketchEntityUse;
use crate::test_support::extrusion::travel;
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::BTreeSet;

/// A curve with its traversal flag, its piece ordinal, and its piece count.
type Member = (&'static str, bool, [u32; 2]);

type Shown = Option<(BTreeSet<BTreeSet<String>>, usize)>;

/// The rings of the first, second, and fourth of four cells. The bottom line
/// runs from the first cell to the last one, the top line back, and the lines
/// between the cells run upwards.
const FIRST: [Member; 4] = [
    ("bottom", false, [1, 2]),
    ("one", false, [1, 1]),
    ("top", false, [2, 2]),
    ("left", false, [1, 1]),
];
const SECOND: [Member; 4] = [
    ("bottom", false, [2, 3]),
    ("two", false, [1, 1]),
    ("top", false, [2, 3]),
    ("one", true, [1, 1]),
];
const FOURTH: [Member; 4] = [
    ("bottom", false, [2, 2]),
    ("right", false, [1, 1]),
    ("top", false, [1, 2]),
    ("three", true, [1, 1]),
];

/// The regions of a Cut that takes the second and the fourth cell, while the
/// first and the third one lie over air, with the number of regions that the
/// rings rule out.
fn cut(rings: &[[Member; 4]]) -> Shown {
    cut_beside(rings, 0.0)
}

/// As [`cut`], with a square whose left side is at `square`, unless this is 0.
fn cut_beside(rings: &[[Member; 4]], square: f64) -> Shown {
    cut_by(rings, square, Undecided::Refused)
}

/// As [`cut_beside`], with the given reading of the regions that the rings
/// decide neither way.
fn cut_by(rings: &[[Member; 4]], square: f64, undecided: Undecided) -> Shown {
    let blocks = [
        block(10, [3.0, 6.0], -1.0, 2.0),
        block(11, [9.0, 12.0], -1.0, 2.0),
    ];
    cut_between(rings, square, undecided, [body(&blocks), body(&[])])
}

fn cut_between(
    rings: &[[Member; 4]],
    square: f64,
    undecided: Undecided,
    states: [AsmHistoricalTopology; 2],
) -> Shown {
    let mut entities = lines(&[
        ("bottom", (0.0, 0.0), (12.0, 0.0)),
        ("right", (12.0, 0.0), (12.0, 1.0)),
        ("top", (12.0, 1.0), (0.0, 1.0)),
        ("left", (0.0, 1.0), (0.0, 0.0)),
        ("one", (3.0, 0.0), (3.0, 1.0)),
        ("two", (6.0, 0.0), (6.0, 1.0)),
        ("three", (9.0, 0.0), (9.0, 1.0)),
    ]);
    if square > 0.0 {
        let [low, high] = [square, square + 0.5];
        entities.extend(lines(&[
            ("square-bottom", (low, 0.25), (high, 0.25)),
            ("square-right", (high, 0.25), (high, 0.75)),
            ("square-top", (high, 0.75), (low, 0.75)),
            ("square-left", (low, 0.75), (low, 0.25)),
        ]));
    }
    let named = entities
        .iter()
        .map(|entity| (entity.id().clone(), entity.geometry.clone()))
        .collect();
    let parts = rings.iter().map(|ring| {
        let entries = ring.iter().map(|(name, reversed, piece)| {
            let entity = SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap();
            let use_ = SketchEntityUse {
                entity,
                reversed: *reversed,
            };
            (use_, *piece)
        });
        entries.collect()
    });
    let rings = RingNames::new(named, FastSet::default()).with_parts(parts.collect());
    let states = states.map(|topology| (topology, Vec::new()));
    let through = travel(
        DesignExtrudeOperation::Cut,
        TravelSides::One(TravelEnd::ThroughAll),
    );
    let (regions, ruled_out) = regions_by(
        &entities,
        states.into(),
        &through,
        (Some(&rings), undecided),
    )?;
    let curves = regions.iter().map(|region| {
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
            panic!("trimmed region");
        };
        names(outer_boundary.as_slice())
    });
    Some((curves.collect(), ruled_out))
}

fn with_top_and_bottom(mut ring: [Member; 4], pieces: [[u32; 2]; 2]) -> [Member; 4] {
    ring[0].2 = pieces[0];
    ring[2].2 = pieces[1];
    ring
}

/// The rings around the second and the fourth cell name pieces of the two long
/// sides of the third one, and none of these pieces is at the third cell.
#[test]
fn a_region_over_air_is_picked_when_the_rings_run_around_it() {
    let cells = [FIRST, SECOND, FOURTH];
    let picked = cells.map(|ring| BTreeSet::from(ring.map(|(name, ..)| name.to_owned())));
    assert_eq!(cut(&cells), Some((BTreeSet::from(picked), 1)));
}

/// A block beside the Sketch has a face without a box. No face then shows that
/// the first cell lies over air.
#[test]
fn rings_pick_no_region_under_an_unread_face() {
    let beside = block(13, [-3.0, -1.0], -1.0, 2.0);
    let blocks = [
        block(10, [3.0, 6.0], -1.0, 2.0),
        block(11, [9.0, 12.0], -1.0, 2.0),
        beside,
    ];
    let cells = [FIRST, SECOND, FOURTH];
    let read = [body(&blocks), body(&[beside])];
    assert!(cut_between(&cells, 0.0, Undecided::Refused, read).is_some());
    let hidden = [unread(&blocks, UNREAD), unread(&[beside], UNREAD)];
    assert_eq!(cut_between(&cells, 0.0, Undecided::Refused, hidden), None);
}

#[test]
fn rings_that_run_around_no_region_over_air_state_no_profile() {
    assert_eq!(cut(&[SECOND, FOURTH]), None);
    assert_eq!(cut(&[]), None);
}

/// The flags of the ring around the first cell give the area to its outside.
#[test]
fn a_region_that_the_rings_name_from_the_wrong_side_stays_open() {
    let against = FIRST.map(|(name, reversed, piece)| (name, !reversed, piece));
    assert_eq!(cut(&[against, SECOND, FOURTH]), None);
}

/// The long sides have another number of pieces in the ring than it counts, so
/// only the short sides of the first cell are named.
#[test]
fn a_region_with_unread_long_sides_stays_open() {
    let changed = with_top_and_bottom(FIRST, [[1, 3], [3, 3]]);
    assert_eq!(cut(&[changed, SECOND, FOURTH]), None);
}

/// The ring around the second cell gives the area at its border to the first
/// cell too, so no ring gives it to the second cell, which the Cut changes.
#[test]
fn a_border_of_two_picked_regions_that_names_one_of_them_leaves_the_pick_open() {
    let mut turned = SECOND;
    turned[3].1 = false;
    assert_eq!(cut(&[FIRST, turned, FOURTH]), None);
}

/// The square is later than the rings, so it was a part of the third cell.
#[test]
fn a_part_of_a_region_that_is_not_picked_is_not_picked_either() {
    let cells = [FIRST, SECOND, FOURTH];
    let picked = cells.map(|ring| BTreeSet::from(ring.map(|(name, ..)| name.to_owned())));
    assert_eq!(cut_beside(&cells, 7.0), Some((BTreeSet::from(picked), 2)));
}

/// The square is a hole of the first cell, which only the rings show as picked.
#[test]
fn the_hole_of_a_region_that_the_rings_pick_is_not_picked() {
    let hole = ["square-bottom", "square-right", "square-top", "square-left"]
        .map(|name| (name, true, [1, 1]));
    let cells = [FIRST, SECOND, FOURTH];
    let picked = cells.map(|ring| BTreeSet::from(ring.map(|(name, ..)| name.to_owned())));
    let rings = [FIRST, SECOND, FOURTH, hole];
    assert_eq!(cut_beside(&rings, 1.0), Some((BTreeSet::from(picked), 2)));
}

#[test]
fn a_region_with_a_named_side_and_none_against_it_is_assumed_to_be_picked() {
    let changed = with_top_and_bottom(FIRST, [[1, 3], [3, 3]]);
    let cells = [FIRST, SECOND, FOURTH];
    let picked = cells.map(|ring| BTreeSet::from(ring.map(|(name, ..)| name.to_owned())));
    assert_eq!(
        cut_by(&[changed, SECOND, FOURTH], 0.0, Undecided::Assumed),
        Some((BTreeSet::from(picked), 1))
    );
}

/// The left line bounds the first cell alone, and its ring gives the area to the
/// outside of the cell.
#[test]
fn a_region_that_the_rings_name_from_the_wrong_side_is_not_assumed() {
    let against = FIRST.map(|(name, reversed, piece)| (name, !reversed, piece));
    assert_eq!(
        cut_by(&[against, SECOND, FOURTH], 0.0, Undecided::Assumed),
        None
    );
}
