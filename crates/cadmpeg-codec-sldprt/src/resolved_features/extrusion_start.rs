// SPDX-License-Identifier: Apache-2.0
//! The start condition of an extrusion, from its `moFromEndSpec_c` object.
//!
//! The object follows the extrusion's block of 72, 74 or 76 bytes, or the
//! tail of a drafted block. Its leading u32 is the start type. Type `0`
//! starts on the profile plane. Type `5` starts on
//! a plane offset from the profile plane by the display-distance dimension
//! that follows the type. Type `1` starts at the face or the plane of the
//! reference that follows the type, and type `2` at the point of its
//! reference; only the archive walk reads these references. The condition of
//! both, and of every other type, is unresolved. The decoder and the native validator both
//! reach the definition through [`condition`], so a start that is not type `0`
//! cannot be reported as the profile plane.

use super::is_class_token;
use crate::carchive::start_blocks::plain_block_at;
use crate::carchive::start_blocks::zeros_at;
use crate::carchive::start_blocks::BLOCK_ANCHOR;
use crate::carchive::start_blocks::WORD_BLOCK_LEN;
use crate::design_read::WalkedStartTags;
use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use std::collections::BTreeMap;

const START_PROFILE_PLANE: u32 = 0;
const START_OFFSET: u32 = 5;
// resource-cap: MAX_START_TYPE = 1
const MAX_START_TYPE: u32 = 0xff;
/// The length of the block whose u32 word is followed by four zero bytes.
const SHORT_BLOCK_LEN: usize = WORD_BLOCK_LEN - 4;
const DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0f\x00moFromEndSpec_c";

const CLASS: &str = "moFromEndSpec_c";

pub(crate) const START_CONDITION: &str = "StartCondition";
const UNRESOLVED: &str = "Unresolved";
const OFFSET: &str = "Offset";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartCondition {
    ProfilePlane,
    Offset,
    Unresolved,
}

pub(crate) fn condition(kind: u32) -> StartCondition {
    match kind {
        START_PROFILE_PLANE => StartCondition::ProfilePlane,
        START_OFFSET => StartCondition::Offset,
        _ => StartCondition::Unresolved,
    }
}

pub(crate) fn common_condition(conditions: &[StartCondition]) -> StartCondition {
    if conditions.contains(&StartCondition::Unresolved) {
        StartCondition::Unresolved
    } else if conditions.contains(&StartCondition::Offset) {
        StartCondition::Offset
    } else {
        StartCondition::ProfilePlane
    }
}

pub(crate) fn object_pointer_at(payload: &[u8], offset: usize) -> bool {
    payload
        .get(offset..offset + 2)
        .and_then(|bytes| View::u16_le_at(bytes, 0))
        .is_some_and(|word| is_class_token(word) || word == u16::MAX)
}

fn start_at(payload: &[u8], object: usize) -> Option<(usize, u32)> {
    let body = if payload.get(object..object + DECLARATION.len()) == Some(DECLARATION) {
        object + DECLARATION.len()
    } else if payload
        .get(object..object + 2)
        .and_then(|bytes| View::u16_le_at(bytes, 0))
        .is_some_and(is_class_token)
    {
        object + 2
    } else {
        return None;
    };
    let kind = View::u32_le_at(payload, body)?;
    if kind > MAX_START_TYPE {
        return None;
    }
    (kind == START_PROFILE_PLANE || object_pointer_at(payload, body + 4)).then_some((body, kind))
}

fn drafted_tail_ends_at(payload: &[u8], end: usize) -> bool {
    use crate::carchive::start_blocks::drafted_tail_at;
    use crate::layout::extrusion_drafted_compact_tail as compact_tail;
    use crate::layout::extrusion_drafted_second_slot_tail as second_slot_tail;
    use crate::layout::extrusion_drafted_short_tail as short_tail;
    let tail = |shape: (usize, usize, usize), flag_value: u32, allow_zero_flag: bool| {
        end.checked_sub(shape.0).is_some_and(|start| {
            drafted_tail_at(payload, start, shape, flag_value, allow_zero_flag)
        })
    };
    tail(
        (
            short_tail::LEN,
            short_tail::FLAG,
            short_tail::TRAILING_ZEROS,
        ),
        short_tail::FLAG_VALUE,
        false,
    ) || tail(
        (
            compact_tail::LEN,
            compact_tail::FLAG,
            compact_tail::TRAILING_ZEROS,
        ),
        compact_tail::FLAG_VALUE,
        false,
    ) || tail(
        (34, short_tail::FLAG, short_tail::TRAILING_ZEROS),
        short_tail::FLAG_VALUE,
        true,
    ) || tail(
        (
            second_slot_tail::LEN,
            second_slot_tail::FLAG,
            second_slot_tail::TRAILING_ZEROS,
        ),
        second_slot_tail::FLAG_VALUE,
        false,
    )
}

/// The start object after the block whose [`BLOCK_ANCHOR`] stands at
/// `anchor`, and where its type word starts, with its type. The block has a
/// zero pointer slot and ends with its u32 word and four zero bytes (72 bytes)
/// or eight (74 or 76 bytes).
fn start_after_block(payload: &[u8], anchor: usize) -> Option<(usize, u32)> {
    use crate::layout::extrusion_start_block as block;
    if !plain_block_at(payload, anchor) {
        return None;
    }
    let at = |field: usize| anchor + field - block::ANCHOR;
    [WORD_BLOCK_LEN, SHORT_BLOCK_LEN]
        .into_iter()
        .filter(|&len| {
            zeros_at(
                payload,
                at(block::TRAILING_ZEROS),
                len - block::TRAILING_ZEROS,
            )
        })
        .find_map(|len| start_at(payload, at(len)))
}

fn identified_starts(payload: &[u8], span: std::ops::Range<usize>) -> Vec<(usize, u32)> {
    let end = span.end.min(payload.len());
    let mut starts = (span.start..end)
        .filter(|&offset| payload.get(offset..offset + BLOCK_ANCHOR.len()) == Some(&BLOCK_ANCHOR))
        .filter_map(|anchor| start_after_block(payload, anchor))
        .filter(|&(body, _)| body < end)
        .collect::<Vec<_>>();
    starts.extend(
        memchr::memmem::find_iter(
            payload.get(span.start..end).unwrap_or_default(),
            DECLARATION,
        )
        .filter_map(|offset| start_at(payload, span.start + offset)),
    );
    starts
}

impl WalkedStartTags {
    pub(crate) fn of(exact: &super::profiles::ExactProfiles) -> Self {
        Self {
            tags: exact.class_tags(CLASS),
            ends: exact.by_lane(|walk| &walk.end_specs),
            starts: exact.by_lane(|walk| &walk.starts),
            types: exact.by_lane(|walk| &walk.start_types),
        }
    }

    pub(crate) fn lane(&self, lane: &str) -> &[u16] {
        self.tags.get(lane).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn start(
        &self,
        lane: &str,
        kind_at: usize,
    ) -> Option<&crate::carchive::reader::WalkedStart> {
        let mut starts = self.starts.get(lane)?.iter();
        starts.find(|start| start.kind_at == kind_at)
    }

    pub(crate) fn add_starts(
        &self,
        lane: &str,
        span: &std::ops::Range<usize>,
        found: &mut Vec<(usize, u32)>,
    ) {
        let types = self.types.get(lane).map_or(&[][..], Vec::as_slice);
        found.extend(types.iter().filter(|(at, _)| span.contains(at)));
        found.sort_unstable();
        found.dedup();
    }

    pub(crate) fn ends(&self, lane: &str) -> &[crate::carchive::reader::WalkedEndSpec] {
        self.ends.get(lane).map_or(&[], Vec::as_slice)
    }
}

pub(crate) fn start_tokens(payload: &[u8], walked: &[u16]) -> Vec<u16> {
    let mut tokens = identified_starts(payload, 0..payload.len())
        .into_iter()
        .filter_map(|(body, _)| View::u16_le_at(payload, body.checked_sub(2)?))
        .chain(walked.iter().copied())
        .filter(|&token| is_class_token(token))
        .collect::<Vec<_>>();
    tokens.sort_unstable();
    tokens.dedup();
    tokens
}

pub(crate) fn object_starts(
    payload: &[u8],
    span: std::ops::Range<usize>,
    tokens: &[u16],
) -> Vec<(usize, u32)> {
    let end = span.end.min(payload.len());
    let mut starts = identified_starts(payload, span.clone());
    starts.extend(
        (span.start..end)
            .filter(|&object| {
                View::u16_le_at(payload, object).is_some_and(|token| tokens.contains(&token))
                    && drafted_tail_ends_at(payload, object)
            })
            .filter_map(|object| start_at(payload, object))
            .filter(|&(body, _)| body < end),
    );
    starts.sort_unstable();
    starts.dedup();
    starts
}

pub(crate) fn object_condition(starts: &[(usize, u32)]) -> Option<StartCondition> {
    let conditions = starts
        .iter()
        .map(|(_, kind)| condition(*kind))
        .collect::<Vec<_>>();
    (!conditions.is_empty()).then(|| common_condition(&conditions))
}

pub(crate) fn insert_condition(
    properties: &mut BTreeMap<NonBlankString, String>,
    condition: StartCondition,
) -> Result<(), cadmpeg_core::CodecError> {
    let value = match condition {
        StartCondition::ProfilePlane => return Ok(()),
        StartCondition::Offset => OFFSET,
        StartCondition::Unresolved => UNRESOLVED,
    };
    let key = NonBlankString::new(START_CONDITION.to_owned())
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("blank start field name"))?;
    properties.insert(key, value.to_owned());
    Ok(())
}

#[cfg(test)]
mod tests;
