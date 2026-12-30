// SPDX-License-Identifier: Apache-2.0
//! Compact-atom, compact-int, and reference-token readers.
//!
//! `object_ref` exposes the `(&[u8], &mut usize)` signature used by the `b5`
//! and `e5` scan loops. It is a thin adapter over [`Cursor`], which owns the
//! byte semantics; `counted_refs` composes it. The free-function surface is the settled boundary
//! between those position-threading loops and the cursor.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::cursor::Cursor;
use cadmpeg_core::decode::View;
use serde::{Deserialize, Serialize};

/// Reads a reference token at `*position`, advancing `*position` past it.
///
/// Bits `0x08`, `0x10`, and `0x20` of the lead state which of the three value
/// bytes follow. A lead of `0x80..=0xff` is the value itself. Any other lead
/// byte fails the read without advancing.
pub(crate) fn object_ref(bytes: &[u8], position: &mut usize) -> Option<u32> {
    let mut cursor = Cursor::new_at(bytes, *position)?;
    let value = cursor.object_ref()?;
    *position = cursor.position();
    Some(value)
}

/// Reads a count-prefixed reference list: a lead byte `0x80 + count` followed
/// by `count` reference tokens.
///
/// Returns the references and the offset just past the last token. Callers
/// that require the payload to be fully consumed check the returned offset
/// against the payload length themselves.
pub(crate) fn counted_refs(payload: &[u8]) -> Option<(Vec<u32>, usize)> {
    let count = payload.first().and_then(|lead| lead.checked_sub(0x80))?;
    let mut position = 1;
    let references = (0..count)
        .map(|_| object_ref(payload, &mut position))
        .collect::<Option<Vec<_>>>();
    references.map(|references| (references, position))
}

/// Read a catalog/entity compact atom from `view`.
///
/// Leads `0x80..=0xd0` encode `0..=80`. Leads `0xd1..=0xe4` encode
/// `(lead - 0xd1) * 256 + tail + 1`. Other leads and truncated atoms fail.
fn compact_atom_from(lead: u8, read_next: impl FnOnce() -> Option<u8>) -> Option<u32> {
    match lead {
        0x80..=0xd0 => Some(u32::from(lead.checked_sub(0x80)?)),
        0xd1..=0xe4 => u32::from(lead.checked_sub(0xd1)?)
            .checked_mul(256)?
            .checked_add(u32::from(read_next()?))?
            .checked_add(1),
        _ => None,
    }
}

pub(crate) fn read_compact_atom(view: &mut View<'_>) -> Option<u32> {
    compact_atom_from(view.u8()?, || view.u8())
}

/// Read a catalog/entity compact atom and return its value and end offset.
pub(crate) fn compact_atom(data: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut view = View::over_retained(data);
    view.seek(at)?;
    Some((read_compact_atom(&mut view)?, view.position()))
}

/// Read an entity-identity token from `view`.
///
/// `80 <u32le>` (and `32 <u32le>` when `allow_selector_32` is true) holds the
/// identity. The compact `81..=D0` token holds `lead - 81`, and the paged
/// `D1..=E4 <low>` token holds `(lead - D1) * 256 + low`.
pub(crate) fn read_entity_identity(view: &mut View<'_>, allow_selector_32: bool) -> Option<u32> {
    match view.u8()? {
        0x80 => view.u32_le(),
        0x32 if allow_selector_32 => view.u32_le(),
        lead => compact_atom_from(lead, || view.u8())?.checked_sub(1),
    }
}

/// Read an entity-identity token and return the identity and its end offset.
///
/// `80 <u32le>` holds the identity. The compact `81..=D0` token holds
/// `lead - 81`, and the paged `D1..=E4 <low>` token holds
/// `(lead - D1) * 256 + low`. Identity zero names no entity.
pub(crate) fn entity_identity(data: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut view = View::over_retained(data);
    view.seek(at)?;
    Some((read_entity_identity(&mut view, false)?, view.position()))
}

/// Byte order of multi-byte integers in a framed CATIA stream or property set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    pub(crate) fn u16_at(self, bytes: &[u8], at: usize) -> Option<u16> {
        match self {
            Self::Little => View::u16_le_at(bytes, at),
            Self::Big => View::u16_be_at(bytes, at),
        }
    }

    pub(crate) fn u32_at(self, bytes: &[u8], at: usize) -> Option<u32> {
        match self {
            Self::Little => View::u32_le_at(bytes, at),
            Self::Big => View::u32_be_at(bytes, at),
        }
    }

    pub(crate) fn u64_at(self, bytes: &[u8], at: usize) -> Option<u64> {
        match self {
            Self::Little => View::u64_le_at(bytes, at),
            Self::Big => View::u64_be_at(bytes, at),
        }
    }

    pub(crate) fn selector(self, bytes: &[u8], at: usize) -> Option<(u32, usize)> {
        if self == Self::Big && bytes.get(at) == Some(&0x80) {
            return Some((self.u32_at(bytes, at.checked_add(1)?)?, at.checked_add(5)?));
        }
        entity_identity(bytes, at)
    }
}

pub(crate) fn tag_entry(tag: u8) -> Option<usize> {
    match tag {
        0x34..=0xfd => Some(usize::from(tag.checked_sub(0x34)?)),
        _ => None,
    }
}

pub(crate) fn ordinal_entry(ordinal: u32) -> Option<usize> {
    usize::try_from(ordinal.checked_sub(1)?).ok()
}

/// Read a catalog field token and return the zero-based entry it selects and
/// its end offset.
///
/// A field token is one tag byte `34..=FD` or `32 <ordinal:u32le>`.
pub(crate) fn catalog_entry(data: &[u8], at: usize) -> Option<(usize, usize)> {
    match *data.get(at)? {
        0x32 => Some((
            ordinal_entry(View::u32_le_at(data, at.checked_add(1)?)?)?,
            at.checked_add(5)?,
        )),
        tag => Some((tag_entry(tag)?, at.checked_add(1)?)),
    }
}

pub(crate) fn compact_prefix(data: &[u8], at: usize) -> Option<(usize, usize, usize)> {
    const LEAD_BITS: u8 = 0x1f;
    const FLAG_BITS: u8 = 0x0d;
    let class = at.checked_add(crate::layout::compact_definition_prefix_header::LEN)?;
    let [lead, flags] = *data.get(at..class)? else {
        return None;
    };
    (lead & !LEAD_BITS == 0 && flags & !FLAG_BITS == 0).then_some(())?;
    let (_, second) = catalog_entry(data, class)?;
    let (_, end) = catalog_entry(data, second)?;
    Some((class, second, end))
}

pub(crate) fn read_catalog_entry(view: &mut View<'_>) -> Option<u32> {
    let entry = match view.u8()? {
        0x32 => ordinal_entry(view.u32_le()?)?,
        tag => tag_entry(tag)?,
    };
    u32::try_from(entry).ok()
}

/// Stored token of one compact field: a class, a second prefix field, or a
/// payload field tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaFieldToken {
    /// One-byte tag: the entry's one-based ordinal plus `33`.
    Tag(u8),
    /// Wide `32 <ordinal:u32le>` field: the entry's one-based ordinal.
    Wide(u32),
}

/// One field token at the start of `bytes` and the bytes after it: the wide
/// field `32 <ordinal:u32le>` or one tag byte.
pub(crate) fn field_token(bytes: &[u8]) -> Option<(CatiaFieldToken, &[u8])> {
    let (_, end) = catalog_entry(bytes, 0)?;
    let token = match *bytes.first()? {
        0x32 => CatiaFieldToken::Wide(View::u32_le_at(bytes, 1)?),
        tag => CatiaFieldToken::Tag(tag),
    };
    Some((token, bytes.get(end..)?))
}

#[cfg(test)]
mod tests {
    use super::{catalog_entry, compact_prefix, entity_identity};

    #[test]
    fn a_compact_prefix_is_a_lead_flags_and_two_field_tokens() {
        for lead in [0x00, 0x01, 0x06, 0x08, 0x09, 0x10, 0x16, 0x18] {
            for flags in [0x00, 0x01, 0x04, 0x08, 0x0d] {
                assert_eq!(
                    compact_prefix(&[0xea, lead, flags, 0x35, 0x36, 0xea], 1),
                    Some((3, 4, 5)),
                    "{lead:02x} {flags:02x}"
                );
            }
        }
        assert_eq!(
            compact_prefix(&[0x00, 0x08, 0x32, 2, 0, 0, 0, 0x36], 0),
            Some((2, 7, 8))
        );
        for prefix in [
            &[0x35, 0x00, 0x35, 0x36][..],
            &[0x00, 0x02, 0x35, 0x36],
            &[0x00, 0x00, 0xfe, 0xf6],
            &[0x00, 0x00, 0x35],
        ] {
            assert_eq!(compact_prefix(prefix, 0), None, "{prefix:02x?}");
        }
    }

    #[test]
    fn the_field_token_forms_select_one_continuous_run_of_entries() {
        assert_eq!(catalog_entry(&[0x34], 0), Some((0, 1)));
        assert_eq!(catalog_entry(&[0xfd], 0), Some((201, 1)));
        assert_eq!(catalog_entry(&[0x32, 203, 0, 0, 0], 0), Some((202, 5)));
        assert_eq!(catalog_entry(&[0x32, 1, 0, 0, 0], 0), Some((0, 5)));
    }

    #[test]
    fn a_byte_outside_the_field_token_forms_selects_no_entry() {
        for byte in [0x00, 0x31, 0x33, 0xfe, 0xff] {
            assert_eq!(catalog_entry(&[byte], 0), None, "{byte:02x}");
        }
        assert_eq!(catalog_entry(&[0x32, 0, 0, 0, 0], 0), None);
        assert_eq!(catalog_entry(&[0x32, 1, 0, 0], 0), None);
    }

    #[test]
    fn the_entity_identity_forms_name_one_continuous_range() {
        assert_eq!(entity_identity(&[0x81], 0), Some((0, 1)));
        assert_eq!(entity_identity(&[0xd0], 0), Some((79, 1)));
        assert_eq!(entity_identity(&[0xd1, 80], 0), Some((80, 2)));
        assert_eq!(entity_identity(&[0xe4, 0xff], 0), Some((5119, 2)));
        assert_eq!(
            entity_identity(&[0x80, 0x00, 0x14, 0, 0], 0),
            Some((5120, 5))
        );
        assert_eq!(entity_identity(&[0x80, 7, 0, 0], 0), None);
        assert_eq!(entity_identity(&[0xd1], 0), None);
        assert_eq!(entity_identity(&[0x32, 7, 0, 0, 0], 0), None);
    }
}
