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
    /// Neither the record nor the scope reference table gives the face-selection
    /// groups.
    References,
}

impl std::fmt::Display for ThreadRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotThread => f.write_str("the scope is not a Thread scope"),
            Self::Prefix => f.write_str("the bytes before its thread class do not read"),
            Self::Members => f.write_str(
                "its members from the thread class through the right-handed flag do not read",
            ),
            Self::References => f.write_str(
                "neither the record nor the reference table of the scope gives its face-selection groups",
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

/// A Thread construction and what its record states of it.
pub(super) struct StoredThread {
    pub(super) construction: DesignThreadConstruction,
    /// The count of the 16-byte entries; `None` in a record without that member.
    pub(super) entries: Option<usize>,
    /// Whether an owner reference that the full-length flag requires is null, or
    /// one of the two is.
    owner_missing: bool,
    /// Whether the scope reference table gives the face-selection groups in
    /// place of the record.
    groups_from_table: bool,
}

/// The type of a Thread scope record.
const THREAD_TYPE_GUID: &str = "584D9526-EF22-4F6F-9FE1-5FCF1F3CE575";

/// The type version whose member order the specification states.
const STATED_TYPE_VERSION: u32 = 5;

/// The type version that `row` registers for a Thread scope record.
pub(super) fn thread_type_version(
    row: Option<&crate::records::entity_header::SegmentType>,
) -> Option<u32> {
    row.filter(|row| {
        row.type_guid
            .as_str()
            .eq_ignore_ascii_case(THREAD_TYPE_GUID)
    })
    .map(|row| row.version)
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

/// The place in [`LAYOUTS`] of the layout that `type_version` is known to have.
fn known_layout(type_version: Option<u32>) -> Option<usize> {
    match type_version? {
        0 => Some(0),
        1 | 2 => Some(1),
        STATED_TYPE_VERSION => Some(3),
        _ => None,
    }
}

pub(super) fn stored_thread(
    bytes: &[u8],
    scope: &DesignParameterScope,
    type_version: Option<u32>,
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
    let read = LAYOUTS.map(|layout| {
        let mut stored = thread_members(
            record,
            scope.byte_offset(),
            side_at + 1,
            layout,
            external,
            angle,
        )?;
        stored.construction.layout_assumed |= type_version != Some(STATED_TYPE_VERSION);
        stored.groups_from_table |= !stored.construction.groups_hold(scope);
        Some(stored)
    });
    let place = |holds: &dyn Fn(&StoredThread) -> bool| {
        read.iter()
            .position(|stored| stored.as_ref().is_some_and(holds))
    };
    let place = place(&|stored| !stored.groups_from_table && !stored.owner_missing)
        .or_else(|| place(&|stored| !stored.groups_from_table))
        .or_else(|| match known_layout(type_version) {
            Some(place) => read[place].is_some().then_some(place),
            None => read.iter().rposition(Option::is_some),
        })
        .ok_or(ThreadRefusal::Members)?;
    let mut stored = read
        .into_iter()
        .nth(place)
        .flatten()
        .ok_or(ThreadRefusal::Members)?;
    if stored.groups_from_table {
        stored.construction.face_group_record_indices =
            table_groups(&stored, scope).ok_or(ThreadRefusal::References)?;
    }
    Ok(stored)
}

/// The first record of each pair of references that `scope` lists beside the
/// owners and the Hole of `stored`.
fn table_groups(stored: &StoredThread, scope: &DesignParameterScope) -> Option<Vec<u32>> {
    let construction = &stored.construction;
    let named = |record: &u32| {
        construction.owners.is_some_and(|owners| {
            [owners.length_record_index, owners.offset_record_index].contains(record)
        }) || construction
            .hole
            .is_some_and(|hole| hole.value.get() == *record)
    };
    let pairs = scope
        .reference_members()
        .values()
        .copied()
        .filter(|record| !named(record))
        .collect::<Vec<_>>();
    let groups = pairs.iter().step_by(2).copied().collect::<Vec<_>>();
    let entries = stored.entries.filter(|count| *count != 0);
    (!groups.is_empty()
        && pairs.len().is_multiple_of(2)
        && entries.is_none_or(|count| count == groups.len()))
    .then_some(groups)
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
/// `layout` gives. A record whose face-selection groups do not read leaves them
/// to the scope reference table.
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
    let [end, 0, 0, 0] = fields[scalars::SECOND_MARKER..scalars::MAJOR_DIAMETER] else {
        return None;
    };
    let end = thread::DesignThreadEnd::of_marker(end)?;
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
    let (owners, owner_missing) = match (length, offset) {
        (Some(length), Some(offset)) => (
            Some(thread::DesignThreadOwners {
                length_record_index: length.value.get(),
                offset_record_index: offset.value.get(),
            }),
            false,
        ),
        (None, None) => (None, !full_length),
        _ => (None, true),
    };
    let hand = if flag_at(record, at)? {
        Hand::Right
    } else {
        Hand::Left
    };
    at += 1;
    let zero_block =
        record.get(at..at.checked_add(GROUP_LIST_ZERO_BLOCK)?) == Some(&[0; GROUP_LIST_ZERO_BLOCK]);
    if zero_block {
        at += GROUP_LIST_ZERO_BLOCK;
    }
    let groups = (|| {
        let count = View::u32_le_at(record, at)?;
        at += 4;
        (0..count)
            .map(|_| {
                let group = take_thread_reference(
                    record,
                    record_offset,
                    &mut at,
                    OPERAND_GROUP_TYPE_GUID,
                )??;
                typed |= group.typed;
                Some(group.target.value.get())
            })
            .collect::<Option<Vec<_>>>()
    })()
    .filter(|groups| {
        !groups.is_empty() && entries.is_none_or(|count| count == 0 || count == groups.len())
    });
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
            end,
            hole,
            owners,
            layout_assumed: typed
                || !zero_block
                || owners.is_none()
                || !(layout.entries && layout.designation_copy && layout.hole),
            hand,
            face_group_record_indices: groups.clone().unwrap_or_default(),
        },
        entries,
        owner_missing,
        groups_from_table: groups.is_none(),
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
            "Thread scope {} does not have the stated layout of type version 5; its members, with its side, full-length and modeled flags, and its hand where no helical face states it, are read with the assumption that they have the order and the meaning of that version (DR-142).",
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
    let hand = (construction.modeled
        && construction.hole.is_some()
        && !construction.layout_assumed)
        .then(|| {
            crate::loss::F3dLossCode::ThreadHandAssumed.note(format!(
                "Thread scope {} is a modeled thread that names a Hole; its helical faces are read with the hand of its right-handed flag, as in a thread without a Hole (DR-142).",
                scope.id
            ))
        });
    let groups = stored.groups_from_table.then(|| {
        crate::loss::F3dLossCode::ThreadFaceGroupsAssumed.note(format!(
            "Thread scope {} stores face-selection groups that do not read or that disagree with its reference table; the groups are read as the first record of each pair of references that the table lists beside the owners and the Hole (DR-142).",
            scope.id
        ))
    });
    let owner = (stored.owner_missing || !construction.owners_hold(scope, owners)).then(|| {
        crate::loss::F3dLossCode::ThreadOwnerUnresolved.note(format!(
            "Thread scope {} stores a null owner that its full-length flag or its other owner requires, or names an owner that its reference table does not list, or whose record is absent or does not have the ordinal and the value of its member; the length and the start of the thread come from the owner with the ordinal of each, or are not stated.",
            scope.id
        ))
    });
    assumed
        .into_iter()
        .chain(hand)
        .chain(groups)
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
