//! The GUID pairs an in-place mark record can write after its identifier lists.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::Reader;
use super::{objat, PMARK_GUIDS};

const CLOSE_ZEROS: usize = 14;

/// Where the record ends when its lists word at `lists` counts GUID pairs: the word *n*,
/// then *n* pairs of a u32 identifier and a GUID `CString`, fourteen zero bytes and the next
/// object.
pub(super) fn pairs_end(r: &Reader<'_>, lists: usize) -> Option<usize> {
    let pairs = r
        .pu32(lists)
        .ok()
        .filter(|n| (1..=PMARK_GUIDS).contains(n))?;
    let mut end = lists.checked_add(4)?;
    for _ in 0..pairs {
        end = r.cstring_end(end.checked_add(4)?)?;
    }
    let after = end.checked_add(CLOSE_ZEROS)?;
    (r.zeros(end, CLOSE_ZEROS) && objat(r, after)).then_some(after)
}
