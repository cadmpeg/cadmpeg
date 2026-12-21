//! The GUID pairs an in-place mark record can write after its identifier lists.

use super::super::super::reader::Reader;
use super::{objat, FFFEFF};

/// The most GUID pairs that lists word counts.
const GUID_PAIRS: u32 = 8;
/// The zero bytes that close the record before the next object.
const CLOSE_ZEROS: usize = 14;

/// Where the record ends when its lists word at `lists` counts GUID pairs: the word *n* (`1` to
/// `8`), then *n* pairs of a u32 identifier and a GUID `CString`, fourteen zero bytes and the next
/// object.
pub(super) fn pairs_end(r: &Reader<'_>, lists: usize) -> Option<usize> {
    let pairs = r
        .pu32(lists)
        .ok()
        .filter(|n| (1..=GUID_PAIRS).contains(n))?;
    let mut end = lists + 4;
    for _ in 0..pairs {
        end += 4;
        if !r.eq(end, &FFFEFF) {
            return None;
        }
        end += 4 + 2 * usize::from(r.byte(end + 3).ok()?);
    }
    (r.zeros(end, CLOSE_ZEROS) && objat(r, end + CLOSE_ZEROS)).then_some(end + CLOSE_ZEROS)
}

#[cfg(test)]
mod tests;
