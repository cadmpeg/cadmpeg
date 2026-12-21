// SPDX-License-Identifier: Apache-2.0
//! The counted close of a mark record (`moPMarkRecord_c`).

use crate::carchive::reader::{Reader, Res, V};

/// The zero bytes before the u16 count of a mark record's close.
const LEAD: usize = 8;
/// The most back-references in that close.
const REFS_MAX: u16 = 16;
/// The zero bytes after those back-references.
const TAIL: usize = 4;

/// The close of a mark record's zero form in its counted form: eight zero bytes, a u16 count,
/// that many back-references and four zero bytes. The fourteen zero bytes of the usual close are
/// this form with a count of `0`. Returns the back-references with the reader after the close,
/// or `None`, with the reader in place, when the count is not `1` to `16`.
pub(crate) fn counted(r: &mut Reader<'_>) -> Res<Option<V>> {
    if !r.zeros(r.p, LEAD) {
        return Ok(None);
    }
    let n = r.pu16(r.p + LEAD)?;
    if !(1..=REFS_MAX).contains(&n) {
        return Ok(None);
    }
    let refs_at = r.p + LEAD + 2;
    let n = usize::from(n);
    let back_ref = |at: usize| r.pu16(at).is_ok_and(|w| w != 0 && w & 0x8000 == 0);
    let tail = refs_at + 2 * n;
    if !((0..n).all(|k| back_ref(refs_at + 2 * k)) && r.zeros(tail, TAIL)) {
        return Ok(None);
    }
    let refs = (0..n)
        .map(|k| r.pu16(refs_at + 2 * k).map(V::from))
        .collect::<Res<Vec<_>>>()?;
    r.p = tail + TAIL;
    Ok(Some(V::map([("close_refs", V::from(refs))])))
}
