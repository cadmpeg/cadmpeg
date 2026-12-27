// SPDX-License-Identifier: Apache-2.0
//! Complete entry sequences of indexed EXTREFSTREAM handle-set records.

use cadmpeg_core::decode::View;

use crate::layout::extrefstream_handle_set_record as handle_set;

const HANDLE_TOKEN_LEN: usize = 5;
const HANDLE_TOKEN_TAG: u8 = 0xe0;
const ENTRY_MARKER: u8 = 1;

fn tail_token_len(lead: u8) -> Option<usize> {
    match lead {
        0x80..=0x9f => Some(2),
        0xa0..=0xbf => Some(3),
        0xc0..=0xdf => Some(4),
        HANDLE_TOKEN_TAG => Some(HANDLE_TOKEN_LEN),
        _ => None,
    }
}

fn record_header(view: &mut View<'_>) -> Option<(u16, usize)> {
    if view.array::<{ handle_set::N }>()? != [1, 0, 0, 0] {
        return None;
    }
    let declared_count = view.u16_be().filter(|&count| count >= 2)?;
    Some((declared_count, usize::from(declared_count - 1)))
}

fn entry_prefix<'a>(view: &mut View<'a>) -> Option<([u32; 4], &'a [u8])> {
    let header = view.take(handle_set::LEN - handle_set::MARKER_A)?;
    if header.first() != Some(&ENTRY_MARKER) {
        return None;
    }
    let mut slots = [0; 4];
    for (i, slot) in slots.iter_mut().enumerate() {
        *slot = View::u32_le_at(header, handle_set::ID_SLOTS - handle_set::MARKER_A + i * 4)?;
    }
    if header.get(handle_set::MARKER_B - handle_set::MARKER_A) != Some(&ENTRY_MARKER) {
        return None;
    }
    let count = header
        .get(handle_set::COUNT - handle_set::MARKER_A)
        .copied()
        .filter(|count| *count >= 2)?;
    let handle_token_count = usize::from(count - 1);
    let handle_bytes = view.take(handle_token_count.checked_mul(HANDLE_TOKEN_LEN)?)?;
    for token in handle_bytes.as_chunks::<HANDLE_TOKEN_LEN>().0 {
        if token[0] != HANDLE_TOKEN_TAG {
            return None;
        }
    }
    if view.u8()? != count {
        return None;
    }
    Some((slots, handle_bytes))
}

pub(super) type FirstExtrefEntry<'a> = (u16, [u32; 4], &'a [u8], usize, usize);

pub(super) fn first_entry(record: &[u8]) -> Option<FirstExtrefEntry<'_>> {
    let mut view = View::over_retained(record);
    let (declared_count, _) = record_header(&mut view)?;
    let (slots, handle_bytes) = entry_prefix(&mut view)?;
    let prefix_byte_len = view.position();
    Some((
        declared_count,
        slots,
        handle_bytes,
        prefix_byte_len,
        view.unread().len(),
    ))
}

pub(super) fn record_entries(record: &[u8]) -> Option<Vec<[u32; 4]>> {
    let mut view = View::over_retained(record);
    let (_, declared) = record_header(&mut view)?;
    let bounded = view.counted(u64::try_from(declared).ok()?, handle_set::LEN)?;
    let mut entries = Vec::with_capacity(bounded.get());
    for _ in 0..declared {
        let (slots, _) = entry_prefix(&mut view)?;
        while let Some(&lead) = view.unread().first() {
            if lead == ENTRY_MARKER {
                break;
            }
            view.skip(tail_token_len(lead)?)?;
        }
        entries.push(slots);
    }
    match view.unread() {
        [] | [ENTRY_MARKER] => Some(entries),
        _ => None,
    }
}
