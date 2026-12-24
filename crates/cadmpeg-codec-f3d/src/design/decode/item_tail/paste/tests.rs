// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::*;
use crate::design::test_support::timeline_of;
use crate::test_support::{indexed_header, lp_utf16, optional_reference};

const ITEM: u64 = 50;
const SCOPE: u64 = 51;
const OTHER_SCOPE: u64 = 52;
const OTHER_ITEM: u64 = 60;
const RESULTS: u64 = 70;
const REMOVAL: u64 = 71;
const COMPANION: u64 = 72;
const TIMESTAMPS: u64 = 73;
const BASE_FEATURE: &str = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";
const REMOVE_BODY: &str = "4A782808-FBDD-4351-A10A-F7AE5693D330";

/// The type GUID of each record of the stream.
const TYPES: [(u64, &str); 8] = [
    (ITEM, PASTE_BODIES_TYPE_GUID),
    (OTHER_ITEM, PASTE_BODIES_TYPE_GUID),
    (SCOPE, BASE_FEATURE),
    (OTHER_SCOPE, BASE_FEATURE),
    (RESULTS, RESULTS_TYPE_GUID),
    (REMOVAL, REMOVE_BODY),
    (COMPANION, COMPANION_TYPE_GUID),
    (TIMESTAMPS, TIMESTAMPS_TYPE_GUID),
];

/// The record of the paste object `item`, whose associated references are
/// `associated` and whose tail states a current result.
fn record(item: u64, typed: bool, label: &str, associated: &[u64]) -> Vec<u8> {
    record_with((item, typed, label, associated), [0; 3], 0)
}

/// As [`record`], with the state bytes `state` and the no-result flag
/// `no_result`. The plain tail stores a null slot after its results and a one
/// before its flags; the typed tail stores neither.
fn record_with(
    (item, typed, label, associated): (u64, bool, &str, &[u64]),
    state: [u8; 3],
    no_result: u8,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", u32::try_from(item).expect("a u32"));
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "CutPasteBodies");
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    lp_utf16(&mut bytes, label);
    bytes.extend_from_slice(
        &u32::try_from(associated.len())
            .expect("a u32")
            .to_le_bytes(),
    );
    let reference = |bytes: &mut Vec<u8>, target: u64| {
        let guid = TYPES
            .iter()
            .find(|(record, _)| *record == target)
            .map(|(_, guid)| *guid);
        optional_reference(bytes, target, guid.filter(|_| typed));
    };
    for &target in associated {
        reference(&mut bytes, target);
    }
    bytes.extend_from_slice(&state);
    reference(&mut bytes, RESULTS);
    if !typed {
        bytes.push(0);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&[0; 16]);
    reference(&mut bytes, COMPANION);
    if !typed {
        bytes.push(1);
    }
    bytes.extend_from_slice(&[no_result, 0]);
    reference(&mut bytes, TIMESTAMPS);
    reference(&mut bytes, item);
    bytes.push(0);
    bytes
}

/// The links of a timeline that lists the paste objects of `records`.
fn links(records: &[(u64, Vec<u8>)]) -> Vec<(u64, u64)> {
    let mut bytes = Vec::new();
    let mut frames = HashMap::new();
    for (item, record) in records {
        let start = bytes.len();
        bytes.extend_from_slice(record);
        frames.insert(*item, (start, bytes.len()));
    }
    let types: HashMap<u64, Vec<&str>> = TYPES
        .into_iter()
        .map(|(record, guid)| (record, vec![guid]))
        .collect();
    let items = records.iter().map(|(item, _)| *item).collect::<Vec<_>>();
    ItemTails {
        bytes: &bytes,
        types: &types,
        frames,
    }
    .pastes(&timeline_of(&items))
    .iter()
    .map(|paste| (paste.record_index, paste.scope_record_index))
    .collect()
}

fn link(record: Vec<u8>) -> Option<u64> {
    links(&[(ITEM, record)]).first().map(|(_, scope)| *scope)
}

#[test]
fn the_tail_of_a_paste_object_links_its_base_feature() {
    for typed in [false, true] {
        for label in ["", "Moved parts"] {
            for associated in [&[ITEM, SCOPE][..], &[ITEM, REMOVAL, SCOPE]] {
                assert_eq!(
                    link(record(ITEM, typed, label, associated)),
                    Some(SCOPE),
                    "{typed} {label:?} {associated:?}"
                );
            }
        }
    }
}

#[test]
fn a_tail_that_links_no_one_base_feature_gives_no_link() {
    for typed in [false, true] {
        for associated in [
            &[][..],
            &[ITEM],
            &[ITEM, REMOVAL],
            &[ITEM, SCOPE, OTHER_SCOPE],
            &[OTHER_ITEM, SCOPE],
            &[SCOPE, ITEM],
        ] {
            assert_eq!(
                link(record(ITEM, typed, "", associated)),
                None,
                "{typed} {associated:?}"
            );
        }
        let mut twice = record(ITEM, typed, "", &[ITEM, SCOPE]);
        twice.extend(record(ITEM, typed, "", &[ITEM, SCOPE]));
        assert_eq!(link(twice), None);
    }
}

#[test]
fn a_paste_object_without_a_current_result_gives_no_link() {
    for typed in [false, true] {
        for (state, no_result, linked) in [
            ([0; 3], 0, Some(SCOPE)),
            ([0; 3], 1, None),
            ([1, 0, 0], 1, None),
            ([0, 1, 0], 1, None),
            ([0, 0, 1], 1, None),
            ([1, 0, 0], 0, None),
        ] {
            let object = (ITEM, typed, "", &[ITEM, SCOPE][..]);
            assert_eq!(
                link(record_with(object, state, no_result)),
                linked,
                "{typed} {state:?} {no_result}"
            );
        }
    }
}

#[test]
fn a_base_feature_that_is_an_item_of_the_timeline_belongs_to_no_paste_object() {
    let paste = (ITEM, record(ITEM, true, "", &[ITEM, SCOPE]));
    assert_eq!(
        links(&[paste.clone(), (OTHER_ITEM, Vec::new())]),
        [(ITEM, SCOPE)]
    );
    assert!(links(&[paste, (SCOPE, Vec::new())]).is_empty());
}

#[test]
fn a_base_feature_that_two_paste_objects_link_belongs_to_neither() {
    let of = |item, scope| (item, record(item, true, "", &[item, scope]));
    assert_eq!(
        links(&[of(ITEM, SCOPE), of(OTHER_ITEM, OTHER_SCOPE)]),
        [(ITEM, SCOPE), (OTHER_ITEM, OTHER_SCOPE)]
    );
    assert!(links(&[of(ITEM, SCOPE), of(OTHER_ITEM, SCOPE)]).is_empty());
}

#[test]
fn the_links_of_a_timeline_name_its_items_in_order() {
    let paste = |record_index| DesignTimelinePaste {
        record_index,
        scope_record_index: SCOPE,
    };
    let timeline = || timeline_of(&[ITEM, OTHER_ITEM]);
    let linked = timeline()
        .with_pastes(vec![paste(ITEM), paste(OTHER_ITEM)])
        .expect("both are items");
    let wire = cadmpeg_core::serde_erase::json::to_value(&linked).expect("the wire");
    assert_eq!(
        cadmpeg_core::serde_erase::json::from_value::<DesignFeatureTimeline>(wire)
            .expect("the record"),
        linked
    );
    assert!(timeline().with_pastes(vec![paste(RESULTS)]).is_err());
    assert!(timeline()
        .with_pastes(vec![paste(OTHER_ITEM), paste(ITEM)])
        .is_err());
}
