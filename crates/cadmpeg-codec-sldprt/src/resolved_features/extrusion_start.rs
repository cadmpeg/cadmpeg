// SPDX-License-Identifier: Apache-2.0
//! The start condition of an extrusion, from its `moFromEndSpec_c` object.
//!
//! The object follows the extrusion's block of 72, 74 or 76 bytes, or the
//! tail of a drafted block. Its leading u32 is the start type. Type `0`
//! starts on the profile plane. Type `5` starts on
//! a plane offset from the profile plane by the display-distance dimension
//! that follows the type. Every other type names no plane, and the definition
//! keeps that start unresolved. The decoder and the native validator both
//! reach the definition through [`condition`], so a start that is not type `0`
//! cannot be reported as the profile plane.

use super::is_class_token;
use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use std::collections::BTreeMap;

/// The start type that names the profile plane.
const START_PROFILE_PLANE: u32 = 0;
/// The start type that names a plane offset from the profile plane.
const START_OFFSET: u32 = 5;
/// The largest start type word; a larger word is not a start type.
const MAX_START_TYPE: u32 = 0xff;
/// The bytes from +2 of the extrusion's block. The 74-byte block opens with
/// them, and the 72-byte and 76-byte blocks write them after two bytes.
const BLOCK_ANCHOR: [u8; 6] = [1, 0, 0, 1, 0, 0];
/// Where [`BLOCK_ANCHOR`] stands in the 72-byte and 76-byte blocks.
const BLOCK_ANCHOR_AT: usize = 2;
/// The length of the block whose u32 word is followed by four zero bytes.
const SHORT_BLOCK_LEN: usize = 72;
/// The length of the block whose u32 word is followed by eight zero bytes.
const WORD_BLOCK_LEN: usize = 76;
/// Where the u32 word of the block starts, from the block start.
const BLOCK_WORD_AT: usize = 64;
/// Where the block's pointer slot starts: zero, or the draft dimension of a
/// drafted extrusion.
const DRAFT_SLOT_AT: usize = 40;
/// How far after its pointer slot the tail of a drafted block can end.
const DRAFTED_TAIL_REACH: usize = 1024;
/// The direct class declaration of a `moFromEndSpec_c` object.
const DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0f\x00moFromEndSpec_c";

/// History property naming a start that is not the profile plane.
pub(crate) const START_CONDITION: &str = "StartCondition";
/// The value of [`START_CONDITION`] for a start with no supported reading.
const UNRESOLVED: &str = "Unresolved";
/// The value of [`START_CONDITION`] for a start offset from the profile plane.
const OFFSET: &str = "Offset";

/// A start condition read from the lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartCondition {
    /// The profile plane.
    ProfilePlane,
    /// A plane offset from the profile plane by the dimension that follows
    /// the start object.
    Offset,
    /// A start with no supported reading.
    Unresolved,
}

/// The condition of one start type: type `0` is the profile plane, type `5`
/// an offset plane, every other type is unresolved.
pub(crate) fn condition(kind: u32) -> StartCondition {
    match kind {
        START_PROFILE_PLANE => StartCondition::ProfilePlane,
        START_OFFSET => StartCondition::Offset,
        _ => StartCondition::Unresolved,
    }
}

/// The condition shared by the starts of one extrusion. A start other than
/// the profile plane outweighs a profile-plane reading of the same object, and
/// an unresolved start outweighs an offset start.
pub(crate) fn common_condition(conditions: &[StartCondition]) -> StartCondition {
    if conditions.contains(&StartCondition::Unresolved) {
        StartCondition::Unresolved
    } else if conditions.contains(&StartCondition::Offset) {
        StartCondition::Offset
    } else {
        StartCondition::ProfilePlane
    }
}

/// Whether `offset` holds a class token or the marker of a class declaration.
fn object_pointer_at(payload: &[u8], offset: usize) -> bool {
    payload
        .get(offset..offset + 2)
        .and_then(|bytes| View::u16_le_at(bytes, 0))
        .is_some_and(|word| is_class_token(word) || word == u16::MAX)
}

/// Whether `len` zero bytes start at `offset`.
fn zeros_at(payload: &[u8], offset: usize, len: usize) -> bool {
    payload
        .get(offset..offset + len)
        .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
}

/// The start type of the start object at `object`, and where its type word
/// starts: a class token or the class declaration, then the type word. Type
/// `0` is followed by the 16-byte stamp; another type is followed by an object
/// pointer.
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

/// Whether a drafted tail ends at `end`: the last 34 bytes of the 76-byte
/// block, the 30-byte tail or the 32-byte compact tail.
fn drafted_tail_ends_at(payload: &[u8], end: usize) -> bool {
    use crate::layout::extrusion_drafted_block_tail as block_tail;
    use crate::layout::extrusion_drafted_compact_tail as compact_tail;
    use crate::layout::extrusion_drafted_short_tail as short_tail;
    let tail = |len: usize, flag: usize, flag_value: u32| {
        end.checked_sub(len).is_some_and(|start| {
            zeros_at(payload, start, flag)
                && View::u32_le_at(payload, start + flag) == Some(flag_value)
                && zeros_at(payload, start + flag + 4, len - flag - 4)
        })
    };
    tail(block_tail::LEN, block_tail::FLAG, block_tail::FLAG_VALUE)
        || tail(short_tail::LEN, short_tail::FLAG, short_tail::FLAG_VALUE)
        || tail(
            compact_tail::LEN,
            compact_tail::FLAG,
            compact_tail::FLAG_VALUE,
        )
}

/// The start object after the block whose [`BLOCK_ANCHOR`] stands at
/// `anchor`, and where its type word starts, with its type. A block with a
/// zero pointer slot ends with its u32 word `0` or `1` and four zero bytes
/// (72 bytes) or eight (74 or 76 bytes). A drafted block holds the draft
/// dimension in its pointer slot, and the start object follows the first
/// drafted tail after it.
fn start_after_block(payload: &[u8], anchor: usize) -> Option<(usize, u32)> {
    let at = |offset: usize| anchor + offset - BLOCK_ANCHOR_AT;
    let slot = at(DRAFT_SLOT_AT);
    if View::u16_le_at(payload, slot)? == 0 {
        if View::u32_le_at(payload, at(BLOCK_WORD_AT)).is_none_or(|word| word > 1) {
            return None;
        }
        return [WORD_BLOCK_LEN, SHORT_BLOCK_LEN]
            .into_iter()
            .filter(|&len| zeros_at(payload, at(BLOCK_WORD_AT) + 4, len - BLOCK_WORD_AT - 4))
            .find_map(|len| start_at(payload, at(len)));
    }
    if !object_pointer_at(payload, slot) {
        return None;
    }
    let end = (slot + DRAFTED_TAIL_REACH).min(payload.len());
    (slot + 2..end)
        .filter(|&object| drafted_tail_ends_at(payload, object))
        .find_map(|object| start_at(payload, object))
}

/// The start objects that an extrusion block or the direct declaration
/// identifies inside `span` of the lane payload.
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

/// The class tokens of the start objects that an extrusion block identifies
/// anywhere in the lane payload.
pub(crate) fn start_tokens(payload: &[u8]) -> Vec<u16> {
    let mut tokens = identified_starts(payload, 0..payload.len())
        .into_iter()
        .filter_map(|(body, _)| View::u16_le_at(payload, body.checked_sub(2)?))
        .filter(|&token| is_class_token(token))
        .collect::<Vec<_>>();
    tokens.sort_unstable();
    tokens.dedup();
    tokens
}

/// The start objects written inside `span` of the lane payload: where each
/// type word starts, and the type. A start object follows an extrusion block,
/// or names its class by the direct declaration. A drafted tail at the end of
/// another block also precedes a start object when the class token after it is
/// one of `tokens`, the lane's [`start_tokens`].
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

/// The i32 `-12345` word of a handle run.
const HANDLE_RUN_WORD: [u8; 4] = (-12_345_i32).to_le_bytes();
/// The first bytes of the block of an extrusion that ends at a vertex.
const VERTEX_BLOCK_LEAD: [u8; 5] = [0, 0, 1, 0, 0];

/// The number of i32 `-12345` words that start at `offset`.
pub(crate) fn handle_run_len(payload: &[u8], offset: usize) -> usize {
    payload
        .get(offset..)
        .unwrap_or_default()
        .chunks_exact(HANDLE_RUN_WORD.len())
        .take_while(|word| *word == HANDLE_RUN_WORD)
        .count()
}

/// The vertex position, in metres, that a run of two or more i32 `-12345`
/// words at `run` stores: after the run, a zero u32, the schema version, as
/// many zero u32 words as the run holds and three finite f64. Also where the
/// position ends.
pub(crate) fn handle_run_point(payload: &[u8], run: usize) -> Option<([f64; 3], usize)> {
    use crate::layout::extrusion_vertex_point_tail as tail;
    let words = handle_run_len(payload, run);
    let run_end = run + HANDLE_RUN_WORD.len() * words;
    let point = run_end + tail::LEN + HANDLE_RUN_WORD.len() * words;
    if words < 2
        || View::u32_le_at(payload, run_end + tail::ZERO_WORD) != Some(tail::ZERO_WORD_VALUE)
        || !zeros_at(payload, run_end + tail::LEN, point - run_end - tail::LEN)
    {
        return None;
    }
    let mut position = [0.0; 3];
    for (index, coordinate) in position.iter_mut().enumerate() {
        *coordinate = View::f64_le_at(payload, point + index * size_of::<f64>())
            .filter(|value| value.is_finite())?;
    }
    Some((position, point + 3 * size_of::<f64>()))
}

/// The vertex, in metres, that the block of an up-to-vertex extrusion at
/// `block` stores, and where the 74-byte block after the vertex starts: the
/// block head, the handle run and its vertex.
pub(crate) fn vertex_block(payload: &[u8], block: usize) -> Option<([f64; 3], usize)> {
    use crate::layout::extrusion_vertex_block_head as head;
    if payload.get(block + head::LEAD..block + head::LEAD + VERTEX_BLOCK_LEAD.len())
        != Some(&VERTEX_BLOCK_LEAD)
        || !zeros_at(
            payload,
            block + head::LEAD_ZEROS,
            head::TOKEN - head::LEAD_ZEROS,
        )
        || !zeros_at(payload, block + head::ZEROS, head::LEN - head::ZEROS)
    {
        return None;
    }
    handle_run_point(payload, block + head::LEN)
}

/// Whether the 74-byte block starts at `offset`.
pub(crate) fn block74_at(payload: &[u8], offset: usize) -> bool {
    let at = |field: usize| offset + field - BLOCK_ANCHOR_AT;
    payload.get(offset..offset + BLOCK_ANCHOR.len()) == Some(&BLOCK_ANCHOR)
        && View::u16_le_at(payload, at(DRAFT_SLOT_AT)) == Some(0)
        && View::u32_le_at(payload, at(BLOCK_WORD_AT)).is_some_and(|word| word <= 1)
        && zeros_at(
            payload,
            at(BLOCK_WORD_AT) + 4,
            WORD_BLOCK_LEN - BLOCK_WORD_AT - 4,
        )
}

/// The condition of the extrusion object spanning `span` of the lane payload:
/// the common condition of the start objects written inside it. `None` when no
/// start object has its written form there.
pub(crate) fn object_condition(
    payload: &[u8],
    span: std::ops::Range<usize>,
    tokens: &[u16],
) -> Option<StartCondition> {
    let conditions = object_starts(payload, span, tokens)
        .into_iter()
        .map(|(_, kind)| condition(kind))
        .collect::<Vec<_>>();
    (!conditions.is_empty()).then(|| common_condition(&conditions))
}

/// Record `condition` on the history properties of an extrusion. The profile
/// plane leaves them unchanged.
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
