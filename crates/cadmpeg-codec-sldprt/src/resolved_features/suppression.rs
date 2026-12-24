// SPDX-License-Identifier: Apache-2.0
//! The suppression flag that a configuration's lane writes in the
//! feature-object block of each named object (`sldprt.md` §2.3). The bytes
//! give the flag of a block whose inputs are references. The archive walk of
//! the lane gives the flag of a block whose inputs are written in place, and
//! the nesting of the blocks gives it where the walk does not reach the block.

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use super::NAME_MARKER;
use crate::carchive::rules::feature::opens_with_tail_marker;
use crate::layout::feature_object_block_head as block;
use crate::layout::named_object_header as header;
use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};

mod nested;

/// What a lane's block states of its object's suppression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flag {
    /// Flag `0`: the feature is built in the lane's configuration.
    Built,
    /// Flag `1`: the feature is suppressed in the lane's configuration.
    Suppressed,
    /// The block holds `0` where the place of its flag is not settled
    /// (DI-110). A lane of the same part that states the feature suppressed
    /// settles the place, and the feature is then built in this lane.
    Unsettled,
    /// The block holds an input object written in place and neither the walk
    /// nor the nesting of the blocks gives a flag field, or its flag field
    /// holds another value: the flag is not read.
    Unread,
}

/// The offset of the suppression flag of each feature block that the archive
/// walk of a lane read, by the object identifier of its named object.
pub(crate) type WalkedFields = BTreeMap<u32, usize>;

/// The bytes that open a Unicode `CString`.
const STRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
/// The u16 that a string length byte `ff` announces.
const LONG_STRING: u8 = 0xff;
/// A class tag with bit 15 clear is a reference of two bytes; `ff 7f` opens a
/// reference whose index follows as a u32 (`sldprt.md` §2.2).
const WIDE_REFERENCE: u16 = 0x7fff;
/// The bytes of a reference whose index follows `ff 7f` as a u32.
const WIDE_REFERENCE_LEN: usize = 6;
/// The bytes of a reference with an index below `0x7fff`.
const REFERENCE_LEN: usize = 2;

/// The flag of every named object of `lane` whose header holds an object
/// identifier, and of every object of `walked`, by that identifier
/// ([`fields`]).
pub(crate) fn flags(lane: &FeatureInputLane, walked: Option<&WalkedFields>) -> BTreeMap<u32, Flag> {
    let payload: &[u8] = &lane.native_payload;
    let nested = nested::fields(payload);
    read_fields(lane, walked, &nested)
        .into_iter()
        .map(|(id, field)| {
            let flag = match field.and_then(|at| View::u16_le_at(payload, at)) {
                Some(0) => Flag::Built,
                Some(1) => Flag::Suppressed,
                None if nested.get(&id) == Some(&nested::Field::Unsettled) => Flag::Unsettled,
                _ => Flag::Unread,
            };
            (id, flag)
        })
        .collect()
}

/// The offset in the payload of `lane` of the flag of every named object
/// whose header holds an object identifier, by that identifier; `None` where
/// the flag is not read. An identifier the lane writes more than once keeps
/// its first read field. Where the bytes give no field, the field of
/// `walked`, the fields that the archive walk of the lane read, gives it, and
/// where the walk gives none, the nesting of the blocks ([`nested`]).
pub(crate) fn fields(
    lane: &FeatureInputLane,
    walked: Option<&WalkedFields>,
) -> BTreeMap<u32, Option<usize>> {
    read_fields(lane, walked, &nested::fields(&lane.native_payload))
}

/// [`fields`], with the fields that the nesting of the blocks of `lane` gives.
fn read_fields(
    lane: &FeatureInputLane,
    walked: Option<&WalkedFields>,
    nested: &BTreeMap<u32, nested::Field>,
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
    for (id, field) in &mut fields {
        if let (None, Some(&nested::Field::At(at))) = (&field, nested.get(id)) {
            *field = Some(at);
        }
    }
    fields
}

/// The end of the name string `name`, where a named-object header for `id`
/// follows it.
fn header_end(payload: &[u8], name: &FeatureInputName, id: u32) -> Option<usize> {
    let marker = usize::try_from(name.offset).ok()?;
    let units = usize::from(*payload.get(marker.checked_add(NAME_MARKER.len())?)?);
    let end = marker
        .checked_add(NAME_MARKER.len() + 1)?
        .checked_add(units.checked_mul(2)?)?;
    (View::u32_le_at(payload, end + header::OBJECT_ID)? == id).then_some(end)
}

/// The offset of the flag of the block after the header that opens at `end`,
/// or `None` where the flag is not read.
fn flag_field(payload: &[u8], end: usize) -> Option<usize> {
    after_header(payload, end).find_map(|start| block_field(payload, start))
}

/// Where the block after the header that opens at `end` can open: after the
/// string of the header, or, for a header without its string, after the
/// header or at its u32 at +12, which is then the block's u32 `0`. The form
/// after which the block's +55 string and tail marker follow is the one read.
fn after_header(payload: &[u8], end: usize) -> impl Iterator<Item = usize> + '_ {
    let after = end + header::LEN;
    let starts = match string_end(payload, after) {
        Some(string) => [Some(string), None],
        None => [Some(after), Some(end + header::WORD_12)],
    };
    starts
        .into_iter()
        .flatten()
        .filter(|&start| View::u32_le_at(payload, start + block::INPUT_ZERO) == Some(0))
}

/// The offset of the flag field of the block that opens at `start`, where its
/// input list holds references only, its +55 string and tail marker follow
/// the fixed bytes, and the flag is `0` or `1` with a zero u16 after it.
fn block_field(payload: &[u8], start: usize) -> Option<usize> {
    let inputs = input_list(payload, start)
        .filter(|inputs| !inputs.in_place)?
        .end;
    let string = inputs + FIXED_LEN;
    let tail = string_end(payload, string)?;
    if !opens_with_tail_marker(payload.get(tail..)?) {
        return None;
    }
    let at = |offset: usize| inputs + (offset - block::INPUT_WORD);
    let flag = View::u16_le_at(payload, at(block::SUPPRESSED))?;
    let zero = View::u16_le_at(payload, at(block::ZERO_14))?;
    (flag <= 1 && zero == 0).then(|| at(block::SUPPRESSED))
}

/// The bytes from the end of the inputs of a block to its +55 string.
const FIXED_LEN: usize = block::LEN - block::INPUT_WORD;

/// The references that open the input list of a block.
struct Inputs {
    /// The end of the references.
    end: usize,
    /// Whether an object written in place follows them in the list.
    in_place: bool,
}

/// The input list of the block that opens at `start`, up to its first object
/// written in place.
fn input_list(payload: &[u8], start: usize) -> Option<Inputs> {
    let count = View::u16_le_at(payload, start + block::INPUT_COUNT)?;
    let mut end = start + block::INPUT_WORD;
    for _ in 0..count {
        let tag = View::u16_le_at(payload, end)?;
        end += if tag == WIDE_REFERENCE {
            WIDE_REFERENCE_LEN
        } else if tag & 0x8000 == 0 {
            REFERENCE_LEN
        } else {
            return Some(Inputs {
                end,
                in_place: true,
            });
        };
    }
    Some(Inputs {
        end,
        in_place: false,
    })
}

/// The end of the Unicode `CString` at `at`.
fn string_end(payload: &[u8], at: usize) -> Option<usize> {
    if payload.get(at..at + STRING_MARKER.len())? != STRING_MARKER {
        return None;
    }
    let length = *payload.get(at + 3)?;
    let (units, text) = if length == LONG_STRING {
        (usize::from(View::u16_le_at(payload, at + 4)?), at + 6)
    } else {
        (usize::from(length), at + 4)
    };
    let end = text.checked_add(units.checked_mul(2)?)?;
    (end <= payload.len()).then_some(end)
}

#[cfg(test)]
mod tests;
