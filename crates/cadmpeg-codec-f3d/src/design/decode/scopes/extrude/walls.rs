// SPDX-License-Identifier: Apache-2.0
//! The thin-wall block of a current reference-aware Extrude (§3.1).

use super::super::prologue_fields::flag_byte_at;
use super::super::shared_frames::MARKED_REFERENCE_LEN;
use cadmpeg_core::decode::{index_from_u64, u64_from_index, View};

use super::super::shared_frames::marked_record_reference;
use super::side_controls::end_of_second_fields;
use crate::layout::current_extrude_face_target_payload as target_payload;
use crate::layout::current_extrude_non_target_extent_pair as extrude_extent_pair;
use crate::layout::current_extrude_wall_block as wall_block;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeMeasurement, DesignExtrudePrologue, DesignExtrudeWall, DesignExtrudeWallLocation,
    DesignExtrudeWalls,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_ir::report::loss::LossNote;

fn nullable_slot(bytes: &[u8], at: usize, members: &[u32]) -> Option<(Option<u32>, usize)> {
    match bytes.get(at)? {
        0 => Some((None, at.checked_add(1)?)),
        1 => {
            let record = marked_record_reference(bytes, at)?;
            members
                .contains(&record)
                .then_some((Some(record), at.checked_add(MARKED_REFERENCE_LEN)?))
        }
        _ => None,
    }
}

fn wall_at(bytes: &[u8], at: usize, members: &[u32]) -> Option<(DesignExtrudeWall, usize)> {
    let location = DesignExtrudeWallLocation::from_raw(View::u32_le_at(bytes, at)?)?;
    let (owner, end) = nullable_slot(bytes, at.checked_add(4)?, members)?;
    Some((
        DesignExtrudeWall {
            location,
            location_offset: u64_from_index(at),
            owner,
        },
        end,
    ))
}

fn second_side_extent(
    bytes: &[u8],
    first_side: u32,
    first_at: usize,
    second_at: usize,
    members: &[u32],
) -> Option<usize> {
    if first_side == 2 {
        let offset = first_at.checked_add(target_payload::FIRST_SIDE_OFFSET_REFERENCE)?;
        let (Some(_), _) = nullable_slot(bytes, offset, members)? else {
            return None;
        };
        let at = first_at.checked_add(target_payload::SECOND_SIDE_EXTENT)?;
        matches!(View::u32_le_at(bytes, at)?, 0 | 1).then_some(at)
    } else {
        (first_at.checked_add(extrude_extent_pair::SECOND_SIDE_EXTENT)? == second_at)
            .then_some(second_at)
    }
}

const LAST_VERSION_WITHOUT_WALLS: u32 = 6;

const FLAG_BEFORE_THIN: u64 = 1 + u64_from_index(wall_block::THIN);

pub(crate) fn stores_wall_block(
    prologue: &DesignExtrudePrologue,
    typed: bool,
    version: Option<u32>,
) -> bool {
    !typed
        && version.is_none_or(|version| version > LAST_VERSION_WITHOUT_WALLS)
        && matches!(prologue, DesignExtrudePrologue::ReferenceAware { .. })
}

pub(in crate::design::decode::scopes) fn withhold_absent_walls(
    scope: &mut DesignParameterScope,
    version: Option<u32>,
) {
    let typed = scope.has_typed_references();
    if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
        let stored = extrude
            .extrude_prologue
            .is_some_and(|prologue| stores_wall_block(&prologue, typed, version));
        extrude.extrude_walls = extrude.extrude_walls.filter(|_| stored);
    }
}

pub(crate) fn exact_extrude_walls(
    bytes: &[u8],
    prologue: &DesignExtrudePrologue,
    reference_count_at: usize,
    members: &[u32],
) -> Option<DesignExtrudeWalls> {
    let DesignExtrudePrologue::ReferenceAware {
        common,
        first_side_target_ordinal: None,
        ..
    } = prologue
    else {
        return None;
    };
    let first_side = &common.side_extent_discriminators[0];
    let [first_at, second_at] = &common.side_extent_discriminator_offsets;
    let second_at = second_side_extent(
        bytes,
        *first_side,
        index_from_u64(*first_at)?,
        index_from_u64(*second_at)?,
        members,
    )?;
    let taper_slot = end_of_second_fields(bytes, second_at)?;
    let (_, flag_at) = nullable_slot(bytes, taper_slot, members)?;
    let flagged = flag_byte_at(bytes, flag_at)?;
    let block = flag_at.checked_add(1)?;
    DesignExtrudeMeasurement::from_raw(View::u32_le_at(
        bytes,
        block.checked_add(wall_block::MEASUREMENT)?,
    )?)?;
    let thin_at = block.checked_add(wall_block::THIN)?;
    let thin = match bytes.get(thin_at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if flagged && !thin {
        return None;
    }
    let (first, second_location_at) = wall_at(
        bytes,
        block.checked_add(wall_block::FIRST_LOCATION)?,
        members,
    )?;
    let (second, end) = wall_at(bytes, second_location_at, members)?;
    (end <= reference_count_at).then_some(DesignExtrudeWalls {
        thin,
        thin_offset: u64_from_index(thin_at),
        sides: [first, second],
    })
}

/// Charge the thin-wall block of `scope` that stands behind a set flag byte.
pub(in crate::design::decode::scopes) fn flagged_wall_block_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<LossNote> {
    let DesignScopePayload::Extrude(Some(extrude)) = scope.payload() else {
        return None;
    };
    let flag_at = extrude
        .extrude_walls?
        .thin_offset
        .checked_sub(FLAG_BEFORE_THIN)?;
    flag_byte_at(bytes, index_from_u64(flag_at)?)?.then(|| {
        F3dLossCode::FeatureExtrudeWallBlockFlagAssumed.note(format!(
            "Extrude scope {} stores the byte 1 before its measurement word; the thin-wall block behind it is assumed to have the meaning that it has behind the byte 0 (DR-4208B).",
            scope.id
        ))
    })
}
