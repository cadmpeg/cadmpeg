// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the label table of an `EXTRUDE` payload.

use super::{extrude_labels, ExtrudeLabels, ROW_CLASS, TABLE_CLASS};
use crate::om::TypeDefinition;

fn types() -> [TypeDefinition<'static>; 2] {
    [TABLE_CLASS, ROW_CLASS].map(|name| TypeDefinition {
        offset: 0,
        name,
        registry_tail: &[],
    })
}

/// A table of two rows with a curve, one row without and one loop.
const TABLE: [u8; 37] = [
    0x01, 0x00, 0x00, 0x01, // the class of the table
    0x01, 0x03, // two rows
    0x02, 0x01, 0x02, 0x80, 0xbe, 0xf0, 0x11, // label 190, curve 11
    0x02, 0x01, 0x02, 0x47, 0xf1, 0x01, 0x12, // label 70, curve 112
    0x01, 0x02, // one row
    0x02, 0x01, 0x02, 0x79, 0xff, // label 120, no curve
    0x00, 0x00, // two empty lists
    0x01, 0x02, // one loop
    0x07, 0x01, 0x03, 0xf0, 0x11, 0xf1, // its curves
];
const TABLE_END: [u8; 8] = [0x01, 0x12, 0x01, 0x03, 0x79, 0x80, 0x82, 0x00];

#[test]
fn the_table_gives_the_sides_and_the_loops() {
    let payload = [&[0x44; 9][..], &TABLE, &TABLE_END, &[0x01, 0x80]].concat();
    assert_eq!(
        extrude_labels(&payload, &types()),
        Some(ExtrudeLabels {
            sides: vec![(190, 0x11), (70, 0x112)],
            loops: vec![vec![0x11, 0x112]],
        })
    );
}

#[test]
fn a_table_of_another_class_or_without_its_end_is_none() {
    let mut payload = [&TABLE[..], &TABLE_END].concat();
    assert_eq!(
        extrude_labels(&payload[..payload.len() - 1], &types()),
        None
    );
    payload[3] = 0x02;
    assert_eq!(extrude_labels(&payload, &types()), None);
}
