// SPDX-License-Identifier: Apache-2.0
//! The suppression flag that a configuration's lane writes in the
//! feature-object block of each named object (`sldprt.md` §2.3). The bytes
//! give the flag of a block whose inputs are references; the archive walk of
//! the lane gives the flag of a block whose inputs are written in place.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::carchive::WalkedFields;
use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use super::names::name_end;
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::layout::feature_object_block_head as block;
use crate::layout::named_object_header as header;
use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};
use crate::word::back_ref_at;
use cadmpeg_core::mfc_string::text_range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flag {
    Built,
    Suppressed,
    Unread,
}

const NULL_POINTER_LEN: usize = 2;

pub(crate) fn flags(lane: &FeatureInputLane, walked: Option<&WalkedFields>) -> BTreeMap<u32, Flag> {
    let payload: &[u8] = &lane.native_payload;
    fields(lane, walked)
        .into_iter()
        .map(|(id, field)| {
            let flag = match field.and_then(|at| View::u16_le_at(payload, at)) {
                Some(0) => Flag::Built,
                Some(1) => Flag::Suppressed,
                _ => Flag::Unread,
            };
            (id, flag)
        })
        .collect()
}

pub(crate) fn fields(
    lane: &FeatureInputLane,
    walked: Option<&WalkedFields>,
) -> BTreeMap<u32, Option<usize>> {
    let payload: &[u8] = &lane.native_payload;
    let mut fields = BTreeMap::new();
    for name in &lane.names {
        let Some(id) = name.object_id.and_then(ObjectId::value) else {
            continue;
        };
        let Some(end) = header_end(payload, name, id) else {
            continue;
        };
        let field = flag_field(payload, end);
        fields
            .entry(id)
            .and_modify(|held: &mut Option<usize>| {
                if held.is_none() {
                    *held = field;
                }
            })
            .or_insert(field);
    }
    for (&id, &at) in walked.into_iter().flatten() {
        fields.entry(id).or_insert(None).get_or_insert(at);
    }
    fields
}

fn header_end(payload: &[u8], name: &FeatureInputName, id: u32) -> Option<usize> {
    let marker = usize::try_from(name.offset).ok()?;
    let end = name_end(payload, marker)?;
    if View::u32_le_at(payload, end)? != 0
        || View::u32_le_at(payload, end.checked_add(header::OBJECT_ID)?)? != id
        || View::u32_le_at(payload, end.checked_add(header::WORD_12)?)? != 0
    {
        return None;
    }
    Some(end)
}

fn flag_field(payload: &[u8], end: usize) -> Option<usize> {
    let after = end.checked_add(header::LEN)?;
    let starts = match string_end(payload, after) {
        Some(string) => vec![string],
        // A header without its string: the block opens after the header, or
        // at the header's u32 at +12, which is then the block's u32 `0`. The
        // form after which the block's +55 string and tail marker follow is
        // the one read.
        None => vec![after, end.checked_add(header::WORD_12)?],
    };
    starts
        .into_iter()
        .filter(|&start| {
            start
                .checked_add(block::INPUT_ZERO)
                .and_then(|at| View::u32_le_at(payload, at))
                == Some(0)
        })
        .find_map(|start| block_field(payload, start))
}

/// The offset of the flag field of the block that opens at `start`, where its
/// input list holds references only, its +55 string and tail marker follow
/// the fixed bytes, and the flag is `0` or `1` with a zero u16 after it.
fn block_field(payload: &[u8], start: usize) -> Option<usize> {
    let inputs = inputs_end(payload, start)?;
    let string = inputs.checked_add(block::LEN.checked_sub(block::INPUT_WORD)?)?;
    let tail = string_end(payload, string)?;
    if !opens_with_tail_marker(payload.get(tail..)?) {
        return None;
    }
    let at = |offset: usize| inputs.checked_add(offset.checked_sub(block::INPUT_WORD)?);
    let suppressed = at(block::SUPPRESSED)?;
    let flag = View::u16_le_at(payload, suppressed)?;
    let zero = View::u16_le_at(payload, at(block::ZERO_14)?)?;
    (flag <= 1 && zero == 0).then_some(suppressed)
}

fn inputs_end(payload: &[u8], start: usize) -> Option<usize> {
    let count = View::u16_le_at(payload, start.checked_add(block::INPUT_COUNT)?)?;
    let mut at = start.checked_add(block::INPUT_WORD)?;
    for _ in 0..count {
        at = match View::u16_le_at(payload, at)? {
            0 => at.checked_add(NULL_POINTER_LEN)?,
            _ => back_ref_at(payload, at)?.1,
        };
    }
    Some(at)
}

fn string_end(payload: &[u8], at: usize) -> Option<usize> {
    text_range(payload, at).map(|text| text.end)
}
