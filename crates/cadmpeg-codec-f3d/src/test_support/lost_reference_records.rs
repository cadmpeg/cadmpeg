// SPDX-License-Identifier: Apache-2.0
//! The status record of a selection and the records that it references.

use super::optional_reference;
use cadmpeg_test_support::bytes::push_lp;

pub(crate) const STATUS_TYPE: (&str, u32) = ("5FBE538E-139B-46D4-BCAF-CC796D1E1F78", 0);
pub(crate) const REFERENCE_TYPE: (&str, u32) = ("1ABFB679-C79B-4F24-AD6C-215A7DCE1AC4", 0);

/// The payload of a status record that references `targets`, in the typed
/// spelling where `type_guid` is stated.
pub(crate) fn status_payload(targets: &[u32], type_guid: Option<&str>) -> Vec<u8> {
    let mut payload = vec![0; 9];
    payload.push(1);
    payload.extend_from_slice(&0_u32.to_le_bytes());
    let count = u32::try_from(targets.len()).expect("reference count");
    payload.extend_from_slice(&count.to_le_bytes());
    for target in targets {
        optional_reference(&mut payload, u64::from(*target), type_guid);
    }
    let word: u32 = if targets.is_empty() { 0 } else { 3 };
    payload.extend_from_slice(&word.to_le_bytes());
    payload
}

pub(crate) fn marker_payload(marker: &str) -> Vec<u8> {
    let mut payload = vec![0; 14];
    push_lp(&mut payload, marker);
    payload
}
