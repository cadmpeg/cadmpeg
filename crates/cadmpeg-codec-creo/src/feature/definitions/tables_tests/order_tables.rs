// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::order_table;
use crate::feature::definitions::positional_order_table;
use crate::feature::definitions::FeatureOrderTable;

/// The named and the unnamed table with one first row, and the offset of that
/// row in each.
fn tables(count: u8, first: [u8; 3], later: &[u8]) -> [(FeatureOrderTable, usize); 2] {
    let mut named = b"order_table\0\xf8".to_vec();
    named.push(count);
    named.extend_from_slice(b"\xf7\x42\xfb\xe2\xe0\x01");
    let named_row = named.len();
    for (label, value) in [b"ext_id\0".as_slice(), b"int_id\0", b"bitmask\0"]
        .into_iter()
        .zip(first)
    {
        if named.len() > named_row {
            named.extend_from_slice(b"\xe0\x01");
        }
        named.extend_from_slice(label);
        named.push(value);
    }
    let mut unnamed = b"\xf8".to_vec();
    unnamed.push(count);
    unnamed.extend_from_slice(b"\xf7\x42\xfb\xe2\xf7\x43");
    let unnamed_row = unnamed.len();
    unnamed.extend_from_slice(&first);
    for payload in [&mut named, &mut unnamed] {
        payload.extend_from_slice(b"\xf1\xf7\x42\xe2");
        payload.extend_from_slice(later);
        payload.extend_from_slice(b"\xe0\x01order_rg_united\0");
    }
    [
        (
            order_table(&named, 0, named.len()).expect("named order table"),
            named_row,
        ),
        (
            positional_order_table(&unnamed, 0, unnamed.len(), 0x42).expect("unnamed order table"),
            unnamed_row,
        ),
    ]
}

#[test]
fn the_first_order_row_joins_its_pair() {
    for (table, first_offset) in tables(3, [4, 0, 2], b"\x05\x01\x00\xe2\x13\x07\x01\xe2") {
        assert!(table.is_complete());
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[0].bitmask, 2);
        assert_eq!(table.rows[0].offset, first_offset);
        for (external_id, internal_id) in [(4, 0), (5, 1), (19, 7)] {
            assert_eq!(table.internal_id(external_id), Some(internal_id));
            assert_eq!(table.external_id(internal_id), Some(external_id));
        }
    }
}

#[test]
fn a_declared_count_of_one_states_only_the_first_order_row() {
    for (table, _) in tables(1, [4, 0, 14], b"") {
        assert!(table.is_complete());
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.internal_id(4), Some(0));
        assert_eq!(table.external_id(0), Some(4));
    }
}

#[test]
fn a_later_order_row_can_repeat_the_first_pair_with_a_different_bitmask() {
    for (table, _) in tables(3, [8, 3, 34], &[8, 3, 4, 0xe2, 9, 4, 0, 0xe2]) {
        assert!(table.is_complete());
        assert_eq!(table.internal_id(8), Some(3));
        assert_eq!(table.external_id(3), Some(8));
    }
}

#[test]
fn a_duplicate_or_contradicted_first_order_row_leaves_the_table_incomplete() {
    for later in [[8, 3, 34], [8, 4, 0], [9, 3, 0]] {
        let mut tail = later.to_vec();
        tail.push(0xe2);
        for (table, _) in tables(2, [8, 3, 34], &tail) {
            assert!(!table.is_complete());
            assert_eq!(table.rows.len(), 1);
            assert_eq!(table.internal_id(8), None);
            assert_eq!(table.external_id(3), None);
        }
    }
}

#[test]
fn a_null_field_in_the_first_order_row_leaves_the_table_incomplete() {
    for null_field in 0..3 {
        let mut first = [4, 0, 2];
        first[null_field] = 0xf6;
        for (table, _) in tables(2, first, b"\x05\x01\x00\xe2") {
            assert!(!table.is_complete());
            assert_eq!(table.rows.len(), 1);
            assert_eq!(table.rows[0].external_id, 5);
            assert_eq!(table.internal_id(5), None);
        }
    }
}

#[test]
fn order_table_keeps_complete_rows_when_last_row_crosses_end() {
    let mut payload = b"order_table\0\xf8\x03\xf7\x42\xfb\xe2\xe0\x01\
        ext_id\0\x04\xe0\x01int_id\0\x00\xe0\x01bitmask\0\x02\
        \xf1\xf7\x42\xe2\
        \x05\x01\x00\xe2\
        \x06\x02\x80"
        .to_vec();
    let end = payload.len();
    payload.push(0x01); // completes 0x80 0x01 only past `end`
    let table = order_table(&payload, 0, end).expect("order table retains complete rows");
    assert_eq!(table.rows.len(), 2);
    assert!(!table.is_complete());
}

#[test]
fn order_table_ending_short_at_f2_f7_stays_incomplete() {
    let payload = b"order_table\0\xf8\x03\xf7\x42\xfb\xe2\xe0\x01\
        ext_id\0\x04\xe0\x01int_id\0\x00\xe0\x01bitmask\0\x02\
        \xf1\xf7\x42\xe2\
        \x05\x01\x00\xf2\xf7\x44";
    let table = order_table(payload, 0, payload.len()).expect("order table");
    assert_eq!(table.rows.len(), 2);
    assert!(!table.is_complete());
}
