// SPDX-License-Identifier: Apache-2.0
//! The places and the extent codes of the current reference-aware Extrude
//! prologue (§3.1), for its decoder and for the native check.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u64, u64_from_index};
use cadmpeg_f3d_native::bytes::empty_prologue_end;

use super::specified_color;
use super::OpaqueDistanceWordForm;
use crate::design::decode::scopes::prologue_fields::{CurrentParts, Fields};
use crate::design::decode::scopes::shared_frames::MARKED_REFERENCE_LEN;
use crate::layout::compact_shifted_extrude_prologue as compact;
use crate::layout::compact_typed_reference_extrude_anchor_prefix as compact_typed_anchor;
use crate::layout::current_extrude_face_target_payload as target_payload;
use crate::layout::current_extrude_non_target_extent_pair as extent_pair;
use crate::layout::current_extrude_operation_fields as extrude_fields;
use crate::layout::current_extrude_shape_target_extent_prefix as extrude_target;
use crate::layout::offset_23_extrude_prologue as offset_23;
use crate::layout::offset_24_extrude_prologue as offset_24;
use crate::layout::shifted_extrude_prologue as shifted;
use crate::layout::shifted_typed_reference_extrude_prologue as shifted_typed;
use crate::layout::typed_reference_extrude_anchor_prefix as typed_anchor;
use crate::layout::typed_reference_extrude_prologue as typed;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{local_reference_len, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudePrologueReference,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

/// The operation when no other form of the plain prefix holds.
pub(super) const DEFAULT_OPERATION: usize = 28;

const PLAIN_OPERATIONS: [usize; 5] = [
    offset_23::OPERATION,
    offset_24::OPERATION,
    compact::OPERATION,
    shifted::OPERATION,
    DEFAULT_OPERATION,
];

/// A prefix of zero bytes before a typed-reference operation.
pub(super) struct TypedPrefix {
    prologue_end: usize,
    /// The construction-group reference between the zero bytes and the operation.
    pub(super) group: Option<usize>,
    pub(super) operation: usize,
}

/// The typed prefixes, in the order in which a prologue is read.
pub(super) const TYPED_PREFIXES: [TypedPrefix; 4] = [
    TypedPrefix {
        prologue_end: compact_typed_anchor::CONSTRUCTION_GROUP_REFERENCE,
        group: None,
        operation: typed::OPERATION,
    },
    TypedPrefix {
        prologue_end: typed_anchor::CONSTRUCTION_GROUP_REFERENCE,
        group: None,
        operation: shifted_typed::OPERATION,
    },
    TypedPrefix {
        prologue_end: typed_anchor::CONSTRUCTION_GROUP_REFERENCE,
        group: Some(typed_anchor::CONSTRUCTION_GROUP_REFERENCE),
        operation: typed_anchor::LEN,
    },
    TypedPrefix {
        prologue_end: compact_typed_anchor::CONSTRUCTION_GROUP_REFERENCE,
        group: Some(compact_typed_anchor::CONSTRUCTION_GROUP_REFERENCE),
        operation: compact_typed_anchor::LEN,
    },
];

impl TypedPrefix {
    /// Whether the bytes before the group reference or the operation have this form.
    pub(super) fn holds(&self, bytes: &[u8], start: usize) -> bool {
        bytes.get(start..).is_some_and(|scope| {
            empty_prologue_end(scope, 0) == Some(self.prologue_end)
                && zeros_in(
                    scope,
                    self.prologue_end..self.group.unwrap_or(self.operation),
                )
        })
    }
}

/// The place of the field `field` of the current face-target payload whose
/// first side extent is at `first`. A field behind a reference moves with the
/// end of the reference.
pub(in crate::design::decode::scopes) fn target_field_at(
    first: usize,
    field: usize,
    typed: bool,
) -> Option<usize> {
    let references = [
        target_payload::FIRST_SIDE_TARGET_WORD,
        target_payload::SECOND_SIDE_TARGET_WORD,
    ]
    .into_iter()
    .filter(|end| *end <= field)
    .count();
    let longer = local_reference_len(typed).checked_sub(local_reference_len(false))?;
    first
        .checked_add(field)?
        .checked_add(longer.checked_mul(references)?)
}

/// The place of the second side extent. `in_payload` tells whether the payload
/// of a first side that ends at a face states it.
pub(super) fn second_side_at(
    first: usize,
    first_code: u32,
    in_payload: bool,
    reference_count_at: usize,
    typed: bool,
) -> Option<usize> {
    match (first_code, in_payload) {
        (2, true) => target_field_at(first, target_payload::SECOND_SIDE_EXTENT, typed),
        (2, false) => reference_count_at.checked_sub(4),
        _ => first.checked_add(extent_pair::SECOND_SIDE_EXTENT),
    }
}

pub(super) const PLAIN_ANCHOR_MARKER: usize = 25;
pub(super) const PLAIN_ANCHOR_PADDING: usize = PLAIN_ANCHOR_MARKER + 5;
/// The operation behind a plain reference, and the marker byte before it.
pub(super) const PLAIN_ANCHORS: [(usize, Option<usize>); 4] =
    [(36, None), (37, None), (38, None), (38, Some(37))];

pub(super) fn plain_anchor(
    start: usize,
    (operation, marker): (usize, Option<usize>),
    record_index: u32,
) -> Option<DesignExtrudePrologueReference> {
    let offset = |place: usize| start.checked_add(place).map(u64_from_index);
    let padding = marker
        .unwrap_or(operation)
        .checked_sub(PLAIN_ANCHOR_PADDING)?;
    Some(DesignExtrudePrologueReference {
        record_index,
        type_guid: None,
        record_index_offset: offset(PLAIN_ANCHOR_MARKER + 1)?,
        trailing_zero_count: u8::try_from(padding).ok()?,
        operation_prefix_marker_offset: marker.and_then(offset),
    })
}

fn prefix_stores(
    start: usize,
    is_typed: bool,
    operation: usize,
    reference: Option<DesignExtrudePrologueReference>,
) -> bool {
    match reference {
        None if is_typed => TYPED_PREFIXES
            .iter()
            .filter(|prefix| prefix.group.is_none())
            .map(|prefix| prefix.operation)
            .chain([specified_color::TYPED_OPERATION])
            .any(|place| place == operation),
        None => PLAIN_OPERATIONS
            .into_iter()
            .chain(specified_color::PLAIN_OPERATIONS)
            .any(|place| place == operation),
        Some(reference) if reference.type_guid.is_some() => {
            is_typed
                && reference.trailing_zero_count == 0
                && reference.operation_prefix_marker_offset.is_none()
                && TYPED_PREFIXES.iter().any(|prefix| {
                    prefix.operation == operation
                        && prefix
                            .group
                            .and_then(|group| start.checked_add(group.checked_add(1)?))
                            .map(u64_from_index)
                            == Some(reference.record_index_offset)
                })
        }
        Some(reference) => PLAIN_ANCHORS.into_iter().any(|anchor| {
            anchor.0 == operation
                && plain_anchor(start, anchor, reference.record_index) == Some(reference)
        }),
    }
}

/// The extent that the travel direction and the two side-extent codes state
/// alone.
pub(crate) fn settled_extent(direction: u32, codes: [u32; 2]) -> Option<DesignExtrudeExtent> {
    match (direction, codes) {
        (1, [1, 0]) => Some(DesignExtrudeExtent::OneSidedDistance),
        (1, [2, 0]) => Some(DesignExtrudeExtent::OneSidedToFace),
        (1, [3, 0]) => Some(DesignExtrudeExtent::OneSidedThroughNext),
        (1, [4, 0]) => Some(DesignExtrudeExtent::OneSidedThroughAll),
        (2, [2, 0 | 2]) => Some(DesignExtrudeExtent::TwoSidedToFaces),
        (2, [1, 1]) => Some(DesignExtrudeExtent::TwoSidedDistance),
        (2, [1, 4]) => Some(DesignExtrudeExtent::TwoSidedDistanceThroughAll),
        (2, [4, 1]) => Some(DesignExtrudeExtent::TwoSidedThroughAllDistance),
        (2, [4, 4]) => Some(DesignExtrudeExtent::TwoSidedThroughAll),
        (3, [1, 0]) => Some(DesignExtrudeExtent::SymmetricDistance),
        (3, [4, 4]) => Some(DesignExtrudeExtent::SymmetricThroughAll),
        _ => None,
    }
}

/// The extent of a current prologue. `option` is the target option of a first
/// side that ends at a face, or the control byte of a second side that does.
pub(super) fn extent(
    [direction, face_extend]: [u32; 2],
    codes: [u32; 2],
    option: Option<u32>,
) -> Option<DesignExtrudeExtent> {
    match (direction, codes, option) {
        (2, [2, 1], Some(0)) => Some(DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero),
        (2, [2, 2], Some(0)) => Some(DesignExtrudeExtent::TwoSidedToTargetsOptionZero),
        (2, [2, 2], Some(2)) => Some(DesignExtrudeExtent::TwoSidedToTargetsOptionTwo),
        (2, [1, 2], Some(0)) => Some(DesignExtrudeExtent::TwoSidedDistanceToFace),
        (2, [1, 2], Some(1)) => Some(DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne),
        (2, [4, 2], Some(0)) => Some(DesignExtrudeExtent::TwoSidedThroughAllToFace),
        (3, [1, 1], _) if face_extend == 2 => Some(DesignExtrudeExtent::SymmetricDistance),
        _ => settled_extent(direction, codes),
    }
}

/// Whether the current layout can store `prologue` in the frame of `scope`. The
/// group that a shape target names is not checked.
pub(super) fn stores(
    start: usize,
    scope: &DesignParameterScope,
    prologue: DesignExtrudePrologue,
) -> Option<bool> {
    let DesignExtrudePrologue::ReferenceAware {
        reference,
        common,
        first_side_target_ordinal,
        distance_tail,
        opaque_distance_word,
        extent: stated,
    } = prologue
    else {
        return None;
    };
    let operation_offset = common.operation_offset;
    let codes = common.side_extent_discriminators;
    let [first_offset, second_offset] = common.side_extent_discriminator_offsets;
    let is_typed = scope.has_typed_references();
    let operation_at = index_from_u64(operation_offset)?;
    let operation = operation_at.checked_sub(start)?;
    let [first, second] = [
        index_from_u64(first_offset)?,
        index_from_u64(second_offset)?,
    ];
    let count_at = index_from_u64(scope.reference_count_offset())?;
    let fields = Fields::stated(prologue, operation_at)?;
    let target = first_side_target_ordinal.is_some();
    let parts = CurrentParts {
        reference,
        first_side_target_ordinal,
        distance_tail,
        opaque_distance_word,
    };

    let slot = (if is_typed {
        TYPED_LOCAL_REFERENCE_LEN
    } else {
        MARKED_REFERENCE_LEN
    })
    .checked_sub(1)?;
    let slots = operation_at
        .checked_add(extrude_fields::LEN + 7)?
        .checked_add(if target {
            extrude_target::FIRST_SIDE_EXTENT
        } else {
            0
        })?;
    let present = first.checked_sub(slots)?;
    let in_payload = codes[1] == 2
        || (codes[1] == 1 && stated == DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero);
    let second_side = second_side_at(first, codes[0], in_payload, count_at, is_typed);
    let word_holds = opaque_distance_word.is_none_or(|word| {
        index_from_u64(word.byte_offset)
            .and_then(|at| at.checked_sub(first))
            .is_some_and(|place| {
                OpaqueDistanceWordForm {
                    operation,
                    typed: is_typed,
                    direction_face_extend: fields.direction_face_extend_values,
                    side_extents: codes,
                    solid: fields.solid_operation,
                    start: fields.start,
                    measured: distance_tail.is_some(),
                }
                .admits(word.value, place)
            })
    });
    Some(
        prefix_stores(start, is_typed, operation, reference)
            && reference.is_none_or(|reference| scope.names_record(reference.record_index))
            && present <= slot.checked_mul(7)?
            && present.is_multiple_of(slot)
            && second_side == Some(second)
            && second.checked_add(4)? <= count_at
            && (!target || codes[0] == 2)
            && word_holds
            && [None, Some(0), Some(1), Some(2)].into_iter().any(|option| {
                extent(fields.direction_face_extend_values, codes, option) == Some(stated)
            })
            && fields.current([first, second], codes, stated, parts) == prologue,
    )
}
