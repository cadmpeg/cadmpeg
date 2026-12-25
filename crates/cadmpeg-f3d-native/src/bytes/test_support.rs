// SPDX-License-Identifier: Apache-2.0
//! Pure byte and JSON wire helpers shared by lower-layer unit tests.

pub(crate) fn real(value: f64) -> cadmpeg_ir::scalar::FiniteReal {
    cadmpeg_ir::scalar::FiniteReal::new(value).expect("a finite test value")
}

pub(crate) fn reals<const N: usize>(values: [f64; N]) -> [cadmpeg_ir::scalar::FiniteReal; N] {
    values.map(real)
}

/// Append a typed local reference: `01`, the u64 target, the LP-ASCII 36 type
/// GUID, and two zero bytes.
pub(crate) fn typed_local_reference(bytes: &mut Vec<u8>, target: u64, type_guid: &str) {
    bytes.push(1);
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&36u32.to_le_bytes());
    bytes.extend_from_slice(type_guid.as_bytes());
    bytes.extend_from_slice(&[0, 0]);
}

#[track_caller]
pub(crate) fn assert_wire_preserved<T>(wire: &str) -> T
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let value: T = serde_json::from_str(wire).unwrap_or_else(|error| panic!("{error}: {wire}"));
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_string(&value).expect("the value serializes"),
        wire
    );
    value
}

#[track_caller]
pub(crate) fn assert_wire_refused<T: serde::de::DeserializeOwned>(wire: &str, fields: &[&str]) {
    let Err(error) = serde_json::from_str::<T>(wire) else {
        panic!("admitted {wire}");
    };
    let error = error.to_string();
    for field in fields {
        assert!(error.contains(field), "{error:?} names {field:?}: {wire}");
    }
}

#[track_caller]
pub(crate) fn assert_value_refused<T: serde::de::DeserializeOwned>(
    wire: &serde_json::Value,
    fragment: &str,
) {
    let Err(error) = cadmpeg_core::serde_erase::json::from_value::<T>(wire.clone()) else {
        panic!("admitted {wire}");
    };
    let error = error.to_string();
    assert!(
        error.contains(fragment),
        "{error:?} does not contain {fragment:?}: {wire}"
    );
}
