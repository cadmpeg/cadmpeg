// SPDX-License-Identifier: Apache-2.0
//! The distance tail of a distance Extrude with a legacy shifted prologue
//! (§3.1).

use cadmpeg_core::decode::{index_from_u64, u64_from_index, View};

use super::side_controls::{last_words, ONE_SIDED, SYMMETRIC};
use super::{extrude_distance_tail, member_slots_end};
use crate::design::decode::scopes::shared_frames::MARKED_REFERENCE_LEN;
use crate::layout::current_extrude_non_target_extent_pair as extent_pair;
use crate::layout::current_extrude_operation_fields as extrude_fields;
use crate::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeExtent, DesignExtrudePrologue,
};

/// The places of the measurement word after the first-side extent: with an
/// absent and with a present side-two taper slot.
const MEASUREMENTS: [usize; 2] = last_words(MARKED_REFERENCE_LEN);

/// The travel direction of the distance extents whose tail is read.
fn direction(extent: Option<DesignExtrudeExtent>) -> Option<u32> {
    match extent? {
        DesignExtrudeExtent::OneSidedDistance => Some(ONE_SIDED),
        DesignExtrudeExtent::SymmetricDistance => Some(SYMMETRIC),
        _ => None,
    }
}

/// `prologue` with the distance tail that its scope stores, when it states a
/// symmetric distance with a legacy shifted layout, or a one-sided distance
/// with an opaque word in its target-option field.
pub(super) fn with_distance_tail(
    mut prologue: DesignExtrudePrologue,
    bytes: &[u8],
    reference_count_at: usize,
    reference_members: &[u32],
) -> DesignExtrudePrologue {
    if let DesignExtrudePrologue::LegacyShifted {
        operation_offset,
        side_extent_discriminator_offsets: [first, _],
        extent,
        distance_tail,
        ..
    } = &mut prologue
    {
        *distance_tail = direction(*extent)
            .and_then(|direction| {
                read_tail(
                    bytes,
                    [*operation_offset, *first],
                    reference_count_at,
                    reference_members,
                    direction,
                )
            })
            .filter(|tail| tail.states(*extent));
    }
    prologue
}

fn read_tail(
    bytes: &[u8],
    [operation, first]: [u64; 2],
    reference_count_at: usize,
    reference_members: &[u32],
    direction: u32,
) -> Option<DesignExtrudeDistanceTail> {
    let first = index_from_u64(first)?;
    let slots = index_from_u64(operation)?.checked_add(extrude_fields::LEN)?;
    if member_slots_end(bytes, slots, reference_members)? != first
        || bytes.get(first.checked_add(4)?..first.checked_add(extent_pair::TARGET_OPTION)?)?
            != [0; 5]
    {
        return None;
    }
    let target_option_offset = first.checked_add(extent_pair::TARGET_OPTION)?;
    let second = first.checked_add(extent_pair::SECOND_SIDE_EXTENT)?;
    let second_extent = View::u32_le_at(bytes, second)?;
    if second_extent != 0 && (direction, second_extent) != (SYMMETRIC, 1) {
        return None;
    }
    extrude_distance_tail(
        bytes,
        false,
        (
            View::u32_le_at(bytes, target_option_offset)?,
            target_option_offset,
        ),
        second,
        reference_count_at,
        reference_members,
        direction,
    )
}

/// Whether the distance tail of `prologue` stands where
/// [`with_distance_tail`] reads it, before the scope reference count.
pub(crate) fn distance_tail_admitted(
    prologue: DesignExtrudePrologue,
    reference_count_offset: u64,
) -> bool {
    let DesignExtrudePrologue::LegacyShifted {
        side_extent_discriminator_offsets: [first, _],
        extent,
        distance_tail: Some(tail),
        ..
    } = prologue
    else {
        return true;
    };
    let after_first = |place: usize| first.checked_add(u64_from_index(place));
    tail.states(extent)
        && Some(tail.target_option_offset) == after_first(extent_pair::TARGET_OPTION)
        && MEASUREMENTS
            .into_iter()
            .any(|place| Some(tail.measurement_offset) == after_first(place))
        && tail
            .measurement_offset
            .checked_add(4)
            .is_some_and(|end| end <= reference_count_offset)
}

#[cfg(test)]
mod tests;
