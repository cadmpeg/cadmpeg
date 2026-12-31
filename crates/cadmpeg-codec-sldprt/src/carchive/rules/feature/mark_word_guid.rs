//! The GUID form of a mark record that writes a word in place of its GUID count.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::Reader;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

/// The bytes before that GUID: u16 `0`, the u32 word and ten zero bytes.
pub(super) const WORD_GUID_LEAD: usize = 16;

/// The word of a mark record's GUID form at `at`: u16 `0`, a little-endian u32, ten zero bytes
/// and the GUID as a Unicode `CString`.
pub(super) fn word_guid_at(r: &Reader<'_>, at: usize) -> Option<u32> {
    let zeros_at = at.checked_add(6)?;
    let marker_at = at.checked_add(WORD_GUID_LEAD)?;
    let word_at = at.checked_add(2)?;
    (r.zeros(at, 2) && r.zeros(zeros_at, 10) && r.eq(marker_at, &STRING_MARKER))
        .then(|| r.pu32(word_at).ok())
        .flatten()
}
