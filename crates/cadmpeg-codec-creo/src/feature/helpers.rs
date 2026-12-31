// SPDX-License-Identifier: Apache-2.0
//! Shared feature-byte helpers used by definition and row decoders.

use cadmpeg_core::decode::{bounded_len, View};

use crate::psb;
use crate::scalar;

pub(super) fn decode_exact_scalars(
    payload: &[u8],
    slot_count: usize,
    cache: &scalar::ScalarCache,
) -> Option<Vec<f64>> {
    bounded_len(
        cadmpeg_core::decode::u64_from_index(slot_count),
        1,
        payload.len(),
    )?;
    let mut values = Vec::new();
    let mut cursor = psb::Cursor::new(payload);
    for _ in 0..slot_count {
        let value = cursor.take_with(|data, pos| scalar::decode_in_lane(data, pos, cache))?;
        values.push(value);
    }
    (cursor.pos() == payload.len()).then_some(values)
}

pub(super) fn find_bytes(payload: &[u8], needle: &[u8], start: usize, end: usize) -> Option<usize> {
    cadmpeg_core::bytes::find_in(payload, needle, start, end)
}

pub(super) fn canonical_identifier(view: &mut View<'_>) -> Option<u32> {
    let start = view.position();
    let value = psb::compact(view)?;
    let width = view.position().checked_sub(start)?;
    let canonical = match width {
        1 => value < 0x80,
        2 => (0x80..0x4000).contains(&value),
        3 => value >= 0x4000,
        _ => false,
    };
    canonical.then_some(value)
}
