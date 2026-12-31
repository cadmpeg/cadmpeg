// SPDX-License-Identifier: Apache-2.0
//! Read serialized output in tests without adding production inspection APIs.

use cadmpeg_core::serde_erase::json;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// Read a required field through the value's wire representation.
/// Nested fields use slash-separated JSON pointer components.
///
/// # Panics
///
/// Panics if serialization fails, the field is absent, or its type differs.
pub fn field<T: DeserializeOwned>(value: &impl Serialize, key: &str) -> T {
    let mut wire =
        cadmpeg_ir::hash::finite_json::to_json_value(value).expect("serialize tested value");
    let field = wire.pointer_mut(&format!("/{key}")).map_or_else(
        || panic!("tested value has no field {key}"),
        serde_json::Value::take,
    );
    json::from_value(field).unwrap_or_else(|error| panic!("field {key}: {error}"))
}

/// Read a field whose wire contract omits the default value.
///
/// # Panics
///
/// Panics if serialization fails or a present field has an unexpected type.
pub fn field_or_default<T: DeserializeOwned + Default>(value: &impl Serialize, key: &str) -> T {
    let mut wire =
        cadmpeg_ir::hash::finite_json::to_json_value(value).expect("serialize tested value");
    wire.pointer_mut(&format!("/{key}"))
        .map(serde_json::Value::take)
        .map_or_else(T::default, |field| {
            json::from_value(field).unwrap_or_else(|error| panic!("field {key}: {error}"))
        })
}

/// Read a decode coverage measure, including the contract's implicit zero.
///
/// # Panics
///
/// Panics if the report cannot be serialized or its coverage has the wrong type.
pub fn coverage_count(report: &impl Serialize, key: &str) -> usize {
    coverage(report).get(key).copied().unwrap_or(0)
}

/// Decode a transparent value through its wire representation.
///
/// # Panics
///
/// Panics if serialization or decoding the expected type fails.
pub fn value<T: DeserializeOwned>(value: &impl Serialize) -> T {
    json::from_value(
        cadmpeg_ir::hash::finite_json::to_json_value(value).expect("serialize tested value"),
    )
    .expect("decode tested wire value")
}

/// Read all recorded coverage measures, including an omitted empty map.
///
/// # Panics
///
/// Panics if the report cannot be serialized or coverage has the wrong type.
pub fn coverage(report: &impl Serialize) -> std::collections::BTreeMap<String, usize> {
    field_or_default(report, "coverage")
}

/// Find the row of a slice of JSON values whose `key` equals `expected`.
///
/// # Panics
///
/// Panics if no row matches.
#[track_caller]
pub fn slice_row<'a>(
    entries: &'a [serde_json::Value],
    key: &str,
    expected: &str,
) -> &'a serde_json::Value {
    entries
        .iter()
        .find(|entry| entry[key].as_str() == Some(expected))
        .unwrap_or_else(|| panic!("no row with {key}={expected} in {entries:?}"))
}

/// Find the row of a JSON array whose `key` equals `expected`.
///
/// # Panics
///
/// Panics if `entries` is not an array or no row matches.
#[track_caller]
pub fn row<'a>(entries: &'a serde_json::Value, key: &str, expected: &str) -> &'a serde_json::Value {
    let entries = entries
        .as_array()
        .unwrap_or_else(|| panic!("expected a JSON array for lookup by {key}"));
    slice_row(entries, key, expected)
}
