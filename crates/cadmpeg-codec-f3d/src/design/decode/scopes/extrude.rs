// SPDX-License-Identifier: Apache-2.0
//! Exact extrude admission frames.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

mod early_lanes;
pub(crate) mod frame_layouts;
pub(crate) mod legacy_tail;
pub(crate) mod pick_normal;
pub(crate) mod place_words;
pub(crate) mod reference_aware;
pub(crate) mod side_controls;
pub(crate) mod specified_color;
pub(crate) mod through_all;
pub(crate) mod walls;

use super::legacy_class_397;
use super::legacy_class_415;
use super::prologue_fields::{
    all_members, flag_byte_at, member_slots_end, nullable_slots, reference_slots_end, u32_pair_at,
    unit_normal_at, CurrentParts, Fields,
};
use super::shared_frames::extrude_operation_at;
use super::shared_frames::marked_record_reference;
use crate::design::decode::text::fixed_guid_end;
use crate::layout::class_296_261_legacy_extrude_prefix as class_296_legacy_prefix;
use crate::layout::class_296_261_two_sided_to_faces_extrude_prefix as class_296_two_faces;
use crate::layout::compact_shifted_extrude_extent_and_table_prefix as compact_extrude_extent;
use crate::layout::compact_shifted_extrude_prologue as compact_extrude;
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
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeExtent;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOpaqueDistanceWord;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudePrologue;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudePrologueReference;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeReferenceType;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeStart;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeTargetOrdinal;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeDistanceTail, DesignExtrudeMeasurement,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use frame_layouts::{ScopeFrame, Shifted};
use std::num::NonZeroU32;

fn exact_class_330_blind_cut(
    bytes: &[u8],
    start: usize,
    references: &[u32],
) -> Option<DesignExtrudePrologue> {
    const OPERATION: usize = offset_23_extrude_prologue::OPERATION;
    const ZERO_RUN_AT: usize = OPERATION + extrude_fields::ZERO_RUN_3;
    const NORMAL_AT: usize = OPERATION + extrude_fields::PROFILE_NORMAL;
    let frame = bytes.get(start..)?;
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
    if frame.get(offset_23_extrude_prologue::ZERO_RUN_12..OPERATION)? != [0; 12]
        || frame.get(ZERO_RUN_AT..NORMAL_AT)? != [0; 3]
    {
        return None;
    }
    unit_normal_at(frame, NORMAL_AT)?;
    let mut cursor = OPERATION + extrude_fields::LEN;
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
            cursor = cursor.checked_add(11)?;
        } else {
            if frame.get(cursor) != Some(&0) {
                return None;
            }
            cursor = cursor.checked_add(1)?;
        }
    }
    if cursor != class_330_cut::FIRST_SIDE_EXTENT
        || View::u32_le_at(frame, class_330_cut::REFERENCE_COUNT)?
            != class_330_cut::REFERENCE_COUNT_VALUE
    {
        return None;
    }
    frame_layouts::CLASS_330_BLIND_CUT
        .read(bytes, start)
        .filter(|prologue| frame_layouts::is_solid_cut(*prologue))
}

/// The checks of an Extrude prologue, in reading order.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Check {
    #[default]
    Prefix,
    Fields,
    Normal,
    Slots,
    Sides,
    DistanceTail,
    Extent,
    Frame,
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::Prefix => "prologue prefix or unique referenced operation",
            Self::Fields => "operation, direction, Boolean, or start-support tag",
            Self::Normal => "profile-normal padding or unit vector",
            Self::Slots => "nullable extent reference slots",
            Self::Sides => "extent layout, target references, or side bounds",
            Self::DistanceTail => "distance target option or measurement tail",
            Self::Extent => "unmapped direction and side-extent combination",
            Self::Frame => "prefix, profile normal, references, or padding of the frame",
        }
    }
}

/// The furthest check at which a layout refused a prologue.
#[derive(Default)]
pub(super) struct Refusal {
    reached: Check,
    frame: Option<String>,
}

impl Refusal {
    fn reach(&mut self, check: Check) {
        self.reached = self.reached.max(check);
    }

    pub(super) fn loss(&self) -> cadmpeg_ir::report::loss::LossNote {
        let frame = self.frame.as_deref().unwrap_or_default();
        crate::loss::F3dLossCode::FeatureExtrudePrologueUnparsed.note(format!(
            "Extrude prologue admission failed{frame}: {}.",
            self.reached.name()
        ))
    }
}

pub(super) fn exact_extrude_prologue_with_canonical_length(
    bytes: &[u8],
    start: usize,
    canonical_frame_length: usize,
    class_tag: &str,
    paired_class_tag: &str,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Result<DesignExtrudePrologue, Refusal> {
    let mut refusal = Refusal::default();
    let Some(reference_count) = reference_count_at.checked_sub(start) else {
        return Err(refusal);
    };
    let frame = ScopeFrame {
        classes: (class_tag, paired_class_tag),
        length: canonical_frame_length,
        reference_count,
        references: reference_members.len(),
    };
    exact_plain_extrude_prologue(
        bytes,
        start,
        frame,
        reference_count_at,
        reference_members,
        &mut refusal,
    )
    .ok_or_else(|| {
        if let Some(check) = frame_layouts::failed_check(frame, bytes, start) {
            refusal.reached = check;
            refusal.frame = Some(format!(
                " in the {}-byte frame of class {class_tag}/{paired_class_tag}",
                frame.length
            ));
        }
        refusal
    })
}

fn exact_plain_extrude_prologue(
    bytes: &[u8],
    start: usize,
    frame: ScopeFrame<'_>,
    reference_count_at: usize,
    reference_members: &[u32],
    refusal: &mut Refusal,
) -> Option<DesignExtrudePrologue> {
    if let Some(form) = through_all::ThroughAll::of(frame) {
        if form.states_through_all(bytes, start)? {
            return form.read(bytes, start, reference_members);
        }
    }
    let mut current = |spelling, opaque_distance_word| {
        PrologueForm {
            spelling,
            opaque_distance_word,
        }
        .parse(bytes, start, reference_count_at, reference_members, refusal)
    };
    if frame.classes == ("415", "265") {
        if frame_layouts::CLASS_415_SYMMETRIC.matches(frame) {
            return exact_class_415_symmetric(
                bytes,
                start,
                current(PrologueSpelling::Plain, false)?,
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
    if frame_layouts::CLASS_330_BLIND_CUT.matches(frame) {
        if let Some(prologue) = exact_class_330_blind_cut(bytes, start, reference_members) {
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
    .or_else(|| current(PrologueSpelling::Plain, false))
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
    .or_else(|| {
        exact_legacy_distance_extrude_prologue(bytes, start, reference_count_at, reference_members)
    })
    .or_else(|| current(PrologueSpelling::PlainAnyDirection, false))
    .or_else(|| current(PrologueSpelling::Plain, true))
    .or_else(|| current(PrologueSpelling::PlainAnyDirection, true))
    .or_else(|| {
        exact_slot_lane_extrude_prologue(bytes, start, reference_count_at, reference_members)
    })
    .or_else(|| {
        exact_compact_tapered_extrude_prologue(bytes, start, reference_count_at, reference_members)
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

/// The seven nullable reference slots of the prologue of `scope`, in the
/// reference spelling of the scope.
pub(crate) fn extrude_reference_slots(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<[Option<u32>; 7]> {
    reference_slots(
        bytes,
        scope.extrude_prologue()?,
        scope.has_typed_references(),
    )
}

fn reference_slots(
    bytes: &[u8],
    prologue: DesignExtrudePrologue,
    typed: bool,
) -> Option<[Option<u32>; 7]> {
    let common = prologue.shifted()?;
    let (operation_offset, first_side_extent_offset) = (
        usize::try_from(common.operation_offset).ok()?,
        usize::try_from(common.side_extent_discriminator_offsets[0]).ok()?,
    );
    let (slots, end) = nullable_slots(
        bytes,
        operation_offset.checked_add(extrude_fields::LEN)?,
        typed,
    )?;
    (end == first_side_extent_offset).then_some(slots)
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
    let side_extents = frame_layouts::compact_side_extents(start, reference_count, false)?;
    let prologue = frame_layouts::compact_distance(
        Fields::read(bytes, operation_offset)?,
        side_extents,
        u32_pair_at(bytes, side_extents)?,
    )?;
    if reference_count != compact_extrude_extent::REFERENCE_COUNT
        && (!profile_normal_holds(bytes, operation_offset)?
            || reference_slots(bytes, prologue, false)?
                .into_iter()
                .flatten()
                .any(|slot| !reference_members.contains(&slot)))
    {
        return None;
    }
    Some(prologue)
}

/// A symmetric distance form whose side-two taper slot holds a reference.
fn exact_compact_tapered_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Option<DesignExtrudePrologue> {
    if !shifted_prefix_holds(bytes, start, compact_extrude::OPERATION)? {
        return None;
    }
    let operation_offset = start.checked_add(compact_extrude::OPERATION)?;
    let fields = Fields::read(bytes, operation_offset)?;
    let slots = operation_offset.checked_add(extrude_fields::LEN)?;
    let reference_count = reference_count_at.checked_sub(start)?;
    let side_extents = frame_layouts::compact_side_extents(start, reference_count, true)?;
    if fields.direction_face_extend_values[0] != side_controls::SYMMETRIC
        || !profile_normal_holds(bytes, operation_offset)?
        || member_slots_end(bytes, slots, reference_members)? != side_extents[0]
    {
        return None;
    }
    let taper = side_extents[0].checked_add(side_controls::SECOND_FIELDS_END)?;
    if !reference_members.contains(&marked_record_reference(bytes, taper)?) {
        return None;
    }
    let codes = u32_pair_at(bytes, side_extents)?;
    frame_layouts::compact_distance(fields, side_extents, codes)
}

/// Whether zero bytes and a unit profile normal follow the operation fields.
fn profile_normal_holds(bytes: &[u8], operation_offset: usize) -> Option<bool> {
    let normal = operation_offset.checked_add(extrude_fields::PROFILE_NORMAL)?;
    let zeros = operation_offset.checked_add(extrude_fields::ZERO_RUN_3)?..normal;
    unit_normal_at(bytes, normal)?;
    Some(zeros_in(bytes, zeros))
}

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
    reference_members: &[u32],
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
    if View::u32_le_at(bytes, field(4)?)? != 2
        || !zeros_in(bytes, field(10)?..field(early_lanes::PROFILE_NORMAL)?)
    {
        return None;
    }
    let reference_count = reference_count_at.checked_sub(start)?;
    let against_reference = if layout.is_shortest(reference_count) {
        None
    } else {
        early_lanes::read(
            bytes,
            operation_offset,
            reference_count_at,
            reference_members,
        )?
        .against_reference
    };
    layout.complete(
        start,
        reference_count,
        extrude_operation_at(bytes, operation_offset)?,
        flag_byte_at(bytes, field(8)?)?,
        flag_byte_at(bytes, field(9)?)?,
        against_reference.map(u64_from_index),
    )
}

fn exact_class_415_symmetric(
    bytes: &[u8],
    start: usize,
    prologue: DesignExtrudePrologue,
) -> Option<DesignExtrudePrologue> {
    let at = |offset: usize| start.checked_add(offset);
    let marker = at(class_415::OPERATION_PREFIX_MARKER)?;
    let sides = [
        u64_from_index(at(class_415::FIRST_SIDE_EXTENT)?),
        u64_from_index(at(class_415::SECOND_SIDE_EXTENT)?),
    ];
    (View::u32_le_at(bytes, at(class_415::PREFIX_CONSTANT)?)? == 1
        && zeros_in(bytes, at(class_415::ZERO_RUN_3)?..marker)
        && bytes.get(marker) == Some(&1)
        && frame_layouts::CLASS_415_SYMMETRIC
            .read(bytes, start)
            .is_some()
        && matches!(
            prologue,
            DesignExtrudePrologue::ReferenceAware { common, .. }
                if common.side_extent_discriminator_offsets == sides
        )
        && reference_slots(bytes, prologue, false)?.map(|slot| slot.is_some())
            == [false, true, true, true, false, true, false])
    .then_some(prologue)
}

#[derive(Clone, Copy)]
pub(crate) struct OpaqueDistanceWordForm {
    pub(crate) operation: usize,
    pub(crate) typed: bool,
    pub(crate) direction_face_extend: [u32; 2],
    pub(crate) side_extents: [u32; 2],
    pub(crate) solid: bool,
    pub(crate) start: DesignExtrudeStart,
    pub(crate) measured: bool,
}

impl OpaqueDistanceWordForm {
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

    fn two_sided(self) -> bool {
        self.direction_face_extend[0] == 2 && self.side_extents == [1, 1]
    }

    fn stores_opaque_last_word(self) -> bool {
        self.typed
            && (self.two_sided()
                || (self.direction_face_extend[0] == 1 && self.side_extents == [1, 0]))
    }
}

pub(super) fn exact_typed_extrude_prologue(
    bytes: &[u8],
    start: usize,
    reference_count_at: usize,
    reference_members: &[u32],
) -> Result<DesignExtrudePrologue, Refusal> {
    let mut refusal = Refusal::default();
    PrologueForm {
        spelling: PrologueSpelling::Typed,
        opaque_distance_word: true,
    }
    .parse(
        bytes,
        start,
        reference_count_at,
        reference_members,
        &mut refusal,
    )
    .ok_or(refusal)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrologueSpelling {
    /// Eleven-byte references, with one direction at those offsets.
    Plain,
    /// Eleven-byte references, with any direction at those offsets.
    PlainAnyDirection,
    /// 51-byte typed references.
    Typed,
}

#[derive(Clone, Copy)]
struct PrologueForm {
    spelling: PrologueSpelling,
    /// Whether a solid distance can hold an opaque word in its target-option
    /// field. Every other form is tried first. An operation at offset 23 also
    /// starts the frame whose side extents are adjacent, which stores another
    /// field there, so that offset takes no word.
    opaque_distance_word: bool,
}

impl PrologueForm {
    /// The current Extrude prologue in one reference spelling. The present extent
    /// slots of the typed form are 51-byte typed references.
    fn parse(
        self,
        bytes: &[u8],
        start: usize,
        reference_count_at: usize,
        reference_members: &[u32],
        refusal: &mut Refusal,
    ) -> Option<DesignExtrudePrologue> {
        let typed = self.spelling == PrologueSpelling::Typed;
        let any_direction = self.spelling == PrologueSpelling::PlainAnyDirection;
        refusal.reach(Check::Prefix);
        let names_construction_group = |at: usize| {
            cadmpeg_f3d_native::bytes::typed_local_reference(bytes, at).is_some_and(
                |(record_index, guid)| {
                    guid == "2CA5A1CD-C99B-4C9B-91AF-57989148E841"
                        && reference_members.contains(&record_index)
                },
            )
        };
        let names_operation = |at: usize| extrude_operation_at(bytes, at).is_some();
        let two_sided = |prefix: usize| -> Option<bool> {
            let direction = View::u32_le_at(
                bytes,
                start
                    .checked_add(prefix)?
                    .checked_add(extrude_fields::DIRECTION)?,
            )?;
            Some(direction == 2 || (any_direction && matches!(direction, 1 | 3)))
        };
        let mut typed_reference = None;
        let direct_offset =
            if let Some(operation) = specified_color::operation_offset(bytes, start, typed) {
                operation
            } else if typed {
                let prefix = reference_aware::TYPED_PREFIXES.iter().find(|prefix| {
                    prefix.holds(bytes, start)
                        && prefix.group.is_none_or(|group| {
                            start
                                .checked_add(group)
                                .is_some_and(names_construction_group)
                        })
                })?;
                typed_reference = prefix.group;
                start.checked_add(prefix.operation)?
            } else if shifted_prefix_holds(bytes, start, shifted_extrude::OPERATION) == Some(true)
                && two_sided(shifted_extrude::OPERATION) == Some(true)
                && exact_legacy_shifted_extrude_prologue(
                    bytes,
                    start,
                    reference_count_at,
                    reference_members,
                )
                .is_none()
            {
                start.checked_add(shifted_extrude::OPERATION)?
            } else if shifted_prefix_holds(bytes, start, compact_extrude::OPERATION) == Some(true)
                && two_sided(compact_extrude::OPERATION) == Some(true)
            {
                start.checked_add(compact_extrude::OPERATION)?
            } else {
                let zero_run = start.checked_add(offset_24_extrude_prologue::ZERO_RUN_12)?;
                let flag = start.checked_add(offset_24_extrude_prologue::PREFIX_FLAG)?;
                let flagged = start.checked_add(offset_24_extrude_prologue::OPERATION)?;
                let unflagged = start.checked_add(offset_23_extrude_prologue::OPERATION)?;
                if zeros_in(bytes, zero_run..flag)
                    && flag_byte_at(bytes, flag).is_some()
                    && names_operation(flagged)
                {
                    flagged
                } else if zeros_in(bytes, zero_run..unflagged) && names_operation(unflagged) {
                    unflagged
                } else {
                    start.checked_add(reference_aware::DEFAULT_OPERATION)?
                }
            };
        let reference = if let Some(place) = typed_reference {
            let reference_offset = start.checked_add(place)?;
            let (record_index, _) =
                cadmpeg_f3d_native::bytes::typed_local_reference(bytes, reference_offset)?;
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
            && bytes.get(start.checked_add(reference_aware::PLAIN_ANCHOR_MARKER)?) == Some(&1)
        {
            let record_index = View::u32_le_at(
                bytes,
                start.checked_add(reference_aware::PLAIN_ANCHOR_MARKER + 1)?,
            )?;
            if !reference_members.contains(&record_index) {
                return None;
            }
            let padding = start.checked_add(reference_aware::PLAIN_ANCHOR_PADDING)?;
            let at = |place: usize| start.checked_add(place);
            let mut candidates = reference_aware::PLAIN_ANCHORS
                .into_iter()
                .filter(|(operation, _)| {
                    any_direction || *operation != reference_aware::PLAIN_ANCHORS[0].0
                })
                .filter(|(operation, marker)| {
                    at(marker.unwrap_or(*operation))
                        .is_some_and(|end| zeros_in(bytes, padding..end))
                        && marker.is_none_or(|marker| {
                            at(marker).and_then(|marker| bytes.get(marker)) == Some(&1)
                        })
                        && at(*operation)
                            .and_then(|operation| Fields::read(bytes, operation))
                            .is_some_and(|fields| {
                                matches!(fields.direction_face_extend_values[0], 1..=3)
                            })
                });
            let anchor = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            Some((
                at(anchor.0)?,
                reference_aware::plain_anchor(start, anchor, record_index)?,
            ))
        } else {
            None
        };
        let (operation_offset, reference) = reference
            .map_or((direct_offset, None), |(offset, reference)| {
                (offset, Some(reference))
            });
        refusal.reach(Check::Fields);
        let fields = Fields::read(bytes, operation_offset)?;
        let direction = fields.direction_face_extend_values[0];
        if !matches!(direction, 1..=3) {
            return None;
        }
        refusal.reach(Check::Normal);
        let profile_normal_offset = operation_offset.checked_add(extrude_fields::PROFILE_NORMAL)?;
        if !zeros_in(
            bytes,
            operation_offset.checked_add(extrude_fields::ZERO_RUN_3)?..profile_normal_offset,
        ) {
            return None;
        }
        unit_normal_at(bytes, profile_normal_offset)?;
        refusal.reach(Check::Slots);
        let (slots, mut extent_cursor) = nullable_slots(
            bytes,
            operation_offset.checked_add(extrude_fields::LEN)?,
            typed,
        )?;
        if !all_members(&slots, reference_members) {
            return None;
        }
        let first_side_target_ordinal = slots[6].and_then(|record_index| {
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
            extent_cursor = extent_cursor.checked_add(extrude_target::FIRST_SIDE_EXTENT)?;
        }
        refusal.reach(Check::Sides);
        let first_side_extent_offset = extent_cursor;
        let first_side_extent = View::u32_le_at(bytes, first_side_extent_offset)?;
        let first_target_option = (first_side_extent == 2)
            .then(|| {
                reference_aware::target_field_at(
                    first_side_extent_offset,
                    crate::layout::current_extrude_face_target_payload::TARGET_OPTION,
                    typed,
                )
                .and_then(|offset| View::u32_le_at(bytes, offset))
            })
            .flatten();
        if !typed
            && (direct_offset == start.checked_add(compact_extrude::OPERATION)?
                || direct_offset == start.checked_add(shifted_extrude::OPERATION)?)
            && first_side_extent != 1
            && !(any_direction && direction == 1 && matches!(first_side_extent, 2 | 4))
            && !(any_direction
                && direction == 2
                && first_side_extent == 2
                && direct_offset == start.checked_add(shifted_extrude::OPERATION)?
                && first_target_option == Some(1)
                && reference_count_at.checked_sub(start)?
                    != shifted_reference_aware::REFERENCE_COUNT)
            && !(direction == 2
                && (first_side_extent == 4
                    || (first_side_extent == 2
                        && direct_offset == start.checked_add(shifted_extrude::OPERATION)?
                        && matches!(first_target_option, Some(0 | 2)))))
        {
            return None;
        }
        let tapered_tail = (!typed && direction == 2)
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
            let second_side_at = |in_payload| {
                reference_aware::second_side_at(
                    first_side_extent_offset,
                    first_side_extent,
                    in_payload,
                    reference_count_at,
                    typed,
                )
            };
            let payload_second_value =
                second_side_at(true).and_then(|at| View::u32_le_at(bytes, at));
            if direction == 2 && first_side_target_ordinal.is_none() && target_option == Some(1) {
                let code = payload_second_value?;
                if code == 1 {
                    return None;
                }
                second_side_at(code == 2)?
            } else if direction == 2
                && first_side_target_ordinal.is_none()
                && matches!(target_option, Some(0 | 2))
                && matches!(payload_second_value, Some(1 | 2))
            {
                use crate::layout::current_extrude_face_target_payload as target_payload;
                let field = |field| {
                    reference_aware::target_field_at(first_side_extent_offset, field, typed)
                };
                let names_member = |at: usize| {
                    at.checked_add(cadmpeg_f3d_native::bytes::local_reference_len(typed))
                        .is_some_and(|end| end <= reference_count_at)
                        && cadmpeg_f3d_native::bytes::local_reference_target(bytes, at, typed)
                            .is_some_and(|record_index| reference_members.contains(&record_index))
                };
                if !names_member(field(target_payload::FIRST_SIDE_OFFSET_REFERENCE)?) {
                    return None;
                }
                if payload_second_value == Some(2) {
                    let taper = field(target_payload::SECOND_SIDE_TAPER_REFERENCE)?;
                    let untapered =
                        typed && taper < reference_count_at && bytes.get(taper) == Some(&0);
                    if !names_member(field(target_payload::SECOND_SIDE_OFFSET_REFERENCE)?)
                        || !(untapered || names_member(taper))
                    {
                        return None;
                    }
                }
                second_side_at(true)?
            } else {
                second_side_at(false)?
            }
        } else {
            let second_side_extent_offset = reference_aware::second_side_at(
                first_side_extent_offset,
                first_side_extent,
                false,
                reference_count_at,
                typed,
            )?;
            let separator =
                bytes.get(first_side_extent_offset.checked_add(extrude_extent_pair::SEPARATOR)?)?;
            let control = View::u32_le_at(
                bytes,
                first_side_extent_offset.checked_add(extrude_extent_pair::CONTROL)?,
            )?;
            if *separator != 0 || !side_controls::side_control_admitted(first_side_extent, control)
            {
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
            && direction == 2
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
        refusal.reach(Check::DistanceTail);
        let (distance_tail, opaque_distance_word) = if first_side_extent == 2 {
            (None, None)
        } else {
            let target_option_offset =
                first_side_extent_offset.checked_add(extrude_extent_pair::TARGET_OPTION)?;
            let target_option = View::u32_le_at(bytes, target_option_offset)?;
            let tail = tapered_tail.or_else(|| {
                (direction == 3 || (!typed && direction == 2))
                    .then(|| {
                        extrude_distance_tail(
                            bytes,
                            typed,
                            (target_option, target_option_offset),
                            second_side_extent_offset,
                            reference_count_at,
                            reference_members,
                            direction,
                        )
                    })
                    .flatten()
            });
            let word_form = OpaqueDistanceWordForm {
                operation: operation_offset.checked_sub(start)?,
                typed,
                direction_face_extend: fields.direction_face_extend_values,
                side_extents: side_extent_discriminators,
                solid: fields.solid_operation,
                start: fields.start,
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
                    if self.opaque_distance_word
                        && (!word_form.two_sided()
                            || last_word.and_then(|at| View::u32_le_at(bytes, at))
                                == Some(word)) =>
                {
                    (tail, Some(opaque_word(target_option_offset)?))
                }
                _ => return None,
            }
        };
        refusal.reach(Check::Extent);
        let option = if first_side_extent == 2 {
            first_target_option.filter(|_| first_side_target_ordinal.is_none())
        } else {
            mixed_to_face_control.map(u32::from)
        };
        let extent = reference_aware::extent(
            fields.direction_face_extend_values,
            side_extent_discriminators,
            option,
        )?;
        Some(fields.current(
            [first_side_extent_offset, second_side_extent_offset],
            side_extent_discriminators,
            extent,
            CurrentParts {
                reference,
                first_side_target_ordinal,
                distance_tail,
                opaque_distance_word,
            },
        ))
    }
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
            common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                direction_face_extend_values: [2, _],
                side_extent_discriminators: [4, 4],
                ..
            },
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

const TWO_SIDED_WORD: u32 = 2;

const TYPED_LAST_WORDS: [usize; 2] = side_controls::TYPED_LAST_WORDS;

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
                    cadmpeg_f3d_native::bytes::typed_local_reference_target(bytes, at)?,
                    cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN,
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

#[derive(Clone, Copy)]
struct TrailingReference {
    count: usize,
    reference: usize,
    padding: usize,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaneSource {
    ReferenceCount,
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
    let marked = extrude_operation_at(bytes, operation).is_none();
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
    if slots_end_before_through_all(bytes, shifted, reference_members) == Some(true) {
        return None;
    }
    (zeros_in(bytes, at(150)?..at(first)?)
        && zeros_in(bytes, at(170)?..at(second)?)
        && [139, 159, 182]
            .into_iter()
            .all(|offset| member(offset) == Some(true)))
    .then_some(side_extents)
}

/// Whether the side extents behind the seven slots of a two-sided form are a
/// through-all side and a side of a distance or through all. Such a frame is a
/// slotted frame of the current layout, and the words at the offsets of the
/// two-sided distance form are the counts of its group lists.
fn slots_end_before_through_all(
    bytes: &[u8],
    shifted: &Shifted,
    reference_members: &[u32],
) -> Option<bool> {
    let slots = shifted
        .operation_offset()?
        .checked_add(extrude_fields::LEN)?;
    let first = member_slots_end(bytes, slots, reference_members)?;
    let second = first.checked_add(extrude_extent_pair::SECOND_SIDE_EXTENT)?;
    Some(matches!(
        u32_pair_at(bytes, [first, second])?,
        [1, 4] | [4, 1 | 4]
    ))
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
