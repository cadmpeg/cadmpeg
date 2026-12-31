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

fn read(records: &[PinRecord]) -> Option<Vec<String>> {
    pinned(records)?.ok()
}

fn pinned(records: &[PinRecord]) -> Option<Result<Vec<String>, u32>> {
    let mut bytes = Vec::new();
    let mut frames = HashMap::new();
    let mut types = crate::metastream::RegisteredTypes::default();
    let mut type_rows = Vec::new();
    for (ordinal, (type_guid, version, index, body)) in records.iter().enumerate() {
        let start = bytes.len();
        bytes.extend(tagged(256 + ordinal, body));
        frames.insert(*index, (start, bytes.len()));
        types.insert(*index, type_guid);
        type_rows.push(crate::design::test_support::design_type(
            type_guid,
            None,
            *version,
            "Fusion",
            vec![*index],
        ));
    }
    let tails = ItemTails {
        bytes: &bytes,
        types: &types,
        frames,
    };
    Some(
        tails
            .pinned_path(PIN, &type_rows)?
            .map(|keys| keys.iter().map(|key| key.as_str().to_owned()).collect()),
    )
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

#[test]
fn a_pin_accepts_a_typed_wrapper_reference_and_checks_type_versions() {
    let mut records = records(active(&[INNER]), Extension::Null, 3);
    let wrapper = &mut records[3].3;
    let at = wrapper.len() - 11;
    let mut typed = vec![wrapper[at]];
    typed.extend_from_slice(&wrapper[at + 1..at + 9]);
    typed.extend_from_slice(&36_u32.to_le_bytes());
    typed.extend_from_slice(TYPED_OCCURRENCE_PATH_TYPE_GUID.as_bytes());
    typed.extend_from_slice(&[0, 0]);
    wrapper.splice(at.., typed);
    assert_eq!(read(&records).unwrap(), [INNER]);

    let mut wrong_wrapper = records.clone();
    wrong_wrapper[3].1 = 2;
    assert_eq!(read(&wrong_wrapper), None);

    let mut wrong_path = records;
    wrong_path[2].1 = 3;
    assert_eq!(read(&wrong_path), None);
}

#[test]
fn a_pin_reports_the_path_record_that_is_not_read() {
    let mut records = records(active(&[INNER]), Extension::Null, 3);
    let path = &mut records[2];
    let index = u32::try_from(path.2).unwrap();
    path.3.truncate(path.3.len() - 12);
    assert_eq!(pinned(&records), Some(Err(index)));
}
