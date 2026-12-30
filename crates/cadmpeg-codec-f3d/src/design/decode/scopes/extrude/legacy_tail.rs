// SPDX-License-Identifier: Apache-2.0
//! The distance tail of a distance Extrude with a legacy shifted prologue
//! (§3.1).

use cadmpeg_core::decode::{index_from_u64, u64_from_index, View};

use super::side_controls::{last_words, ONE_SIDED, SYMMETRIC};
use super::{extrude_distance_tail, member_slots_end};
use crate::design::decode::scopes::shared_frames::MARKED_REFERENCE_LEN;
use crate::layout::current_extrude_non_target_extent_pair as extent_pair;
use crate::layout::current_extrude_operation_fields as extrude_fields;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeExtent, DesignExtrudePrologue,
};

const MEASUREMENTS: [usize; 2] = last_words(MARKED_REFERENCE_LEN);

fn direction(extent: Option<DesignExtrudeExtent>) -> Option<u32> {
    match extent? {
        DesignExtrudeExtent::OneSidedDistance => Some(ONE_SIDED),
        DesignExtrudeExtent::SymmetricDistance => Some(SYMMETRIC),
        _ => None,
    }
}

pub(super) fn with_distance_tail(
    mut prologue: DesignExtrudePrologue,
    bytes: &[u8],
    reference_count_at: usize,
    reference_members: &[u32],
) -> DesignExtrudePrologue {
    if let DesignExtrudePrologue::LegacyShifted {
        common,
        extent,
        distance_tail,
        ..
    } = &mut prologue
    {
        *distance_tail = direction(*extent)
            .and_then(|direction| {
                read_tail(
                    bytes,
                    [
                        common.operation_offset,
                        common.side_extent_discriminator_offsets[0],
                    ],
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

pub(crate) fn distance_tail_admitted(
    prologue: DesignExtrudePrologue,
    reference_count_offset: u64,
) -> bool {
    let DesignExtrudePrologue::LegacyShifted {
        common,
        extent,
        distance_tail: Some(tail),
        ..
    } = prologue
    else {
        return true;
    };
    let first = common.side_extent_discriminator_offsets[0];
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
