// SPDX-License-Identifier: Apache-2.0
//! The feature timeline of a generated design.

use super::push_reference_u64;
use cadmpeg_test_support::bytes::push_lp;

pub(crate) const TIMELINE_TYPE: (&str, &str, u32, &str, &[u64]) = (
    "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
    "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
    2,
    "Fusion",
    &[35],
);

pub(super) fn append_timeline(
    out: &mut Vec<u8>,
    records: &mut Vec<(u64, u64)>,
    type_ordinal: usize,
    item: u64,
) {
    append_timeline_of(out, records, type_ordinal, &[item]);
}

pub(crate) fn append_timeline_of(
    out: &mut Vec<u8>,
    records: &mut Vec<(u64, u64)>,
    type_ordinal: usize,
    items: &[u64],
) {
    let offset = u64::try_from(out.len()).expect("synthetic timeline offset");
    records.push((35, offset));
    push_lp(out, &(256 + type_ordinal).to_string());
    out.extend_from_slice(&35_u64.to_le_bytes());
    push_lp(out, "Timeline");
    out.extend_from_slice(&[0, 0]);
    push_reference_u64(out, items[0]);
    let count = u32::try_from(items.len()).expect("synthetic timeline length");
    out.extend_from_slice(&count.to_le_bytes());
    for item in items {
        push_reference_u64(out, *item);
    }
}
