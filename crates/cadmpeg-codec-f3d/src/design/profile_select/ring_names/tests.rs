// SPDX-License-Identifier: Apache-2.0

use super::{hole_rings, rings_of_parts, Entry, Loop, StoredRegion};
use std::collections::BTreeSet;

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
fn a_hole_ring_around_a_picked_exterior_ring_bounds_a_picked_region() {
    let holes = |further: Vec<Vec<Loop>>, second: &[u64]| {
        let around = StoredRegion {
            first: vec![ring(true, &[31, 34]), ring(false, &[41, 47, 44])],
            further,
        };
        let beside = StoredRegion {
            first: vec![ring(true, second)],
            further: Vec::new(),
        };
        hole_rings(&[around, beside], |(name, _)| name != 60)
    };
    let hole = BTreeSet::from([(41, 0), (44, 0), (47, 0)]);
    assert_eq!(
        holes(Vec::new(), &[41, 44, 52]),
        std::slice::from_ref(&hole)
    );
    assert_eq!(holes(vec![vec![ring(false, &[41])]], &[52]), [hole]);
    // The Sketch no longer holds curve 60.
    for picked in [&[44, 41, 47][..], &[44, 41, 60], &[41, 44]] {
        assert!(holes(Vec::new(), picked).is_empty(), "{picked:?}");
    }
    assert!(holes(vec![vec![ring(true, &[47, 44, 41])]], &[52]).is_empty());
}

/// The first region repeats the curves of its parts, so it counts only without
/// parts.
#[test]
fn the_rings_of_the_parts_stand_for_the_first_region() {
    let own = ring(true, &[31, 34]);
    let part = ring(true, &[31]);
    let hole = ring(false, &[47]);
    let rings = |further: Vec<Vec<Loop>>| {
        let region = StoredRegion {
            first: vec![own.clone()],
            further,
        };
        rings_of_parts(&[region]).cloned().collect::<Vec<_>>()
    };
    assert_eq!(rings(Vec::new()), std::slice::from_ref(&own));
    let further = vec![vec![part.clone(), hole.clone()], vec![part.clone()]];
    assert_eq!(rings(further), [part.clone(), hole, part]);
}
