// SPDX-License-Identifier: Apache-2.0
//! Bounded operation-state group-table, journal, audit-trail and message entry points.

use crate::om::operation_state_group_table_before_counter_map;

#[test]
fn operation_state_group_table_handles_a_long_adjacent_group_run() {
    const GROUP_COUNT: usize = 4096;
    let mut bytes = Vec::with_capacity(GROUP_COUNT * 3 + 12);
    for _ in 0..GROUP_COUNT {
        bytes.extend([0x01, 0x00, 0x00]);
    }
    let map_start = bytes.len();
    bytes.extend([0x05, 0x01, 0x00, 0x01, 0x01, 0x4e]);
    bytes.extend([0x05, 0x02, 0x01, 0x01, 0x01, 0x4e]);

    let table = cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| operation_state_group_table_before_counter_map(ctx, &bytes, map_start, 0),
    )
    .unwrap()
    .expect("long adjacent group run");
    assert_eq!(table.groups().len(), GROUP_COUNT);
    assert_eq!(table.offset(), 0);
    assert_eq!(table.end_offset(), map_start);
    assert!(table.trailing_bytes().is_empty());
}

#[test]
fn a_journal_goes_on_past_the_last_save_of_one_byte() {
    let row = |save: &[u8]| {
        [
            &[0xe0, 0x60, 0, 0, 0, 0xe0, 0x10, 0, 0, 0, 0x0c][..],
            save,
            &[0x13],
        ]
        .concat()
    };
    let rows = [&[0x7e][..], &[0x7f], &[0x80, 0x7f], &[0x80, 0x80]].map(row);
    let bytes = [&[0x04, 0x05, 0x03, 0x00][..], &rows.concat()].concat();
    let groups =
        crate::om::operation_state_journal_groups_before_boundary(&bytes, 0, bytes.len(), 0)
            .expect("the save numbers rise");
    let saves: Vec<_> = groups
        .iter()
        .flat_map(|group| group.rows().iter().map(|row| row.save()))
        .collect();
    assert_eq!(saves, [125, 126, 127, 128].map(Some));
}
