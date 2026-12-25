// SPDX-License-Identifier: Apache-2.0
//! Complete entry sequences of indexed EXTREFSTREAM handle-set records.

use cadmpeg_core::decode::View;

use crate::layout::extrefstream_handle_set_record as handle_set;

/// Persistent-handle token: `e0, handle:u32 BE`.
const HANDLE_TOKEN_LEN: usize = 5;
const HANDLE_TOKEN_TAG: u8 = 0xe0;
/// Byte that opens an entry and that can end a record.
const ENTRY_MARKER: u8 = 1;

/// Tail-token length selected by its lead byte.
fn tail_token_len(lead: u8) -> Option<usize> {
    match lead {
        0x80..=0x9f => Some(2),
        0xa0..=0xbf => Some(3),
        0xc0..=0xdf => Some(4),
        HANDLE_TOKEN_TAG => Some(HANDLE_TOKEN_LEN),
        _ => None,
    }
}

/// One entry: `01, slot[4]:u32 LE, 01, count:u8, (e0 handle)[count-1], count, token*`.
fn entry(view: &mut View<'_>) -> Option<[u32; 4]> {
    if view.u8()? != ENTRY_MARKER {
        return None;
    }
    let mut slots = [0; 4];
    for slot in &mut slots {
        *slot = view.u32_le()?;
    }
    if view.u8()? != ENTRY_MARKER {
        return None;
    }
    let count = view.u8().filter(|count| *count >= 2)?;
    for _ in 1..count {
        if view.u8()? != HANDLE_TOKEN_TAG {
            return None;
        }
        view.skip(HANDLE_TOKEN_LEN - 1)?;
    }
    if view.u8()? != count {
        return None;
    }
    while let Some(&lead) = view.unread().first() {
        if lead == ENTRY_MARKER {
            break;
        }
        view.skip(tail_token_len(lead)?)?;
    }
    Some(slots)
}

/// Ordered string-table slots of every entry, or `None` when any byte of the
/// record falls outside the grammar.
///
/// A record is `01 00 00 00, n:u16 BE, entry[n-1]`, optionally followed by
/// one `01` byte at the record end.
pub(super) fn record_entries(record: &[u8]) -> Option<Vec<[u32; 4]>> {
    let mut view = View::over_retained(record);
    if view.array::<{ handle_set::N }>()? != [1, 0, 0, 0] {
        return None;
    }
    let declared = usize::from(view.u16_be()?).checked_sub(1)?;
    let bounded = view.counted(u64::try_from(declared).ok()?, handle_set::LEN)?;
    let mut entries = Vec::with_capacity(bounded.get());
    for _ in 0..declared {
        entries.push(entry(&mut view)?);
    }
    match view.unread() {
        [] | [ENTRY_MARKER] => Some(entries),
        _ => None,
    }
}
