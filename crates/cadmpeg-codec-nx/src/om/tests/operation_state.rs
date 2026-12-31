// SPDX-License-Identifier: Apache-2.0
//! Bounded operation-state group-table, journal, audit-trail and message entry points.

use std::collections::BTreeSet;

use crate::om::model_objects::scan_om_sections;
use crate::om::operation_chain::{operation_saves, ObjectStarts};
use crate::om::{audit_trail_rows, operation_state_group_table_before_counter_map};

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
    assert_eq!(saves, [125, 126, 127, 128]);
}

/// The numbers of an entry that is not the first one of its chain.
fn entry(save: &[u8], closing: &[u8]) -> Vec<u8> {
    let start: &[u8] = &[0xe0, 0x60, 0, 0, 0, 0xe0, 0x10, 0, 0, 0, 0x0c];
    [start, save, closing].concat()
}

/// The save number and the closing number of each audit row, and the user that
/// it keeps.
fn audit_rows(bytes: &[u8]) -> Option<Vec<(u16, u16, Option<u8>)>> {
    Some(
        audit_trail_rows(bytes, 0, bytes.len(), 0)?
            .iter()
            .map(|row| row.record())
            .map(|row| {
                (
                    row.save.number(),
                    row.closing_number.number(),
                    row.frame_selector,
                )
            })
            .collect(),
    )
}

fn journal_rows(bytes: &[u8]) -> Option<Vec<u32>> {
    let start = crate::om::operation_state_journal_start(bytes, 0)?;
    let groups =
        crate::om::operation_state_journal_groups_before_boundary(bytes, start, bytes.len(), 0)?;
    Some(
        groups
            .iter()
            .flat_map(|group| group.rows().iter().map(|row| row.save()))
            .collect(),
    )
}

#[test]
fn a_trail_goes_on_past_each_form_of_a_user_and_each_closing_number() {
    let bytes = [
        // A message of its own, whose letter starts with the marker of a time.
        &[0x41, 0x00, 0x03, 0x03, 0x05, 0xe0, 0xa0, 0x80, 0x00, 0x00][..],
        // A chain of two entries, whose last user is in the shared list.
        &[0x04, 0x00, 0x04, 0x05, 0x02, 0x00],
        &entry(&[0x02], &[0x10]),
        &entry(&[0x03], &[0x10]),
        // An own user without letters.
        &[0x04, 0x03, 0x02, 0x00, 0x00],
        &entry(&[0x04], &[0x13]),
        // A chain that has an own user with letters in front.
        &[0x04, 0x03, 0x04, b'b', b'c', 0x00, 0x04, 0x05, 0x03, 0x00],
        &entry(&[0x05], &[0x80, 0x90]),
        &entry(&[0x06], &[0x13]),
        &[0x0d, 0x06, 0x00, 0x00],
    ]
    .concat();
    assert_eq!(
        audit_rows(&bytes).unwrap(),
        [
            (1, 15, Some(2)),
            (2, 15, None),
            (3, 18, None),
            (4, 0x90, Some(3)),
            (5, 18, None)
        ]
    );
    assert_eq!(journal_rows(&bytes).unwrap(), [1, 2, 3, 4, 5]);
}

#[test]
fn the_shorts_of_an_entry_from_4096_on_have_two_bytes_behind_the_first() {
    let bytes = [
        &[0x41, 0x00, 0x03, 0x05, 0x01, 0x00, 0x04, 0x05, 0x02, 0x00][..],
        &entry(&[0x8f, 0xff], &[0x13]),
        &entry(&[0xc0, 0x10, 0x00], &[0xc0, 0x20, 0x03]),
        // Not a form of 16 bits.
        &entry(&[0xc0, 0x10, 0x01], &[0xa0, 0x00, 0x13]),
    ]
    .concat();
    assert_eq!(
        audit_rows(&bytes).unwrap(),
        [(0xfff, 18, Some(2)), (0x1000, 0x2003, None)]
    );
    assert_eq!(journal_rows(&bytes).unwrap(), [0xfff, 0x1000]);
}

#[test]
fn a_repeated_entry_ends_a_trail_and_a_falling_save_number_refuses_it() {
    const HEAD: [u8; 10] = [0x41, 0x00, 0x03, 0x05, 0x01, 0x00, 0x04, 0x05, 0x02, 0x00];
    // The time 0 is `01`. The entry has the object id and the save number of
    // the one before it.
    let repeated = [0x01, 0x01, 0x0c, 0x03, 0x13];
    let trail = |middle: &[u8]| {
        [
            &HEAD[..],
            &entry(&[0x02], &[0x13]),
            &entry(&[0x03], &[0x13]),
            middle,
            &entry(&[0x04], &[0x13]),
        ]
        .concat()
    };
    let bytes = trail(&repeated);
    assert_eq!(audit_rows(&bytes).unwrap().len(), 2);
    assert_eq!(journal_rows(&bytes).unwrap(), [1, 2]);

    let bytes = trail(&entry(&[0x02], &[0x13]));
    assert_eq!(audit_rows(&bytes), None);
    assert_eq!(journal_rows(&bytes), None);
}

const CORPUS: [&[u8]; 2] = [
    include_bytes!("../../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt"),
    include_bytes!("../../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt"),
];
const HISTORY_CLASS: &[u8] = b"UGS::CM_part";
const OCCURRENCE_CLASS: &[u8] = b"UGS::OCC_part";

/// Gives `check` the section that declares `class`, and the time, the last
/// object id and the number of each save that its first record states.
fn with_saves(file: &[u8], class: &[u8], check: impl FnOnce(&[u8], &[(u32, u32, u32)])) {
    let container = crate::container::scan_bytes(file).unwrap();
    let (_, payload) = container
        .part_entry()
        .and_then(|entry| entry.payload_in(&container.data))
        .unwrap();
    let sections = scan_om_sections(payload, 0).into_iter();
    let declares = |section: &[u8]| cadmpeg_core::bytes::find(section, class).is_some();
    let section = crate::om::unique_candidate(
        sections
            .map(|section| section.bytes)
            .filter(|section| declares(section)),
    )
    .unwrap();
    let objects = ObjectStarts::read(section).unwrap();
    let first = objects.object(0).unwrap();
    let saves: Vec<_> = audit_trail_rows(first, 0, first.len(), 0)
        .expect("the save numbers rise")
        .iter()
        .map(|row| row.record())
        .map(|row| {
            (
                row.timestamp,
                row.last_object_id.number(),
                row.save.number().into(),
            )
        })
        .collect();
    check(section, &saves);
}

#[test]
fn a_corpus_trail_has_one_row_for_each_save() {
    for (file, count, first, last) in [
        (CORPUS[0], 134, (0x47ec_cf3f, 3, 1), (0x6193_cf3e, 917, 134)),
        (CORPUS[1], 43, (0x59a7_29c9, 3, 1), (0x60d5_dab4, 5358, 43)),
    ] {
        with_saves(file, OCCURRENCE_CLASS, |_, saves| {
            assert_eq!(saves.len(), count);
            assert_eq!((saves[0], saves[count - 1]), (first, last));
            for pair in saves.windows(2) {
                assert!(pair[0].0 <= pair[1].0 && pair[0].1 <= pair[1].1);
                assert_eq!(pair[0].2 + 1, pair[1].2);
            }
        });
    }
}

#[test]
fn the_save_numbers_of_a_corpus_operation_are_in_the_trail_of_its_section() {
    const HEADER: [u8; 5] = [0x80, 0xcd, 0x01, 0x04, 0x01];
    for (file, operations, changed_later) in [(CORPUS[0], 119, 3), (CORPUS[1], 1, 0)] {
        with_saves(file, HISTORY_CLASS, |section, trail| {
            let headers: Vec<_> = section
                .windows(HEADER.len())
                .enumerate()
                .filter_map(|(at, window)| (window == HEADER).then_some(at))
                .collect();
            let saves: Vec<_> = operation_saves(section, &headers)
                .into_iter()
                .collect::<Option<_>>()
                .expect("each operation has an object of its own");
            assert_eq!(saves.len(), operations);
            let numbers: BTreeSet<_> = trail.iter().map(|(_, _, save)| *save).collect();
            assert!(saves.iter().all(|saves| {
                numbers.contains(&saves.introduced) && numbers.contains(&saves.modified)
            }));
            let later = saves
                .iter()
                .filter(|saves| saves.introduced < saves.modified);
            assert_eq!(later.count(), changed_later);
        });
    }
}
