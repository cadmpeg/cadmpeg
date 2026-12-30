// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::{lost_selections, Selections};
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::lost_reference_records::{marker_payload, status_payload, REFERENCE_TYPE};
use crate::test_support::{indexed_header, optional_reference};

const SELECTION: u32 = 6200;
const STATUS: u32 = SELECTION + 2;
const LOST: u32 = 6240;
const SEPARATE: u32 = 6250;
const OTHER_TYPE: &str = "11111111-2222-3333-4444-555555555555";

fn record(bytes: &mut Vec<u8>, class_tag: [u8; 3], record_index: u32, payload: &[u8]) {
    indexed_header(bytes, class_tag, record_index);
    bytes.extend_from_slice(payload);
}

/// A selection record without a tail, its status record, and one record that
/// stores `marker`.
fn stream(status: &[u8], marker: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    record(&mut bytes, *b"301", SELECTION, &[0; 10]);
    record(&mut bytes, *b"302", SELECTION, &[]);
    record(&mut bytes, *b"303", SELECTION + 1, &[0; 10]);
    record(&mut bytes, *b"304", STATUS, status);
    record(&mut bytes, *b"305", LOST, &marker_payload(marker));
    indexed_header(&mut bytes, *b"306", LOST + 1);
    bytes
}

fn lost(bytes: &[u8]) -> Selections<&str> {
    lost_selections(bytes, &indexed_record_offsets_for_test(bytes))
}

#[test]
fn a_status_record_names_the_lost_reference_of_its_selection_in_both_spellings() {
    let typed = Some(REFERENCE_TYPE.0);
    for (marker, type_guid) in [
        ("BODY_REFERENCE_LOST", None),
        ("FACE_REFERENCE_LOST", None),
        ("EDGE_REFERENCE_LOST", None),
        ("PROFILE_REFERENCE_LOST", typed),
        ("ENTITY_REFERENCE_LOST_USE_CACHE", None),
        ("ENTITY_REFERENCE_LOST_USE_CACHE", typed),
    ] {
        let bytes = stream(&status_payload(&[LOST], type_guid), marker);
        let expected = Selections::from([(SELECTION, BTreeSet::from([marker]))]);
        assert_eq!(lost(&bytes), expected, "{marker} {type_guid:?}");
    }
}

#[test]
fn a_status_record_without_a_lost_reference_states_none() {
    let marker = "FACE_REFERENCE_LOST";
    for (case, status) in [
        ("no references", status_payload(&[], None)),
        ("an absent record", status_payload(&[LOST + 9], None)),
        (
            "a reference of another type",
            status_payload(&[LOST], Some(OTHER_TYPE)),
        ),
    ] {
        assert!(lost(&stream(&status, marker)).is_empty(), "{case}");
    }
    let mut without_word = status_payload(&[LOST], None);
    without_word.truncate(without_word.len() - 4);
    assert!(lost(&stream(&without_word, marker)).is_empty());
    for marker in [
        "MULTIPLE_TARGET_ERROR",
        "SNAPSHOT_NOTHING_CHANGE",
        "TARGET_OCCURRENCE_LOST",
    ] {
        let bytes = stream(&status_payload(&[LOST], None), marker);
        assert!(lost(&bytes).is_empty(), "{marker}");
    }
}

#[test]
fn a_separate_status_record_belongs_to_the_selection_that_names_it() {
    let marker = "FACE_REFERENCE_LOST";
    for (type_guid, flags) in [
        (None, &[1, 0, 0][..]),
        (None, &[1, 0]),
        (Some(OTHER_TYPE), &[1, 0, 0]),
        (Some(OTHER_TYPE), &[1, 0]),
    ] {
        let mut bytes = Vec::new();
        let mut tail = vec![0; 10];
        optional_reference(&mut tail, u64::from(SEPARATE), type_guid);
        tail.extend_from_slice(flags);
        optional_reference(&mut tail, u64::from(SELECTION + 1), type_guid);
        tail.push(0);
        optional_reference(&mut tail, 6100, type_guid);
        record(&mut bytes, *b"301", SELECTION, &tail);
        record(&mut bytes, *b"302", SELECTION, &[]);
        record(&mut bytes, *b"303", SELECTION + 1, &[0; 10]);
        record(&mut bytes, *b"307", SEPARATE - 2, &[0; 10]);
        let status = status_payload(&[LOST], None);
        record(&mut bytes, *b"304", SEPARATE, &status);
        record(&mut bytes, *b"305", LOST, &marker_payload(marker));
        indexed_header(&mut bytes, *b"306", LOST + 1);
        let expected = Selections::from([(SELECTION, BTreeSet::from([marker]))]);
        assert_eq!(lost(&bytes), expected, "{type_guid:?} {flags:?}");
    }
}
