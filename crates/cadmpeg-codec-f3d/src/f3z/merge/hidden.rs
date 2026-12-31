// SPDX-License-Identifier: Apache-2.0
//! Occurrences that a hidden-occurrence record hides inside one external
//! occurrence
//! ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).

use std::collections::BTreeMap;

use cadmpeg_ir::products::Occurrence;

use cadmpeg_f3d_native::records::xref::XrefReference;

/// Hide the occurrences whose component-occurrence record `reference` lists.
/// `carriers` gives the record index of each of the member's native records.
pub(super) fn hide_contained(
    carriers: &BTreeMap<String, u32>,
    reference: &XrefReference,
    occurrences: &mut [Occurrence],
) {
    for occurrence in occurrences {
        let record = occurrence
            .native_ref
            .as_ref()
            .and_then(|native| carriers.get(native.as_str()));
        if record.is_some_and(|record| reference.hidden_contained.contains(&u64::from(*record))) {
            occurrence.visible = Some(false);
        }
    }
}
