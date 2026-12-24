// SPDX-License-Identifier: Apache-2.0
//! Exact thread construction scopes and thread payloads.

use crate::bytes::{lp_utf16_bounded, take_reference, Reference};
use crate::layout::marked_thread_hole_companion_flags as marked_flags;
use crate::layout::thread_construction_scalars as scalars;
use crate::layout::thread_direct_scope_prefix as direct_prefix;
use crate::layout::thread_hole_companion_tail as companion_tail;
use crate::layout::thread_owner_marked_scope_prefix as owner_prefix;
use crate::records::feature::scope;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::thread;
use crate::records::feature::thread::DesignThreadConstruction;
use crate::records::identity::Located;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::report::loss::LossNote;
use std::num::NonZeroU32;

/// The 88-byte companion tail of a Thread scope that owns a Hole.
#[derive(Debug, Clone, Copy)]
pub(super) struct HoleCompanionTail {
    /// Tail offset of the preceding history-state identity.
    pub(super) previous_history_state: usize,
    /// Tail offset of the suppression flag.
    pub(super) flag: usize,
    /// The suppression flag.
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

/// The stage at which a Thread scope has no admitted construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ThreadRefusal {
    /// The scope is not a Thread scope.
    NotThread,
    /// The bytes before the thread class are not those of a Thread record.
    Prefix,
    /// The members after the side byte read in no layout.
    Members,
    /// The scope reference table does not list a named group, or the record
    /// names a group twice.
    References,
}

impl std::fmt::Display for ThreadRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotThread => f.write_str("the scope is not a Thread scope"),
            Self::Prefix => f.write_str("the bytes before its thread class do not read"),
            Self::Members => f.write_str(
                "its members from the thread class through the face-selection groups do not read",
            ),
            Self::References => f.write_str(
                "its face-selection groups disagree with the reference table of the scope",
            ),
        }
    }
}

/// Prefix offsets of the side byte and class of the direct and owner-marked
/// prologues, which the unresolved-construction loss reports.
const PREFIX_FORM_BYTES: std::ops::Range<usize> = 29..46;

/// The loss of a Thread scope without an admitted construction.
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
        PREFIX_FORM_BYTES.end - 1,
    )))
}

/// A Thread construction and the count of its 16-byte entries.
pub(super) struct StoredThread {
    pub(super) construction: DesignThreadConstruction,
    /// `None` in a record without that member.
    pub(super) entries: Option<usize>,
}

/// Which of the members that depend on the type version a Thread record stores.
#[derive(Debug, Clone, Copy)]
struct Layout {
    entries: bool,
    designation_copy: bool,
    hole: bool,
}

const LAYOUTS: [Layout; 4] = [
    // Type version 0.
    Layout {
        entries: false,
        designation_copy: false,
        hole: false,
    },
    // Type versions 1 and 2.
    Layout {
        entries: false,
        designation_copy: false,
        hole: true,
    },
    // No known type version (DR-142).
    Layout {
        entries: true,
        designation_copy: false,
        hole: true,
    },
    // Type version 5.
    Layout {
        entries: true,
        designation_copy: true,
        hole: true,
    },
];

pub(super) fn stored_thread(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Result<StoredThread, ThreadRefusal> {
    if scope.kind() != scope::DesignFeatureKind::Thread {
        return Err(ThreadRefusal::NotThread);
    }
    let record = (|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let end = usize::try_from(scope.paired_byte_offset()).ok()?;
        bytes.get(start..end.min(bytes.len()))
    })()
    .ok_or(ThreadRefusal::Prefix)?;
    let (angle, side_at) = thread_prologue(record).ok_or(ThreadRefusal::Prefix)?;
    let external = flag_at(record, side_at).ok_or(ThreadRefusal::Prefix)?;
    let stored = LAYOUTS
        .into_iter()
        .find_map(|layout| {
            thread_members(
                record,
                scope.byte_offset(),
                side_at + 1,
                layout,
                external,
                angle,
            )
        })
        .ok_or(ThreadRefusal::Members)?;
    if !stored.construction.groups_hold(scope) {
        return Err(ThreadRefusal::References);
    }
    Ok(stored)
}

/// The angle between the flanks and the offset of the side byte.
fn thread_prologue(record: &[u8]) -> Option<(thread::DesignThreadAngle, usize)> {
    let (angle_at, side_at) =
        if record.get(direct_prefix::ZERO_RUN_10..direct_prefix::ANGLE)? == [0; 10] {
            (direct_prefix::ANGLE, direct_prefix::SIDE)
        } else if record.get(owner_prefix::ZERO_RUN_9..owner_prefix::OWNER_MARKER)? == [0; 9]
            && View::u32_le_at(record, owner_prefix::OWNER_MARKER) == Some(1)
            && record.get(owner_prefix::SEPARATOR) == Some(&0)
        {
            (owner_prefix::ANGLE, owner_prefix::SIDE)
        } else {
            return None;
        };
    let angle = thread::DesignThreadAngle::new(View::f64_le_at(record, angle_at)?)?;
    Some((angle, side_at))
}

fn flag_at(record: &[u8], at: usize) -> Option<bool> {
    match record.get(at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Bytes of one face entry.
const ENTRY_LEN: usize = 16;

/// Longest thread class, in UTF-16 code units.
const THREAD_CLASS_UNITS: usize = 16;

/// Zero bytes between the hand byte and the group count in the type versions
/// that store the block.
const GROUP_LIST_ZERO_BLOCK: usize = 40;

const HOLE_TYPE_GUID: &str = "1C037A07-4A15-43F6-ABFC-BBF61B9038D4";
const PARAMETER_OWNER_TYPE_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const OPERAND_GROUP_TYPE_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";

/// Read the members of `record` after its side byte in the order that
/// `layout` gives.
fn thread_members(
    record: &[u8],
    record_offset: u64,
    mut at: usize,
    layout: Layout,
    external: bool,
    angle: thread::DesignThreadAngle,
) -> Option<StoredThread> {
    let entries = if layout.entries {
        let count = usize::try_from(View::u32_le_at(record, at)?).ok()?;
        at = at
            .checked_add(4)?
            .checked_add(count.checked_mul(ENTRY_LEN)?)?;
        Some(count)
    } else {
        None
    };
    let class = take_text(record, &mut at, 1..=THREAD_CLASS_UNITS)?;
    if class.chars().any(char::is_control) {
        return None;
    }
    let designation_copy = if layout.designation_copy {
        take_text(record, &mut at, 0..=128)?
    } else {
        String::new()
    };
    let designation_at = at;
    let designation = take_text(record, &mut at, 1..=128)?;
    if !designation_copy.is_empty() && designation_copy != designation {
        return None;
    }
    let nominal_size_text = take_text(record, &mut at, 1..=64)?;
    let profile = take_text(record, &mut at, 1..=256)?;
    let fields = record.get(at..at.checked_add(scalars::LEN)?)?;
    if !matches!(
        fields[scalars::SECOND_MARKER..scalars::MAJOR_DIAMETER],
        [1 | 2, 0, 0, 0]
    ) {
        return None;
    }
    let full_length = flag_at(fields, scalars::FULL_LENGTH)?;
    let stated_modeled = flag_at(fields, scalars::MODELED_FLAG)?;
    let scalar = |at| View::f64_le_at(fields, at);
    let diameters = thread::DesignThreadDiameters::new(
        scalar(scalars::MAJOR_DIAMETER)?,
        scalar(scalars::MINOR_DIAMETER)?,
        scalar(scalars::PITCH_DIAMETER)?,
    )?;
    let pitch = cadmpeg_ir::scalar::PositiveReal::new(scalar(scalars::PITCH)?)?;
    at += scalars::LEN;
    let mut typed = false;
    let mut take = |type_guid| {
        let reference = take_thread_reference(record, record_offset, &mut at, type_guid)?;
        typed |= reference.as_ref().is_some_and(|reference| reference.typed);
        Some(reference.map(|reference| reference.target))
    };
    let hole = if layout.hole {
        take(HOLE_TYPE_GUID)?
    } else {
        None
    };
    let length = take(PARAMETER_OWNER_TYPE_GUID)?;
    let offset = take(PARAMETER_OWNER_TYPE_GUID)?;
    let owners = match (length, offset) {
        (None, None) if full_length => None,
        (Some(length), Some(offset)) => Some(thread::DesignThreadOwners {
            length_record_index: length.value.get(),
            offset_record_index: offset.value.get(),
        }),
        _ => return None,
    };
    let hand = if flag_at(record, at)? {
        Hand::Right
    } else {
        Hand::Left
    };
    at += 1;
    let zero_block = View::u32_le_at(record, at)? == 0;
    if zero_block {
        if record.get(at..at.checked_add(GROUP_LIST_ZERO_BLOCK)?)? != [0; GROUP_LIST_ZERO_BLOCK] {
            return None;
        }
        at += GROUP_LIST_ZERO_BLOCK;
    }
    let group_count = View::u32_le_at(record, at)?;
    at += 4;
    let face_group_record_indices = (0..group_count)
        .map(|_| {
            let group =
                take_thread_reference(record, record_offset, &mut at, OPERAND_GROUP_TYPE_GUID)??;
            typed |= group.typed;
            Some(group.target.value.get())
        })
        .collect::<Option<Vec<_>>>()?;
    if face_group_record_indices.is_empty()
        || entries.is_some_and(|count| count != 0 && count != face_group_record_indices.len())
    {
        return None;
    }
    Some(StoredThread {
        construction: DesignThreadConstruction {
            external,
            class: cadmpeg_core::text::NonBlankString::new(class)?,
            designation_offset: record_offset.checked_add(u64::try_from(designation_at).ok()?)?,
            designation: cadmpeg_core::text::NonBlankString::new(designation)?,
            nominal_size: thread::DesignThreadNominalSize::try_from(nominal_size_text).ok()?,
            profile: cadmpeg_core::text::NonBlankString::new(profile)?,
            diameters,
            pitch,
            modeled: stated_modeled || entries.is_some_and(|count| count != 0),
            angle,
            full_length,
            hole,
            owners,
            layout_assumed: typed
                || !zero_block
                || !(layout.entries && layout.designation_copy && layout.hole),
            hand,
            face_group_record_indices,
        },
        entries,
    })
}

/// Take one LP-UTF16 text, advancing `at` past it.
fn take_text(
    record: &[u8],
    at: &mut usize,
    units: std::ops::RangeInclusive<usize>,
) -> Option<String> {
    let (text, end) = lp_utf16_bounded(record, *at, units)?;
    *at = end;
    Some(text)
}

/// A non-null reference of a Thread record.
struct ThreadReference {
    target: Located<NonZeroU32>,
    /// Whether the reference states the type of its target.
    typed: bool,
}

/// Take one null or same-segment reference, advancing `at` past it. An inline
/// type GUID must be `type_guid`.
fn take_thread_reference(
    record: &[u8],
    record_offset: u64,
    at: &mut usize,
    type_guid: &str,
) -> Option<Option<ThreadReference>> {
    let index_at = u64::try_from(at.checked_add(1)?).ok()?;
    match take_reference(record, at)? {
        Reference::Null => Some(None),
        Reference::Local {
            target,
            inline_type_guid,
        } if inline_type_guid.is_none_or(|guid| guid.eq_ignore_ascii_case(type_guid)) => {
            Some(Some(ThreadReference {
                target: Located {
                    value: NonZeroU32::new(u32::try_from(target).ok()?)?,
                    offset: record_offset.checked_add(index_at)?,
                },
                typed: inline_type_guid.is_some(),
            }))
        }
        _ => None,
    }
}

/// The losses of a Thread whose construction is read.
pub(super) fn thread_losses(
    scope: &DesignParameterScope,
    stored: &StoredThread,
    owners: &[crate::records::parameters::DesignParameterOwner],
) -> impl Iterator<Item = LossNote> {
    let construction = &stored.construction;
    let assumed = if construction.layout_assumed {
        Some(crate::loss::F3dLossCode::ThreadLayoutAssumed.note(format!(
            "Thread scope {} has another layout than type version 5; its members, with its side, full-length and modeled flags, and its hand where no helical face states it, are read with the assumption that they have the order and the meaning of that version (DR-142).",
            scope.id
        )))
    } else {
        (construction.external && construction.full_length && construction.hole.is_some()).then(|| {
            crate::loss::F3dLossCode::ThreadFullLengthAssumed.note(format!(
                "Thread scope {} is external, names a Hole and stores full-length flag 1; it is read as a thread along the full face length, as in a thread without a Hole (DR-142).",
                scope.id
            ))
        })
    };
    let owner = (!construction.owners_hold(scope, owners)).then(|| {
        crate::loss::F3dLossCode::ThreadOwnerUnresolved.note(format!(
            "Thread scope {} names a length or an offset owner that its reference table does not list, or whose record is absent or does not have the ordinal and the value of its member; the length and the start of the thread come from the owner with the ordinal of each, or are not stated.",
            scope.id
        ))
    });
    assumed
        .into_iter()
        .chain(owner)
        .chain(thread_modeled_flag_loss(scope, stored))
        .chain(thread_modeled_entries_loss(scope, stored))
}

fn thread_modeled_entries_loss(
    scope: &DesignParameterScope,
    stored: &StoredThread,
) -> Option<LossNote> {
    (stored.construction.modeled && stored.entries == Some(0)).then(|| {
        crate::loss::F3dLossCode::ThreadModeledEntriesAbsent.note(format!(
            "Thread scope {} stores modeled flag 1 and no face entries; it is read as a modeled thread (DR-205).",
            scope.id
        ))
    })
}

fn thread_modeled_flag_loss(
    scope: &DesignParameterScope,
    stored: &StoredThread,
) -> Option<LossNote> {
    (stored.construction.layout_assumed
        && !stored.construction.modeled
        && scope.history_state_id().is_none())
    .then(|| {
        crate::loss::F3dLossCode::ThreadModeledFlagAssumed.note(format!(
            "Thread scope {} has no face entries in an assumed layout, commits no history state, and stores modeled flag 0; it is read as a cosmetic thread, and a modeled thread can store the same value in such a scope (DR-142).",
            scope.id
        ))
    })
}
