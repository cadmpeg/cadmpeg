// SPDX-License-Identifier: Apache-2.0

use super::{hole_rings, named_shares, Entry, Loop, StoredRegion};
use std::collections::{BTreeMap, BTreeSet};

fn ring(outer: bool, curves: &[u64]) -> Loop {
    let entries = curves.iter().map(|primary_id| Entry {
        primary_id: *primary_id,
        secondary_id: 0,
        reversed: false,
        piece: [1, 1],
    });
    Loop {
        entries: entries.collect(),
        outer,
    }
}

#[test]
fn a_hole_ring_that_is_an_exterior_ring_too_bounds_a_picked_region() {
    let holes = |further: Vec<Vec<Loop>>, second: &[u64]| {
        let around = StoredRegion {
            first: vec![ring(true, &[31, 34]), ring(false, &[41, 47, 44])],
            further,
        };
        let beside = StoredRegion {
            first: vec![ring(true, second)],
            further: Vec::new(),
        };
        hole_rings(&[around, beside])
    };
    let hole = BTreeSet::from([(41, 0), (44, 0), (47, 0)]);
    assert_eq!(holes(Vec::new(), &[41, 44]), [hole.clone()]);
    assert_eq!(holes(vec![vec![ring(false, &[41])]], &[52]), [hole]);
    assert!(holes(Vec::new(), &[44, 41, 47]).is_empty());
    assert!(holes(vec![vec![ring(true, &[47, 44, 41])]], &[52]).is_empty());
}

/// The rings of the parts name the sides of the area. The first region repeats
/// their curves, so it counts only without parts.
#[test]
fn a_ring_names_the_part_of_a_curve_that_its_entry_counts() {
    let entry = |primary_id, reversed, piece| Entry {
        primary_id,
        secondary_id: 0,
        reversed,
        piece,
    };
    let own = Loop {
        entries: vec![entry(31, false, [1, 1]), entry(34, true, [2, 4])],
        outer: true,
    };
    let part = Loop {
        entries: vec![
            entry(31, false, [1, 2]),
            entry(31, true, [2, 2]),
            entry(31, false, [2, 2]),
        ],
        outer: true,
    };
    let region = |further| StoredRegion {
        first: vec![own.clone()],
        further,
    };
    assert_eq!(
        named_shares(&[region(Vec::new())]),
        BTreeMap::from([((31, 0), [1.0, 0.0]), ((34, 0), [0.0, 0.25])])
    );
    assert_eq!(
        named_shares(&[region(vec![vec![part]])]),
        BTreeMap::from([((31, 0), [1.0, 0.5])])
    );
}
