// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::*;
use crate::test_support::occurrence_pin::{records, tagged, Extension, Pin, PinRecord, PIN};

const OUTER: &str = "00000000-0000-4000-8001-000000000401";
const INNER: &str = "00000000-0000-4000-8001-000000000402";

fn active(keys: &'static [&'static str]) -> Pin {
    Pin {
        keys,
        suppressed: false,
        rolled_back: false,
    }
}

/// The path keys that the pin of `records` names.
fn read(records: &[PinRecord]) -> Option<Vec<String>> {
    let mut bytes = Vec::new();
    let mut frames = HashMap::new();
    let mut types = HashMap::new();
    for (ordinal, (type_guid, _, index, body)) in records.iter().enumerate() {
        let start = bytes.len();
        bytes.extend(tagged(256 + ordinal, body));
        frames.insert(*index, (start, bytes.len()));
        types.insert(*index, vec![*type_guid]);
    }
    let tails = ItemTails {
        bytes: &bytes,
        types: &types,
        frames,
    };
    let keys = tails.pinned_path(PIN)?;
    Some(keys.iter().map(|key| key.as_str().to_owned()).collect())
}

#[test]
fn a_pin_names_its_occurrence_in_each_form() {
    for keys in [&[INNER][..], &[OUTER, INNER], &["34"]] {
        for extension in [Extension::Null, Extension::Counted] {
            for version in [3, 5] {
                let records = records(active(keys), extension, version);
                assert_eq!(records[1].3.len() + 7, if version == 3 { 62 } else { 87 });
                assert_eq!(read(&records).unwrap(), keys);
            }
        }
    }
}

/// Each case changes one byte, counted from the start or from the end of one
/// record.
#[test]
fn a_pin_with_another_frame_names_nothing() {
    let read_with = |record: usize, change: &dyn Fn(&mut Vec<u8>)| {
        let mut records = records(active(&[INNER]), Extension::Null, 5);
        change(&mut records[record].3);
        read(&records)
    };
    assert!(read_with(0, &|_| {}).is_some());
    // Offsets are those of the record less the seven bytes of its class tag.
    for (record, at) in [(0, 11), (0, 13), (0, 14), (0, 16), (2, 8), (3, 8), (3, 15)] {
        assert_eq!(
            read_with(record, &|bytes| bytes[at] ^= 2),
            None,
            "record {record} byte {at}"
        );
    }
    for from_end in [1, 6, 16, 27] {
        assert_eq!(
            read_with(1, &|bytes| {
                let at = bytes.len() - from_end;
                bytes[at] ^= 2;
            }),
            None,
            "locator byte {from_end} from the end"
        );
    }
    assert_eq!(read_with(2, &|bytes| bytes.truncate(100)), None);
    assert_eq!(read_with(3, &|bytes| bytes.push(0)), None);
}

#[test]
fn a_pin_whose_references_name_other_types_names_nothing() {
    for record in 1..=3 {
        let mut records = records(active(&[INNER]), Extension::Null, 5);
        records[record].0 = "00000000-0000-4000-8000-000000000001";
        assert_eq!(read(&records), None, "record {record}");
    }
}
