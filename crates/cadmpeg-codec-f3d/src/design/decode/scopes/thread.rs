// SPDX-License-Identifier: Apache-2.0
//! Exact thread construction scopes and thread payloads.

use crate::design::decode::parameters::PARAMETER_OWNER_TYPE_GUID;
use crate::layout::marked_thread_hole_companion_flags as marked_flags;
use crate::layout::thread_construction_scalars as scalars;
use crate::layout::thread_direct_scope_prefix as direct_prefix;
use crate::layout::thread_hole_companion_tail as companion_tail;
use crate::layout::thread_owner_marked_scope_prefix as owner_prefix;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference, Reference};
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::thread;
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;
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
                "its members from the thread class through the pitch diameter do not read",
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
    /// The records that the length-owner and offset-owner references name.
    named_owners: [Option<u32>; 2],
    /// Whether an owner reference that the full-length flag requires is null, or
    /// one of the two is, or one of the two does not read.
    owner_missing: bool,
    /// The turning sense of the right-handed flag, where it reads.
    hand: Option<Hand>,
    /// Whether each member before the zero block reads.
    complete: bool,
    /// Whether the scope reference table gives the face-selection groups in
    /// place of the record.
    groups_from_table: bool,
}

/// The type of a Thread scope record.
const THREAD_TYPE_GUID: &str = "584D9526-EF22-4F6F-9FE1-5FCF1F3CE575";

/// The type version of a Thread record, by the members that it stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ThreadVersion {
    /// Type version `0`.
    WithoutHole,
    /// Type versions `1` and `2`.
    WithHole,
    /// Type version `5`, whose member order the specification states.
    Stated,
    /// Any other type version, or none (DR-142).
    Other,
}

impl ThreadVersion {
    pub(super) const fn new(type_version: Option<u32>) -> Self {
        match type_version {
            Some(0) => Self::WithoutHole,
            Some(1 | 2) => Self::WithHole,
            Some(5) => Self::Stated,
            _ => Self::Other,
        }
    }

    /// The layout of the version, when it is known.
    const fn layout(self) -> Option<Layout> {
        match self {
            Self::WithoutHole => Some(Layout::WITHOUT_HOLE),
            Self::WithHole => Some(Layout::WITH_HOLE),
            Self::Stated => Some(Layout::STATED),
            Self::Other => None,
        }
    }
}

/// The type version that `row` registers for a Thread scope record.
pub(super) fn thread_type_version(
    row: Option<&cadmpeg_f3d_native::records::entity_header::SegmentType>,
) -> Option<u32> {
    row.filter(|row| {
        row.type_guid
            .as_str()
            .eq_ignore_ascii_case(THREAD_TYPE_GUID)
    })
    .map(|row| row.version)
}

/// Which of the members that depend on the type version a Thread record stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    entries: bool,
    designation_copy: bool,
    hole: bool,
}

impl Layout {
    const WITHOUT_HOLE: Self = Self {
        entries: false,
        designation_copy: false,
        hole: false,
    };
    const WITH_HOLE: Self = Self {
        hole: true,
        ..Self::WITHOUT_HOLE
    };
    /// The layout of no known type version (DR-142).
    const WITHOUT_COPY: Self = Self {
        entries: true,
        ..Self::WITH_HOLE
    };
    const STATED: Self = Self {
        designation_copy: true,
        ..Self::WITHOUT_COPY
    };
    const ALL: [Self; 4] = [
        Self::WITHOUT_HOLE,
        Self::WITH_HOLE,
        Self::WITHOUT_COPY,
        Self::STATED,
    ];
}

pub(super) fn stored_thread(
    bytes: &[u8],
    scope: &DesignParameterScope,
    version: ThreadVersion,
    owners: &[DesignParameterOwner],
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
    let read = Layout::ALL.map(|layout| {
        let mut stored = thread_members(
            record,
            scope.byte_offset(),
            side_at + 1,
            layout,
            external,
            angle,
        )?;
        if version != ThreadVersion::Stated {
            stored.construction.layout = thread::DesignThreadLayout::Assumed;
        }
        stored.groups_from_table |= !stored.construction.groups_hold(scope)
            || (stored.complete
                && table_groups(&stored, scope, owners)
                    .is_some_and(|table| !stored.construction.names_the_groups(&table)));
        Some((layout, stored))
    });
    let first = |holds: &dyn Fn(Layout, &StoredThread) -> bool| {
        read.iter().position(|read| {
            read.as_ref()
                .is_some_and(|(layout, stored)| holds(*layout, stored))
        })
    };
    let last = |complete: bool| {
        read.iter().rposition(|read| {
            read.as_ref()
                .is_some_and(|(_, stored)| stored.complete || !complete)
        })
    };
    let place = first(&|_, stored| !stored.groups_from_table && !stored.owner_missing)
        .or_else(|| first(&|_, stored| !stored.groups_from_table))
        .or_else(|| first(&|layout, _| Some(layout) == version.layout()))
        .or_else(|| last(true))
        .or_else(|| last(false))
        .ok_or(ThreadRefusal::Members)?;
    let (_, mut stored) = read
        .into_iter()
        .nth(place)
        .flatten()
        .ok_or(ThreadRefusal::Members)?;
    if stored.groups_from_table {
        stored.construction.face_group_record_indices =
            table_groups(&stored, scope, owners).ok_or(ThreadRefusal::References)?;
    }
    Ok(stored)
}

/// The first record of each pair of references that `scope` lists beside its
/// parameter owners and the records that `stored` names as an owner or the Hole.
fn table_groups(
    stored: &StoredThread,
    scope: &DesignParameterScope,
    owners: &[DesignParameterOwner],
) -> Option<Vec<u32>> {
    let mut named = scope
        .owners_among(owners)
        .map(DesignParameterOwner::record_index)
        .collect::<Vec<_>>();
    named.extend(stored.named_owners.into_iter().flatten());
    named.extend(stored.construction.hole.map(|hole| hole.value.get()));
    let pairs = scope
        .reference_members()
        .values()
        .copied()
        .filter(|record| !named.contains(record))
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
    let tail = thread_tail(record, record_offset, at, layout.hole);
    let groups = tail.groups.filter(|groups| {
        !groups.is_empty() && entries.is_none_or(|count| count == 0 || count == groups.len())
    });
    let [length, offset] = tail.owners;
    let owners = length
        .zip(offset)
        .map(|(length, offset)| thread::DesignThreadOwners {
            length_record_index: length,
            offset_record_index: offset,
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
            hole: tail.hole,
            owners,
            layout: if tail.irregular
                || owners.is_none()
                || !tail.complete
                || layout != Layout::STATED
            {
                thread::DesignThreadLayout::Assumed
            } else {
                thread::DesignThreadLayout::Stated
            },
            hand: tail.hand.unwrap_or(Hand::Right),
            face_group_record_indices: groups.clone().unwrap_or_default(),
        },
        entries,
        named_owners: tail.owners,
        owner_missing: owners.is_none()
            && (tail.owner_unread || length.or(offset).is_some() || !full_length),
        hand: tail.hand,
        complete: tail.complete,
        groups_from_table: groups.is_none(),
    })
}

/// The members of a Thread record after its construction scalars. A member that
/// does not read is absent, as is each member after one whose length is unknown.
#[derive(Default)]
struct ThreadTail {
    hole: Option<Located<NonZeroU32>>,
    /// The length owner and the offset owner.
    owners: [Option<u32>; 2],
    owner_unread: bool,
    hand: Option<Hand>,
    groups: Option<Vec<u32>>,
    /// Whether a reference states the type of its target, or the zero block
    /// before the groups is absent.
    irregular: bool,
    /// Whether each member before the zero block reads.
    complete: bool,
}

fn thread_tail(record: &[u8], record_offset: u64, mut at: usize, hole: bool) -> ThreadTail {
    let mut tail = ThreadTail::default();
    let mut unread = false;
    if hole {
        match take_thread_reference(record, record_offset, &mut at, HOLE_TYPE_GUID) {
            Some(ThreadReference::Null) => {}
            Some(ThreadReference::Record { target, typed }) => {
                tail.hole = Some(target);
                tail.irregular |= typed;
            }
            Some(ThreadReference::Other) => unread = true,
            None => {
                tail.owner_unread = true;
                return tail;
            }
        }
    }
    for owner in &mut tail.owners {
        match take_thread_reference(record, record_offset, &mut at, PARAMETER_OWNER_TYPE_GUID) {
            Some(ThreadReference::Null) => {}
            Some(ThreadReference::Record { target, typed }) => {
                *owner = Some(target.value.get());
                tail.irregular |= typed;
            }
            Some(ThreadReference::Other) => tail.owner_unread = true,
            None => {
                tail.owner_unread = true;
                return tail;
            }
        }
    }
    let Some(right) = flag_at(record, at) else {
        return tail;
    };
    tail.hand = Some(if right { Hand::Right } else { Hand::Left });
    tail.complete = !unread && !tail.owner_unread;
    at += 1;
    let zero_block = at
        .checked_add(GROUP_LIST_ZERO_BLOCK)
        .and_then(|end| record.get(at..end))
        .is_some_and(|block| block == [0; GROUP_LIST_ZERO_BLOCK]);
    if zero_block {
        at += GROUP_LIST_ZERO_BLOCK;
    } else {
        tail.irregular = true;
    }
    tail.groups = (|| {
        let count = View::u32_le_at(record, at)?;
        at += 4;
        (0..count)
            .map(|_| {
                let ThreadReference::Record { target, typed } =
                    take_thread_reference(record, record_offset, &mut at, OPERAND_GROUP_TYPE_GUID)?
                else {
                    return None;
                };
                tail.irregular |= typed;
                Some(target.value.get())
            })
            .collect()
    })();
    tail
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

/// A reference of a Thread record.
enum ThreadReference {
    Null,
    /// A record of the same segment.
    Record {
        target: Located<NonZeroU32>,
        /// Whether the reference states the type of its target.
        typed: bool,
    },
    /// A record of another segment or of another type than the member names, or
    /// no record index.
    Other,
}

/// Take one reference to a record of the type `type_guid`, advancing `at` past
/// it.
fn take_thread_reference(
    record: &[u8],
    record_offset: u64,
    at: &mut usize,
    type_guid: &str,
) -> Option<ThreadReference> {
    let index_at = u64::try_from(at.checked_add(1)?).ok()?;
    let (target, inline_type_guid) = match take_reference(record, at)? {
        Reference::Null => return Some(ThreadReference::Null),
        Reference::Local {
            target,
            inline_type_guid,
        } => (target, inline_type_guid),
        _ => return Some(ThreadReference::Other),
    };
    let record = u32::try_from(target)
        .ok()
        .and_then(NonZeroU32::new)
        .filter(|_| inline_type_guid.is_none_or(|guid| guid.eq_ignore_ascii_case(type_guid)));
    Some(match record {
        Some(value) => ThreadReference::Record {
            target: Located {
                value,
                offset: record_offset.checked_add(index_at)?,
            },
            typed: inline_type_guid.is_some(),
        },
        None => ThreadReference::Other,
    })
}

/// The losses of a Thread whose construction is read.
pub(super) fn thread_losses(
    scope: &DesignParameterScope,
    stored: &StoredThread,
    owners: &[DesignParameterOwner],
) -> impl Iterator<Item = LossNote> {
    let construction = &stored.construction;
    let assumed = if construction.layout_assumed() {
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
    let hand = if stored.hand.is_none() {
        Some(crate::loss::F3dLossCode::ThreadHandAssumed.note(format!(
            "Thread scope {} has no right-handed flag that reads; where no helical face states its hand, it is read as right-handed (DR-142).",
            scope.id
        )))
    } else {
        (construction.modeled && construction.hole.is_some() && !construction.layout_assumed()).then(
            || {
                crate::loss::F3dLossCode::ThreadHandAssumed.note(format!(
                    "Thread scope {} is a modeled thread that names a Hole; its helical faces are read with the hand of its right-handed flag, as in a thread without a Hole (DR-142).",
                    scope.id
                ))
            },
        )
    };
    let groups = stored.groups_from_table.then(|| {
        crate::loss::F3dLossCode::ThreadFaceGroupsAssumed.note(format!(
            "Thread scope {} stores face-selection groups that do not read or that disagree with its reference table; the groups are read as the first record of each pair of references that the table lists beside the owners and the Hole (DR-142).",
            scope.id
        ))
    });
    let owner = (stored.owner_missing || !construction.owners_hold(scope, owners)).then(|| {
        crate::loss::F3dLossCode::ThreadOwnerUnresolved.note(format!(
            "Thread scope {} stores a null owner that its full-length flag or its other owner requires, or an owner reference that does not read, or names an owner that its reference table does not list, or whose record is absent or does not have the ordinal and the value of its member; the length and the start of the thread come from the owner with the ordinal of each, or are not stated.",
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
    (stored.construction.layout_assumed()
        && !stored.construction.modeled
        && scope.history_state_id().is_none())
    .then(|| {
        crate::loss::F3dLossCode::ThreadModeledFlagAssumed.note(format!(
            "Thread scope {} has no face entries in an assumed layout, commits no history state, and stores modeled flag 0; it is read as a cosmetic thread, and a modeled thread can store the same value in such a scope (DR-142).",
            scope.id
        ))
    })
}
