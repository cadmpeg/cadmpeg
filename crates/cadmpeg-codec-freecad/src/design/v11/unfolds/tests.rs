// SPDX-License-Identifier: Apache-2.0
//! The names of a wall in a record, replaced by those of its unfold.

use super::*;

const WALL: &str = "fcstd:design:feature#Bend";
const UNFOLD: &str = "fcstd:design:feature#Bend:unfold";

fn names() -> HashMap<String, String> {
    HashMap::from([(WALL.to_owned(), UNFOLD.to_owned())])
}

#[test]
fn each_whole_name_is_replaced_in_values_and_keys() {
    let mut value = serde_json::json!({
        "within": { "feature": WALL },
        "list": [WALL, "fcstd:design:feature#Bend001"],
        WALL: 1,
    });
    assert!(rename_value(&mut value, &names(), None));
    assert_eq!(
        value,
        serde_json::json!({
            "within": { "feature": UNFOLD },
            "list": [UNFOLD, "fcstd:design:feature#Bend001"],
            UNFOLD: 1,
        })
    );
}

#[test]
fn a_record_keeps_its_own_name() {
    let mut value = serde_json::json!({ "id": WALL });
    assert!(!rename_value(&mut value, &names(), Some(WALL)));
    assert_eq!(value, serde_json::json!({ "id": WALL }));
}
