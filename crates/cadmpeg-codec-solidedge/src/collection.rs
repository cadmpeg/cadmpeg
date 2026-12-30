// SPDX-License-Identifier: Apache-2.0
//! The entries of a collection object (`docs/formats/solidedge.md` §9.1).
//!
//! The form byte selects the grammar. Form 1 stores a counted text and then an
//! object identifier for each entry. Form 2 is an empty list and stores no
//! count. Form 3 stores a bitmap with one bit for
//! each entry, then the entries: an object identifier, followed by a counted
//! text where the bit of the entry is clear. The count is one byte that holds
//! the length times four. Another form reads as form 3.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::layout::references_collection as header;

/// The form that stores counted texts before the identifiers (§9.1).
const FORM_COUNTED: u8 = 1;
/// The form of an empty list, which stores no count (§9.1).
pub(super) const FORM_EMPTY: u8 = 2;
/// The form that stores a bitmap before the entries (§9.1).
const FORM_FLAGGED: u8 = 3;
/// The bits of the count byte of form 3 below the length (§9.1). A count byte
/// that sets one of them has another width.
const COUNT_WIDTH: u8 = 0x3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry<'a> {
    pub(super) object: u32,
    pub(super) text: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Listing<'a> {
    pub(super) declared: usize,
    pub(super) entries: Vec<Entry<'a>>,
    pub(super) assumed_form: Option<u8>,
}

pub(super) fn listing(bytes: &[u8]) -> Listing<'_> {
    let form = bytes.get(header::FORM).copied();
    let declared = View::u32_le_at(bytes, header::COUNT)
        .filter(|_| form != Some(FORM_EMPTY))
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0);
    let entries = if form == Some(FORM_COUNTED) {
        collect_entries(declared, header::LEN, |_, at| counted_entry(bytes, at))
    } else if let Some(start) = header::LEN.checked_add(declared.div_ceil(8)) {
        collect_entries(declared, start, |index, at| flagged_entry(bytes, index, at))
    } else {
        Vec::new()
    };
    Listing {
        declared,
        entries,
        assumed_form: form
            .filter(|form| declared > 0 && ![FORM_COUNTED, FORM_FLAGGED].contains(form)),
    }
}

pub(crate) fn flagged_objects(bytes: &[u8], form_at: usize) -> Option<Vec<u32>> {
    let found = listing(bytes.get(form_at.checked_sub(header::FORM)?..)?);
    let complete = bytes.get(form_at) == Some(&FORM_FLAGGED)
        && found.declared > 0
        && found.entries.len() == found.declared;
    complete.then(|| found.entries.iter().map(|entry| entry.object).collect())
}

fn collect_entries<'a>(
    declared: usize,
    mut at: usize,
    mut read: impl FnMut(usize, usize) -> Option<(Entry<'a>, usize)>,
) -> Vec<Entry<'a>> {
    let mut entries = Vec::new();
    while entries.len() < declared {
        let Some((entry, next)) = read(entries.len(), at) else {
            break;
        };
        entries.push(entry);
        at = next;
    }
    entries
}

fn counted_entry(bytes: &[u8], at: usize) -> Option<(Entry<'_>, usize)> {
    let (text, end) = crate::counted_span(bytes, at, 1)?;
    let object = View::u32_le_at(bytes, end)?;
    let text = text.strip_suffix(&[0]).unwrap_or(text);
    Some((Entry { object, text }, end.checked_add(4)?))
}

fn flagged_entry(bytes: &[u8], index: usize, at: usize) -> Option<(Entry<'_>, usize)> {
    let flags = *bytes.get(header::LEN.checked_add(index / 8)?)?;
    let object = View::u32_le_at(bytes, at)?;
    let start = at.checked_add(4)?;
    let bit = u32::try_from(index % 8).ok()?;
    if flags.checked_shr(bit)? & 1 == 1 {
        return Some((Entry { object, text: &[] }, start));
    }
    let count = *bytes.get(start)?;
    if count & COUNT_WIDTH != 0 {
        return None;
    }
    let start = start.checked_add(1)?;
    let end = start.checked_add(usize::from(count >> 2))?;
    let text = bytes.get(start..end)?;
    let text = text.strip_suffix(&[0]).unwrap_or(text);
    Some((Entry { object, text }, end))
}

#[cfg(test)]
mod tests {
    use super::{listing, Entry};

    fn head(form: u8, count: u32) -> Vec<u8> {
        let mut bytes = vec![0; 16];
        bytes[15] = form;
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes
    }

    fn entry(object: u32, text: &[u8]) -> Entry<'_> {
        Entry { object, text }
    }

    #[test]
    fn an_empty_list_takes_no_count_from_the_bytes_after_its_form() {
        for tail in [&[][..], &[0x60, 0x96, 0xdd, 0x92, 0xb4, 0x37]] {
            let mut bytes = head(2, 0);
            bytes.truncate(16);
            bytes.extend_from_slice(tail);
            let found = listing(&bytes);
            assert_eq!(found.declared, 0);
            assert!(found.entries.is_empty());
            assert_eq!(found.assumed_form, None);
        }
    }

    #[test]
    fn an_entry_past_the_object_ends_the_listing() {
        let mut flagged = head(3, u32::MAX);
        flagged.extend_from_slice(&[0; 8]);
        assert!(listing(&flagged).entries.is_empty());
        for text in [&b"\x14cut"[..], b"\x11wide\0"] {
            let mut bytes = head(3, 2);
            bytes.push(0b01);
            bytes.extend_from_slice(&20_u32.to_le_bytes());
            bytes.extend_from_slice(&21_u32.to_le_bytes());
            bytes.extend_from_slice(text);
            assert_eq!(listing(&bytes).entries, [entry(20, b"")]);
        }
        let mut counted = head(1, 2);
        counted.extend_from_slice(&u32::MAX.to_le_bytes());
        counted.extend_from_slice(&30_u32.to_le_bytes());
        assert!(listing(&counted).entries.is_empty());
        assert_eq!(listing(&[]).declared, 0);
    }
}
