// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_wire::assert_canonical_wire;
use cadmpeg_core::serde_erase::json;
use serde::Serialize;

pub(super) fn check_lane_wire<T>(json: &str, columns: &[&str])
where
    T: serde::de::DeserializeOwned + Serialize,
{
    assert_canonical_wire::<T>(json);
    for column in columns {
        let mut malformed: serde_json::Value = serde_json::from_str(json).unwrap();
        if let serde_json::Value::String(bytes) = &mut malformed[*column] {
            bytes.truncate(bytes.len() - 2);
        } else {
            malformed[*column].as_array_mut().unwrap().pop();
        }
        assert!(json::from_value::<T>(malformed).is_err(), "{column}");
    }
}
