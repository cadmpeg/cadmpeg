// SPDX-License-Identifier: Apache-2.0
//! Complete entry sequences of indexed EXTREFSTREAM handle-set records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::layout::extrefstream_handle_set_record as handle_set;
use crate::om::state_index::StateIndexToken;

const HANDLE_TOKEN_LEN: usize = 5;
const HANDLE_TOKEN_TAG: u8 = 0xe0;
const ENTRY_MARKER: u8 = 1;

/// The length of the token that states `handles` handles: one byte below 127,
/// and two bytes up to 4095. `None` for a number that neither form states.
pub(super) fn count_token_len(handles: usize) -> Option<usize> {
    match handles {
        1..=0x7e => Some(1),
        0x7f..=0x0fff => Some(2),
        _ => None,
    }
}

fn tail_token_len(lead: u8) -> Option<usize> {
    match lead {
        0x80..=0x9f => Some(2),
        0xa0..=0xbf => Some(3),
        0xc0..=0xdf => Some(4),
        HANDLE_TOKEN_TAG | 0xff => Some(HANDLE_TOKEN_LEN),
        _ => None,
    }
}

fn entry_prefix<'a>(view: &mut View<'a>) -> Option<([u32; 4], &'a [u8])> {
    let header = view.take(handle_set::COUNT.checked_sub(handle_set::MARKER_A)?)?;
    if header.first() != Some(&ENTRY_MARKER) {
        return None;
    }
    let slots_base = handle_set::ID_SLOTS.checked_sub(handle_set::MARKER_A)?;
    let mut slots = [0_u32; 4];
    for (i, slot) in slots.iter_mut().enumerate() {
        let offset = slots_base.checked_add(i.checked_mul(4_usize)?)?;
        *slot = View::u32_le_at(header, offset)?;
    }
    if header.get(handle_set::MARKER_B.checked_sub(handle_set::MARKER_A)?) != Some(&ENTRY_MARKER) {
        return None;
    }
    let token = StateIndexToken::read_at(view.unread(), 0)?;
    let handle_token_count = usize::try_from(token.object_number()?)
        .ok()
        .filter(|count| *count > 0)?;
    let count_len = count_token_len(handle_token_count)?;
    let count = view.take(count_len)?;
    if count != token.raw() {
        return None;
    }
    let handle_bytes = view.take(handle_token_count.checked_mul(HANDLE_TOKEN_LEN)?)?;
    for token in handle_bytes.as_chunks::<HANDLE_TOKEN_LEN>().0 {
        if token[0] != HANDLE_TOKEN_TAG {
            return None;
        }
    }
    if view.take(count_len)? != count {
        return None;
    }
    Some((slots, handle_bytes))
}

pub(super) struct ParsedExtrefEntry<'a> {
    pub(super) entry_offset: usize,
    pub(super) id_slots: [u32; 4],
    pub(super) handle_bytes: &'a [u8],
    pub(super) tail_byte_len: usize,
}

pub(super) struct ParsedExtrefRecord<'a> {
    pub(super) declared_count: u16,
    pub(super) entries: Vec<ParsedExtrefEntry<'a>>,
    /// Whether the entries are the declared ones and fill the record.
    pub(super) complete: bool,
}

/// Skip the tokens of an entry tail. `None` where a byte starts no token.
fn skip_tail(view: &mut View<'_>) -> Option<()> {
    while let Some(&lead) = view.unread().first() {
        if lead == ENTRY_MARKER {
            break;
        }
        view.skip(tail_token_len(lead)?)?;
    }
    Some(())
}

/// The entries of a handle-set record up to the first bytes of another form.
/// These bytes are part of the tail of the last entry.
pub(super) fn parse_record(record: &[u8]) -> Option<ParsedExtrefRecord<'_>> {
    let mut view = View::over_retained(record);
    if view.array::<{ handle_set::N }>()? != [1, 0, 0, 0] {
        return None;
    }
    let declared_count = view.u16_be()?;
    let declared = usize::from(declared_count.max(1_u16).checked_sub(1_u16)?);
    let mut entries = Vec::new();
    let mut tail_start = view.position();
    let mut framed = true;
    while framed && entries.len() < declared.max(1) {
        let entry_start = view.position();
        let Some((id_slots, handle_bytes)) = entry_prefix(&mut view) else {
            break;
        };
        tail_start = view.position();
        framed = skip_tail(&mut view).is_some();
        entries.push(ParsedExtrefEntry {
            entry_offset: if entries.is_empty() {
                0
            } else {
                entry_start.checked_sub(handle_set::MARKER_A)?
            },
            id_slots,
            handle_bytes,
            tail_byte_len: view.position().checked_sub(tail_start)?,
        });
    }
    let complete =
        framed && entries.len() == declared && matches!(view.unread(), [] | [ENTRY_MARKER]);
    if !complete {
        if let Some(last) = entries.last_mut() {
            last.tail_byte_len = record.len().checked_sub(tail_start)?;
        }
    }
    Some(ParsedExtrefRecord {
        declared_count,
        entries,
        complete,
    })
}

pub(super) fn record_entries(record: &[u8]) -> Option<Vec<[u32; 4]>> {
    let parsed = parse_record(record)?;
    parsed
        .complete
        .then(|| parsed.entries.iter().map(|entry| entry.id_slots).collect())
}
