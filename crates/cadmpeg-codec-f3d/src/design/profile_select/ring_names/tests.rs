// SPDX-License-Identifier: Apache-2.0

use super::{hole_rings, Entry, Loop, StoredRegion};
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
