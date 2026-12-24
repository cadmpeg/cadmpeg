// SPDX-License-Identifier: Apache-2.0
//! Exact extrude admission frames.

use cadmpeg_core::decode::u64_from_index;

mod compact_through_all;
pub(crate) mod frame_layouts;
pub(crate) mod legacy_tail;
pub(crate) mod pick_normal;
pub(crate) mod place_words;
pub(crate) mod side_controls;
pub(crate) mod specified_color;
pub(crate) mod through_all;
pub(crate) mod walls;

use super::legacy_class_397;
use super::legacy_class_415;
use super::prologue_fields::{
    extrude_start_at, flag_byte_at, member_slots_end, reference_slots_end, u32_pair_at,
    unit_normal_at, zeros_in, Fields,
};
use super::shared_frames::extrude_operation_at;
use super::shared_frames::marked_record_reference;
use crate::design::decode::text::fixed_guid_end;
use crate::layout::class_296_261_legacy_extrude_prefix as class_296_legacy_prefix;
use crate::layout::class_296_261_two_sided_to_faces_extrude_prefix as class_296_two_faces;
use crate::layout::compact_shifted_extrude_extent_and_table_prefix as compact_extrude_extent;
use crate::layout::compact_shifted_extrude_prologue as compact_extrude;
use crate::layout::compact_typed_reference_extrude_anchor_prefix as compact_typed_anchor;
use crate::layout::current_extrude_non_target_extent_pair as extrude_extent_pair;
use crate::layout::current_extrude_operation_fields as extrude_fields;
use crate::layout::current_extrude_shape_target_extent_prefix as extrude_target;
use crate::layout::current_extrude_tapered_through_all_tail as tapered_all;
use crate::layout::early_distance_extrude_absent_prefix as early_absent;
use crate::layout::early_distance_extrude_present_prefix as early_present;
use crate::layout::legacy_class_330_blind_cut_extrude_frame as class_330_cut;
use crate::layout::legacy_class_338_two_sided_distance_extrude_frame as class_338_legacy;
use crate::layout::legacy_class_415_symmetric_extrude_prefix as class_415;
use crate::layout::legacy_reference_extrude_profile_normal as legacy_reference_normal;
use crate::layout::offset_23_extrude_prologue;
use crate::layout::offset_24_extrude_prologue;
use crate::layout::shifted_extrude_offset_283_two_sided_tail as shifted_283;
use crate::layout::shifted_extrude_prologue as shifted_extrude;
use crate::layout::shifted_reference_aware_extrude_class_323_symmetric_prefix as shifted_reference_aware_323_symmetric;
use crate::layout::shifted_reference_aware_extrude_class_323_tail as shifted_reference_aware_323_tail;
use crate::layout::shifted_reference_aware_extrude_scope_prefix as shifted_reference_aware;
use crate::layout::shifted_typed_reference_extrude_prologue as shifted_typed;
use crate::layout::typed_reference_extrude_anchor_prefix as typed_reference_anchor;
use crate::layout::typed_reference_extrude_prologue as typed_prologue;
use crate::records::feature::extrude::DesignExtrudeExtent;
use crate::records::feature::extrude::DesignExtrudeOpaqueDistanceWord;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::extrude::DesignExtrudePrologue;
use crate::records::feature::extrude::DesignExtrudePrologueReference;
use crate::records::feature::extrude::DesignExtrudeReferenceType;
use crate::records::feature::extrude::DesignExtrudeStart;
use crate::records::feature::extrude::DesignExtrudeTargetOrdinal;
use crate::records::feature::extrude::{DesignExtrudeDistanceTail, DesignExtrudeMeasurement};
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::View;
use frame_layouts::{ScopeFrame, Shifted};
use std::num::NonZeroU32;

fn exact_class_330_blind_cut(
    frame: &[u8],
    start: usize,
    references: &[u32],
) -> Option<DesignExtrudePrologue> {
    let [_, _, _, _, distance, taper, auxiliary] = references else {
        return None;
    };
    if references
        .iter()
        .enumerate()
        .any(|(index, reference)| *reference == 0 || references[..index].contains(reference))
    {
        return None;
    }
    let operation = offset_23_extrude_prologue::OPERATION;
    let field = |offset| operation + offset;
    let normal_at = field(extrude_fields::PROFILE_NORMAL);
    if frame.get(offset_23_extrude_prologue::ZERO_RUN_12..operation)? != [0; 12]
        || extrude_operation_at(frame, operation)? != DesignExtrudeOperation::Cut
        || View::u32_le_at(frame, field(extrude_fields::DIRECTION))? != 1
        || View::u32_le_at(frame, field(extrude_fields::FACE_EXTEND))? != 2
        || !flag_byte_at(frame, field(extrude_fields::GEOMETRY_KIND))?
        || extrude_start_at(frame, field(extrude_fields::START_SUPPORT))?
            != DesignExtrudeStart::ProfilePlane
        || frame.get(field(extrude_fields::ZERO_RUN_3)..normal_at)? != [0; 3]
    {
        return None;
    }
    unit_normal_at(frame, normal_at)?;
    let mut cursor = field(extrude_fields::LEN);
    for reference in [
        None,
        None,
        Some(*distance),
        Some(*auxiliary),
        None,
        Some(*taper),
        None,
    ] {
        if let Some(reference) = reference {
            if marked_record_reference(frame, cursor)? != reference {
                return None;
            }
            cursor += 11;
        } else {
            if frame.get(cursor) != Some(&0) {
                return None;
            }
            cursor += 1;
        }
    }
    if cursor != class_330_cut::FIRST_SIDE_EXTENT
        || View::u32_le_at(frame, class_330_cut::FIRST_SIDE_EXTENT)? != 1
        || View::u32_le_at(frame, class_330_cut::SECOND_SIDE_EXTENT)? != 0
        || View::u32_le_at(frame, class_330_cut::REFERENCE_COUNT)?
            != class_330_cut::REFERENCE_COUNT_VALUE
    {
        return None;
    }
    DesignExtrudePrologue::legacy_class_330_blind_cut(
        u64_from_index(start),
        flag_byte_at(frame, field(extrude_fields::DIRECTION_REVERSED))?,
    )
}

#[derive(Clone, Copy)]
pub(super) struct ExtrudeScopeSpan {
    pub(super) start: usize,
    pub(super) paired_at: usize,
    pub(super) canonical_frame_length: usize,
}

#[cfg(test)]
pub(super) fn exact_extrude_prologue(
    bytes: &[u8],
    start: usize,
    paired_at: usize,
    class_tag: &str,
    paired_class_tag: &str,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let span = ExtrudeScopeSpan {
        start,
        paired_at,
        canonical_frame_length: paired_at.checked_sub(start)?,
    };
    exact_extrude_prologue_with_canonical_length(
        bytes,
        span,
        class_tag,
        paired_class_tag,
        reference_count_at,
        reference_members,
    )
}

pub(super) fn exact_extrude_prologue_with_canonical_length(
    bytes: &[u8],
    span: ExtrudeScopeSpan,
    class_tag: &str,
    paired_class_tag: &str,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let ExtrudeScopeSpan {
        start,
        paired_at,
        canonical_frame_length,
    } = span;
    if class_tag == "323"
        && paired_class_tag == "263"
        && reference_count_at.checked_sub(start).is_some_and(|count| {
            compact_through_all::matches_frame(
                u64_from_index(canonical_frame_length),
                u64_from_index(count),
                reference_members.len(),
            )
        })
    {
        let prologue = compact_through_all::exact(bytes, start, reference_members);
        if prologue.is_some() || compact_through_all::states_two_sided_through_all(bytes, start) {
            return prologue;
        }
    }
    if reference_count_at
        .checked_sub(start)
        .is_some_and(|count_offset| {
            through_all::matches_frame(
                u64_from_index(canonical_frame_length),
                u64_from_index(count_offset),
                reference_members.len(),
            )
        })
    {
        use crate::layout::class_349_two_sided_through_all_extrude_frame as through_all_frame;
        let first = start
            .checked_add(through_all_frame::FIRST_SIDE_EXTENT)
            .and_then(|offset| View::u32_le_at(bytes, offset));
        let second = start
            .checked_add(through_all_frame::SECOND_SIDE_EXTENT)
            .and_then(|offset| View::u32_le_at(bytes, offset));
        if (first == Some(4) && !matches!(second, Some(1..=3)))
            || (second == Some(4) && !matches!(first, Some(1..=3)))
        {
            return through_all::exact(bytes, start, reference_members);
        }
    }
    let frame = ScopeFrame {
        classes: (class_tag, paired_class_tag),
        length: canonical_frame_length,
        reference_count: reference_count_at.checked_sub(start)?,
        references: reference_members.len(),
    };
    if frame.classes == ("415", "265") {
        if legacy_class_415::is_symmetric_distance_layout(frame) {
            return exact_current_extrude_prologue(
                bytes,
                start,
                reference_count_at,
                reference_members,
                true,
            );
        }
        return legacy_class_415::exact_one_sided_extrude_prologue(
            bytes,
            start,
            frame,
            reference_count_at,
            reference_members,
        );
    }
    if class_tag == "330"
        && paired_class_tag == "262"
        && canonical_frame_length == class_330_cut::LEN
        && reference_count_at.checked_sub(start) == Some(class_330_cut::REFERENCE_COUNT)
    {
        if let Some(prologue) =
            exact_class_330_blind_cut(bytes.get(start..paired_at)?, start, reference_members)
        {
            return Some(prologue);
        }
    }
    exact_shifted_reference_aware_extrude_prologue(
        bytes,
        start,
        frame,
        reference_count_at,
        reference_members,
    )
    .or_else(|| {
        exact_current_extrude_prologue(bytes, start, reference_count_at, reference_members, false)
    })
    .or_else(|| {
        legacy_class_397::exact_symmetric_extrude_prologue(bytes, start, frame, reference_members)
    })
    .or_else(|| {
        exact_class_338_two_sided_distance_extrude_prologue(bytes, start, frame, reference_members)
    })
    .or_else(|| {
        exact_legacy_shifted_extrude_prologue(bytes, start, reference_count_at, reference_members)
    })
    .or_else(|| {
        exact_compact_shifted_extrude_prologue(bytes, start, reference_count_at, reference_members)
    })
    .or_else(|| exact_compact_fixed_extrude_prologue(bytes, start, frame))
    .or_else(|| {
        exact_class_296_two_sided_to_faces_extrude_prologue(bytes, start, frame, reference_members)
    })
    .or_else(|| {
        exact_class_296_legacy_one_sided_extrude_prologue(bytes, start, frame, reference_members)
    })
    .or_else(|| exact_legacy_distance_extrude_prologue(bytes, start, reference_count_at))
    .or_else(|| exact_slotted_extrude_prologue(bytes, start, reference_count_at, reference_members))
    .or_else(|| {
        exact_opaque_distance_extrude_prologue(bytes, start, reference_count_at, reference_members)
    })
    .or_else(|| {
        exact_slot_lane_extrude_prologue(bytes, start, reference_count_at, reference_members)
    })
    .map(|prologue| {
        legacy_tail::with_distance_tail(prologue, bytes, reference_count_at, reference_members)
    })
}

/// Charge what a decoded prologue leaves out or assumes: the display colour of
/// its property block, and the prefix byte `1` before an operation at offset 24.
pub(super) fn decoded_prologue_losses(
    bytes: &[u8],
    start: usize,
    scope: &str,
    prologue: DesignExtrudePrologue,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let color = specified_color::color(bytes, start).map(|[red, green, blue, alpha]| {
        crate::loss::F3dLossCode::ExtrudeScopeColorOmitted.note(format!(
            "Extrude scope {scope} holds the display colour ({red}, {green}, {blue}, {alpha}), which the output does not state."
        ))
    });
    let operation = start.checked_add(offset_24_extrude_prologue::OPERATION);
    let flag = start.checked_add(offset_24_extrude_prologue::PREFIX_FLAG);
    let prefix = (matches!(prologue, DesignExtrudePrologue::ReferenceAware { .. })
        && operation.map(u64_from_index) == Some(prologue.operation_offset())
        && flag.and_then(|at| flag_byte_at(bytes, at)) == Some(true))
    .then(|| {
        crate::loss::F3dLossCode::FeatureExtrudePrefixByteAssumed.note(format!(
            "Extrude scope {scope} stores the prefix byte 1 before its operation; the fields behind it are assumed to have the meaning that they have behind the byte 0 (DR-4586)."
        ))
    });
    color.into_iter().chain(prefix).collect()
}

pub(super) fn extrude_prologue_loss(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> cadmpeg_ir::report::loss::LossNote {
    let mut condition = "prologue layout";
    for typed in [false, true] {
        let mut failure = "prologue layout";
        let parsed = exact_current_extrude_prologue_with(
            bytes,
            start,
            reference_count_at,
            reference_members,
            PrologueForm {
                legacy_class_415_symmetric_distance: false,
                spelling: if typed {
                    PrologueSpelling::Typed
                } else {
                    PrologueSpelling::PlainAnyDirection
                },
                opaque_distance_word: true,
            },
            &mut failure,
        );
        if parsed.is_none()
            && (condition == "prologue layout"
                || failure == "unmapped direction and side-extent combination")
        {
            condition = failure;
        }
    }
    crate::loss::F3dLossCode::FeatureExtrudePrologueUnparsed
        .note(format!("Extrude prologue admission failed: {condition}."))
}

pub(crate) fn extrude_marked_reference_slots(
    bytes: &[u8],
    prologue: DesignExtrudePrologue,
) -> Option<[Option<u32>; 7]> {
    reference_slots(bytes, prologue, false)
}

/// The seven nullable reference slots between the profile normal and the
/// first-side extent of `prologue`, in its plain or its typed spelling.
fn reference_slots(
    bytes: &[u8],
    prologue: DesignExtrudePrologue,
    typed: bool,
) -> Option<[Option<u32>; 7]> {
    let (operation_offset, first_side_extent_offset) = match prologue {
        DesignExtrudePrologue::ReferenceAware {
            operation_offset,
            side_extent_discriminator_offsets: [first_side_extent_offset, _],
            ..
        }
        | DesignExtrudePrologue::ShiftedReferenceAware {
            operation_offset,
            side_extent_discriminator_offsets: [first_side_extent_offset, _],
            ..
        }
        | DesignExtrudePrologue::LegacyShifted {
            operation_offset,
            side_extent_discriminator_offsets: [first_side_extent_offset, _],
            ..
        } => (
            usize::try_from(operation_offset).ok()?,
            usize::try_from(first_side_extent_offset).ok()?,
        ),
        DesignExtrudePrologue::LegacyDistance { .. } => return None,
    };
    let mut cursor = operation_offset
        .checked_add(extrude_fields::PROFILE_NORMAL)?
        .checked_add(24)?;
    let mut slots = [None; 7];
    for slot in &mut slots {
        match bytes.get(cursor)? {
            0 => cursor = cursor.checked_add(1)?,
            1 => {
                let (record_index, width) = if typed {
                    (
                        crate::bytes::typed_local_reference_target(bytes, cursor)?,
                        crate::bytes::TYPED_LOCAL_REFERENCE_LEN,
                    )
                } else {
                    (marked_record_reference(bytes, cursor)?, 11)
                };
                *slot = Some(record_index);
                cursor = cursor.checked_add(width)?;
            }
            _ => return None,
        }
    }
    (cursor == first_side_extent_offset).then_some(slots)
}

pub(crate) fn is_class_296_two_sided_to_faces_scope(scope: &DesignParameterScope) -> bool {
    frame_layouts::CLASS_296_TO_FACES.matches_scope(scope)
        && scope
            .extrude_prologue()
            .and_then(DesignExtrudePrologue::extent)
            == Some(DesignExtrudeExtent::TwoSidedToFaces)
}

/// Whether the word 1 at offset 20 and zero bytes stand before the operation at
/// the offset `operation`.
fn shifted_prefix_holds(bytes: &[u8], start: usize, operation: usize) -> Option<bool> {
    let zeros = start.checked_add(shifted_extrude::ZERO_RUN_3)?..start.checked_add(operation)?;
    Some(
        View::u32_le_at(bytes, start.checked_add(shifted_extrude::PREFIX_CONSTANT)?)? == 1
            && zeros_in(bytes, zeros),
    )
}

fn exact_compact_shifted_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    if !shifted_prefix_holds(bytes, start, compact_extrude::OPERATION)? {
        return None;
    }
    let operation_offset = start.checked_add(compact_extrude::OPERATION)?;
    let reference_count = reference_count_at.checked_sub(start)?;
    let side_extents = frame_layouts::compact_side_extents(start, reference_count)?;
    let prologue = frame_layouts::compact_distance(
        Fields::read(bytes, operation_offset)?,
        side_extents,
        u32_pair_at(bytes, side_extents)?,
    )?;
    if reference_count != compact_extrude_extent::REFERENCE_COUNT {
        let normal_offset = operation_offset.checked_add(extrude_fields::PROFILE_NORMAL)?;
        let zeros = operation_offset.checked_add(extrude_fields::ZERO_RUN_3)?..normal_offset;
        unit_normal_at(bytes, normal_offset)?;
        if !zeros_in(bytes, zeros)
            || extrude_marked_reference_slots(bytes, prologue)?
                .into_iter()
                .flatten()
                .any(|slot| !reference_members.contains(&slot))
        {
            return None;
        }
    }
    Some(prologue)
}

/// The compact prologues that their frame and their codes settle.
fn exact_compact_fixed_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
) -> Option<DesignExtrudePrologue> {
    let layout = [
        &frame_layouts::COMPACT_DISTANCE_TO_FACE,
        &frame_layouts::CLASS_296_TO_FACE,
        &frame_layouts::CLASS_296_SYMMETRIC,
    ]
    .into_iter()
    .find(|layout| layout.matches(frame))?;
    shifted_prefix_holds(bytes, start, compact_extrude::OPERATION)?
        .then(|| layout.read(bytes, start))
        .flatten()
}

fn exact_class_296_two_sided_to_faces_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let layout = &frame_layouts::CLASS_296_TO_FACES;
    let at = |offset: usize| start.checked_add(offset);
    if !layout.matches(frame)
        || !shifted_prefix_holds(bytes, start, compact_extrude::OPERATION)?
        || !zeros_in(
            bytes,
            at(class_296_two_faces::ZERO_RUN_3_AFTER_START)?
                ..at(class_296_two_faces::PROFILE_NORMAL)?,
        )
    {
        return None;
    }
    unit_normal_at(bytes, at(class_296_two_faces::PROFILE_NORMAL)?)?;
    let slot_end = reference_slots_end(
        bytes,
        at(class_296_two_faces::REFERENCE_SLOTS)?,
        [false, false, false, true, true, true, true],
        reference_members,
    )?;
    (slot_end == at(class_296_two_faces::FIRST_SIDE_EXTENT)?)
        .then(|| layout.read(bytes, start))
        .flatten()
}

fn exact_class_296_legacy_one_sided_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let (layout, slot_presence) = [
        (
            &frame_layouts::CLASS_296_LEGACY_TO_FACE,
            [true, false, false, true, false, true, true],
        ),
        (
            &frame_layouts::CLASS_296_LEGACY_DISTANCE,
            [true, false, true, true, false, true, false],
        ),
    ]
    .into_iter()
    .find(|(layout, _)| layout.matches(frame))?;
    let at = |offset: usize| start.checked_add(offset);
    let reference = at(class_296_legacy_prefix::REFERENCE)?;
    if View::u32_le_at(bytes, at(class_296_legacy_prefix::PREFIX_CONSTANT)?)? != 1
        || !zeros_in(
            bytes,
            at(class_296_legacy_prefix::ZERO_BEFORE_REFERENCE)?..reference,
        )
        || !reference_members.contains(&marked_record_reference(bytes, reference)?)
        || !zeros_in(
            bytes,
            reference.checked_add(5)?..at(class_296_legacy_prefix::OPERATION)?,
        )
        || !zeros_in(
            bytes,
            at(class_296_legacy_prefix::ZERO_AFTER_START)?
                ..at(class_296_legacy_prefix::PROFILE_NORMAL)?,
        )
    {
        return None;
    }
    unit_normal_at(bytes, at(legacy_reference_normal::PROFILE_NORMAL)?)?;
    let slot_end = reference_slots_end(
        bytes,
        at(legacy_reference_normal::LEN)?,
        slot_presence,
        reference_members,
    )?;
    (slot_end == at(class_296_legacy_prefix::FIRST_SIDE_EXTENT)?)
        .then(|| layout.read(bytes, start))
        .flatten()
}

fn exact_legacy_distance_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
) -> Option<DesignExtrudePrologue> {
    let (layout, operation_offset) =
        match bytes.get(start.checked_add(early_absent::ABSENT_PREFIX)?)? {
            0 => (
                &frame_layouts::EARLY_ABSENT,
                start.checked_add(early_absent::OPERATION)?,
            ),
            1 if View::u32_le_at(bytes, start.checked_add(early_present::PREFIX_VALUE)?)? == 0 => (
                &frame_layouts::EARLY_PRESENT,
                start.checked_add(early_present::OPERATION)?,
            ),
            _ => return None,
        };
    let field = |offset: usize| operation_offset.checked_add(offset);
    if View::u32_le_at(bytes, field(4)?)? != 2 {
        return None;
    }
    layout.complete(
        start,
        reference_count_at.checked_sub(start)?,
        extrude_operation_at(bytes, operation_offset)?,
        flag_byte_at(bytes, field(8)?)?,
        match View::u32_le_at(bytes, field(9)?)? {
            0 => false,
            1 => true,
            _ => return None,
        },
    )
}

fn exact_current_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
    legacy_class_415_symmetric_distance: bool,
) -> Option<DesignExtrudePrologue> {
    exact_current_extrude_prologue_with(
        bytes,
        start,
        reference_count_at,
        reference_members,
        PrologueForm {
            legacy_class_415_symmetric_distance,
            spelling: PrologueSpelling::Plain,
            opaque_distance_word: false,
        },
        &mut "prologue layout",
    )
}

/// The current Extrude prologue at the compact or shifted operation offset
/// with any travel direction.
fn exact_slotted_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    exact_current_extrude_prologue_with(
        bytes,
        start,
        reference_count_at,
        reference_members,
        PrologueForm {
            legacy_class_415_symmetric_distance: false,
            spelling: PrologueSpelling::PlainAnyDirection,
            opaque_distance_word: false,
        },
        &mut "prologue layout",
    )
}

/// The current Extrude prologue of a solid distance that holds an opaque word
/// in its target-option field. Every other form is tried first. An
/// operation at offset 23 also starts the frame whose side extents are
/// adjacent, which stores another field there, so that offset takes no word.
fn exact_opaque_distance_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    [PrologueSpelling::Plain, PrologueSpelling::PlainAnyDirection]
        .into_iter()
        .find_map(|spelling| {
            exact_current_extrude_prologue_with(
                bytes,
                start,
                reference_count_at,
                reference_members,
                PrologueForm {
                    legacy_class_415_symmetric_distance: false,
                    spelling,
                    opaque_distance_word: true,
                },
                &mut "prologue layout",
            )
        })
}

/// The stored fields that decide whether a distance Extrude can hold an opaque
/// word, and where.
#[derive(Clone, Copy)]
pub(crate) struct OpaqueDistanceWordForm {
    /// Offset of the operation in its scope.
    pub(crate) operation: usize,
    /// Whether the scope spells its references in 51 bytes.
    pub(crate) typed: bool,
    pub(crate) direction_face_extend: [u32; 2],
    pub(crate) side_extents: [u32; 2],
    pub(crate) solid: bool,
    pub(crate) start: DesignExtrudeStart,
    /// Whether the distance tail states a symmetric measurement.
    pub(crate) measured: bool,
}

impl OpaqueDistanceWordForm {
    /// Whether this form can hold `word` at `place` bytes after its first-side
    /// extent.
    pub(crate) fn admits(self, word: NonZeroU32, place: usize) -> bool {
        if place == extrude_extent_pair::TARGET_OPTION {
            self.admits_target_option(word.get())
        } else {
            self.stores_opaque_last_word() && TYPED_LAST_WORDS.contains(&place)
        }
    }

    fn admits_target_option(self, word: u32) -> bool {
        self.operation != offset_23_extrude_prologue::OPERATION
            && self.solid
            && self.start == DesignExtrudeStart::ProfilePlane
            && match (self.direction_face_extend, self.side_extents) {
                ([1, 2], [1, 0]) => !self.measured,
                ([2, 2], [1, 1]) => word == TWO_SIDED_WORD,
                ([3, 2], [1, 0]) => self.typed && self.measured,
                ([3, 2], [1, 1]) => self.measured,
                _ => false,
            }
    }

    /// Whether this is a two-sided distance.
    fn two_sided(self) -> bool {
        self.direction_face_extend[0] == 2 && self.side_extents == [1, 1]
    }

    /// Whether the word that ends the distance tail of this form is opaque.
    fn stores_opaque_last_word(self) -> bool {
        self.typed
            && (self.two_sided()
                || (self.direction_face_extend[0] == 1 && self.side_extents == [1, 0]))
    }
}

/// The Extrude prologue of a typed-reference scope, which has only the
/// typed form.
pub(super) fn exact_typed_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    exact_current_extrude_prologue_with(
        bytes,
        start,
        reference_count_at,
        reference_members,
        PrologueForm {
            legacy_class_415_symmetric_distance: false,
            spelling: PrologueSpelling::Typed,
            opaque_distance_word: true,
        },
        &mut "prologue layout",
    )
}

/// How the prologue spells its references, and the travel directions that the
/// compact and shifted operation offsets take.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PrologueSpelling {
    /// Eleven-byte references, with one direction at those offsets.
    Plain,
    /// Eleven-byte references, with any direction at those offsets.
    PlainAnyDirection,
    /// 51-byte typed references.
    Typed,
}

/// The prologue spelling and admission scope that one parse attempt accepts.
#[derive(Clone, Copy)]
struct PrologueForm {
    legacy_class_415_symmetric_distance: bool,
    spelling: PrologueSpelling,
    /// Whether the forms of `OpaqueDistanceWordForm` are admitted.
    opaque_distance_word: bool,
}

/// The current Extrude prologue in one reference spelling. The present extent
/// slots of the typed form are 51-byte typed references.
fn exact_current_extrude_prologue_with(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
    form: PrologueForm,
    failure: &mut &'static str,
) -> Option<DesignExtrudePrologue> {
    let PrologueForm {
        legacy_class_415_symmetric_distance,
        spelling,
        opaque_distance_word: admits_opaque_word,
    } = form;
    let typed = spelling == PrologueSpelling::Typed;
    let any_direction = spelling == PrologueSpelling::PlainAnyDirection;

    if legacy_class_415_symmetric_distance
        && (View::u32_le_at(bytes, start.checked_add(class_415::PREFIX_CONSTANT)?)? != 1
            || bytes.get(
                start.checked_add(class_415::ZERO_RUN_3)?
                    ..start.checked_add(class_415::OPERATION_PREFIX_MARKER)?,
            )? != [0; 3]
            || bytes.get(start.checked_add(class_415::OPERATION_PREFIX_MARKER)?) != Some(&1))
    {
        return None;
    }
    *failure = "prologue prefix or unique referenced operation";
    let names_construction_group = |at: usize| {
        crate::bytes::typed_local_reference(bytes, at).is_some_and(|(record_index, guid)| {
            guid == "2CA5A1CD-C99B-4C9B-91AF-57989148E841"
                && reference_members.contains(&record_index)
        })
    };
    let direct_offset = if let Some(operation) =
        specified_color::operation_offset(bytes, start, typed)
    {
        operation
    } else if typed {
        let marker = start.checked_add(shifted_typed::MARKER)?;
        if bytes.get(
            start.checked_add(typed_prologue::ZERO_RUN_11)?
                ..start.checked_add(typed_prologue::OPERATION)?,
        )? == [0; 11]
        {
            start.checked_add(typed_prologue::OPERATION)?
        } else if bytes.get(start.checked_add(shifted_typed::ZERO_RUN_9)?..marker)? == [0; 9]
            && View::u32_le_at(bytes, marker)? == 1
            && bytes.get(
                start.checked_add(shifted_typed::ZERO_RUN_2)?
                    ..start.checked_add(shifted_typed::OPERATION)?,
            )? == [0; 2]
        {
            start.checked_add(shifted_typed::OPERATION)?
        } else if bytes.get(start.checked_add(shifted_typed::ZERO_RUN_9)?..marker)? == [0; 9]
            && View::u32_le_at(bytes, marker)? == 1
            && bytes.get(start.checked_add(shifted_typed::ZERO_RUN_2)?) == Some(&0)
            && names_construction_group(
                start.checked_add(typed_reference_anchor::CONSTRUCTION_GROUP_REFERENCE)?,
            )
        {
            start.checked_add(typed_reference_anchor::LEN)?
        } else if bytes.get(
            start.checked_add(compact_typed_anchor::ZERO_RUN_10)?
                ..start.checked_add(compact_typed_anchor::CONSTRUCTION_GROUP_REFERENCE)?,
        )? == [0; 10]
            && names_construction_group(
                start.checked_add(compact_typed_anchor::CONSTRUCTION_GROUP_REFERENCE)?,
            )
        {
            start.checked_add(compact_typed_anchor::LEN)?
        } else {
            return None;
        }
    } else if View::u32_le_at(bytes, start.checked_add(shifted_extrude::PREFIX_CONSTANT)?)
        == Some(1)
        && bytes.get(
            start.checked_add(shifted_extrude::ZERO_RUN_3)?
                ..start.checked_add(shifted_extrude::OPERATION)?,
        ) == Some(&[0; 3])
        && View::u32_le_at(
            bytes,
            start
                .checked_add(shifted_extrude::OPERATION)?
                .checked_add(extrude_fields::DIRECTION)?,
        )
        .is_some_and(|direction| direction == 2 || (any_direction && matches!(direction, 1 | 3)))
        && exact_legacy_shifted_extrude_prologue(
            bytes,
            start,
            reference_count_at,
            reference_members,
        )
        .is_none()
    {
        start.checked_add(shifted_extrude::OPERATION)?
    } else if View::u32_le_at(bytes, start.checked_add(compact_extrude::PREFIX_CONSTANT)?)
        == Some(1)
        && bytes.get(
            start.checked_add(compact_extrude::ZERO_RUN_2)?
                ..start.checked_add(compact_extrude::OPERATION)?,
        ) == Some(&[0; 2])
        && View::u32_le_at(bytes, start.checked_add(compact_extrude::DIRECTION)?).is_some_and(
            |direction| direction == 2 || (any_direction && matches!(direction, 1 | 3)),
        )
    {
        start.checked_add(compact_extrude::OPERATION)?
    } else if bytes.get(
        start.checked_add(offset_24_extrude_prologue::ZERO_RUN_12)?
            ..start.checked_add(offset_24_extrude_prologue::PREFIX_FLAG)?,
    ) == Some(&[0; 12])
        && flag_byte_at(
            bytes,
            start.checked_add(offset_24_extrude_prologue::PREFIX_FLAG)?,
        )
        .is_some()
        && matches!(
            View::u32_le_at(
                bytes,
                start.checked_add(offset_24_extrude_prologue::OPERATION)?
            ),
            Some(1..=4)
        )
    {
        start.checked_add(offset_24_extrude_prologue::OPERATION)?
    } else if bytes.get(
        start.checked_add(offset_23_extrude_prologue::ZERO_RUN_12)?
            ..start.checked_add(offset_23_extrude_prologue::OPERATION)?,
    ) == Some(&[0; 12])
        && matches!(
            View::u32_le_at(
                bytes,
                start.checked_add(offset_23_extrude_prologue::OPERATION)?
            ),
            Some(1..=4)
        )
    {
        start.checked_add(offset_23_extrude_prologue::OPERATION)?
    } else {
        start.checked_add(28)?
    };
    let typed_reference = [
        (
            typed_reference_anchor::LEN,
            typed_reference_anchor::CONSTRUCTION_GROUP_REFERENCE,
        ),
        (
            compact_typed_anchor::LEN,
            compact_typed_anchor::CONSTRUCTION_GROUP_REFERENCE,
        ),
    ]
    .into_iter()
    .find(|(operation, _)| typed && start.checked_add(*operation) == Some(direct_offset))
    .map(|(_, place)| place);
    let reference = if let Some(place) = typed_reference {
        let reference_offset = start.checked_add(place)?;
        let (record_index, _) = crate::bytes::typed_local_reference(bytes, reference_offset)?;
        Some((
            direct_offset,
            DesignExtrudePrologueReference {
                record_index,
                type_guid: Some(DesignExtrudeReferenceType::ConstructionGroup),
                record_index_offset: u64_from_index(reference_offset.checked_add(1)?),
                trailing_zero_count: 0,
                operation_prefix_marker_offset: None,
            },
        ))
    } else if !typed
        && direct_offset != start.checked_add(offset_24_extrude_prologue::OPERATION)?
        && bytes.get(start.checked_add(25)?) == Some(&1)
    {
        let reference_record_index_offset = start.checked_add(26)?;
        let record_index = View::u32_le_at(bytes, reference_record_index_offset)?;
        let prefix_tail = start.checked_add(30)?;
        let six_zero_operation = start.checked_add(36)?;
        let mut candidates = [
            (six_zero_operation, None),
            (start.checked_add(37)?, None),
            (start.checked_add(38)?, None),
            (start.checked_add(38)?, Some(start.checked_add(37)?)),
        ]
        .into_iter()
        .filter(|(operation_offset, _)| any_direction || *operation_offset != six_zero_operation)
        .filter(|(operation_offset, marker_offset)| {
            let padding_end = marker_offset.unwrap_or(*operation_offset);
            bytes
                .get(prefix_tail..padding_end)
                .is_some_and(|padding| padding.iter().all(|byte| *byte == 0))
                && marker_offset.is_none_or(|offset| bytes.get(offset) == Some(&1))
                && reference_members.contains(&record_index)
                && matches!(View::u32_le_at(bytes, *operation_offset), Some(1..=4))
                && matches!(
                    operation_offset
                        .checked_add(4)
                        .and_then(|at| View::u32_le_at(bytes, at)),
                    Some(1..=3)
                )
                && operation_offset
                    .checked_add(8)
                    .and_then(|at| View::u32_le_at(bytes, at))
                    .is_some()
                && matches!(
                    operation_offset
                        .checked_add(12)
                        .and_then(|at| bytes.get(at)),
                    Some(0 | 1)
                )
                && matches!(
                    operation_offset
                        .checked_add(13)
                        .and_then(|at| bytes.get(at)),
                    Some(0 | 1)
                )
                && matches!(
                    operation_offset
                        .checked_add(14)
                        .and_then(|at| bytes.get(at)),
                    Some(0..=2)
                )
        });
        let (operation_offset, operation_marker_offset) = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let padding_end = operation_marker_offset.unwrap_or(operation_offset);
        let trailing_zero_count = u8::try_from(padding_end.checked_sub(prefix_tail)?).ok()?;
        Some((
            operation_offset,
            DesignExtrudePrologueReference {
                record_index,
                type_guid: None,
                record_index_offset: u64_from_index(reference_record_index_offset),
                trailing_zero_count,
                operation_prefix_marker_offset: operation_marker_offset
                    .and_then(|offset| u64::try_from(offset).ok()),
            },
        ))
    } else {
        None
    };
    let (operation_offset, reference) = reference
        .map_or((direct_offset, None), |(offset, reference)| {
            (offset, Some(reference))
        });
    *failure = "operation, direction, Boolean, or start-support tag";
    let operation = extrude_operation_at(bytes, operation_offset)?;
    let direction_offset = operation_offset.checked_add(extrude_fields::DIRECTION)?;
    let face_extend_offset = operation_offset.checked_add(extrude_fields::FACE_EXTEND)?;
    let direction_face_extend_values = [
        View::u32_le_at(bytes, direction_offset)?,
        View::u32_le_at(bytes, face_extend_offset)?,
    ];
    if !matches!(direction_face_extend_values[0], 1..=3) {
        return None;
    }
    let direction_reversed_offset =
        operation_offset.checked_add(extrude_fields::DIRECTION_REVERSED)?;
    let direction_reversed = flag_byte_at(bytes, direction_reversed_offset)?;
    let solid_operation_offset = operation_offset.checked_add(extrude_fields::GEOMETRY_KIND)?;
    let solid_operation = flag_byte_at(bytes, solid_operation_offset)?;
    let start_offset = operation_offset.checked_add(extrude_fields::START_SUPPORT)?;
    let start_support = extrude_start_at(bytes, start_offset)?;
    *failure = "profile-normal padding or unit vector";
    let profile_normal_offset = operation_offset.checked_add(extrude_fields::PROFILE_NORMAL)?;
    if bytes
        .get(operation_offset.checked_add(extrude_fields::ZERO_RUN_3)?..profile_normal_offset)?
        != [0; 3]
    {
        return None;
    }
    unit_normal_at(bytes, profile_normal_offset)?;
    *failure = "nullable extent reference slots";
    let mut extent_cursor = profile_normal_offset.checked_add(24)?;
    let mut final_slot_reference = None;
    let mut slot_presence = [false; 7];
    for (slot_ordinal, slot_present) in slot_presence.iter_mut().enumerate() {
        match bytes.get(extent_cursor)? {
            0 => extent_cursor = extent_cursor.checked_add(1)?,
            1 => {
                *slot_present = true;
                let (record_index, width) = if typed {
                    (
                        crate::bytes::typed_local_reference_target(bytes, extent_cursor)?,
                        crate::bytes::TYPED_LOCAL_REFERENCE_LEN,
                    )
                } else {
                    (marked_record_reference(bytes, extent_cursor)?, 11)
                };
                if !reference_members.contains(&record_index) {
                    return None;
                }
                if slot_ordinal == 6 {
                    final_slot_reference = Some(record_index);
                }
                extent_cursor = extent_cursor.checked_add(width)?;
            }
            _ => return None,
        }
    }
    if legacy_class_415_symmetric_distance
        && slot_presence != [false, true, true, true, false, true, false]
    {
        return None;
    }
    let first_side_target_ordinal = final_slot_reference.and_then(|record_index| {
        let scope_reference_ordinal = View::u32_le_at(bytes, extent_cursor)?;
        if !side_controls::shape_target_ordinal_admitted(scope_reference_ordinal) {
            return None;
        }
        let ordinal = usize::try_from(scope_reference_ordinal).ok()?;
        if reference_members.get(ordinal) != Some(&record_index)
            || bytes.get(extent_cursor.checked_add(extrude_target::ZERO_SEPARATOR)?) != Some(&0)
            || View::u32_le_at(
                bytes,
                extent_cursor.checked_add(extrude_target::FIRST_SIDE_EXTENT)?,
            ) != Some(2)
        {
            return None;
        }
        Some(DesignExtrudeTargetOrdinal {
            scope_reference_ordinal,
            scope_reference_ordinal_offset: u64_from_index(extent_cursor),
        })
    });
    if first_side_target_ordinal.is_some() {
        extent_cursor = extent_cursor.checked_add(5)?;
    }
    *failure = "extent layout, target references, or side bounds";
    let first_side_extent_offset = extent_cursor;
    let first_side_extent = View::u32_le_at(bytes, first_side_extent_offset)?;
    let first_target_option = (first_side_extent == 2)
        .then(|| {
            first_side_extent_offset
                .checked_add(crate::layout::current_extrude_face_target_payload::TARGET_OPTION)
                .and_then(|offset| View::u32_le_at(bytes, offset))
        })
        .flatten();
    if !typed
        && (direct_offset == start.checked_add(compact_extrude::OPERATION)?
            || direct_offset == start.checked_add(shifted_extrude::OPERATION)?)
        && first_side_extent != 1
        && !(any_direction
            && direction_face_extend_values[0] == 1
            && matches!(first_side_extent, 2 | 4))
        && !(any_direction
            && direction_face_extend_values[0] == 2
            && first_side_extent == 2
            && direct_offset == start.checked_add(shifted_extrude::OPERATION)?
            && first_target_option == Some(1)
            && reference_count_at.checked_sub(start)? != shifted_reference_aware::REFERENCE_COUNT)
        && !(direction_face_extend_values[0] == 2
            && (first_side_extent == 4
                || (first_side_extent == 2
                    && direct_offset == start.checked_add(shifted_extrude::OPERATION)?
                    && matches!(first_target_option, Some(0 | 2)))))
    {
        return None;
    }
    let tapered_tail = (!typed && direction_face_extend_values[0] == 2)
        .then(|| {
            tapered_through_all_tail(
                bytes,
                first_side_extent_offset,
                reference_count_at,
                reference_members,
            )
        })
        .flatten();
    let second_side_extent_offset = if first_side_extent == 2 {
        let target_option = first_target_option;
        let payload_second = first_side_extent_offset
            .checked_add(crate::layout::current_extrude_face_target_payload::SECOND_SIDE_EXTENT);
        let payload_second_value = payload_second.and_then(|at| View::u32_le_at(bytes, at));
        if direction_face_extend_values[0] == 2
            && first_side_target_ordinal.is_none()
            && target_option == Some(1)
        {
            match payload_second_value? {
                1 => return None,
                2 => payload_second?,
                _ => reference_count_at.checked_sub(4)?,
            }
        } else if direction_face_extend_values[0] == 2
            && first_side_target_ordinal.is_none()
            && matches!(target_option, Some(0 | 2))
            && matches!(payload_second_value, Some(1 | 2))
        {
            use crate::layout::current_extrude_face_target_payload as target_payload;
            let first_offset = first_side_extent_offset
                .checked_add(target_payload::FIRST_SIDE_OFFSET_REFERENCE)?;
            if first_offset.checked_add(11)? > reference_count_at
                || !marked_record_reference(bytes, first_offset)
                    .is_some_and(|record_index| reference_members.contains(&record_index))
            {
                return None;
            }
            if payload_second_value == Some(2) {
                for offset in [
                    target_payload::SECOND_SIDE_OFFSET_REFERENCE,
                    target_payload::SECOND_SIDE_TAPER_REFERENCE,
                ] {
                    let at = first_side_extent_offset.checked_add(offset)?;
                    if at.checked_add(11)? > reference_count_at
                        || !marked_record_reference(bytes, at)
                            .is_some_and(|record_index| reference_members.contains(&record_index))
                    {
                        return None;
                    }
                }
            }
            payload_second?
        } else {
            reference_count_at.checked_sub(4)?
        }
    } else {
        let second_side_extent_offset =
            first_side_extent_offset.checked_add(extrude_extent_pair::SECOND_SIDE_EXTENT)?;
        let separator =
            bytes.get(first_side_extent_offset.checked_add(extrude_extent_pair::SEPARATOR)?)?;
        let control = View::u32_le_at(
            bytes,
            first_side_extent_offset.checked_add(extrude_extent_pair::CONTROL)?,
        )?;
        if *separator != 0 || !side_controls::side_control_admitted(first_side_extent, control) {
            return None;
        }
        second_side_extent_offset
    };
    if second_side_extent_offset < first_side_extent_offset.checked_add(4)?
        || second_side_extent_offset.checked_add(4)? > reference_count_at
    {
        return None;
    }
    let side_extent_discriminators = [
        first_side_extent,
        View::u32_le_at(bytes, second_side_extent_offset)?,
    ];
    let mixed_to_face_control = if !typed
        && direction_face_extend_values[0] == 2
        && matches!(side_extent_discriminators, [1 | 4, 2])
    {
        use crate::layout::current_extrude_face_target_payload as target_payload;
        let offset_at = second_side_extent_offset.checked_add(
            target_payload::SECOND_SIDE_OFFSET_REFERENCE - target_payload::SECOND_SIDE_EXTENT,
        )?;
        let taper_at = second_side_extent_offset.checked_add(
            target_payload::SECOND_SIDE_TAPER_REFERENCE - target_payload::SECOND_SIDE_EXTENT,
        )?;
        let target_word_at = second_side_extent_offset.checked_add(
            target_payload::SECOND_SIDE_TARGET_WORD - target_payload::SECOND_SIDE_EXTENT,
        )?;
        let taper_end = taper_at.checked_add(11)?;
        let control = *bytes.get(second_side_extent_offset.checked_add(4)?)?;
        (View::u32_le_at(
            bytes,
            first_side_extent_offset.checked_add(extrude_extent_pair::TARGET_OPTION)?,
        ) == Some(1)
            && matches!(control, 0 | 1)
            && matches!(View::u32_le_at(bytes, target_word_at), Some(0..=2))
            && taper_end <= reference_count_at
            && [offset_at, taper_at].into_iter().all(|at| {
                marked_record_reference(bytes, at)
                    .is_some_and(|record_index| reference_members.contains(&record_index))
            }))
        .then_some(control)
    } else {
        None
    };
    *failure = "distance target option or measurement tail";
    let (distance_tail, opaque_distance_word) = if first_side_extent == 2 {
        (None, None)
    } else {
        let target_option_offset =
            first_side_extent_offset.checked_add(extrude_extent_pair::TARGET_OPTION)?;
        let target_option = View::u32_le_at(bytes, target_option_offset)?;
        let tail = tapered_tail.or_else(|| {
            (direction_face_extend_values[0] == 3
                || (!typed && direction_face_extend_values[0] == 2))
                .then(|| {
                    extrude_distance_tail(
                        bytes,
                        typed,
                        (target_option, target_option_offset),
                        second_side_extent_offset,
                        reference_count_at,
                        reference_members,
                        direction_face_extend_values[0],
                    )
                })
                .flatten()
        });
        let word_form = OpaqueDistanceWordForm {
            operation: operation_offset.checked_sub(start)?,
            typed,
            direction_face_extend: direction_face_extend_values,
            side_extents: side_extent_discriminators,
            solid: solid_operation,
            start: start_support,
            measured: tail.is_some(),
        };
        let opaque_word = |offset: usize| {
            let value = NonZeroU32::new(View::u32_le_at(bytes, offset)?)?;
            let place = offset.checked_sub(first_side_extent_offset)?;
            word_form
                .admits(value, place)
                .then_some(DesignExtrudeOpaqueDistanceWord {
                    value,
                    byte_offset: u64_from_index(offset),
                })
        };
        let last_word = (word_form.stores_opaque_last_word() || word_form.two_sided())
            .then(|| {
                measurement_word_offset(
                    bytes,
                    typed,
                    second_side_extent_offset,
                    reference_count_at,
                    reference_members,
                )
            })
            .flatten();
        match (target_option, tail) {
            (0, tail) => (tail, last_word.and_then(opaque_word)),
            (1, Some(tail)) if !typed => (Some(tail), None),
            (1, None) if mixed_to_face_control.is_some() => (None, None),
            (word, tail)
                if admits_opaque_word
                    && (!word_form.two_sided()
                        || last_word.and_then(|at| View::u32_le_at(bytes, at)) == Some(word)) =>
            {
                (tail, Some(opaque_word(target_option_offset)?))
            }
            _ => return None,
        }
    };
    if legacy_class_415_symmetric_distance
        && (extent_cursor != start.checked_add(class_415::FIRST_SIDE_EXTENT)?
            || first_side_extent_offset != start.checked_add(class_415::FIRST_SIDE_EXTENT)?
            || second_side_extent_offset != start.checked_add(class_415::SECOND_SIDE_EXTENT)?
            || reference_count_at != start.checked_add(class_415::REFERENCE_COUNT)?
            || direction_face_extend_values != [3, 2]
            || side_extent_discriminators != [1, 1])
    {
        return None;
    }
    let target_option = (first_side_extent == 2 && first_side_target_ordinal.is_none())
        .then(|| {
            first_side_extent_offset
                .checked_add(crate::layout::current_extrude_face_target_payload::TARGET_OPTION)
                .and_then(|offset| View::u32_le_at(bytes, offset))
        })
        .flatten();
    let unsettled_target = match (
        direction_face_extend_values[0],
        side_extent_discriminators,
        target_option,
    ) {
        (2, [2, 1], Some(0)) => Some(DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero),
        (2, [2, 2], Some(0)) => Some(DesignExtrudeExtent::TwoSidedToTargetsOptionZero),
        (2, [2, 2], Some(2)) => Some(DesignExtrudeExtent::TwoSidedToTargetsOptionTwo),
        _ => None,
    };
    *failure = "unmapped direction and side-extent combination";
    let extent = unsettled_target
        .or_else(|| {
            exact_extrude_extent(direction_face_extend_values[0], side_extent_discriminators)
        })
        .or(match mixed_to_face_control {
            Some(0) if first_side_extent == 1 => Some(DesignExtrudeExtent::TwoSidedDistanceToFace),
            Some(1) if first_side_extent == 1 => {
                Some(DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne)
            }
            Some(0) if first_side_extent == 4 => {
                Some(DesignExtrudeExtent::TwoSidedThroughAllToFace)
            }
            _ => None,
        })
        .or_else(|| {
            (legacy_class_415_symmetric_distance
                && direction_face_extend_values == [3, 2]
                && side_extent_discriminators == [1, 1])
            .then_some(DesignExtrudeExtent::SymmetricDistance)
        })
        .or_else(|| {
            // Dual distance lanes sharing one per-side distance: each side
            // travels it, as for the settled symmetric Revolve form.
            (direction_face_extend_values == [3, 2] && side_extent_discriminators == [1, 1])
                .then_some(DesignExtrudeExtent::SymmetricDistance)
        })?;
    Some(DesignExtrudePrologue::ReferenceAware {
        reference,
        operation,
        operation_offset: u64_from_index(operation_offset),
        direction_face_extend_values,
        side_extent_discriminators,
        side_extent_discriminator_offsets: [
            u64_from_index(first_side_extent_offset),
            u64_from_index(second_side_extent_offset),
        ],
        first_side_target_ordinal,
        distance_tail,
        opaque_distance_word,
        extent,
        direction_face_extend_offsets: [
            u64_from_index(direction_offset),
            u64_from_index(face_extend_offset),
        ],
        direction_reversed,
        direction_reversed_offset: u64_from_index(direction_reversed_offset),
        solid_operation,
        solid_operation_offset: u64_from_index(solid_operation_offset),
        start: start_support,
        start_offset: u64_from_index(start_offset),
    })
}

fn tapered_through_all_tail(
    bytes: &[u8],
    first: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudeDistanceTail> {
    if first.checked_add(tapered_all::LEN)? > reference_count_at {
        return None;
    }
    for (offset, expected) in [
        (
            tapered_all::FIRST_SIDE_EXTENT,
            tapered_all::FIRST_SIDE_EXTENT_VALUE,
        ),
        (tapered_all::FIRST_CONTROL, tapered_all::FIRST_CONTROL_VALUE),
        (tapered_all::TARGET_OPTION, tapered_all::TARGET_OPTION_VALUE),
        (
            tapered_all::SECOND_SIDE_EXTENT,
            tapered_all::SECOND_SIDE_EXTENT_VALUE,
        ),
        (
            tapered_all::SECOND_CONTROL,
            tapered_all::SECOND_CONTROL_VALUE,
        ),
        (tapered_all::MEASUREMENT, tapered_all::MEASUREMENT_VALUE),
    ] {
        if View::u32_le_at(bytes, first.checked_add(offset)?)? != expected {
            return None;
        }
    }
    for offset in [tapered_all::SEPARATOR, tapered_all::POST_TAPER_SEPARATOR] {
        if bytes.get(first.checked_add(offset)?) != Some(&0) {
            return None;
        }
    }
    let padding = first.checked_add(tapered_all::ZERO_RUN_2)?;
    if bytes.get(padding..padding.checked_add(2)?)? != [0; 2]
        || !reference_members.contains(&marked_record_reference(
            bytes,
            first.checked_add(tapered_all::SECOND_TAPER_REFERENCE)?,
        )?)
    {
        return None;
    }
    Some(DesignExtrudeDistanceTail {
        target_option: tapered_all::TARGET_OPTION_VALUE,
        target_option_offset: u64_from_index(first.checked_add(tapered_all::TARGET_OPTION)?),
        measurement: DesignExtrudeMeasurement::Sided,
        measurement_offset: u64_from_index(first.checked_add(tapered_all::MEASUREMENT)?),
    })
}

pub(crate) fn is_tapered_through_all(prologue: DesignExtrudePrologue) -> bool {
    matches!(
        prologue,
        DesignExtrudePrologue::ReferenceAware {
            direction_face_extend_values: [2, _],
            side_extent_discriminators: [4, 4],
            extent: DesignExtrudeExtent::TwoSidedThroughAll,
            distance_tail: Some(DesignExtrudeDistanceTail {
                target_option: 1,
                measurement: DesignExtrudeMeasurement::Sided,
                ..
            }),
            ..
        }
    )
}

/// The target option, and the word that ends the distance tail, of a two-sided
/// distance Extrude with face-extend option `2`.
const TWO_SIDED_WORD: u32 = 2;

/// The places of the word that ends the distance tail of a typed-reference
/// scope, after its first-side extent: with an absent and with a present
/// side-two taper slot.
const TYPED_LAST_WORDS: [usize; 2] = [
    side_controls::SECOND_FIELDS_END + 2,
    side_controls::SECOND_FIELDS_END + crate::bytes::TYPED_LOCAL_REFERENCE_LEN + 1,
];

/// The fields after the second-side value of a two-sided or symmetric
/// distance first side: the prefix and the control word of the second side,
/// the nullable side-two taper slot, one zero byte, and the measurement word.
/// A typed scope stores the taper slot as a typed reference.
fn extrude_distance_tail(
    bytes: &[u8],
    typed: bool,
    (target_option, target_option_offset): (u32, usize),
    second_side_extent_offset: usize,
    reference_count_at: usize,
    reference_members: &[u32],
    direction: u32,
) -> Option<DesignExtrudeDistanceTail> {
    let measurement_offset = measurement_word_offset(
        bytes,
        typed,
        second_side_extent_offset,
        reference_count_at,
        reference_members,
    )?;
    let measurement =
        DesignExtrudeMeasurement::from_raw(View::u32_le_at(bytes, measurement_offset)?)?;
    if (direction == 3) == (measurement == DesignExtrudeMeasurement::Sided) {
        return None;
    }
    Some(DesignExtrudeDistanceTail {
        target_option,
        target_option_offset: u64_from_index(target_option_offset),
        measurement,
        measurement_offset: u64_from_index(measurement_offset),
    })
}

/// The offset of the word that ends the distance tail of
/// `extrude_distance_tail`, before the scope reference count.
fn measurement_word_offset(
    bytes: &[u8],
    typed: bool,
    second_side_extent_offset: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<usize> {
    let mut at = side_controls::end_of_second_fields(bytes, second_side_extent_offset)?;
    match bytes.get(at)? {
        0 => at = at.checked_add(1)?,
        1 => {
            let (record_index, width) = if typed {
                (
                    crate::bytes::typed_local_reference_target(bytes, at)?,
                    crate::bytes::TYPED_LOCAL_REFERENCE_LEN,
                )
            } else {
                (marked_record_reference(bytes, at)?, 11)
            };
            if !reference_members.contains(&record_index) {
                return None;
            }
            at = at.checked_add(width)?;
        }
        _ => return None,
    }
    if bytes.get(at) != Some(&0) {
        return None;
    }
    let word = at.checked_add(1)?;
    (word.checked_add(4)? <= reference_count_at).then_some(word)
}

/// The trailing reference of a two-face-target frame.
#[derive(Clone, Copy)]
struct TrailingReference {
    count: usize,
    reference: usize,
    padding: usize,
    /// Whether the reference names a member of the scope.
    member: bool,
}

fn exact_shifted_reference_aware_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let (layout, trailing) = [
        (
            &frame_layouts::SHIFTED_TO_FACES,
            Some(TrailingReference {
                count: shifted_reference_aware::BODY_GROUP_COUNT,
                reference: shifted_reference_aware::BODY_GROUP_REFERENCE,
                padding: shifted_reference_aware::BODY_GROUP_GUID_PREFIX,
                member: true,
            }),
        ),
        (
            &frame_layouts::CLASS_323_TO_FACES,
            Some(TrailingReference {
                count: shifted_reference_aware_323_tail::TRAILING_REFERENCE_COUNT,
                reference: shifted_reference_aware_323_tail::TRAILING_REFERENCE,
                padding: shifted_reference_aware_323_tail::TRAILING_REFERENCE_PADDING,
                member: false,
            }),
        ),
        (&frame_layouts::CLASS_323_SYMMETRIC, None),
    ]
    .into_iter()
    .find(|(layout, _)| layout.matches(frame))?;
    let at = |offset: usize| start.checked_add(offset);
    if !shifted_prefix_holds(bytes, start, shifted_reference_aware::OPERATION)?
        || !zeros_in(
            bytes,
            at(shifted_reference_aware::ZERO_RUN_3_AFTER_START)?
                ..at(shifted_reference_aware::PROFILE_NORMAL)?,
        )
    {
        return None;
    }
    unit_normal_at(bytes, at(shifted_reference_aware::PROFILE_NORMAL)?)?;
    let slot_end = reference_slots_end(
        bytes,
        at(shifted_reference_aware::REFERENCE_SLOTS)?,
        [false, false, false, true, true, true, true],
        reference_members,
    )?;
    if slot_end != at(shifted_reference_aware::FIRST_SIDE_EXTENT)? {
        return None;
    }
    let (tail_holds, guid) = match trailing {
        Some(trailing) => (
            two_face_tail_holds(bytes, start, trailing, reference_members)?,
            at(shifted_reference_aware::BODY_GROUP_GUID_PREFIX)?,
        ),
        None => (
            symmetric_through_all_tail_holds(bytes, start, reference_members)?,
            at(shifted_reference_aware_323_symmetric::GUID_PREFIX)?,
        ),
    };
    let guid_end = fixed_guid_end(bytes, guid)?;
    (tail_holds && zeros_in(bytes, guid_end..reference_count_at))
        .then(|| layout.read(bytes, start))
        .flatten()
}

/// Whether the span from the first side extent to the trailing GUID holds the
/// fixed words and the member references of a two-face-target frame.
fn two_face_tail_holds(
    bytes: &[u8],
    start: usize,
    trailing: TrailingReference,
    reference_members: &[u32],
) -> Option<bool> {
    use shifted_reference_aware as tail;

    let at = |offset: usize| start.checked_add(offset);
    for reference in [
        tail::FIRST_SIDE_OWNER_REFERENCE,
        tail::SECOND_SIDE_OFFSET_REFERENCE,
        tail::SECOND_SIDE_TAPER_REFERENCE,
        tail::PROFILE_GROUP_REFERENCE,
    ] {
        if !reference_members.contains(&marked_record_reference(bytes, at(reference)?)?) {
            return Some(false);
        }
    }
    for (word, value) in [
        (tail::FIRST_SIDE_DISCRIMINANT, 1),
        (tail::FIRST_SIDE_PAYLOAD, 2),
        (tail::PROFILE_GROUP_COUNT, 1),
        (trailing.count, 1),
    ] {
        if View::u32_le_at(bytes, at(word)?)? != value {
            return Some(false);
        }
    }
    for (from, to) in [
        (tail::FIRST_SIDE_PADDING, tail::FIRST_SIDE_DISCRIMINANT),
        (
            tail::FIRST_SIDE_SEPARATOR,
            tail::SECOND_SIDE_OFFSET_REFERENCE,
        ),
        (
            tail::SECOND_SIDE_OFFSET_PADDING,
            tail::SECOND_SIDE_TAPER_REFERENCE,
        ),
        (tail::SECOND_SIDE_TAPER_PADDING, tail::PROFILE_GROUP_COUNT),
        (tail::PROFILE_GROUP_PADDING, trailing.count),
        (trailing.padding, tail::BODY_GROUP_GUID_PREFIX),
    ] {
        if !zeros_in(bytes, at(from)?..at(to)?) {
            return Some(false);
        }
    }
    let reference = marked_record_reference(bytes, at(trailing.reference)?)?;
    let member = reference_members.contains(&reference);
    Some(if trailing.member {
        member
    } else {
        reference != 0 && !member
    })
}

/// Whether the span from the first side extent to the trailing GUID holds the
/// fixed words and the member references of the symmetric class-323 frame.
fn symmetric_through_all_tail_holds(
    bytes: &[u8],
    start: usize,
    reference_members: &[u32],
) -> Option<bool> {
    use shifted_reference_aware_323_symmetric as tail;

    let at = |offset: usize| start.checked_add(offset);
    for reference in [
        tail::SYMMETRIC_EXTENT_REFERENCE,
        tail::PROFILE_GROUP_REFERENCE,
        tail::TRAILING_REFERENCE,
    ] {
        if !reference_members.contains(&marked_record_reference(bytes, at(reference)?)?) {
            return Some(false);
        }
    }
    for (word, value) in [
        (tail::PROFILE_GROUP_COUNT, tail::PROFILE_GROUP_COUNT_VALUE),
        (
            tail::TRAILING_REFERENCE_COUNT,
            tail::TRAILING_REFERENCE_COUNT_VALUE,
        ),
    ] {
        if View::u32_le_at(bytes, at(word)?)? != value {
            return Some(false);
        }
    }
    for (from, to) in [
        (tail::FIRST_SIDE_PADDING, tail::SECOND_SIDE_EXTENT),
        (tail::SECOND_SIDE_PADDING, tail::SYMMETRIC_EXTENT_REFERENCE),
        (tail::SYMMETRIC_EXTENT_PADDING, tail::PROFILE_GROUP_COUNT),
        (tail::PROFILE_GROUP_PADDING, tail::TRAILING_REFERENCE_COUNT),
    ] {
        if !zeros_in(bytes, at(from)?..at(to)?) {
            return Some(false);
        }
    }
    Some(true)
}

pub(crate) fn exact_extrude_extent(
    direction: u32,
    side_extent_discriminators: [u32; 2],
) -> Option<DesignExtrudeExtent> {
    match (direction, side_extent_discriminators) {
        (1, [1, 0]) => Some(DesignExtrudeExtent::OneSidedDistance),
        (1, [2, 0]) => Some(DesignExtrudeExtent::OneSidedToFace),
        (1, [3, 0]) => Some(DesignExtrudeExtent::OneSidedThroughNext),
        (1, [4, 0]) => Some(DesignExtrudeExtent::OneSidedThroughAll),
        (2, [2, 0 | 2]) => Some(DesignExtrudeExtent::TwoSidedToFaces),
        (2, [1, 1]) => Some(DesignExtrudeExtent::TwoSidedDistance),
        (2, [1, 4]) => Some(DesignExtrudeExtent::TwoSidedDistanceThroughAll),
        (2, [4, 4]) => Some(DesignExtrudeExtent::TwoSidedThroughAll),
        (3, [1, 0]) => Some(DesignExtrudeExtent::SymmetricDistance),
        (3, [4, 4]) => Some(DesignExtrudeExtent::SymmetricThroughAll),
        _ => None,
    }
}

/// Which field gives the first-side extent of a one-sided or symmetric shifted
/// legacy prologue.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaneSource {
    /// The scope reference count, which the reference slots do not contradict.
    ReferenceCount,
    /// The reference slots, which contradict the scope reference count.
    Slots,
}

fn exact_legacy_shifted_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    legacy_shifted_extrude_prologue(
        bytes,
        start,
        reference_count_at,
        reference_members,
        LaneSource::ReferenceCount,
    )
}

/// The shifted legacy prologue whose first-side extent follows its reference
/// slots at another offset than its reference count selects. The readers of the
/// current layout take the forms that they admit first.
fn exact_slot_lane_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    legacy_shifted_extrude_prologue(
        bytes,
        start,
        reference_count_at,
        reference_members,
        LaneSource::Slots,
    )
}

/// Whether the seventh slot, which ends at `end`, names the target group that
/// the reference ordinal of a shape target at `end` also names.
fn states_shape_target(bytes: &[u8], end: usize, members: &[u32]) -> Option<bool> {
    let group = marked_record_reference(bytes, end.checked_sub(11)?)?;
    let ordinal = View::u32_le_at(bytes, end)?;
    if !side_controls::shape_target_ordinal_admitted(ordinal) {
        return None;
    }
    let ordinal = usize::try_from(ordinal).ok()?;
    let extent = end.checked_add(extrude_target::FIRST_SIDE_EXTENT)?;
    Some(members.get(ordinal) == Some(&group) && View::u32_le_at(bytes, extent)? == 2)
}

/// The side extents that `source` gives for a one-sided or symmetric shifted
/// prologue. `None` when the reference slots contradict the reference count for
/// [`LaneSource::ReferenceCount`], and when they do not for
/// [`LaneSource::Slots`].
fn shifted_lane(
    bytes: &[u8],
    shifted: &Shifted,
    start: DesignExtrudeStart,
    reference_members: &[u32],
    source: LaneSource,
) -> Option<[usize; 2]> {
    let count_lane = shifted.lane(start)?;
    let slots = shifted
        .operation_offset()?
        .checked_add(extrude_fields::LEN)?;
    let slots_end = member_slots_end(bytes, slots, reference_members)
        .filter(|end| slots.checked_add(7) != Some(*end));
    if slots_end.is_some_and(|end| states_shape_target(bytes, end, reference_members) == Some(true))
    {
        return None;
    }
    let slot_lane = slots_end.and_then(|end| end.checked_sub(shifted.origin));
    match (source, slot_lane) {
        (LaneSource::ReferenceCount, None) => Some(count_lane),
        (LaneSource::ReferenceCount, Some(offset)) if offset == count_lane[0] => Some(count_lane),
        (LaneSource::Slots, Some(offset)) if offset != count_lane[0] => Shifted::SLOT_LANES
            .into_iter()
            .find(|[first, _]| *first == offset),
        _ => None,
    }
}

fn legacy_shifted_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
    source: LaneSource,
) -> Option<DesignExtrudePrologue> {
    if !shifted_prefix_holds(bytes, start, shifted_extrude::OPERATION)? {
        return None;
    }
    let operation = start.checked_add(shifted_extrude::OPERATION)?;
    let marked = !matches!(View::u32_le_at(bytes, operation), Some(1..=4));
    if marked && bytes.get(operation) != Some(&1) {
        return None;
    }
    let shifted = Shifted::new(start, reference_count_at.checked_sub(start)?, marked)?;
    let fields = Fields::read(bytes, shifted.operation_offset()?)?;
    let side_extents = if fields.direction_face_extend_values[0] == 2 {
        if source == LaneSource::Slots {
            return None;
        }
        two_sided_shifted_extents(bytes, &shifted, reference_members)?
    } else {
        let lane = shifted_lane(bytes, &shifted, fields.start, reference_members, source)?;
        let first_side = View::u32_le_at(bytes, shifted.origin.checked_add(lane[0])?)?;
        shifted.side_extents(lane, first_side)?
    };
    let codes = u32_pair_at(
        bytes,
        frame_layouts::stream_offsets(shifted.origin, side_extents)?,
    )?;
    shifted.complete(fields, side_extents, codes)
}

/// The side extents of a two-sided shifted prologue, in the tail whose
/// references and padding `bytes` hold.
fn two_sided_shifted_extents(
    bytes: &[u8],
    shifted: &Shifted,
    reference_members: &[u32],
) -> Option<[usize; 2]> {
    let at = |offset: usize| shifted.origin.checked_add(offset);
    let member = |offset: usize| {
        marked_record_reference(bytes, at(offset)?)
            .map(|reference| reference_members.contains(&reference))
    };
    let [general, before_283] = shifted.two_sided_tails();
    if let Some(side_extents @ [first, second]) = before_283 {
        if zeros_in(bytes, at(150)?..at(first)?)
            && zeros_in(bytes, at(175)?..at(second)?)
            && member(shifted_283::FIRST_PARAMETER_REFERENCE) == Some(true)
            && member(shifted_283::SECOND_PARAMETER_REFERENCE) == Some(true)
            && marked_record_reference(bytes, at(shifted_283::TRAILING_ENTITY_REFERENCE)?).is_some()
            && zeros_in(bytes, at(shifted_283::ZERO_RUN_8)?..at(shifted_283::LEN)?)
        {
            return Some(side_extents);
        }
    }
    let side_extents @ [first, second] = general?;
    (zeros_in(bytes, at(150)?..at(first)?)
        && zeros_in(bytes, at(170)?..at(second)?)
        && [139, 159, 182]
            .into_iter()
            .all(|offset| member(offset) == Some(true)))
    .then_some(side_extents)
}

fn exact_class_338_two_sided_distance_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    let layout = &frame_layouts::CLASS_338_TWO_SIDED;
    if !layout.matches(frame) {
        return None;
    }
    let at = |offset: usize| start.checked_add(offset);
    let null_lane = at(class_338_legacy::NULL_SCOPE_SCALAR_LANE)?;
    let reference_count_at = at(class_338_legacy::REFERENCE_COUNT)?;
    if !shifted_prefix_holds(bytes, start, class_338_legacy::OPERATION)?
        || !zeros_in(bytes, at(42)?..at(class_338_legacy::PROFILE_NORMAL)?)
        || bytes.get(null_lane) != Some(&1)
        || !zeros_in(bytes, null_lane.checked_add(1)?..null_lane.checked_add(10)?)
        || !zeros_in(bytes, at(160)?..at(class_338_legacy::FIRST_SIDE_EXTENT)?)
        || !zeros_in(bytes, at(180)?..at(class_338_legacy::SECOND_SIDE_EXTENT)?)
        || View::u32_le_at(bytes, reference_count_at)? != class_338_legacy::REFERENCE_COUNT_VALUE
    {
        return None;
    }
    unit_normal_at(bytes, at(class_338_legacy::PROFILE_NORMAL)?)?;
    for offset in [
        class_338_legacy::FIRST_SIDE_PARAMETER_REFERENCE,
        class_338_legacy::PROFILE_GROUP_REFERENCE,
        class_338_legacy::BODY_GROUP_REFERENCE,
    ] {
        if !reference_members.contains(&marked_record_reference(bytes, at(offset)?)?) {
            return None;
        }
    }
    let guid_end = fixed_guid_end(bytes, at(class_338_legacy::GUID)?)?;
    zeros_in(bytes, guid_end..reference_count_at)
        .then(|| layout.read(bytes, start))
        .flatten()
}

#[cfg(test)]
mod tests;
