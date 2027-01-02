// SPDX-License-Identifier: Apache-2.0
//! Exact thread construction scopes and thread payloads.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::layout::marked_thread_hole_companion_flags as marked_flags;
use crate::layout::thread_compact_construction_tail as thread_compact_tail;
use crate::layout::thread_compact_hole_owners_prefix as hole_owners;
use crate::layout::thread_compact_legacy_construction_tail as thread_compact_legacy_tail;
use crate::layout::thread_compact_owned_scope_prefix as compact_owned;
use crate::layout::thread_extended_compact_trailer as extended_compact;
use crate::layout::thread_extended_scope_prefix as thread_extended;
use crate::layout::thread_extended_standard_trailer as extended_standard;
use crate::layout::thread_hole_companion_tail as companion_tail;
use crate::layout::thread_owner_extended_scope_prefix as owner_extended;
use crate::layout::thread_owner_marked_scope_prefix as thread_owner;
use crate::layout::thread_standard_construction_tail as thread_tail;
use crate::layout::thread_standard_legacy_construction_tail as thread_standard_legacy_tail;
use crate::layout::thread_standard_scope_prefix as thread_standard;
use crate::layout::thread_standard_typed_owners_trailer as typed_owners_trailer;
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{
    local_reference_len, local_reference_target, lp_utf16_bounded, typed_local_reference,
    TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::thread;
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;
use cadmpeg_f3d_native::records::feature::thread::DesignThreadForm;
use cadmpeg_ir::report::loss::LossNote;

#[derive(Debug, Clone, Copy)]
pub(super) struct HoleCompanionTail {
    pub(super) previous_history_state: usize,
    pub(super) flag: usize,
    pub(super) suppressed: bool,
}

pub(super) fn hole_companion_tail(tail: &[u8], thread: u32) -> Option<HoleCompanionTail> {
    let reference = |at| super::shared_frames::marked_record_reference(tail, at);
    let first = reference(companion_tail::FIRST_COMPANION)?;
    let hole = reference(companion_tail::HOLE)?;
    let duration = View::f64_le_at(tail, companion_tail::EVALUATION_DURATION)?;
    let flag = match tail.get(companion_tail::FLAGS..companion_tail::THIRD_COMPANION)? {
        [0 | 1, 0, 0] => companion_tail::FLAGS,
        [marked_flags::MARKER_VALUE, 1, marked_flags::ZERO_VALUE] => {
            companion_tail::FLAGS + marked_flags::SUPPRESSION_FLAG
        }
        _ => return None,
    };
    (tail.len() == companion_tail::LEN
        && tail.get(companion_tail::ZERO_PREFIX..companion_tail::FIRST_COMPANION)? == [0; 15]
        && tail.get(companion_tail::NULL_REFERENCE) == Some(&0)
        && first > 2
        && duration.is_finite()
        && duration >= 0.0
        && reference(companion_tail::SECOND_COMPANION)? == first.checked_sub(1)?
        && reference(companion_tail::THIRD_COMPANION)? == first.checked_sub(2)?
        && hole != 0
        && hole < thread
        && tail.get(companion_tail::ZERO_SUFFIX) == Some(&0))
    .then_some(HoleCompanionTail {
        previous_history_state: companion_tail::PREVIOUS_HISTORY_STATE,
        flag,
        suppressed: tail.get(flag) == Some(&1),
    })
}

/// The Hole that a Thread companion tail names when the tail stores
/// `01 00 00`, which is either form (f3d.md §3.1).
pub(super) fn ambiguous_companion_hole(tail: &[u8]) -> Option<u32> {
    let flags = [marked_flags::MARKER_VALUE, 0, marked_flags::ZERO_VALUE];
    (tail.get(companion_tail::FLAGS..companion_tail::THIRD_COMPANION)? == flags)
        .then(|| super::shared_frames::marked_record_reference(tail, companion_tail::HOLE))
        .flatten()
}

/// Tail offset of the cleared flag of a marked companion tail that stores
/// `01 00 00`.
pub(super) const MARKED_ACTIVE_FLAG: usize = companion_tail::FLAGS + marked_flags::SUPPRESSION_FLAG;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ThreadRefusal {
    NotThread,
    ReferenceCount(usize),
    NoPrefix,
    SeveralPrefixes,
    Payload,
    References,
}

impl std::fmt::Display for ThreadRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotThread => f.write_str("the scope is not a Thread scope"),
            Self::ReferenceCount(count) => write!(
                f,
                "its reference table has {count} references, and a Thread has a positive even count"
            ),
            Self::NoPrefix => f.write_str("no admitted prefix layout matches"),
            Self::SeveralPrefixes => f.write_str("more than one admitted prefix layout matches"),
            Self::Payload => f.write_str(
                "its designation payload, construction marker, scalar block, or trailer is not admitted",
            ),
            Self::References => f.write_str(
                "its trailer references, owner records, or designation offset disagree with the scope",
            ),
        }
    }
}

const PREFIX_FORM_BYTES: std::ops::Range<usize> = 29..46;

pub(super) fn thread_construction_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
    refusal: ThreadRefusal,
) -> Option<LossNote> {
    if refusal == ThreadRefusal::NotThread {
        return None;
    }
    let form = usize::try_from(scope.byte_offset())
        .ok()
        .and_then(|start| {
            bytes.get(
                start.checked_add(PREFIX_FORM_BYTES.start)?
                    ..start.checked_add(PREFIX_FORM_BYTES.end)?,
            )
        })
        .map(|form| {
            form.iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    Some(crate::loss::F3dLossCode::ThreadConstructionUnresolved.note(format!(
        "Thread scope {} has no admitted Thread construction because {refusal}; its prefix bytes at offsets {} through {} are [{form}]; it stays an unresolved Thread.",
        scope.id,
        PREFIX_FORM_BYTES.start,
        const { PREFIX_FORM_BYTES.end - 1 },
    )))
}

pub(super) fn exact_thread_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
) -> Result<DesignThreadConstruction, ThreadRefusal> {
    if scope.kind() != scope::DesignFeatureKind::Thread {
        return Err(ThreadRefusal::NotThread);
    }
    let reference_count = scope.reference_members().len();
    if reference_count < 2 || !reference_count.is_multiple_of(2) {
        return Err(ThreadRefusal::ReferenceCount(reference_count));
    }
    let start = usize::try_from(scope.byte_offset()).map_err(|_| ThreadRefusal::NoPrefix)?;
    let end = usize::try_from(scope.paired_byte_offset()).map_err(|_| ThreadRefusal::NoPrefix)?;
    let bytes = &bytes[..end.min(bytes.len())];
    let (prefix_form, designation_delta) =
        exact_thread_prefix(bytes.get(start..).unwrap_or_default())?;
    let designation_at = start
        .checked_add(designation_delta)
        .ok_or(ThreadRefusal::Payload)?;
    let face_group_record_indices = match &prefix_form {
        ThreadPrefix::Standard(_) | ThreadPrefix::Compact(_) => scope
            .reference_members()
            .values()
            .step_by(2)
            .copied()
            .collect(),
        ThreadPrefix::Extended(_)
        | ThreadPrefix::CompactOwned(_)
        | ThreadPrefix::CompactHoleOwners(_) => Vec::new(),
    };
    let mut construction = parse_thread_payload(
        bytes,
        designation_at,
        &prefix_form,
        face_group_record_indices,
    )
    .ok_or(ThreadRefusal::Payload)?;
    construction.angle = bytes
        .get(start..)
        .and_then(prologue_thread_angle)
        .ok_or(ThreadRefusal::Payload)?;
    thread_references_hold(
        bytes,
        scope,
        owners,
        &prefix_form,
        designation_at,
        &mut construction,
    )
    .ok_or(ThreadRefusal::References)?;
    Ok(construction)
}

fn thread_references_hold(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
    prefix_form: &ThreadPrefix,
    designation_at: usize,
    construction: &mut DesignThreadConstruction,
) -> Option<()> {
    let reference_count = scope.reference_members().len();
    if construction.form == DesignThreadForm::StandardOwnersLeading {
        construction.form = typed_owners_form(bytes, scope, owners, designation_at)?;
    }
    if construction.form == DesignThreadForm::Standard {
        construction.face_group_record_indices =
            construction.form.scoped_face_groups(scope, owners);
    }
    if matches!(
        construction.form,
        DesignThreadForm::CompactExtended(_)
            | DesignThreadForm::CompactOwnersLeading
            | DesignThreadForm::CompactOwnersTrailing
            | DesignThreadForm::StandardOwnersLeading
            | DesignThreadForm::StandardOwnersTrailing
    ) {
        let references = scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>();
        construction.face_group_record_indices = construction.form.face_groups(&references);
        if matches!(
            (prefix_form, construction.form),
            (ThreadPrefix::Extended(prefix), DesignThreadForm::CompactExtended(_))
                if prefix.modeled && prefix.entry_count != construction.face_group_record_indices.len()
        ) {
            return None;
        }
    }
    if construction.form == DesignThreadForm::StandardExtended {
        let entries = match prefix_form {
            ThreadPrefix::Extended(prefix) => prefix.entry_count,
            _ => return None,
        };
        construction.face_group_record_indices =
            extended_standard_face_groups(bytes, scope, owners, designation_at, entries)?;
    } else if matches!(
        construction.form,
        DesignThreadForm::CompactExtended(_)
            | DesignThreadForm::CompactOwnersLeading
            | DesignThreadForm::CompactOwnersTrailing
    ) {
        let (_, after_profile) = thread_texts(bytes, designation_at)?;
        let trailer = after_profile.checked_add(thread_tail::STANDARD_TRAILER)?;
        let (length_at, offset_at, length_ordinal, offset_ordinal) = match construction.form {
            DesignThreadForm::CompactOwnersTrailing => (
                extended_standard::LENGTH_REFERENCE,
                extended_standard::OFFSET_REFERENCE,
                reference_count.checked_sub(1)?,
                reference_count.checked_sub(2)?,
            ),
            DesignThreadForm::CompactOwnersLeading => (
                extended_standard::LENGTH_REFERENCE,
                extended_standard::OFFSET_REFERENCE,
                1,
                0,
            ),
            DesignThreadForm::CompactExtended(_) => (
                extended_compact::LENGTH_REFERENCE,
                extended_compact::OFFSET_REFERENCE,
                1,
                0,
            ),
            _ => return None,
        };
        if super::shared_frames::marked_record_reference(bytes, trailer.checked_add(length_at)?)
            != scope
                .reference_members()
                .values()
                .nth(length_ordinal)
                .copied()
            || super::shared_frames::marked_record_reference(bytes, trailer.checked_add(offset_at)?)
                != scope
                    .reference_members()
                    .values()
                    .nth(offset_ordinal)
                    .copied()
        {
            return None;
        }
    }
    (construction
        .form
        .owners_hold(scope, owners, construction.full_length)
        && construction.form.designation_offset_holds(
            construction.designation_offset,
            scope.byte_offset(),
            construction.class.as_str(),
        )
        && construction.form.reference_count_holds(reference_count))
    .then_some(())
}

/// The typed owners form whose owner and group positions in the scope reference
/// table hold the records that the trailer names.
fn typed_owners_form(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
    designation_at: usize,
) -> Option<DesignThreadForm> {
    let (_, after_profile) = thread_texts(bytes, designation_at)?;
    let trailer = after_profile.checked_add(thread_tail::STANDARD_TRAILER)?;
    let (length_owner, offset_owner, groups) = typed_standard_owners_trailer(bytes, trailer)?;
    let references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    [
        DesignThreadForm::StandardOwnersLeading,
        DesignThreadForm::StandardOwnersTrailing,
    ]
    .into_iter()
    .find(|form| {
        form.owner_ordinals(scope, owners)
            .is_some_and(|(offset, length)| {
                references.get(offset) == Some(&offset_owner)
                    && references.get(length) == Some(&length_owner)
            })
            && form.face_groups(&references) == groups
    })
}

fn extended_standard_face_groups(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owners: &[cadmpeg_f3d_native::records::parameters::DesignParameterOwner],
    designation_at: usize,
    entries: usize,
) -> Option<Vec<u32>> {
    let (_, after_profile) = thread_texts(bytes, designation_at)?;
    let trailer = after_profile.checked_add(thread_tail::STANDARD_TRAILER)?;
    let references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let ordinal_of = |at: usize| {
        let record =
            super::shared_frames::marked_record_reference(bytes, trailer.checked_add(at)?)?;
        let mut ordinals = references
            .iter()
            .enumerate()
            .filter(|(_, reference)| **reference == record)
            .map(|(ordinal, _)| ordinal);
        let ordinal = ordinals.next()?;
        ordinals.next().is_none().then_some(ordinal)
    };
    let length = ordinal_of(extended_standard::LENGTH_REFERENCE)?;
    let offset = ordinal_of(extended_standard::OFFSET_REFERENCE)?;
    if length == offset
        || DesignThreadForm::StandardExtended.owner_ordinals(scope, owners)
            != Some((offset, length))
    {
        return None;
    }
    let groups = DesignThreadForm::extended_standard_face_groups(&references, (offset, length));
    (entries == 0 || entries == groups.len()).then_some(groups)
}

pub(super) fn thread_modeled_entries_loss(
    bytes: &[u8],
    scope: &DesignParameterScope,
    construction: &DesignThreadConstruction,
) -> Option<LossNote> {
    if !construction.modeled || construction.extended.is_none() {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let end = usize::try_from(scope.paired_byte_offset()).ok()?;
    let (ThreadPrefix::Extended(prefix), _) =
        exact_thread_prefix(bytes.get(start..end.min(bytes.len()))?).ok()?
    else {
        return None;
    };
    (!prefix.modeled).then(|| {
        crate::loss::F3dLossCode::ThreadModeledEntriesAbsent.note(format!(
            "Thread scope {} stores modeled flag 1 and no extended-prefix face entries; it is read as a modeled thread (DR-205).",
            scope.id
        ))
    })
}

pub(super) fn thread_full_length_loss(
    scope: &DesignParameterScope,
    construction: &DesignThreadConstruction,
) -> Option<LossNote> {
    (construction.full_length == Some(true)
        && matches!(construction.form, DesignThreadForm::CompactExtended(_))
        && construction.external() != Some(false))
    .then(|| {
        crate::loss::F3dLossCode::ThreadFullLengthAssumed.note(format!(
            "Thread scope {} has {} and stores construction marker byte 1; it is read as a thread along the full face length, as in the extended compact form of an internal thread (DR-142).",
            scope.id,
            match construction.external() {
                Some(_) => "the extended compact form of an external thread",
                None => "the word-prefixed compact form",
            }
        ))
    })
}

pub(super) fn thread_modeled_flag_loss(
    scope: &DesignParameterScope,
    construction: &DesignThreadConstruction,
) -> Option<LossNote> {
    (construction.extended.is_none()
        && !construction.modeled
        && scope.history_state_id().is_none())
    .then(|| {
        crate::loss::F3dLossCode::ThreadModeledFlagAssumed.note(format!(
            "Thread scope {} has no extended prefix, commits no history state, and stores modeled flag 0; it is read as a cosmetic thread, and a modeled thread stores the same value in such a scope (DR-142).",
            scope.id
        ))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ThreadPrefix {
    Standard(String),
    Compact(String),
    CompactOwned(String),
    CompactHoleOwners(String),
    Extended(ExtendedThreadPrefix),
}

impl ThreadPrefix {
    fn class(&self) -> &str {
        match self {
            Self::Standard(class)
            | Self::Compact(class)
            | Self::CompactOwned(class)
            | Self::CompactHoleOwners(class) => class,
            Self::Extended(prefix) => &prefix.class,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExtendedThreadPrefix {
    external: bool,
    modeled: bool,
    /// Count of the 16-byte entries.
    entry_count: usize,
    class: String,
    designation_copy: String,
}

const EXTENDED_PREFIX_ENTRY_LIMIT: usize = 4096;

const EXTENDED_PREFIX_ENTRY_LEN: usize = 16;

const THREAD_CLASS_UNITS: usize = 16;

fn exact_thread_prefix(bytes: &[u8]) -> Result<(ThreadPrefix, usize), ThreadRefusal> {
    let direct_prologue = empty_prologue_end(bytes, 0) == Some(thread_standard::FIXED_SCALAR)
        && thread_angle_at(bytes, thread_standard::FIXED_SCALAR).is_some();
    let direct = direct_prologue
        .then(|| thread_form(bytes, thread_standard::SIDE))
        .flatten();
    let compact_hole_owners = (direct_prologue
        && View::u32_le_at(bytes, hole_owners::PREFIX_WORD) == Some(0))
    .then(|| match thread_form(bytes, hole_owners::SIDE)? {
        (ThreadPrefix::Compact(class), designation) => {
            Some((ThreadPrefix::CompactHoleOwners(class), designation))
        }
        _ => None,
    })
    .flatten()
    .filter(|(prefix, designation)| {
        parse_thread_payload(bytes, *designation, prefix, Vec::new()).is_some()
    });
    let owner_marked = owner_prologue(bytes)
        .then(|| thread_form(bytes, thread_owner::SIDE))
        .flatten();
    let compact_owned = (owner_prologue(bytes)
        && View::u32_le_at(bytes, compact_owned::PREFIX_WORD) == Some(0))
    .then(|| match thread_form(bytes, compact_owned::SIDE)? {
        (ThreadPrefix::Compact(class), designation) => {
            Some((ThreadPrefix::CompactOwned(class), designation))
        }
        _ => None,
    })
    .flatten()
    .filter(|(prefix, designation)| {
        parse_thread_payload(bytes, *designation, prefix, Vec::new()).is_some()
    });
    let extended = extended_thread_prefix(bytes).filter(|(prefix, designation)| {
        parse_thread_payload(bytes, *designation, prefix, Vec::new()).is_some()
    });
    let mut candidates = [
        direct,
        owner_marked,
        compact_hole_owners,
        compact_owned,
        extended,
    ]
    .into_iter()
    .flatten();
    let prefix = candidates.next().ok_or(ThreadRefusal::NoPrefix)?;
    match candidates.next() {
        None => Ok(prefix),
        Some(_) => Err(ThreadRefusal::SeveralPrefixes),
    }
}

fn extended_thread_prefix(bytes: &[u8]) -> Option<(ThreadPrefix, usize)> {
    let (external_at, count_at, entries_at) = if owner_prologue(bytes) {
        (
            owner_extended::EXTERNAL_FLAG,
            owner_extended::ENTRY_COUNT,
            owner_extended::LEN,
        )
    } else if bytes.get(thread_extended::ZERO_RUN_10..thread_extended::FIXED_SCALAR)? == [0; 10]
        && thread_angle_at(bytes, thread_extended::FIXED_SCALAR).is_some()
    {
        (
            thread_extended::EXTERNAL_FLAG,
            thread_extended::ENTRY_COUNT,
            thread_extended::LEN,
        )
    } else {
        return None;
    };
    let external = match bytes.get(external_at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let entry_count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    if entry_count > EXTENDED_PREFIX_ENTRY_LIMIT {
        return None;
    }
    let modeled = entry_count != 0;
    let class_at = entries_at.checked_add(entry_count.checked_mul(EXTENDED_PREFIX_ENTRY_LEN)?)?;
    let (class, copy_at) = lp_utf16_bounded(bytes, class_at, 1..=THREAD_CLASS_UNITS)?;
    let (designation_copy, designation_at) = lp_utf16_bounded(bytes, copy_at, 0..=128)?;
    if !designation_copy.is_empty()
        && lp_utf16_bounded(bytes, designation_at, 1..=128)?.0 != designation_copy
    {
        return None;
    }
    Some((
        ThreadPrefix::Extended(ExtendedThreadPrefix {
            external,
            modeled,
            entry_count,
            class,
            designation_copy,
        }),
        designation_at,
    ))
}

fn thread_angle_at(bytes: &[u8], at: usize) -> Option<thread::DesignThreadAngle> {
    thread::DesignThreadAngle::new(View::f64_le_at(bytes, at)?)
}

fn prologue_thread_angle(bytes: &[u8]) -> Option<thread::DesignThreadAngle> {
    thread_angle_at(bytes, empty_prologue_end(bytes, 0)?)
}

fn owner_prologue(bytes: &[u8]) -> bool {
    empty_prologue_end(bytes, 0) == Some(thread_owner::FIXED_SCALAR)
        && thread_angle_at(bytes, thread_owner::FIXED_SCALAR).is_some()
}

fn thread_form(bytes: &[u8], side_at: usize) -> Option<(ThreadPrefix, usize)> {
    let (class, designation_at) =
        lp_utf16_bounded(bytes, side_at.checked_add(1)?, 1..=THREAD_CLASS_UNITS)?;
    if !class.chars().all(|unit| unit.is_ascii_alphanumeric()) {
        return None;
    }
    match bytes.get(side_at)? {
        1 => Some((ThreadPrefix::Standard(class), designation_at)),
        0 => Some((ThreadPrefix::Compact(class), designation_at)),
        _ => None,
    }
}

/// The designation, the nominal size and the profile name at `at`, and their end.
fn thread_texts(bytes: &[u8], at: usize) -> Option<([String; 3], usize)> {
    let (designation, at) = lp_utf16_bounded(bytes, at, 1..=128)?;
    let (nominal_size, at) = lp_utf16_bounded(bytes, at, 1..=64)?;
    let (profile, at) = lp_utf16_bounded(bytes, at, 1..=256)?;
    Some(([designation, nominal_size, profile], at))
}

/// The Thread construction whose designation is at `designation_at`.
/// `pair_heads` are the first records of the reference pairs of the scope.
pub(super) fn parse_thread_payload(
    bytes: &[u8],
    designation_at: usize,
    expected_form: &ThreadPrefix,
    pair_heads: Vec<u32>,
) -> Option<DesignThreadConstruction> {
    let ([designation, nominal_size_text, profile], after_profile) =
        thread_texts(bytes, designation_at)?;
    (|| {
        let extended = match expected_form {
            ThreadPrefix::Extended(prefix) => Some(prefix),
            ThreadPrefix::Standard(_)
            | ThreadPrefix::Compact(_)
            | ThreadPrefix::CompactOwned(_)
            | ThreadPrefix::CompactHoleOwners(_) => None,
        };
        if extended.is_some_and(|prefix| {
            !prefix.designation_copy.is_empty() && prefix.designation_copy != designation
        }) {
            return None;
        }
        let zero_flag_trailer = bytes
            .get(after_profile.checked_add(thread_tail::STANDARD_TRAILER)?)
            == Some(&extended_standard::ZERO_FLAG_VALUE);
        let stated_modeled =
            match bytes.get(after_profile.checked_add(thread_tail::MODELED_FLAG)?)? {
                0 => false,
                1 => true,
                _ => return None,
            };
        let modeled = match extended {
            Some(prefix) => prefix.modeled || stated_modeled,
            None => stated_modeled,
        };
        let entries_absent = extended.is_some_and(|prefix| stated_modeled && !prefix.modeled);
        let (trailer_kind, full_length) = match (
            expected_form,
            bytes.get(after_profile..after_profile.checked_add(5_usize)?)?,
        ) {
            (ThreadPrefix::Extended(_), [flag @ (0 | 1), 1 | 2, 0, 0, 0]) if zero_flag_trailer => {
                (ThreadTrailerKind::ExtendedStandard, Some(*flag == 1))
            }
            (ThreadPrefix::CompactOwned(_), [0, 1, 0, 0, 0]) => {
                (ThreadTrailerKind::CompactOwnersLeading, None)
            }
            (ThreadPrefix::CompactOwned(_), [0, 2, 0, 0, 0]) => {
                (ThreadTrailerKind::CompactOwnersTrailing, None)
            }
            (ThreadPrefix::Standard(_), [0, 1, 0, 0, 0]) => (ThreadTrailerKind::Standard, None),
            (ThreadPrefix::Standard(_), [0, 2, 0, 0, 0]) if zero_flag_trailer => {
                (ThreadTrailerKind::StandardOwnersLeading, None)
            }
            (ThreadPrefix::Standard(_), [1, 1, 0, 0, 0]) => {
                (ThreadTrailerKind::StandardLegacy, None)
            }
            (ThreadPrefix::Standard(_), [1, 2, 0, 0, 0]) => {
                (ThreadTrailerKind::StandardCompact, None)
            }
            (ThreadPrefix::Compact(_), [1, 2, 0, 0, 0]) => (ThreadTrailerKind::Compact, None),
            (ThreadPrefix::Compact(_), [0, 2, 0, 0, 0]) => {
                (ThreadTrailerKind::CompactWithOwners, None)
            }
            (ThreadPrefix::CompactHoleOwners(_), [flag @ (0 | 1), 2, 0, 0, 0]) => {
                (ThreadTrailerKind::CompactWithOwners, Some(*flag == 1))
            }
            (ThreadPrefix::Extended(prefix), [0, 2, 0, 0, 0]) if !prefix.external => {
                (ThreadTrailerKind::CompactWithOwners, Some(false))
            }
            (ThreadPrefix::Extended(prefix), [1, 2, 0, 0, 0])
                if !prefix.modeled || (!prefix.external && stated_modeled) =>
            {
                (ThreadTrailerKind::CompactWithOwners, Some(true))
            }
            (ThreadPrefix::Compact(_), [1, 1, 0, 0, 0]) => (ThreadTrailerKind::CompactLegacy, None),
            _ => return None,
        };
        if entries_absent && trailer_kind != ThreadTrailerKind::ExtendedStandard {
            return None;
        }
        let end = bytes
            .get(after_profile.checked_add(1_usize)?)
            .copied()
            .and_then(thread::DesignThreadEnd::of_marker);
        let nominal_size = thread::DesignThreadNominalSize::try_from(nominal_size_text).ok()?;
        let major_diameter = View::f64_le_at(
            bytes,
            after_profile.checked_add(thread_tail::MAJOR_DIAMETER)?,
        )?;
        let minor_diameter = View::f64_le_at(
            bytes,
            after_profile.checked_add(thread_tail::MINOR_DIAMETER)?,
        )?;
        let pitch = View::f64_le_at(bytes, after_profile.checked_add(thread_tail::PITCH)?)?;
        let pitch_diameter = View::f64_le_at(
            bytes,
            after_profile.checked_add(thread_tail::PITCH_DIAMETER)?,
        )?;
        let trailer_at = match trailer_kind {
            ThreadTrailerKind::Standard => thread_tail::STANDARD_TRAILER,
            ThreadTrailerKind::Compact | ThreadTrailerKind::CompactWithOwners => {
                thread_compact_tail::COMPACT_TRAILER
            }
            ThreadTrailerKind::StandardLegacy => thread_standard_legacy_tail::COUNTED_TRAILER,
            ThreadTrailerKind::CompactLegacy => thread_compact_legacy_tail::COUNTED_TRAILER,
            ThreadTrailerKind::StandardCompact
            | ThreadTrailerKind::ExtendedStandard
            | ThreadTrailerKind::StandardOwnersLeading
            | ThreadTrailerKind::CompactOwnersLeading
            | ThreadTrailerKind::CompactOwnersTrailing => thread_tail::STANDARD_TRAILER,
        };
        let trailer_offset = after_profile.checked_add(trailer_at)?;
        let mut right_handed = match trailer_kind {
            ThreadTrailerKind::ExtendedStandard => {
                match bytes.get(trailer_offset.checked_add(extended_standard::RIGHT_HANDED)?)? {
                    0 => Some(false),
                    1 => Some(true),
                    _ => return None,
                }
            }
            _ => None,
        };
        let counted_groups = match trailer_kind {
            ThreadTrailerKind::StandardLegacy => {
                standard_counted_groups(bytes, trailer_offset, LEGACY_ZERO_RUNS, &pair_heads)
            }
            ThreadTrailerKind::StandardCompact => standard_counted_groups(
                bytes,
                trailer_offset,
                STANDARD_COMPACT_ZERO_RUNS,
                &pair_heads,
            ),
            _ => None,
        };
        let form = match trailer_kind {
            ThreadTrailerKind::ExtendedStandard
                if bytes.get(trailer_offset.checked_add(extended_standard::ZERO_FLAG)?)
                    == Some(&extended_standard::ZERO_FLAG_VALUE) =>
            {
                DesignThreadForm::StandardExtended
            }
            ThreadTrailerKind::StandardOwnersLeading
                if typed_standard_owners_trailer(bytes, trailer_offset).is_some() =>
            {
                DesignThreadForm::StandardOwnersLeading
            }
            ThreadTrailerKind::CompactOwnersLeading | ThreadTrailerKind::CompactOwnersTrailing
                if bytes.get(trailer_offset.checked_add(extended_standard::ZERO_FLAG)?)
                    == Some(&extended_standard::ZERO_FLAG_VALUE)
                    && bytes.get(trailer_offset.checked_add(extended_standard::RIGHT_HANDED)?)
                        == Some(&1) =>
            {
                if matches!(trailer_kind, ThreadTrailerKind::CompactOwnersLeading) {
                    DesignThreadForm::CompactOwnersLeading
                } else {
                    DesignThreadForm::CompactOwnersTrailing
                }
            }
            ThreadTrailerKind::Standard
                if bytes.get(trailer_offset..trailer_offset.checked_add(2_usize)?)? == [0, 1] =>
            {
                DesignThreadForm::Standard
            }
            ThreadTrailerKind::StandardLegacy if counted_groups.is_some() => {
                DesignThreadForm::StandardLegacy
            }
            ThreadTrailerKind::CompactLegacy
                if counted_group_list(bytes, trailer_offset, LEGACY_ZERO_RUNS, &pair_heads)
                    .is_some_and(|list| list.count == pair_heads.len()) =>
            {
                DesignThreadForm::CompactLegacy
            }
            ThreadTrailerKind::StandardCompact if counted_groups.is_some() => {
                DesignThreadForm::StandardCompact
            }
            ThreadTrailerKind::Compact
                if bytes.get(trailer_offset..trailer_offset.checked_add(4_usize)?)?
                    == [0, 0, 0, 1] =>
            {
                DesignThreadForm::Compact(None)
            }
            ThreadTrailerKind::Compact | ThreadTrailerKind::CompactWithOwners
                if bytes.get(trailer_offset) == Some(&1)
                    && bytes.get(
                        trailer_offset.checked_add(5_usize)?
                            ..trailer_offset.checked_add(11_usize)?,
                    )? == [0; 6] =>
            {
                let reference_offset = trailer_offset.checked_add(1)?;
                let record_index =
                    std::num::NonZeroU32::new(View::u32_le_at(bytes, reference_offset)?)?;
                let reference = cadmpeg_f3d_native::records::identity::Located {
                    value: record_index,
                    offset: u64::try_from(reference_offset).ok()?,
                };
                if extended.is_some() || trailer_kind == ThreadTrailerKind::CompactWithOwners {
                    let right = match bytes
                        .get(trailer_offset.checked_add(extended_compact::RIGHT_HANDED)?)?
                    {
                        0 => false,
                        1 => true,
                        _ => return None,
                    };
                    if extended.is_some() {
                        right_handed = Some(right);
                    } else if !right {
                        return None;
                    }
                    DesignThreadForm::CompactExtended(reference)
                } else {
                    DesignThreadForm::Compact(Some(reference))
                }
            }
            _ => return None,
        };
        if extended.is_some()
            && !matches!(
                form,
                DesignThreadForm::CompactExtended(_) | DesignThreadForm::StandardExtended
            )
        {
            return None;
        }
        Some(DesignThreadConstruction {
            angle: cadmpeg_f3d_native::records::feature::thread::DesignThreadAngle::SIXTY,
            form,
            class: cadmpeg_core::text::NonBlankString::new(expected_form.class())?,
            designation_offset: u64::try_from(designation_at).ok()?,
            designation: cadmpeg_core::text::NonBlankString::new(designation)?,
            nominal_size,
            profile: cadmpeg_core::text::NonBlankString::new(profile)?,
            pitch: cadmpeg_ir::scalar::PositiveReal::new(pitch)?,
            modeled,
            face_group_record_indices: counted_groups.unwrap_or(pair_heads),
            diameters: thread::DesignThreadDiameters::new(
                major_diameter,
                minor_diameter,
                pitch_diameter,
            )?,
            full_length,
            extended: extended.map(|prefix| thread::DesignThreadExtended {
                external: prefix.external,
                right_handed,
                end,
            }),
        })
    })()
}

/// The entries of a counted face-group trailer.
struct CountedGroupList {
    count: usize,
    /// The offset of the first entry.
    entries_at: usize,
}

/// The face-selection groups that the counted trailer of a standard-prefix
/// scope lists. They lead the first pairs of the scope references.
fn standard_counted_groups(
    bytes: &[u8],
    trailer_offset: usize,
    zero_runs: std::ops::RangeInclusive<usize>,
    pair_heads: &[u32],
) -> Option<Vec<u32>> {
    let list = counted_group_list(bytes, trailer_offset, zero_runs, pair_heads)?;
    let groups = pair_heads.get(..list.count)?;
    let entry = |at: usize, typed: bool| {
        if typed {
            operand_group_reference(bytes, at)
        } else {
            local_reference_target(bytes, at, false)
        }
    };
    let lists = |typed: bool| {
        groups.iter().enumerate().all(|(ordinal, group)| {
            ordinal
                .checked_mul(local_reference_len(typed))
                .and_then(|delta| list.entries_at.checked_add(delta))
                .and_then(|at| entry(at, typed))
                == Some(*group)
        })
    };
    (groups.len() == 1 || lists(true) || lists(false)).then(|| groups.to_vec())
}

fn counted_group_list(
    bytes: &[u8],
    trailer_offset: usize,
    zero_runs: std::ops::RangeInclusive<usize>,
    pair_heads: &[u32],
) -> Option<CountedGroupList> {
    let tail = bytes.get(trailer_offset..)?;
    let zero_run = tail.iter().take_while(|byte| **byte == 0).count();
    if !zero_runs.contains(&zero_run) || tail.get(zero_run) != Some(&1) {
        return None;
    }
    let mut count_at = zero_run.checked_add(1)?;
    if View::u32_le_at(tail, count_at) == Some(0)
        && take_at(tail, &mut count_at, GROUP_LIST_ZERO_BLOCK) != Some(&[0; GROUP_LIST_ZERO_BLOCK])
    {
        return None;
    }
    let count = usize::try_from(View::u32_le_at(tail, count_at)?).ok()?;
    let marker_at = count_at.checked_add(4)?;
    let index_at = count_at.checked_add(5)?;
    let padding_at = count_at.checked_add(9)?;
    let padding_end = padding_at.checked_add(REFERENCE_PADDING)?;
    (count != 0
        && tail.get(marker_at) == Some(&1)
        && View::u32_le_at(tail, index_at) == pair_heads.first().copied()
        && zeros_in(tail, padding_at..padding_end))
    .then_some(CountedGroupList {
        count,
        entries_at: trailer_offset.checked_add(marker_at)?,
    })
}

const REFERENCE_PADDING: usize = 4;

const GROUP_LIST_ZERO_BLOCK: usize = 40;

const STANDARD_COMPACT_ZERO_RUNS: std::ops::RangeInclusive<usize> = 2..=3;

const PARAMETER_OWNER_TYPE_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";

const OPERAND_GROUP_TYPE_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

/// The record of the typed local reference to a face-selection group at `at`.
fn operand_group_reference(bytes: &[u8], at: usize) -> Option<u32> {
    let (record_index, guid) = typed_local_reference(bytes, at)?;
    guid.eq_ignore_ascii_case(OPERAND_GROUP_TYPE_GUID)
        .then_some(record_index)
}

fn typed_standard_owners_trailer(
    bytes: &[u8],
    trailer_offset: usize,
) -> Option<(u32, u32, Vec<u32>)> {
    let tail = bytes.get(trailer_offset..)?;
    if tail.get(typed_owners_trailer::ZERO_FLAG) != Some(&typed_owners_trailer::ZERO_FLAG_VALUE)
        || tail.get(typed_owners_trailer::FLAG) != Some(&typed_owners_trailer::FLAG_VALUE)
    {
        return None;
    }
    let owner_reference = |at: usize| {
        let (record_index, guid) = typed_local_reference(tail, at)?;
        guid.eq_ignore_ascii_case(PARAMETER_OWNER_TYPE_GUID)
            .then_some(record_index)
    };
    let length_owner = owner_reference(typed_owners_trailer::LENGTH_REFERENCE)?;
    let offset_owner = owner_reference(typed_owners_trailer::OFFSET_REFERENCE)?;
    let mut count_at = typed_owners_trailer::GROUP_COUNT;
    if View::u32_le_at(tail, count_at) == Some(0)
        && take_at(tail, &mut count_at, GROUP_LIST_ZERO_BLOCK) != Some(&[0; GROUP_LIST_ZERO_BLOCK])
    {
        return None;
    }
    let group_count = usize::try_from(View::u32_le_at(tail, count_at)?).ok()?;
    let groups_at = count_at
        .checked_sub(typed_owners_trailer::GROUP_COUNT)?
        .checked_add(typed_owners_trailer::LEN)?;
    if group_count == 0
        || group_count
            .checked_mul(TYPED_LOCAL_REFERENCE_LEN)?
            .checked_add(groups_at)?
            > tail.len()
    {
        return None;
    }
    let groups = (0..group_count)
        .map(|index| {
            let at = index
                .checked_mul(TYPED_LOCAL_REFERENCE_LEN)
                .and_then(|offset| groups_at.checked_add(offset))?;
            operand_group_reference(tail, at)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((length_owner, offset_owner, groups))
}

const LEGACY_ZERO_RUNS: std::ops::RangeInclusive<usize> = 3..=3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThreadTrailerKind {
    Standard,
    Compact,
    CompactWithOwners,
    StandardLegacy,
    CompactLegacy,
    StandardCompact,
    ExtendedStandard,
    StandardOwnersLeading,
    CompactOwnersLeading,
    CompactOwnersTrailing,
}

#[cfg(test)]
mod tests;
