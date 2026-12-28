// SPDX-License-Identifier: Apache-2.0
use crate::carchive::rules::feature::{fillet_tail, FILLET_END, FILLET_END_HEAD};
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;

/// A radius entry of `swVersion` 5000: its two words, its radius, an edge whose component names
/// no entity, and the 58 zero bytes after the edge.
fn entry() -> Vec<u8> {
    let mut bytes = vec![0; 8];
    bytes.extend(0.002_f64.to_le_bytes());
    bytes.extend([1, 0x80, 2, 0x80]);
    let mut component = [0; 43];
    component[0] = 2;
    bytes.extend(component);
    bytes.extend([0; 1 + 2]);
    bytes.extend([0; 58]);
    bytes
}

/// The edges of all entries take map indices, and the end block stands behind the last entry.
#[test]
fn a_fillet_of_version_5000_reads_every_entry_with_a_short_tail() {
    let classes = [(1, "moCompEdge_c".into()), (2, "moUnitComponent_c".into())];
    for count in 1..=3 {
        let entries = entry().repeat(count);
        let mut bytes = entries.clone();
        bytes.extend(&FILLET_END[..FILLET_END_HEAD]);
        bytes.extend([1, 0x80]);
        let classes = HashMap::from(classes.clone());
        let read = read_with_classes(&bytes, classes, 20, Some(5000), |reader| {
            let count = u32::try_from(count).expect("a small count");
            fillet_tail::read_entries(reader, count)
                .map(|()| (reader.p, reader.counter, fillet_tail::short_end_len(reader)))
        });
        let objects = 2 * u32::try_from(count).expect("a small count");
        assert_eq!(
            read,
            Ok((entries.len(), 20 + objects, Some(FILLET_END_HEAD)))
        );
    }
}
