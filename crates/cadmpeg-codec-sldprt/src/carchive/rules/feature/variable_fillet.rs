// SPDX-License-Identifier: Apache-2.0
//! The end of a variable fillet, which writes no `ff` block.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::{bad, Reader, Res};
use super::{
    add_or, at_class, at_class_ok, at_obj, at_zeros, fillet_end_at, FILLET_END_HEAD,
    FILLET_LIST_GAP, SUOBLIST,
};
use crate::layout::variable_fillet_lists_lead as lead;

pub(super) const LEAD_LEN: usize = lead::LEN;

/// A `suObList` that holds no object: its class tag and u16 `0`.
const EMPTY_LIST_LEN: usize = 4;

/// Whether a variable fillet's lead stands at the reader, with an edge list after it: a zero
/// byte, a byte and a u32 that are each `0` or `1`, and a zero byte. A lead of zero bytes is one
/// only where the head of the end block follows two empty lists, since a face fillet writes zero
/// bytes and empty lists before its `ff` block.
pub(super) fn lists_at(r: &Reader<'_>) -> Res<bool> {
    let at = |delta: usize| r.p.checked_add(delta);
    let (Some(flag_at), Some(word_at), Some(close_at)) =
        (at(lead::FLAG), at(lead::WORD), at(lead::CLOSE))
    else {
        return Ok(false);
    };
    let (Ok(flag @ 0..=1), Ok(word @ 0..=1)) = (r.byte(flag_at), r.pu32(word_at)) else {
        return Ok(false);
    };
    if !r.zeros(r.p, lead::FLAG)
        || !r.zeros(close_at, const { lead::LEN - lead::CLOSE })
        || !at_class(r, r.p, lead::LEN, SUOBLIST)?
    {
        return Ok(false);
    }
    Ok((flag, word) != (0, 0) || empty_lists_before_end(r))
}

/// Whether two empty lists and the head of the end block follow the lead at the reader.
fn empty_lists_before_end(r: &Reader<'_>) -> bool {
    const SECOND: usize = lead::LEN + EMPTY_LIST_LEN;
    const AFTER: usize = SECOND + EMPTY_LIST_LEN;
    let Some(after) = r.p.checked_add(AFTER) else {
        return false;
    };
    at_zeros(r, r.p, const { lead::LEN + 2 }, 2)
        && at_class_ok(r, r.p, SECOND, SUOBLIST)
        && at_zeros(r, r.p, const { SECOND + 2 }, 2)
        && after
            .checked_add(r.zero_run(after, FILLET_LIST_GAP))
            .is_some_and(|head| fillet_end_at(r, head, FILLET_END_HEAD))
}

/// A variable fillet's end: `suObList` objects, zero bytes, the head of the end block, then zero
/// bytes and `suObList` objects up to the next object or the end of the stream.
pub(super) fn read_end(r: &mut Reader<'_>) -> Res<()> {
    let mut head = false;
    loop {
        let gap = r.zero_run(r.p, FILLET_LIST_GAP);
        if let Some(gap) = (0..=gap).find(|&z| at_class_ok(r, r.p, z, SUOBLIST)) {
            // Zero bytes and a list; a list's class tag can open with a zero byte.
            r.skip(gap);
            r.ptr(None)?;
            continue;
        }
        if !head
            && r.p
                .checked_add(gap)
                .is_some_and(|p| fillet_end_at(r, p, FILLET_END_HEAD))
        {
            let skip = add_or(gap, FILLET_END_HEAD, "variable fillet end skip")?;
            r.skip(skip);
            head = true;
            continue;
        }
        if head && (at_obj(r, r.p, gap) || r.p.checked_add(gap) == Some(r.len())) {
            r.skip(gap);
            return Ok(());
        }
        return Err(bad(format!("variable fillet end at +{}", r.p)));
    }
}

#[cfg(test)]
mod tests;
