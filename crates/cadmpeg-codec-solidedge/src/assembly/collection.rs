// SPDX-License-Identifier: Apache-2.0
//! The entries of a collection object (`docs/formats/solidedge.md` §9.1).
//!
//! The form byte selects the grammar. Form 1 stores a counted text and then an
//! object identifier for each entry. Form 3 stores a bitmap with one bit for
//! each entry, then the entries: an object identifier, followed by a counted
//! text where the bit of the entry is clear. The count is one byte that holds
//! the length times four. Another form reads as form 3.

use cadmpeg_core::decode::View;

use crate::layout::references_collection as header;

/// The form that stores counted texts before the identifiers (§9.1).
const FORM_COUNTED: u8 = 1;
/// The form that stores a bitmap before the entries (§9.1).
const FORM_FLAGGED: u8 = 3;
/// The bits of the count byte of form 3 below the length (§9.1). A count byte
/// that sets one of them has another width.
const COUNT_WIDTH: u8 = 0x3;

/// One entry of a collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry<'a> {
    pub(super) object: u32,
    /// The text of the entry without its terminator; empty where the entry
    /// stores none.
    pub(super) text: &'a [u8],
}

/// The entries of a collection and the count it states.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Listing<'a> {
    pub(super) declared: usize,
    /// The entries before the first one that does not fit in the object.
    pub(super) entries: Vec<Entry<'a>>,
    /// The form byte of a collection with entries, where the grammar of form 3
    /// is an assumption.
    pub(super) assumed_form: Option<u8>,
}

/// The listing of the collection object `bytes`. A count that does not read is
/// zero.
pub(super) fn listing(bytes: &[u8]) -> Listing<'_> {
    let declared = View::u32_le_at(bytes, header::COUNT)
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0);
    let form = bytes.get(header::FORM).copied();
    let entries = if form == Some(FORM_COUNTED) {
        counted(bytes, declared)
    } else {
        flagged(bytes, declared)
    };
    Listing {
        declared,
        entries,
        assumed_form: form
            .filter(|form| declared > 0 && ![FORM_COUNTED, FORM_FLAGGED].contains(form)),
    }
}

/// The object identifiers of the list of form 3 whose form byte stands at
/// `form_at`. `None` for another form, for no entry and where an entry does not
/// fit.
pub(crate) fn flagged_objects(bytes: &[u8], form_at: usize) -> Option<Vec<u32>> {
    let found = listing(bytes.get(form_at.checked_sub(header::FORM)?..)?);
    let complete = bytes.get(form_at) == Some(&FORM_FLAGGED)
        && found.declared > 0
        && found.entries.len() == found.declared;
    complete.then(|| found.entries.iter().map(|entry| entry.object).collect())
}

fn counted(bytes: &[u8], declared: usize) -> Vec<Entry<'_>> {
    let mut entries = Vec::new();
    let mut at = header::LEN;
    while entries.len() < declared {
        let Some((entry, next)) = counted_entry(bytes, at) else {
            break;
        };
        entries.push(entry);
        at = next;
    }
    entries
}

fn counted_entry(bytes: &[u8], at: usize) -> Option<(Entry<'_>, usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let start = at.checked_add(4)?;
    let end = start.checked_add(length)?;
    let text = bytes.get(start..end)?;
    let object = View::u32_le_at(bytes, end)?;
    let text = text.strip_suffix(&[0]).unwrap_or(text);
    Some((Entry { object, text }, end.checked_add(4)?))
}

fn flagged(bytes: &[u8], declared: usize) -> Vec<Entry<'_>> {
    let mut entries = Vec::new();
    let Some(mut at) = header::LEN.checked_add(declared.div_ceil(8)) else {
        return entries;
    };
    while entries.len() < declared {
        let Some((entry, next)) = flagged_entry(bytes, entries.len(), at) else {
            break;
        };
        entries.push(entry);
        at = next;
    }
    entries
}

fn flagged_entry(bytes: &[u8], index: usize, at: usize) -> Option<(Entry<'_>, usize)> {
    let flags = *bytes.get(header::LEN.checked_add(index / 8)?)?;
    let object = View::u32_le_at(bytes, at)?;
    let start = at.checked_add(4)?;
    if (flags >> (index % 8)) & 1 == 1 {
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
    use super::{flagged_objects, listing, Entry};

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
    fn a_clear_bit_marks_an_entry_with_a_text() {
        let mut bytes = head(3, 3);
        bytes.push(0b010);
        bytes.extend_from_slice(&20_u32.to_le_bytes());
        bytes.extend_from_slice(b"\x10a:1\0");
        bytes.extend_from_slice(&21_u32.to_le_bytes());
        bytes.extend_from_slice(&22_u32.to_le_bytes());
        bytes.extend_from_slice(b"\0");
        let found = listing(&bytes);
        assert_eq!(found.declared, 3);
        assert_eq!(found.assumed_form, None);
        assert_eq!(
            found.entries,
            [entry(20, b"a:1"), entry(21, b""), entry(22, b"")]
        );
    }

    #[test]
    fn the_bitmap_has_one_bit_for_each_entry() {
        let mut bytes = head(3, 9);
        bytes.extend_from_slice(&[0xFF, 0x00]);
        for object in 1..=9_u32 {
            bytes.extend_from_slice(&object.to_le_bytes());
        }
        bytes.extend_from_slice(b"\x14last\0");
        let found = listing(&bytes).entries;
        assert_eq!(found.len(), 9);
        assert_eq!(found[7], entry(8, b""));
        assert_eq!(found[8], entry(9, b"last"));
    }

    #[test]
    fn form_one_stores_a_counted_text_before_the_identifier() {
        let mut bytes = head(1, 2);
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        bytes.extend_from_slice(b"b:2\0");
        bytes.extend_from_slice(&30_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&31_u32.to_le_bytes());
        assert_eq!(listing(&bytes).entries, [entry(30, b"b:2"), entry(31, b"")]);
    }

    #[test]
    fn another_form_reads_as_form_three_and_names_the_form() {
        let mut bytes = head(2, 1);
        bytes.push(0b1);
        bytes.extend_from_slice(&20_u32.to_le_bytes());
        let found = listing(&bytes);
        assert_eq!(found.entries, [entry(20, b"")]);
        assert_eq!(found.assumed_form, Some(2));
        assert_eq!(listing(&head(2, 0)).assumed_form, None);
    }

    #[test]
    fn a_list_inside_an_object_reads_only_when_it_is_complete() {
        let mut bytes = vec![7; 9];
        bytes.extend_from_slice(&head(3, 2));
        bytes.push(0b10);
        bytes.extend_from_slice(&20_u32.to_le_bytes());
        bytes.extend_from_slice(b"\x10a:1\0");
        bytes.extend_from_slice(&21_u32.to_le_bytes());
        assert_eq!(flagged_objects(&bytes, 24), Some(vec![20, 21]));
        assert_eq!(flagged_objects(&bytes[..bytes.len() - 1], 24), None);
        assert_eq!(flagged_objects(&bytes, 14), None);
        assert_eq!(flagged_objects(&bytes, usize::MAX), None);
        bytes[24] = 1;
        assert_eq!(flagged_objects(&bytes, 24), None);
        assert_eq!(flagged_objects(&head(3, 0), 15), None);
    }

    #[test]
    fn an_entry_past_the_object_ends_the_listing() {
        let mut flagged = head(3, u32::MAX);
        flagged.extend_from_slice(&[0; 8]);
        assert!(listing(&flagged).entries.is_empty());
        // The text ends before its count; the count has another width.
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
