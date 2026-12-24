// SPDX-License-Identifier: Apache-2.0
//! The property block that states a display colour in the prologue of an
//! Extrude scope.

use cadmpeg_core::decode::View;

use crate::bytes::lp_utf16_bounded_view;
use crate::layout::extrude_specified_color_property_block as block;
use crate::layout::shifted_typed_reference_extrude_prologue as head;
use crate::records::presentation::APPEARANCE_LIBRARY_ID;

const APPEARANCE: &str = "PrismOpaque";

/// Offset in the scope of the first byte after the block.
const END: usize = head::MARKER + block::LEN;

/// Offset of the operation in a typed-reference scope: one absent prologue
/// reference follows the block.
pub(crate) const TYPED_OPERATION: usize = END + 1;

/// Offsets of the operation in an eleven-byte-reference scope: the absent
/// prologue reference and the prefix bytes of the type version follow the
/// block.
pub(crate) const PLAIN_OPERATIONS: [usize; 3] = [END + 1, END + 2, END + 3];

/// The offset of the operation of the scope at `start` whose property block
/// holds the `SpecifiedColor` property alone.
pub(super) fn operation_offset(bytes: &[u8], start: usize, typed: bool) -> Option<usize> {
    let at = start.checked_add(head::MARKER)?;
    if bytes.get(start.checked_add(head::ZERO_RUN_9)?..at)? != [0; 9]
        || !states_color(bytes.get(at..at.checked_add(block::LEN)?)?)
    {
        return None;
    }
    let places: &[usize] = if typed {
        &[TYPED_OPERATION]
    } else {
        &PLAIN_OPERATIONS
    };
    let prefix_at = start.checked_add(END)?;
    places.iter().find_map(|place| {
        let operation = start.checked_add(*place)?;
        (bytes
            .get(prefix_at..operation)?
            .iter()
            .all(|byte| *byte == 0)
            && matches!(View::u32_le_at(bytes, operation), Some(1..=4)))
        .then_some(operation)
    })
}

/// The red, green, blue, and alpha components of the display colour that the
/// property block of the scope at `start` holds.
pub(super) fn color(bytes: &[u8], start: usize) -> Option<[f32; 4]> {
    let at = start.checked_add(head::MARKER)?;
    let bytes = bytes.get(at..at.checked_add(block::LEN)?)?;
    if !states_color(bytes) {
        return None;
    }
    let channel = |index: usize| View::f32_le_at(bytes, block::COLOR + 4 * index);
    Some([channel(0)?, channel(1)?, channel(2)?, channel(3)?])
}

/// Whether `bytes` is a property block with one `SpecifiedColor` property.
fn states_color(bytes: &[u8]) -> bool {
    let word = |at, value| View::u32_le_at(bytes, at) == Some(value);
    let text = |at, value: &str| {
        lp_utf16_bounded_view(bytes, at, 0..=64)
            .is_some_and(|(stored, _)| stored.chars().eq(value.chars()))
    };
    bytes.get(block::PRESENT) == Some(&block::PRESENT_VALUE)
        && word(block::PROPERTY_COUNT, block::PROPERTY_COUNT_VALUE)
        && word(block::NAME_LENGTH, block::NAME_LENGTH_VALUE)
        && bytes.get(block::NAME..block::TYPE_LENGTH) == Some(&block::NAME_VALUE)
        && word(block::TYPE_LENGTH, block::TYPE_LENGTH_VALUE)
        && bytes.get(block::TYPE_GUID..block::COLOR) == Some(&block::TYPE_GUID_VALUE)
        && (0..4).all(|channel| {
            View::f32_le_at(bytes, block::COLOR + 4 * channel)
                .is_some_and(|value| (0.0..=1.0).contains(&value))
        })
        && bytes.get(block::ASSET_MANAGER) == Some(&block::ASSET_MANAGER_VALUE)
        && bytes.get(block::APPEARANCE_FLAG) == Some(&block::APPEARANCE_FLAG_VALUE)
        && word(
            block::INSTANCE_GUID_LENGTH,
            block::INSTANCE_GUID_LENGTH_VALUE,
        )
        && text(block::LIBRARY_LENGTH, APPEARANCE_LIBRARY_ID)
        && word(block::APPEARANCE_WORD, block::APPEARANCE_WORD_VALUE)
        && text(block::APPEARANCE_NAME_LENGTH, APPEARANCE)
        && word(block::TAIL_WORD, block::TAIL_WORD_VALUE)
        && View::f32_le_at(bytes, block::TAIL_SCALE) == Some(1.0)
}

#[cfg(test)]
mod tests;
