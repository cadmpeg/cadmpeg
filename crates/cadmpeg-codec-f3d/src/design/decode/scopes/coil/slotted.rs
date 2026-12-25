// SPDX-License-Identifier: Apache-2.0
//! Coil scopes whose driving dimensions occupy nullable reference slots.

use super::CoilDiscriminators;
use crate::bytes::{local_reference_target, typed_local_reference_target};
use crate::design::decode::scopes::shared_frames::rigid_transform_at;
use crate::layout::coil_compact_scope_discriminators as compact;
use crate::layout::coil_prefixed_long_scope_prologue as prologue;
use crate::layout::coil_ten_reference_compact_prologue as references;
use crate::records::feature::coil::{
    DesignCoilExtent, DesignCoilSection, DesignCoilSectionPlacement, DesignCoilTransform,
};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::identity::{MaybeRecordedValue, RecordedValue};
use cadmpeg_core::decode::{u64_from_index, View};

/// Bytes of a plain local reference with its zero tail.
const PLAIN_REFERENCE_LEN: usize = 11;
/// Bytes of a row-major f64 4x4 matrix.
const MATRIX_LEN: usize = 16 * 8;

/// The settings of one slotted Coil scope, with its matrix relative to the
/// support placement where the scope stores one.
pub(super) struct SlottedCoil {
    pub(super) discriminators: CoilDiscriminators,
    pub(super) transform: Option<DesignCoilTransform>,
}

/// Reads the reference slots of one scope in one spelling.
struct Slots<'a> {
    bytes: &'a [u8],
    view: View<'a>,
    typed: bool,
    members: &'a [u32],
}

impl Slots<'_> {
    /// A present slot, which names a member of the ordered reference table.
    fn member(&mut self) -> Option<u32> {
        let target = local_reference_target(self.bytes, self.view.position(), self.typed)?;
        self.view.take(if self.typed {
            crate::bytes::TYPED_LOCAL_REFERENCE_LEN
        } else {
            PLAIN_REFERENCE_LEN
        })?;
        self.members.contains(&target).then_some(target)
    }

    /// The slot of a driving dimension: a member where the extent has that
    /// dimension, else one zero byte.
    fn dimension(&mut self, stored: bool) -> Option<()> {
        if stored {
            self.member()?;
        } else if self.view.u8()? != 0 {
            return None;
        }
        Some(())
    }

    fn word(&mut self) -> Option<RecordedValue<u32>> {
        let offset = u64_from_index(self.view.position());
        Some(RecordedValue {
            value: self.view.u32_le()?,
            offset,
        })
    }
}

/// Read the prefixed Coil prologue slot by slot. The slots after the extent
/// word are the diameter, the height, byte `1`, the pitch, the selected-entity
/// group, the placement construction, the identity byte and its matrix, the
/// revolutions, the section position, the section size, the section shape, and
/// the taper angle.
pub(super) fn read(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    kind: &DesignFeatureKind,
    reference_members: &[u32],
) -> Option<SlottedCoil> {
    if *kind != DesignFeatureKind::CoilPrimitive {
        return None;
    }
    let bytes = bytes.get(..paired_at)?;
    let at = |offset: usize| start.checked_add(offset);
    if bytes.get(at(prologue::ZERO_RUN_9)?..at(prologue::ONE_PREFIX)?)? != [0; 9]
        || View::u32_le_at(bytes, at(prologue::ONE_PREFIX)?)? != 1
        || bytes.get(at(prologue::ZERO_FLAG)?) != Some(&0)
    {
        return None;
    }
    let left_hand_at = at(prologue::LEFT_HAND)?;
    let clockwise = match bytes.get(left_hand_at)? {
        0 => true,
        1 => false,
        _ => return None,
    };
    let operation_at = at(prologue::OPERATION)?;
    let operation = match (
        reference_members.len(),
        View::u32_le_at(bytes, operation_at)?,
    ) {
        (10, 1) => DesignExtrudeOperation::Join,
        (10, 2) => DesignExtrudeOperation::Cut,
        (10, 3) => DesignExtrudeOperation::Intersect,
        (8, 4) => DesignExtrudeOperation::NewBody,
        _ => return None,
    };
    let extent_at = at(compact::EXTENT)?;
    let (extent, height, pitch, revolutions) = match View::u32_le_at(bytes, extent_at)? {
        1 => (DesignCoilExtent::RevolutionsHeight, true, false, true),
        2 => (DesignCoilExtent::RevolutionsPitch, false, true, true),
        3 => (DesignCoilExtent::HeightPitch, true, true, false),
        _ => return None,
    };
    let first = at(references::FIRST_MEMBER_REFERENCE)?;
    let mut view = View::over_retained(bytes);
    view.seek(first)?;
    let mut slots = Slots {
        bytes,
        view,
        typed: typed_local_reference_target(bytes, first).is_some(),
        members: reference_members,
    };
    slots.member()?;
    slots.dimension(height)?;
    if slots.view.u8()? != 1 {
        return None;
    }
    slots.dimension(pitch)?;
    slots.member()?;
    let placement = slots.member()?;
    if ![1, 3]
        .into_iter()
        .any(|ordinal| reference_members.get(ordinal) == Some(&placement))
    {
        return None;
    }
    let transform = match slots.view.u8()? {
        0 => {
            let matrix_at = slots.view.position();
            let transform = rigid_transform_at(bytes, matrix_at)?;
            slots.view.take(MATRIX_LEN)?;
            if !transform.is_right_handed() {
                return None;
            }
            Some(DesignCoilTransform {
                transform,
                transform_offset: u64_from_index(matrix_at),
            })
        }
        1 => None,
        _ => return None,
    };
    slots.dimension(revolutions)?;
    let position = slots.word()?;
    let section_placement = match position.value {
        1 => DesignCoilSectionPlacement::Inside,
        2 => DesignCoilSectionPlacement::Center,
        3 => DesignCoilSectionPlacement::Outside,
        _ => return None,
    };
    slots.member()?;
    let shape = slots.word()?;
    let section = match shape.value {
        1 => DesignCoilSection::Circular,
        2 => DesignCoilSection::Square,
        3 => DesignCoilSection::ExternalTriangle,
        4 => DesignCoilSection::InternalTriangle,
        _ => return None,
    };
    slots.member()?;
    Some(SlottedCoil {
        discriminators: CoilDiscriminators {
            operation,
            operation_offset: u64_from_index(operation_at),
            extent: Some(MaybeRecordedValue::Located(RecordedValue {
                value: extent,
                offset: u64_from_index(extent_at),
            })),
            section: Some(section),
            section_offset: Some(shape.offset),
            section_placement: Some(section_placement),
            section_placement_offset: Some(position.offset),
            clockwise,
            clockwise_offset: Some(u64_from_index(left_hand_at)),
        },
        transform,
    })
}

#[cfg(test)]
mod tests;
