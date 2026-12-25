// SPDX-License-Identifier: Apache-2.0
//! The suppression flag of the feature-object blocks of a lane that hold an
//! input written in place (`sldprt.md` §2.3), from the nesting of the blocks.
//!
//! Such an input can hold blocks of its own, so the first block end after a
//! header need not be the end of its block. The headers whose input list
//! holds an object written in place and the block ends that no block of
//! references reaches pair like brackets. A lane whose headers and ends do
//! not pair gives no flag.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::decode::View;

use super::{after_header, input_list, string_end, FIXED_LEN, LONG_STRING, STRING_MARKER};
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::layout::feature_object_block_head as block;
use crate::layout::named_object_header as header;

/// What the twelve bytes before the fixed bytes of a block state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    /// The flag at this offset, `0` or `1`.
    At(usize),
    /// The value `0` in a run of more than twelve zero bytes, or before a
    /// non-zero u32: the place of the flag is not settled (DI-110).
    Unsettled,
}

/// The object identifier of an object that has none.
const NO_OBJECT: u32 = u32::MAX;
/// Bit 15 of the class tag before a name string or a null name pointer.
const CLASS_TAG_BIT: u16 = 0x8000;
/// The bytes of a class tag, and of a null name pointer.
const WORD_LEN: usize = 2;
/// The bytes from the flag of a block to its +55 string.
const FLAG_TO_STRING: usize = block::LEN - block::SUPPRESSED;

/// A header whose block holds an input written in place.
struct Open {
    at: usize,
    object: u32,
}

/// The flag field of each block of `payload` that holds an input written in
/// place, by its object identifier. An identifier written more than once
/// keeps its first field.
pub(super) fn fields(payload: &[u8]) -> BTreeMap<u32, Field> {
    let strings = payload
        .windows(STRING_MARKER.len())
        .enumerate()
        .filter(|(_, bytes)| *bytes == STRING_MARKER)
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let mut ends = strings
        .iter()
        .copied()
        .filter(|&at| is_block_end(payload, at))
        .collect::<HashSet<_>>();
    let mut opens = Vec::new();
    for (at, object, end) in strings.iter().filter_map(|&at| header_at(payload, at)) {
        for start in after_header(payload, end) {
            let Some(inputs) = input_list(payload, start) else {
                continue;
            };
            if inputs.in_place {
                opens.push(Open { at, object });
                break;
            }
            if ends.remove(&(inputs.end + FIXED_LEN)) {
                break;
            }
        }
    }
    pair(&opens, ends).unwrap_or_default().into_iter().fold(
        BTreeMap::new(),
        |mut fields, (object, end)| {
            if let Some(field) = field_before(payload, end) {
                fields.entry(object).or_insert(field);
            }
            fields
        },
    )
}

/// The object identifier of each of `opens` that has one, with its block end
/// of `ends`; `None` where the two do not pair.
fn pair(opens: &[Open], ends: HashSet<usize>) -> Option<Vec<(u32, usize)>> {
    let mut ends = ends.into_iter().collect::<Vec<_>>();
    ends.sort_unstable();
    let mut opens = opens.iter().peekable();
    let mut open = Vec::new();
    let mut pairs = Vec::new();
    for end in ends {
        while let Some(next) = opens.next_if(|next| next.at < end) {
            open.push(next);
        }
        let closed: &Open = open.pop()?;
        if closed.object != NO_OBJECT {
            pairs.push((closed.at, closed.object, end));
        }
    }
    if !open.is_empty() || opens.next().is_some() {
        return None;
    }
    pairs.sort_unstable();
    Some(
        pairs
            .into_iter()
            .map(|(_, object, end)| (object, end))
            .collect(),
    )
}

/// Whether a block's +55 string is at `at`, with its tail marker after it.
fn is_block_end(payload: &[u8], at: usize) -> bool {
    string_end(payload, at)
        .and_then(|end| payload.get(end..))
        .is_some_and(opens_with_tail_marker)
}

/// The named-object header that the string at `at` belongs to: the place
/// where its object opens, its object identifier and the end of its name.
/// The string is the name of an object, or the string that follows the header
/// of an object with a null name pointer and no identifier.
fn header_at(payload: &[u8], at: usize) -> Option<(usize, u32, usize)> {
    let tagged = |name: usize| {
        name.checked_sub(WORD_LEN)
            .and_then(|tag| View::u16_le_at(payload, tag))
            .is_some_and(|tag| tag & CLASS_TAG_BIT != 0)
    };
    if tagged(at) && payload.get(at + STRING_MARKER.len()) != Some(&LONG_STRING) {
        let end = string_end(payload, at)?;
        let object = View::u32_le_at(payload, end + header::OBJECT_ID)?;
        return (object != 0).then_some((at, object, end));
    }
    let end = at.checked_sub(header::LEN)?;
    let name = end.checked_sub(WORD_LEN)?;
    let nameless = tagged(name)
        && View::u16_le_at(payload, name)? == 0
        && View::u32_le_at(payload, end + header::OBJECT_ID)? == NO_OBJECT;
    nameless.then_some((name, NO_OBJECT, end))
}

/// The flag field of the block whose +55 string is at `end`.
fn field_before(payload: &[u8], end: usize) -> Option<Field> {
    let at = end.checked_sub(FLAG_TO_STRING)?;
    let inputs_end = at.checked_sub(block::SUPPRESSED - block::INPUT_WORD)?;
    let last = *payload.get(inputs_end.checked_sub(1)?)?;
    if View::u32_le_at(payload, inputs_end)? != 0
        || View::u16_le_at(payload, at + (block::ZERO_14 - block::SUPPRESSED))? != 0
    {
        return None;
    }
    let after = View::u32_le_at(payload, at + FLAG_TO_WORD_16)?;
    match View::u16_le_at(payload, at)? {
        1 if after == 0 => Some(Field::At(at)),
        0 if after == 0 && last != 0 => Some(Field::At(at)),
        0 => Some(Field::Unsettled),
        _ => None,
    }
}

/// The bytes from the flag of a block to its u32 at +16.
const FLAG_TO_WORD_16: usize = 4;

#[cfg(test)]
mod tests;
