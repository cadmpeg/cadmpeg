// SPDX-License-Identifier: Apache-2.0

use super::rings_of_parts;
use crate::design::profile_select::stored_rings::{Entry, Loop, StoredRegion};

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
