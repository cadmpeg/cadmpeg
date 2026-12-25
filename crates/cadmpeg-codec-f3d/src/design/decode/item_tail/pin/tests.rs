// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::*;
use crate::test_support::occurrence_pin::{
    records, tagged, Extension, Pin, PinRecord, PinState, PIN,
};

const OUTER: &str = "00000000-0000-4000-8001-000000000401";
const INNER: &str = "00000000-0000-4000-8001-000000000402";

fn active(keys: &'static [&'static str]) -> Pin {
    Pin {
        keys,
        state: PinState::Active,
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
