// SPDX-License-Identifier: Apache-2.0
//! The string values of a serialized value: each string that a JSON
//! rendering of the value holds outside an object key.

use std::collections::BTreeSet;

use cadmpeg_core::serde_erase::ErasedSerialize;
use cadmpeg_core::CodecError;

/// Visits each string value of `value`. A value that refuses to serialize is
/// an error.
pub fn string_values(
    value: &dyn ErasedSerialize,
    visit: &mut dyn FnMut(&str),
) -> Result<(), CodecError> {
    crate::native_refs::walk_all(value, visit).map_err(CodecError::malformed)
}

/// The string values of `value`, or none where it refuses to serialize.
pub fn strings_in(value: &dyn ErasedSerialize) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let read = string_values(value, &mut |text| {
        found.insert(text.to_owned());
    });
    read.map_or_else(|_| BTreeSet::new(), |()| found)
}
