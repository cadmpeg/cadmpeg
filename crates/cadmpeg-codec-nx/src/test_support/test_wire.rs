// SPDX-License-Identifier: Apache-2.0
//! Shared JSON wire oracles for the crate's `#[cfg(test)]` suites.

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::NativeNamespace;
use cadmpeg_test_support::native_serialization::assert_native_limit;
use serde::Serialize;
use std::cell::Cell;
use std::thread::LocalKey;

/// Assert that `json` round-trips through `T` in wire order, that `field` set
/// to `invalid` is refused, and that every source-offset lane refuses
/// `u64::MAX`.
pub(crate) fn check_wire<T: serde::de::DeserializeOwned + Serialize + std::fmt::Debug>(
    json: &str,
    field: &str,
    invalid: serde_json::Value,
) {
    assert_canonical_wire::<T>(json);
    let mut wire: serde_json::Value = serde_json::from_str(json).unwrap();
    wire[field] = invalid;
    let error = json::from_value::<T>(wire).unwrap_err();
    assert!(error.to_string().contains(field), "{error}");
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

/// Assert that native serialization of the record `json` states admits it in
/// one pass, stores that wire, and refuses it below its retained length.
#[track_caller]
pub(crate) fn assert_wire_native_limit<T: serde::de::DeserializeOwned + Serialize>(json: &str) {
    let record: T = serde_json::from_str(json).unwrap();
    assert_native_limit_of_wire(&record, json);
}

/// The native limit of a `record` whose stored wire is `json`.
#[track_caller]
pub(crate) fn assert_native_limit_of_wire<T: Serialize>(record: &T, json: &str) {
    assert_native_limit(
        record,
        serde_json::from_str::<serde_json::Value>(json).unwrap(),
    );
}

/// The native limit of a record whose serialization must not run the counted
/// clone or owned-wire conversion.
#[track_caller]
pub(crate) fn assert_native_limit_without_copy<T: Serialize>(
    record: &T,
    expected: impl Into<serde_json::Value>,
    copies: &'static LocalKey<Cell<usize>>,
) {
    copies.with(|count| count.set(0));
    assert_native_limit(record, expected);
    copies.with(|count| assert_eq!(count.get(), 0));
}

/// Assert that a namespace refuses `record` one byte below `stored_len`
/// retained bytes, and that neither that pass nor an admitted one clones it.
#[track_caller]
pub(crate) fn assert_retained_refusal_without_clone<T: Serialize>(
    record: T,
    stored_len: usize,
    clones: &'static LocalKey<Cell<usize>>,
) {
    super::with_decode_context_over(
        &[],
        |policy| {
            policy.limits.max_retained_bytes = u64::try_from(stored_len).unwrap() - 1;
        },
        |limited| {
            clones.with(|count| count.set(0));
            let error = NativeNamespace::default()
                .set_arena(limited, "a", std::slice::from_ref(&record))
                .unwrap_err();
            clones.with(|count| assert_eq!(count.get(), 0));
            assert!(matches!(cadmpeg_core::CodecError::from(error),
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == ResourceDimension::RetainedBytes
                        && limit.operation == "serialize native record"));

            super::with_decode_context(|service| {
                NativeNamespace::default()
                    .set_arena(service, "a", &[record])
                    .unwrap();
                clones.with(|count| assert_eq!(count.get(), 0));
            });
        },
    );
}

/// Assert that the borrowed serialization of `record` writes what the owned
/// wire type `W` writes, and return those bytes.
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

/// [`assert_borrowed_matches_owned`] and the native limit of `record` against
/// its own JSON value.
#[track_caller]
pub(crate) fn assert_borrowed_record_and_limit<T, W>(record: &T)
where
    T: Serialize + Clone,
    W: Serialize + From<T>,
{
    assert_borrowed_matches_owned::<T, W>(record);
    assert_native_limit(record, json::to_value(record).unwrap());
}

/// `wire` with `member` set to `value`.
pub(crate) fn with_member(
    wire: &serde_json::Value,
    member: &str,
    value: serde_json::Value,
) -> serde_json::Value {
    let mut wire = wire.clone();
    wire[member] = value;
    wire
}

/// Read `json` as `T` and assert that the record writes those bytes back.
#[track_caller]
pub(crate) fn assert_canonical_wire<T>(json: &str) -> T
where
    T: serde::de::DeserializeOwned + Serialize,
{
    let record: T = serde_json::from_str(json).unwrap();
    assert_eq!(json::to_vec(&record).unwrap(), json.as_bytes());
    record
}

/// `json` with `value` at `pointer` does not read as `T`, and the error names
/// `field`.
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

/// Assert that the borrowed serialization of `json`'s record writes `json`
/// itself, which the owned wire type `W` also writes.
#[track_caller]
pub(crate) fn assert_borrowed_wire<T, W>(json: &str) -> T
where
    T: serde::de::DeserializeOwned + Serialize + Clone,
    W: Serialize + From<T>,
{
    let record: T = serde_json::from_str(json).unwrap();
    assert_eq!(
        assert_borrowed_matches_owned::<T, W>(&record),
        json.as_bytes()
    );
    record
}

/// [`assert_borrowed_wire`] and the native limit of the same record.
#[track_caller]
pub(crate) fn assert_borrowed_wire_and_limit<T, W>(json: &str)
where
    T: serde::de::DeserializeOwned + Serialize + Clone,
    W: Serialize + From<T>,
{
    let record = assert_borrowed_wire::<T, W>(json);
    assert_native_limit_of_wire(&record, json);
}
