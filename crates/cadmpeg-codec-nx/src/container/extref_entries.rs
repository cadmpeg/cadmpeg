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

#[cfg(test)]
mod tests {
    use super::record_entries;

    fn entry(slots: [u32; 4], handles: &[u32], tail: &[u8]) -> Vec<u8> {
        let mut bytes = vec![1];
        for slot in slots {
            bytes.extend(slot.to_le_bytes());
        }
        let count = u8::try_from(handles.len() + 1).unwrap();
        bytes.extend([1, count]);
        for handle in handles {
            bytes.push(0xe0);
            bytes.extend(handle.to_be_bytes());
        }
        bytes.push(count);
        bytes.extend(tail);
        bytes
    }

    fn record(entries: &[Vec<u8>], terminator: bool) -> Vec<u8> {
        let mut bytes = vec![1, 0, 0, 0];
        bytes.extend(u16::try_from(entries.len() + 1).unwrap().to_be_bytes());
        for entry in entries {
            bytes.extend(entry);
        }
        if terminator {
            bytes.push(1);
        }
        bytes
    }

    #[test]
    fn entries_follow_tail_tokens_of_every_lead_width() {
        let tail = [
            0xe0, 0, 0, 0, 9, 0xc4, 1, 2, 3, 0xab, 1, 2, 0x81, 7, 0xe0, 0, 0, 0, 10,
        ];
        let bytes = record(
            &[
                entry([1, 2, 3, 4], &[5, 6], &tail),
                entry([7, 2, 3, 4], &[5], &[]),
            ],
            true,
        );
        assert_eq!(
            record_entries(&bytes),
            Some(vec![[1, 2, 3, 4], [7, 2, 3, 4]])
        );
        let unterminated = record(&[entry([1, 2, 3, 4], &[5], &tail)], false);
        assert_eq!(record_entries(&unterminated), Some(vec![[1, 2, 3, 4]]));
    }

    #[test]
    fn records_outside_the_grammar_have_no_entries() {
        let valid = entry([1, 2, 3, 4], &[5, 6], &[0xc4, 1, 2, 3]);
        let mut wrong_closing = valid.clone();
        wrong_closing[29] = 9;
        let mut unknown_token = valid.clone();
        unknown_token.push(0x7f);
        for bytes in [
            record(&[wrong_closing], true),
            record(&[valid.clone(), valid.clone()], false)[..20].to_vec(),
            [record(std::slice::from_ref(&valid), true), vec![1]].concat(),
            record(&[unknown_token], false),
        ] {
            assert_eq!(record_entries(&bytes), None);
        }
    }
}
