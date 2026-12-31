// SPDX-License-Identifier: Apache-2.0
//! An in-context group on a face (support type 9).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{blob, f64s, GROUP_END_HEAD};
use crate::carchive::reader::{bad, Reader, Res};
use crate::carchive::rules::feature::isblob;

pub(super) const FACE_SUPPORT: u32 = 9;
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
    let ids = usize::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| bad("face support chain count"))?;
    let Some(words) = r.p.checked_add(4).and_then(|p| p.checked_add(ids)) else {
        return Ok(None);
    };
    let Some(tail) = words.checked_add(8 + 48) else {
        return Ok(None);
    };
    let Some(body) = tail.checked_add(FACE_SUPPORT_WORDS + 16) else {
        return Ok(None);
    };
    let (
        Some(words_4),
        Some(words_8),
        Some(tail_4),
        Some(tail_8),
        Some(tail_12),
        Some(tail_16),
        Some(tail_f64s),
        Some(body_4),
    ) = (
        words.checked_add(4),
        words.checked_add(8),
        tail.checked_add(4),
        tail.checked_add(8),
        tail.checked_add(12),
        tail.checked_add(16),
        tail.checked_add(FACE_SUPPORT_WORDS),
        body.checked_add(4),
    )
    else {
        return Ok(None);
    };
    if !(r.pu32(words)? <= 1
        && r.pu32(words_4)? == 0
        && r.pu32(tail)? == 1
        && r.zeros(tail_4, 4)
        && r.pu32(tail_8)? == 1
        && r.pu32(tail_12)? == 1
        && r.zeros(tail_16, 8)
        && r.pu32(body)? == 1
        && isblob(r, body_4)?)
    {
        return Ok(None);
    }
    r.p = words_8;
    f64s(r, 6)?;
    r.p = tail_f64s;
    f64s(r, 2)?;
    r.skip(4);
    blob(r)?;
    if r.zeros(r.p, FACE_SUPPORT_BODY_TAIL)
        && r.p
            .checked_add(FACE_SUPPORT_BODY_TAIL)
            .is_some_and(|p| r.eq(p, &GROUP_END_HEAD))
    {
        r.skip(2);
        return Ok(Some(0));
    }
    Err(bad(format!("face support body end at +{}", r.p)))
}
