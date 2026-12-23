// SPDX-License-Identifier: Apache-2.0
//! The control fields beside the side extents of an Extrude (§3.1).

use cadmpeg_core::decode::{index_from_u64, u64_from_index, View};

use super::reference_slots;
use crate::layout::current_extrude_non_target_extent_pair as extent_pair;
use crate::layout::current_extrude_tapered_through_all_tail as tapered_all;
use crate::layout::shifted_extrude_offset_profile_extent_lane as offset_lane;
use crate::records::feature::extrude::{
    DesignExtrudePrologue, DesignExtrudeSideControls, DesignExtrudeTargetOrdinal,
};

const TO_TARGET: u32 = 2;
const THROUGH_ALL: u32 = 4;
/// The nonzero control word of a through-all side.
const THROUGH_ALL_CONTROL: u32 = 2;
/// The nonzero prefix of the control word of a through-all second side.
const THROUGH_ALL_PREFIX: u16 = 1;
const SECOND_PREFIX: usize = tapered_all::ZERO_RUN_2 - tapered_all::SECOND_SIDE_EXTENT;
const SECOND_CONTROL: usize = tapered_all::SECOND_CONTROL - tapered_all::SECOND_SIDE_EXTENT;
/// The offset, after the first-side extent, of the byte that follows the control
/// word of the second side.
pub(super) const SECOND_FIELDS_END: usize = extent_pair::SECOND_SIDE_EXTENT + SECOND_CONTROL + 4;
/// The distance between the side extents of a widened legacy extent lane.
const WIDENED_LANE: usize = offset_lane::SECOND_SIDE_EXTENT - offset_lane::FIRST_SIDE_EXTENT;

/// Whether `ordinal` can stand before the extent of a shape target. In that
/// place a through-all side and its control word have the bytes of the ordinal
/// [`THROUGH_ALL`] and its target extent.
pub(crate) fn shape_target_ordinal_admitted(ordinal: u32) -> bool {
    ordinal != THROUGH_ALL
}

/// Whether a side of extent `extent` can store the control word `control`.
pub(super) fn side_control_admitted(extent: u32, control: u32) -> bool {
    control == 0 || (extent == THROUGH_ALL && control == THROUGH_ALL_CONTROL)
}

/// Whether a second side of extent `extent` can store `prefix` and `control`.
fn second_fields_admitted(extent: u32, prefix: u16, control: u32) -> bool {
    side_control_admitted(extent, control)
        && (prefix == 0 || (extent == THROUGH_ALL && prefix == THROUGH_ALL_PREFIX))
}

/// The prefix and the control word after the second-side extent at `second`.
fn second_fields(bytes: &[u8], second: usize) -> Option<(u16, u32)> {
    Some((
        View::u16_le_at(bytes, second.checked_add(SECOND_PREFIX)?)?,
        View::u32_le_at(bytes, second.checked_add(SECOND_CONTROL)?)?,
    ))
}

/// The offset after the prefix and the control word of the second-side extent
/// at `second`, when its side can store them.
pub(super) fn end_of_second_fields(bytes: &[u8], second: usize) -> Option<usize> {
    let extent = View::u32_le_at(bytes, second)?;
    let (prefix, control) = second_fields(bytes, second)?;
    second_fields_admitted(extent, prefix, control)
        .then(|| second.checked_add(SECOND_CONTROL)?.checked_add(4))
        .flatten()
}

/// The two side extents of a prologue whose first side stores its control word
/// between them.
#[derive(Clone, Copy)]
struct SidePair {
    direction: u32,
    extents: [u32; 2],
    offsets: [u64; 2],
    widened: bool,
}

impl SidePair {
    fn of(prologue: DesignExtrudePrologue) -> Option<Self> {
        let (DesignExtrudePrologue::ReferenceAware {
            direction_face_extend_values: [direction, _],
            side_extent_discriminators: extents,
            side_extent_discriminator_offsets: offsets,
            ..
        }
        | DesignExtrudePrologue::ShiftedReferenceAware {
            direction_face_extend_values: [direction, _],
            side_extent_discriminators: extents,
            side_extent_discriminator_offsets: offsets,
            ..
        }
        | DesignExtrudePrologue::LegacyShifted {
            direction_face_extend_values: [direction, _],
            side_extent_discriminators: extents,
            side_extent_discriminator_offsets: offsets,
            ..
        }) = prologue
        else {
            return None;
        };
        let distance = offsets[1].checked_sub(offsets[0])?;
        let widened = matches!(prologue, DesignExtrudePrologue::LegacyShifted { .. })
            && distance == u64_from_index(WIDENED_LANE);
        (extents[0] != TO_TARGET
            && (widened || distance == u64_from_index(extent_pair::SECOND_SIDE_EXTENT)))
        .then_some(Self {
            direction,
            extents,
            offsets,
            widened,
        })
    }

    /// Whether the second side stores a prefix and a control word.
    fn has_second_fields(self) -> bool {
        !self.widened && matches!(self.direction, 2 | 3) && self.extents[1] != TO_TARGET
    }

    /// Whether the extent of a through-all side with control word `2` is
    /// settled for these sides in the plain spelling.
    fn settles_through_all_control(self) -> bool {
        const DISTANCE: u32 = 1;
        match self.direction {
            1 => true,
            2 => matches!(self.extents, [DISTANCE | THROUGH_ALL, THROUGH_ALL]),
            _ => false,
        }
    }

    /// The shape target that a through-all first side with a nonzero control
    /// word also spells.
    fn shape_target(self, first_control: u32) -> Option<DesignExtrudeTargetOrdinal> {
        (self.extents[0] == THROUGH_ALL && first_control == THROUGH_ALL_CONTROL).then_some(
            DesignExtrudeTargetOrdinal {
                scope_reference_ordinal: THROUGH_ALL,
                scope_reference_ordinal_offset: self.offsets[0],
            },
        )
    }
}

/// The control fields of the sides of `prologue`, when one of them is nonzero.
pub(crate) fn exact_extrude_side_controls(
    bytes: &[u8],
    prologue: DesignExtrudePrologue,
    typed: bool,
    members: &[u32],
) -> Option<DesignExtrudeSideControls> {
    let pair = SidePair::of(prologue)?;
    let slots = reference_slots(bytes, prologue, typed)?;
    let control = index_from_u64(pair.offsets[0])?.checked_add(extent_pair::CONTROL)?;
    let first = View::u32_le_at(bytes, control)?;
    let (second_prefix, second) = if pair.has_second_fields() {
        second_fields(bytes, index_from_u64(pair.offsets[1])?)?
    } else {
        (0, 0)
    };
    let shape_target = pair.shape_target(first).filter(|target| {
        index_from_u64(u64::from(target.scope_reference_ordinal))
            .and_then(|ordinal| members.get(ordinal))
            .is_some_and(|member| slots[6] == Some(*member))
    });
    let controls = DesignExtrudeSideControls {
        first,
        second_prefix,
        second,
        shape_target,
    };
    controls.is_stated().then_some(controls)
}

/// The reference spelling of an Extrude prologue that stores side controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SideSpelling {
    Plain,
    Typed,
    LegacyShifted,
}

impl SideSpelling {
    pub(crate) fn of(prologue: DesignExtrudePrologue, typed: bool) -> Self {
        match prologue {
            _ if typed => Self::Typed,
            DesignExtrudePrologue::ReferenceAware { .. } => Self::Plain,
            _ => Self::LegacyShifted,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain reference",
            Self::Typed => "typed-reference",
            Self::LegacyShifted => "legacy shifted",
        }
    }
}

/// Whether the first control word, the second prefix, and the second control
/// word of `controls` each have a value whose extent is settled for the sides of
/// `prologue` in `spelling`.
pub(crate) fn settled_side_controls(
    controls: DesignExtrudeSideControls,
    prologue: DesignExtrudePrologue,
    spelling: SideSpelling,
) -> [bool; 3] {
    let pair = SidePair::of(prologue);
    let extents = pair.map_or([0; 2], |pair| pair.extents);
    let controlled =
        spelling == SideSpelling::Plain && pair.is_some_and(SidePair::settles_through_all_control);
    let word = |extent: u32, control: u32| {
        control == 0 || (controlled && side_control_admitted(extent, control))
    };
    [
        word(extents[0], controls.first),
        controls.second_prefix == 0,
        word(extents[1], controls.second),
    ]
}

/// Whether [`exact_extrude_side_controls`] can state `controls` for `prologue`
/// in a scope with `member_count` references.
pub(crate) fn extrude_side_controls_admitted(
    controls: DesignExtrudeSideControls,
    prologue: DesignExtrudePrologue,
    member_count: usize,
) -> bool {
    let Some(pair) = SidePair::of(prologue) else {
        return false;
    };
    let reference_aware = matches!(prologue, DesignExtrudePrologue::ReferenceAware { .. });
    let DesignExtrudeSideControls {
        first,
        second_prefix,
        second,
        shape_target,
    } = controls;
    controls.is_stated()
        && (!reference_aware || side_control_admitted(pair.extents[0], first))
        && (pair.has_second_fields() || (second_prefix, second) == (0, 0))
        && (prologue.distance_tail().is_none()
            || second_fields_admitted(pair.extents[1], second_prefix, second))
        && shape_target.is_none_or(|target| {
            pair.shape_target(first) == Some(target)
                && index_from_u64(u64::from(target.scope_reference_ordinal))
                    .is_some_and(|ordinal| ordinal < member_count)
        })
}

#[cfg(test)]
mod tests;
