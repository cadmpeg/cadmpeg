// SPDX-License-Identifier: Apache-2.0
//! Shared JSON wire oracles for the crate's `#[cfg(test)]` suites.

use cadmpeg_core::serde_erase::json;
use serde::Serialize;

pub(crate) fn check_wire<T: serde::de::DeserializeOwned + Serialize + std::fmt::Debug>(
    json: &str,
    field: &str,
    invalid: serde_json::Value,
) {
    assert_canonical_wire::<T>(json);
    assert_rejects_edit::<T>(json, &format!("/{field}"), invalid, field);
    let original: serde_json::Value = serde_json::from_str(json).unwrap();
    for field in [
        "first_index_source_offset",
        "object_index_source_offset",
        "target_index_source_offset",
        "source_offset",
    ] {
        if original.get(field).is_none() {
            continue;
        }
        let error =
            json::from_value::<T>(with_member(&original, field, cadmpeg_core::json!(u64::MAX)))
                .unwrap_err();
        assert!(error.to_string().contains(field), "{error}");
    }
    if let Some(offsets) = original
        .get("index_source_offsets")
        .and_then(serde_json::Value::as_array)
    {
        for index in 0..offsets.len() {
            let mut invalid = original.clone();
            invalid["index_source_offsets"][index] = cadmpeg_core::json!(u64::MAX);
            let error = json::from_value::<T>(invalid).unwrap_err();
            assert!(
                error.to_string().contains("index_source_offsets"),
                "{error}"
            );
        }
    }
}

#[track_caller]
pub(crate) fn assert_borrowed_matches_owned<T, W>(record: &T) -> Vec<u8>
where
    T: Serialize + Clone,
    W: Serialize + From<T>,
{
    let borrowed = json::to_vec(record).unwrap();
    let owned = json::to_vec(&W::from(record.clone())).unwrap();
    assert_eq!(borrowed, owned);
    borrowed
}

pub(crate) fn with_member(
    wire: &serde_json::Value,
    member: &str,
    value: serde_json::Value,
) -> serde_json::Value {
    let mut wire = wire.clone();
    wire[member] = value;
    wire
}

#[track_caller]
pub(crate) fn assert_canonical_wire<T>(json: &str) -> T
where
    T: serde::de::DeserializeOwned + Serialize,
{
    let record: T = serde_json::from_str(json).unwrap();
    assert_eq!(json::to_vec(&record).unwrap(), json.as_bytes());
    record
}

#[track_caller]
pub(crate) fn assert_rejects_edit<T>(
    json: &str,
    pointer: &str,
    value: impl Into<serde_json::Value>,
    field: &str,
) where
    T: serde::de::DeserializeOwned + std::fmt::Debug,
{
    let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
    *wire.pointer_mut(pointer).expect("edited member") = value.into();
    let error = json::from_value::<T>(wire).unwrap_err().to_string();
    assert!(error.contains(field), "{pointer}: {error}");
}

/// `json` reads as a `T` with the `boundary` members written into it. It does
/// not with the `mismatch` member, and the error names that member; nor with
/// the `overflow` members, and the error names `source_offset`.
#[track_caller]
pub(crate) fn assert_extent_bounds<T>(
    json: &str,
    mismatch: (&str, u64),
    boundary: &[(&str, u64)],
    overflow: &[(&str, u64)],
) where
    T: serde::de::DeserializeOwned + std::fmt::Debug,
{
    let edited = |members: &[(&str, u64)]| {
        let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
        for &(member, value) in members {
            wire[member] = value.into();
        }
        json::from_value::<T>(wire)
    };
    let error = edited(&[mismatch]).unwrap_err().to_string();
    assert!(error.contains(mismatch.0), "{error}");
    assert!(edited(boundary).is_ok(), "{boundary:?}");
    let error = edited(overflow).unwrap_err().to_string();
    assert!(error.contains("source_offset"), "{error}");
}
