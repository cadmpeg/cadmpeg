// SPDX-License-Identifier: Apache-2.0
//! The feature timeline of a generated design.

use super::{lp_ascii, push_reference_u64};

/// The type row of a feature timeline at record 35.
pub(super) const TIMELINE_TYPE: (&str, &str, u32, &str, &[u64]) = (
    "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
    "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
    2,
    "Fusion",
    &[35],
);

/// Append the feature timeline of [`TIMELINE_TYPE`], whose one item is the
/// scope at `item`. `type_ordinal` is the place of its row in the type table.
pub(super) fn append_timeline(
    out: &mut Vec<u8>,
    records: &mut Vec<(u64, u64)>,
    type_ordinal: usize,
    item: u64,
) {
    append_timeline_of(out, records, type_ordinal, &[item]);
}

/// [`append_timeline`] with the scopes at `items` as its items.
pub(super) fn append_timeline_of(
    out: &mut Vec<u8>,
    records: &mut Vec<(u64, u64)>,
    type_ordinal: usize,
    items: &[u64],
) {
    let offset = u64::try_from(out.len()).expect("synthetic timeline offset");
    records.push((35, offset));
    lp_ascii(out, &(256 + type_ordinal).to_string());
    out.extend_from_slice(&35_u64.to_le_bytes());
    lp_ascii(out, "Timeline");
    out.extend_from_slice(&[0, 0]);
    push_reference_u64(out, items[0]);
    let count = u32::try_from(items.len()).expect("synthetic timeline length");
    out.extend_from_slice(&count.to_le_bytes());
    for item in items {
        push_reference_u64(out, *item);
    }
}
