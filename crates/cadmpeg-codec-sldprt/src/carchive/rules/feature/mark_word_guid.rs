//! The GUID form of a mark record that writes a word in place of its GUID count.

use super::super::super::reader::Reader;
use super::STRING_MARKER;
use crate::framed_string::MARKER as STRING_MARKER;

/// The bytes before that GUID: u16 `0`, the u32 word and ten zero bytes.
pub(super) const WORD_GUID_LEAD: usize = 16;

/// The word of a mark record's GUID form at `at`: u16 `0`, a little-endian u32, ten zero bytes
/// and the GUID as a Unicode `CString`.
pub(super) fn word_guid_at(r: &Reader<'_>, at: usize) -> Option<u32> {
    (r.zeros(at, 2) && r.zeros(at + 6, 10) && r.eq(at + WORD_GUID_LEAD, &STRING_MARKER))
        .then(|| r.pu32(at + 2).ok())
        .flatten()
}
