// SPDX-License-Identifier: Apache-2.0
//! An in-context group on a face (support type 9).

use super::{blob, f64s, GROUP_END_HEAD};
use crate::carchive::reader::{bad, Reader, Res};
use crate::carchive::rules::feature::isblob;

/// The group support type of a face: a face reference, its selection tail, a chain and the face's
/// body.
pub(super) const FACE_SUPPORT: u32 = 9;
/// The most identifiers in the chain of a face support.
const FACE_SUPPORT_CHAIN_IDS: u32 = 64;
/// The bytes from the end of the chain's six f64 to its two f64: u32 `1`, u32 `0`, u32 `1`,
/// u32 `1` and eight zero bytes.
const FACE_SUPPORT_WORDS: usize = 24;
/// The zero bytes after the body: the group's closing u16 `0` and the settings' u32 `0`.
const FACE_SUPPORT_BODY_TAIL: usize = 6;

/// A face support's chain and body after its face selection: a u32 count, that many identifiers,
/// u32 `0` or `1`, u32 `0` and six f64, then u32 `1`, u32 `0`, u32 `1`, u32 `1`, eight zero bytes,
/// two f64, u32 `1` and a compressed body, then the group's closing u16 `0` before the sketch's
/// settings. Returns that u16, or `None` when the bytes at the reader do not hold that form.
pub(super) fn chain_and_body(r: &mut Reader<'_>) -> Res<Option<u32>> {
    let count = r.pu32(r.p)?;
    if count == 0 || count > FACE_SUPPORT_CHAIN_IDS {
        return Ok(None);
    }
    let ids = 4 * usize::try_from(count).map_err(|_| bad("face support chain count"))?;
    let words = r.p + 4 + ids;
    let tail = words + 8 + 48;
    let body = tail + FACE_SUPPORT_WORDS + 16;
    if !(r.pu32(words)? <= 1
        && r.pu32(words + 4)? == 0
        && r.pu32(tail)? == 1
        && r.zeros(tail + 4, 4)
        && r.pu32(tail + 8)? == 1
        && r.pu32(tail + 12)? == 1
        && r.zeros(tail + 16, 8)
        && r.pu32(body)? == 1
        && isblob(r, body + 4)?)
    {
        return Ok(None);
    }
    r.p = words + 8;
    f64s(r, 6)?;
    r.p = tail + FACE_SUPPORT_WORDS;
    f64s(r, 2)?;
    r.skip(4);
    blob(r)?;
    if r.zeros(r.p, FACE_SUPPORT_BODY_TAIL) && r.eq(r.p + FACE_SUPPORT_BODY_TAIL, &GROUP_END_HEAD) {
        r.skip(2);
        return Ok(Some(0));
    }
    Err(bad(format!("face support body end at +{}", r.p)))
}
