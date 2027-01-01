// SPDX-License-Identifier: Apache-2.0
//! Relation rows and the lines of section references.

use crate::feature::definitions::{
    positional_relation_table, positional_section_3d, relation_table, FeatureSectionReferenceLine,
    ReferencePlanes, SectionReferenceSegment,
};
use crate::scalar::ScalarCache;

const DISTANCE: &[u8] = b"\x05\x06\xf6\xe4\x00\xe6\x0f\x10\x0f\xe4\x01\x02\x00";
const TERMINAL: &[u8] = b"\x36\x00\x00\xe6\x00\xe6\x0f\xe6\x01\xf6\x18";

fn relation_ids(payload: &[u8]) -> (u32, Vec<u32>) {
    let table = positional_relation_table(payload, 0, payload.len(), 0x6a).expect("relation table");
    (
        table.declared_count,
        table.rows.iter().map(|row| row.relation_id).collect(),
    )
}

fn three_relations(first_id: u8, after: &[u8]) -> Vec<u8> {
    let mut payload = b"\xf8\x03\xf7\x6a\xfb\xe2\xf7\x6b".to_vec();
    payload.extend_from_slice(&[first_id, 1]);
    payload.extend_from_slice(DISTANCE);
    payload.extend_from_slice(b"\xf1\xf7\x6a\xe2\x35\x01");
    payload.extend_from_slice(DISTANCE);
    payload.push(0xe2);
    payload.extend_from_slice(TERMINAL);
    payload.extend_from_slice(after);
    payload
}

#[test]
fn a_positional_relation_table_has_its_first_and_its_last_row() {
    for after in [b"\xf2".as_slice(), b"\xf8", b"\xe0\x01", b"\xe2", b""] {
        let payload = three_relations(0x34, after);
        assert_eq!(relation_ids(&payload), (3, vec![0x34, 0x35, 0x36]));
        let table =
            positional_relation_table(&payload, 0, payload.len(), 0x6a).expect("relation table");
        assert_eq!(
            table
                .rows
                .iter()
                .map(crate::feature::definitions::FeatureRelation::is_terminal)
                .collect::<Vec<_>>(),
            [false, false, true]
        );
    }
}

#[test]
fn an_unreadable_first_relation_row_is_a_missing_row() {
    let payload = three_relations(0xf5, b"\xf2");
    assert_eq!(relation_ids(&payload), (3, vec![0x35, 0x36]));
}

#[test]
fn a_relation_table_of_one_row_has_that_row() {
    let mut payload = b"\xf8\x01\xf7\x6a\xfb\xe2\xf7\x6b".to_vec();
    payload.extend_from_slice(TERMINAL);
    payload.push(0xf8);
    assert_eq!(relation_ids(&payload), (1, vec![0x36]));
}

#[test]
fn the_labeled_first_relation_row_needs_each_field() {
    let row = b"relat_ptr\0\xf8\x01\xf7\x6a\xfb\xe2\
        \xe0\x01id\0\x33\xe0\x01used\0\x01\
        \xe0\x01a\0\xf8\x04\x05\x06\xf6\xe4\xe0\x01b\0\xf8\x04\x01\x01\x00\xe4\
        \xe0\x02c\0\xf8\x04\x0f\x10\x0f\xe4\xe0\x01sign\0\xf6\
        \xe0\x01idim\0\x02\xe0\x01type\0\x00";
    let table = relation_table(row, 0, row.len()).expect("relation table");
    let [relation] = table.rows.as_slice() else {
        panic!("one relation row");
    };
    assert_eq!(
        (relation.relation_id, relation.used, relation.sign),
        (0x33, 1, -1)
    );
    assert_eq!(relation.dimension_id, Some(2));
    assert_eq!(relation.relation_type, 0);
    assert_eq!(
        relation.operand_vectors,
        Some([
            [Some(5), Some(6), None, Some(1)],
            [Some(1), Some(1), Some(0), Some(1)],
            [Some(15), Some(16), Some(15), Some(1)],
        ])
    );

    let without_type = row.len() - b"\xe0\x01type\0\x00".len();
    let table = relation_table(row, 0, without_type).expect("relation table");
    assert_eq!((table.declared_count, table.rows.len()), (1, 0));
}

/// A section placement with one reference row, whose first six integers join
/// the segment field 4.
fn reference_line(tail: &[u8]) -> Option<FeatureSectionReferenceLine> {
    let mut payload = b"\x07S2D0001\0\x01\x00\xe1\x00\x05\x00\
        \xf8\x01\xf7\x77\xfb\xe2\xf7\x78\x06\x02\x07\x04\x00\x00"
        .to_vec();
    payload.extend_from_slice(tail);
    let cache = ScalarCache::from_section(&payload);
    let section = positional_section_3d(&payload, 0, payload.len(), &cache).expect("placement");
    let ReferencePlanes::Positional(rows) = section.reference_planes else {
        panic!("positional reference rows");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].segment_id, Some(4));
    rows[0].line
}

#[test]
fn a_section_reference_reads_the_line_of_its_segment() {
    // (2, -100, 0) and (2, 100, 0).
    let line = b"\xe3\xf6\xc0\x80\x02\xe2\x08\
        \x2f\x00\x00\x48\x59\x00\x18\x2f\x00\x00\x2f\x59\x00\x18\xf1";
    let ends = [[2.0, -100.0], [2.0, 100.0]];
    assert_eq!(
        reference_line(line),
        Some(FeatureSectionReferenceLine {
            segment: SectionReferenceSegment::RowOrdinal(4),
            ends,
        })
    );
    let mut seventh_integer = vec![0x00];
    seventh_integer.extend_from_slice(line);
    assert_eq!(
        reference_line(&seventh_integer),
        Some(FeatureSectionReferenceLine {
            segment: SectionReferenceSegment::ExternalId(4),
            ends,
        })
    );
}

#[test]
fn a_section_reference_of_another_kind_has_no_line() {
    let other_kind = b"\xe3\xf6\xc0\x80\x01\xe2\x08\
        \x2f\x00\x00\x48\x59\x00\x18\x2f\x00\x00\x2f\x59\x00\x18\xf1";
    let five_scalars = b"\xe3\xf6\xc0\x80\x02\xe2\x08\
        \x2f\x00\x00\x48\x59\x00\x18\x2f\x00\x00\x2f\x59\x00\xf1";
    assert_eq!(reference_line(other_kind), None);
    assert_eq!(reference_line(five_scalars), None);
}
