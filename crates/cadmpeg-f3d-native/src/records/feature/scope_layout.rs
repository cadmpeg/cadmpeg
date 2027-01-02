// SPDX-License-Identifier: Apache-2.0
//! Parameter-scope tail offset tables and rigid-group scope wire layouts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bytes::{empty_prologue_end, zeros_in};
use cadmpeg_core::decode::u64_from_index;

use crate::layout::named_parameter_scope_tail as named_tail;
use crate::layout::thread_hole_companion_tail as thread_companion_tail;
use crate::layout::typed_reference_parameter_scope_tail as typed_tail;
use crate::records::feature::scope::DesignParameterScope;

pub(super) const NAMED_TAIL_REFERENCE_WIDTH: usize =
    named_tail::MIDDLE_REFERENCE - named_tail::FIRST_REFERENCE;
const ASSEMBLE_SHORT_CLOSING_ASSOCIATED: usize = 2;
const ASSEMBLE_SHORT_CLOSING_EXTRA: usize =
    ASSEMBLE_SHORT_CLOSING_ASSOCIATED * NAMED_TAIL_REFERENCE_WIDTH;

pub fn assemble_extended_tail(tail_length: usize) -> Option<(usize, bool)> {
    let extra = tail_length.checked_sub(88)?;
    match (extra / 11, extra % 11) {
        (associated @ 1.., 0) => Some((associated, false)),
        (associated, 10) => Some((associated, true)),
        _ => None,
    }
}

pub fn assemble_short_closing_previous_history_offset(tail_length: usize) -> Option<usize> {
    const NULL_WIDTH: usize = {
        use crate::layout::ordinary_rigid_group_null_tail_77 as null;
        null::PREVIOUS_HISTORY_STATE_ID - null::NULL_REFERENCE
    };
    const BASE: usize =
        named_tail::PREVIOUS_HISTORY_STATE_ID - NULL_WIDTH + ASSEMBLE_SHORT_CLOSING_EXTRA;
    assemble_short_closing_slot(tail_length).and_then(|slot| BASE.checked_add(slot.width()))
}

pub fn assemble_short_closing_slot(tail_length: usize) -> Option<OptionalTailReference> {
    const NULL_WIDTH: usize = {
        use crate::layout::ordinary_rigid_group_null_tail_77 as null;
        null::PREVIOUS_HISTORY_STATE_ID - null::NULL_REFERENCE
    };
    const SHORT: usize = named_tail::LEN - 1 - NULL_WIDTH;
    const BASE: usize = SHORT + ASSEMBLE_SHORT_CLOSING_EXTRA + NAMED_TAIL_REFERENCE_WIDTH - 1;
    OptionalTailReference::ALL
        .into_iter()
        .find(|slot| BASE.checked_add(slot.width()) == Some(tail_length))
}

/// The length of the tail of a `Base Feature` scope that a paste object owns:
/// the 76-byte tail with a reference to the object in its null closing slot.
pub const PASTE_OWNED_TAIL_LENGTH: usize =
    crate::layout::ordinary_rigid_group_tail_76::LEN + NAMED_TAIL_REFERENCE_WIDTH - 1;

/// Whether an unlabeled scope of every kind can store a tail of this length.
pub fn common_scope_tail_length(tail_length: usize) -> bool {
    matches!(tail_length, 72 | 76 | 77 | 78 | 82 | 87 | 88 | 104 | 110)
}

pub fn parameter_scope_tail_length_is_valid(kind: impl AsRef<str>, tail_length: usize) -> bool {
    common_scope_tail_length(tail_length)
        || match kind.as_ref() {
            "Assemble" => {
                const SLOT_EXTRA: usize = NAMED_TAIL_REFERENCE_WIDTH - 1;
                let references = tail_length.checked_sub(named_tail::LEN);
                (0_usize..=2).any(|slots| {
                    references
                        .and_then(|bytes| bytes.checked_sub(slots.checked_mul(SLOT_EXTRA)?))
                        .is_some_and(|bytes| bytes.is_multiple_of(NAMED_TAIL_REFERENCE_WIDTH))
                }) || assemble_short_closing_slot(tail_length).is_some()
            }
            "Base Feature" => tail_length == PASTE_OWNED_TAIL_LENGTH,
            "Canvas" => tail_length == crate::layout::canvas_scope_tail_98::LEN,
            "Hole" => matches!(tail_length, 98 | 108 | 109 | 119 | 120),
            _ => false,
        }
}

pub fn parameter_scope_previous_history_offset(
    kind: impl AsRef<str>,
    tail_length: usize,
    second_tail_reference: bool,
) -> Option<usize> {
    if kind.as_ref() == "Thread"
        && tail_length == thread_companion_tail::LEN
        && !second_tail_reference
    {
        return Some(thread_companion_tail::PREVIOUS_HISTORY_STATE);
    }
    match (kind.as_ref(), tail_length) {
        ("Hole", 110) => Some(53),
        ("Hole", 120) => Some(63),
        (kind, _) => fixed_tail_previous_history_offset(kind, tail_length, second_tail_reference),
    }
}

pub fn named_reciprocal_hole_previous_history_offset(
    tail_length: usize,
    label_units: usize,
) -> Option<usize> {
    let label_bytes = label_units.checked_mul(2)?;
    let relative = match tail_length.checked_sub(label_bytes)? {
        110 => 53,
        120 => 63,
        _ => return None,
    };
    label_bytes.checked_add(relative)
}

pub const TYPED_CLOSING_REFERENCE_EXTRA: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - 1;

pub fn typed_scope_previous_history_offset(kind: &str, tail_length: usize) -> Option<usize> {
    const BASE_FEATURE_LEN: usize = typed_tail::LEN + TYPED_CLOSING_REFERENCE_EXTRA;
    const ASSEMBLE_LEN: usize = typed_tail::LEN + crate::bytes::TYPED_LOCAL_REFERENCE_LEN;
    const ASSEMBLE_OFFSET: usize =
        typed_tail::PREVIOUS_HISTORY_STATE_ID + crate::bytes::TYPED_LOCAL_REFERENCE_LEN;
    if tail_length == typed_tail::LEN || kind == "Base Feature" && tail_length == BASE_FEATURE_LEN {
        Some(typed_tail::PREVIOUS_HISTORY_STATE_ID)
    } else if kind == "Assemble" && tail_length == ASSEMBLE_LEN {
        Some(ASSEMBLE_OFFSET)
    } else {
        None
    }
}

pub fn fixed_tail_previous_history_offset(
    kind: &str,
    tail_length: usize,
    second_tail_reference: bool,
) -> Option<usize> {
    if kind == "Assemble" {
        if let Some((associated, _)) = assemble_extended_tail(tail_length) {
            return associated.checked_mul(11)?.checked_add(41);
        }
    }
    match (kind, tail_length) {
        ("As-built", crate::layout::ordinary_rigid_group_tail_88::LEN) => {
            Some(crate::layout::ordinary_rigid_group_tail_88::PREVIOUS_HISTORY_STATE_ID)
        }
        ("Hole", 98) => Some(42),
        ("Hole", 108) => Some(52),
        ("CopyPasteBodies", 110) | ("Hole", 109) => Some(53),
        ("Hole", 119) => Some(63),
        ("CoilPrimitive", 88) => None,
        ("Base Feature", PASTE_OWNED_TAIL_LENGTH) | (_, 72 | 76) => Some(30),
        (_, 77 | 78) => Some(31),
        (_, 87 | 88) if second_tail_reference => Some(41),
        (_, 87) => Some(31),
        _ => None,
    }
}

pub fn labeled_tail_previous_history_offset(unlabeled: usize) -> Option<usize> {
    match unlabeled {
        72 | 76 => Some(30),
        77 | 78 => Some(31),
        87 | 88 => Some(41),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OrdinaryRigidGroupTail {
    pub previous_history: usize,
    second_reference: usize,
    prefix: usize,
    final_reference: usize,
    flags: usize,
    zero_tail: usize,
    end: usize,
}

pub fn sole<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionalTailReference {
    Absent,
    Null,
    Present,
}

impl OptionalTailReference {
    pub const ALL: [Self; 3] = [Self::Absent, Self::Null, Self::Present];

    pub const fn width(self) -> usize {
        use crate::layout::ordinary_rigid_group_null_tail_77 as null;
        use crate::layout::ordinary_rigid_group_tail_88 as long;
        const NULL_WIDTH: usize = null::PREVIOUS_HISTORY_STATE_ID - null::NULL_REFERENCE;
        const PRESENT_WIDTH: usize = long::PREVIOUS_HISTORY_STATE_ID - long::ADDITIONAL_REFERENCE;
        match self {
            Self::Absent => 0,
            Self::Null => NULL_WIDTH,
            Self::Present => PRESENT_WIDTH,
        }
    }

    pub fn stored(self, bytes: &[u8], at: usize) -> bool {
        match self {
            Self::Absent => true,
            Self::Null => bytes.get(at) == Some(&0),
            Self::Present => crate::bytes::local_reference_target(bytes, at, false).is_some(),
        }
    }
}

impl OrdinaryRigidGroupTail {
    const fn new(optional_reference: OptionalTailReference, wide_field: bool) -> Self {
        use crate::layout::ordinary_rigid_group_tail_76 as short;
        use crate::layout::ordinary_rigid_group_tail_88 as long;
        const REFERENCE_WIDTH: usize = OptionalTailReference::Present.width();
        const NARROW_WIDTH: usize =
            short::THIRD_REFERENCE - short::SECOND_REFERENCE - REFERENCE_WIDTH;
        const WIDE_WIDTH: usize = long::THIRD_REFERENCE - long::SECOND_REFERENCE - REFERENCE_WIDTH;
        const SHORT_END_DELTA: usize = short::LEN - short::ZERO_TAIL;
        const LONG_END_DELTA: usize = long::LEN - long::ZERO_TAIL;
        macro_rules! ordinary_tail {
            ($opt:ident, $width:ident, $end_delta:ident) => {{
                const SHIFT: usize = OptionalTailReference::$opt.width();
                const PREVIOUS: usize = short::PREVIOUS_HISTORY_STATE_ID + SHIFT;
                const SECOND: usize = short::SECOND_REFERENCE + SHIFT;
                const PREFIX: usize = SECOND + REFERENCE_WIDTH;
                const FINAL: usize = PREFIX + $width;
                const FLAGS: usize = FINAL - 2;
                const ZERO: usize = FINAL + REFERENCE_WIDTH;
                const END: usize = ZERO + $end_delta;
                OrdinaryRigidGroupTail {
                    previous_history: PREVIOUS,
                    second_reference: SECOND,
                    prefix: PREFIX,
                    final_reference: FINAL,
                    flags: FLAGS,
                    zero_tail: ZERO,
                    end: END,
                }
            }};
        }
        const ABSENT_NARROW: OrdinaryRigidGroupTail =
            ordinary_tail!(Absent, NARROW_WIDTH, SHORT_END_DELTA);
        const ABSENT_WIDE: OrdinaryRigidGroupTail =
            ordinary_tail!(Absent, WIDE_WIDTH, LONG_END_DELTA);
        const NULL_NARROW: OrdinaryRigidGroupTail =
            ordinary_tail!(Null, NARROW_WIDTH, SHORT_END_DELTA);
        const NULL_WIDE: OrdinaryRigidGroupTail = ordinary_tail!(Null, WIDE_WIDTH, LONG_END_DELTA);
        const PRESENT_NARROW: OrdinaryRigidGroupTail =
            ordinary_tail!(Present, NARROW_WIDTH, SHORT_END_DELTA);
        const PRESENT_WIDE: OrdinaryRigidGroupTail =
            ordinary_tail!(Present, WIDE_WIDTH, LONG_END_DELTA);
        match (optional_reference, wide_field) {
            (OptionalTailReference::Absent, false) => ABSENT_NARROW,
            (OptionalTailReference::Absent, true) => ABSENT_WIDE,
            (OptionalTailReference::Null, false) => NULL_NARROW,
            (OptionalTailReference::Null, true) => NULL_WIDE,
            (OptionalTailReference::Present, false) => PRESENT_NARROW,
            (OptionalTailReference::Present, true) => PRESENT_WIDE,
        }
    }

    fn unique_closed(length: usize, candidates: impl Iterator<Item = Self>) -> Option<Self> {
        sole(candidates.filter(|candidate| candidate.end == length))
    }

    fn forms() -> impl Iterator<Item = Self> {
        OptionalTailReference::ALL.into_iter().flat_map(|optional| {
            [false, true]
                .into_iter()
                .map(move |wide| Self::new(optional, wide))
        })
    }

    pub fn lengths() -> impl Iterator<Item = usize> {
        Self::forms().map(|form| form.end)
    }

    pub fn previous_history_offsets(length: usize) -> impl Iterator<Item = usize> {
        Self::forms()
            .filter(move |form| form.end == length)
            .map(|form| form.previous_history)
    }

    pub fn admits_length(length: usize) -> bool {
        Self::previous_history_offsets(length).next().is_some()
    }

    pub fn state_and_flags(&self) -> (usize, usize) {
        (
            crate::layout::ordinary_rigid_group_tail_76::STATE_BYTES,
            self.flags,
        )
    }

    pub fn read(tail: &[u8]) -> Option<Self> {
        use crate::layout::ordinary_rigid_group_tail_76 as short;
        let target = |at| crate::bytes::local_reference_target(tail, at, false).is_some();
        if !zeros_in(tail, short::ZERO_RUN..short::STATE_BYTES)
            || !tail
                .get(short::STATE_BYTES..short::FIRST_REFERENCE)?
                .iter()
                .all(|byte| *byte <= 1)
            || !target(short::FIRST_REFERENCE)
        {
            return None;
        }
        Self::unique_closed(
            tail.len(),
            OptionalTailReference::ALL.into_iter().flat_map(|optional| {
                let stored = optional.stored(tail, short::PREVIOUS_HISTORY_STATE_ID);
                let widths: &[bool] = match tail.get(Self::new(optional, false).prefix) {
                    Some(0) if stored => &[false],
                    Some(1) if stored => &[false, true],
                    _ => &[],
                };
                widths
                    .iter()
                    .map(move |wide| Self::new(optional, *wide))
                    .filter(|candidate| {
                        target(candidate.second_reference)
                            && target(candidate.final_reference)
                            && zeros_in(tail, candidate.zero_tail..candidate.end)
                    })
            }),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RigidGroupLayout {
    pub members: usize,
    pub count_at: usize,
    pub pathless_reference: usize,
    pub first_reference: usize,
    pub stride: usize,
    pub empty_table: usize,
}

impl RigidGroupLayout {
    pub fn new(frame_length: u64, tail_length: u64) -> Option<Self> {
        let mut candidates = [false, true]
            .into_iter()
            .filter_map(|alternate| Self::with_prologue(frame_length, tail_length, alternate));
        let layout = candidates.next()?;
        candidates.next().is_none().then_some(layout)
    }

    fn with_prologue(frame_length: u64, tail_length: u64, alternate: bool) -> Option<Self> {
        use crate::layout::assembly_alternate_rigid_group_prefix as expanded;
        use crate::layout::assembly_rigid_as_built_scope as ordinary;
        use crate::layout::assembly_typed_rigid_group_scope as typed;
        const ORDINARY_STRIDE: usize =
            ordinary::SECOND_LOCATOR_REFERENCE - ordinary::FIRST_LOCATOR_REFERENCE;
        const TYPED_TAIL_LEN: u64 = u64_from_index(typed::LEN - typed::SCOPE_TAIL);
        const TYPED_STRIDE: usize =
            typed::SECOND_LOCATOR_REFERENCE - typed::FIRST_LOCATOR_REFERENCE;
        const ALTERNATE_SHIFT: usize =
            expanded::PATHLESS_LOCATOR_REFERENCE - ordinary::PATHLESS_LOCATOR_REFERENCE;
        let (kind_end, count_at, first_reference, stride, empty_base) =
            if OrdinaryRigidGroupTail::admits_length(usize::try_from(tail_length).ok()?) {
                (
                    ordinary::SCOPE_TAIL,
                    ordinary::LOCATOR_COUNT,
                    ordinary::FIRST_LOCATOR_REFERENCE,
                    ORDINARY_STRIDE,
                    ordinary::REFERENCE_COUNT,
                )
            } else if tail_length == TYPED_TAIL_LEN {
                (
                    typed::SCOPE_TAIL,
                    typed::LOCATOR_COUNT,
                    typed::FIRST_LOCATOR_REFERENCE,
                    TYPED_STRIDE,
                    typed::REFERENCE_COUNT,
                )
            } else {
                return None;
            };
        let shift = if alternate { ALTERNATE_SHIFT } else { 0 };
        let kind_end = kind_end.checked_add(shift)?;
        let base = u64_from_index(kind_end.checked_sub(2_usize.checked_mul(stride)?)?)
            .checked_add(tail_length)?;
        let member_bytes = usize::try_from(frame_length.checked_sub(base)?).ok()?;
        let members = member_bytes.checked_div(stride)?;
        if !member_bytes.is_multiple_of(stride) || members < 2 {
            return None;
        }
        let empty_table = empty_base
            .checked_add(shift)?
            .checked_add(member_bytes.checked_sub(2_usize.checked_mul(stride)?)?)?;
        Some(Self {
            members,
            count_at: count_at.checked_add(shift)?,
            pathless_reference: ordinary::PATHLESS_LOCATOR_REFERENCE.checked_add(shift)?,
            first_reference: first_reference.checked_add(shift)?,
            stride,
            empty_table,
        })
    }

    /// Whether an empty prologue and one zero byte precede the pathless reference.
    pub fn prologue_matches(self, frame: cadmpeg_core::decode::View<'_>) -> bool {
        let bytes = frame.window();
        empty_prologue_end(bytes, 0).is_some_and(|end| {
            end.checked_add(1) == Some(self.pathless_reference) && bytes.get(end) == Some(&0)
        })
    }

    pub fn for_scope(scope: &DesignParameterScope) -> Option<Self> {
        if scope.kind() != crate::records::feature::scope::DesignFeatureKind::AsBuilt
            || !scope.reference_members().is_empty()
        {
            return None;
        }
        Self::new(
            scope.frame_length(),
            scope
                .paired_byte_offset()
                .checked_sub(scope.feature_ordinal_offset())?,
        )
    }
}
