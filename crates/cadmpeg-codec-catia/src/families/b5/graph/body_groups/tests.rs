// SPDX-License-Identifier: Apache-2.0
use std::collections::HashSet;

use crate::families::b5::graph::{select_object_stream_population, ObjectStreamSelection};
use crate::test_support::test_b5::{
    append_b5_record, b5_closed_triangle_stream_with_native_vertex_chain, b5_object_ref,
};

const FACE: u32 = 500;

fn references(ids: &[u32]) -> Vec<u8> {
    let count = 0x80 + u8::try_from(ids.len()).expect("one-byte count");
    let mut payload = vec![count];
    payload.extend(ids.iter().copied().flat_map(b5_object_ref));
    payload
}

fn select(streams: &[Vec<u8>], shown: &[u32]) -> Option<(Vec<u8>, Vec<super::B5BodyGroup>)> {
    let shown = shown.iter().copied().collect::<HashSet<_>>();
    match select_object_stream_population(streams, &shown, None) {
        ObjectStreamSelection::Selected { source, groups, .. } => Some((source, groups)),
        _ => None,
    }
}

#[test]
fn groups_sharing_a_long_roster_chain_stop_at_the_read_budget() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    let chain = 200_u32;
    let mut previous = FACE;
    for step in 0..chain {
        let roster = 1_000 + step;
        append_b5_record(&mut bytes, 0x60, roster, &references(&[previous]));
        previous = roster;
    }
    // Keep one shown group pointing at the shared chain and many more sharing it.
    let first_shown = 10_000;
    for offset in 0..200_u32 {
        append_b5_record(
            &mut bytes,
            0x5b,
            first_shown + offset,
            &references(&[previous]),
        );
    }
    let shown = (first_shown..first_shown + 200).collect::<Vec<_>>();
    let (_, groups) = select(&[bytes], &shown).expect("one topology run");
    assert!(!groups.is_empty());
    assert!(groups[0].complete);
    assert!(groups.len() < 200);
    assert!(groups.last().is_some_and(|group| !group.complete) || groups.len() < 200);
}
