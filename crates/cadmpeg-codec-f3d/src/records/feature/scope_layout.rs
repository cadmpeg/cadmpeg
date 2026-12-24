// SPDX-License-Identifier: Apache-2.0
//! Parameter-scope tail offset tables and rigid-group scope wire layouts.

use cadmpeg_core::decode::u64_from_index;

use crate::layout::thread_hole_companion_tail as thread_companion_tail;
use crate::layout::typed_reference_parameter_scope_tail as typed_tail;
use crate::records::feature::scope::DesignParameterScope;

pub(crate) fn assemble_extended_tail(tail_length: usize) -> Option<(usize, bool)> {
    let extra = tail_length.checked_sub(88)?;
    match (extra / 11, extra % 11) {
        (associated @ 1.., 0) => Some((associated, false)),
        (associated, 10) => Some((associated, true)),
        _ => None,
    }
}

/// The tail offset of the preceding history-state identity of an unlabeled
/// `Assemble` tail in the short closing form: the 77-byte tail with two
/// associated references and a closing reference, with each form of the
/// reference slot after the first tail reference. The extended form with one
/// associated reference has the null-slot tail length and its own offset.
pub(crate) fn assemble_short_closing_previous_history_offset(tail_length: usize) -> Option<usize> {
    use crate::layout::named_parameter_scope_tail as named_tail;
    let width = named_tail::MIDDLE_REFERENCE - named_tail::FIRST_REFERENCE;
    let null = OptionalTailReference::Null.width();
    assemble_short_closing_slot(tail_length).map(|slot| {
        named_tail::PREVIOUS_HISTORY_STATE_ID - null
            + slot.width()
            + ASSEMBLE_SHORT_CLOSING_ASSOCIATED * width
    })
}

const ASSEMBLE_SHORT_CLOSING_ASSOCIATED: usize = 2;

/// The reference slot form of an unlabeled `Assemble` tail in the short
/// closing form of `tail_length` bytes.
pub(crate) fn assemble_short_closing_slot(tail_length: usize) -> Option<OptionalTailReference> {
    use crate::layout::named_parameter_scope_tail as named_tail;
    let width = named_tail::MIDDLE_REFERENCE - named_tail::FIRST_REFERENCE;
    let short = named_tail::LEN - 1 - OptionalTailReference::Null.width();
    OptionalTailReference::ALL.into_iter().find(|slot| {
        tail_length == short + ASSEMBLE_SHORT_CLOSING_ASSOCIATED * width + slot.width() + width - 1
    })
}

pub(crate) fn parameter_scope_tail_length_is_valid(
    kind: impl AsRef<str>,
    tail_length: usize,
) -> bool {
    let kind = kind.as_ref();
    if (80..=590).contains(&tail_length) && tail_length.is_multiple_of(2) {
        return true;
    }
    match kind {
        "Assemble" => {
            matches!(tail_length, 72 | 76 | 77 | 78 | 87)
                || assemble_extended_tail(tail_length).is_some()
                || assemble_short_closing_previous_history_offset(tail_length).is_some()
        }
        "CopyPasteBodies" => tail_length == 110,
        "Hole" => matches!(tail_length, 72 | 76 | 77 | 78 | 87 | 109 | 119),
        "CoilPrimitive" => matches!(tail_length, 72 | 76 | 77 | 78 | 87 | 88),
        _ => matches!(tail_length, 72 | 76 | 77 | 78 | 87),
    }
}

pub(crate) fn parameter_scope_previous_history_offset(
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

pub(crate) fn named_reciprocal_hole_previous_history_offset(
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

/// The bytes that a typed reference adds to a tail in place of the null
/// reference slot that ends it.
pub(crate) const TYPED_CLOSING_REFERENCE_EXTRA: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - 1;

/// The tail offset of the preceding history-state identity in a typed tail.
/// The closing reference of a `Base Feature` tail names the paste object that
/// owns the scope.
pub(crate) fn typed_scope_previous_history_offset(kind: &str, tail_length: usize) -> Option<usize> {
    if tail_length == typed_tail::LEN
        || kind == "Base Feature" && tail_length == typed_tail::LEN + TYPED_CLOSING_REFERENCE_EXTRA
    {
        Some(typed_tail::PREVIOUS_HISTORY_STATE_ID)
    } else if kind == "Assemble"
        && tail_length == typed_tail::LEN + crate::bytes::TYPED_LOCAL_REFERENCE_LEN
    {
        Some(typed_tail::PREVIOUS_HISTORY_STATE_ID + crate::bytes::TYPED_LOCAL_REFERENCE_LEN)
    } else {
        None
    }
}

pub(crate) fn fixed_tail_previous_history_offset(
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
        (_, 72 | 76) => Some(30),
        (_, 77 | 78) => Some(31),
        (_, 87 | 88) if second_tail_reference => Some(41),
        (_, 87) => Some(31),
        _ => None,
    }
}

/// The offset of the preceding history-state identity in a plain tail with a
/// custom label, where the tail is `unlabeled` bytes long without the code
/// units of the label. The offset also omits them. The tail stores no
/// associated and no closing reference.
pub(crate) fn labeled_tail_previous_history_offset(unlabeled: usize) -> Option<usize> {
    match unlabeled {
        72 | 76 => Some(30),
        77 | 78 => Some(31),
        87 | 88 => Some(41),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OrdinaryRigidGroupTail {
    pub(crate) previous_history: usize,
    second_reference: usize,
    prefix: usize,
    final_reference: usize,
    zero_tail: usize,
    end: usize,
}

/// The only item of `items`, or `None` when it has no item or more than one.
pub(crate) fn sole<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

/// The reference slot that follows the first tail reference: omitted, a null
/// byte, or a plain local reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionalTailReference {
    Absent,
    Null,
    Present,
}

impl OptionalTailReference {
    pub(crate) const ALL: [Self; 3] = [Self::Absent, Self::Null, Self::Present];

    /// The bytes that the slot occupies.
    pub(crate) fn width(self) -> usize {
        use crate::layout::ordinary_rigid_group_null_tail_77 as null;
        use crate::layout::ordinary_rigid_group_tail_88 as long;
        match self {
            Self::Absent => 0,
            Self::Null => null::PREVIOUS_HISTORY_STATE_ID - null::NULL_REFERENCE,
            Self::Present => long::PREVIOUS_HISTORY_STATE_ID - long::ADDITIONAL_REFERENCE,
        }
    }

    /// Whether `bytes` can hold this slot at `at`: an omitted slot holds no
    /// bytes, a null slot one zero byte, and a present slot a plain local
    /// reference.
    pub(crate) fn stored(self, bytes: &[u8], at: usize) -> bool {
        match self {
            Self::Absent => true,
            Self::Null => bytes.get(at) == Some(&0),
            Self::Present => crate::bytes::local_reference_target(bytes, at, false).is_some(),
        }
    }
}

impl OrdinaryRigidGroupTail {
    fn new(optional_reference: OptionalTailReference, wide_field: bool) -> Self {
        use crate::layout::ordinary_rigid_group_tail_76 as short;
        use crate::layout::ordinary_rigid_group_tail_88 as long;
        let reference_width = OptionalTailReference::Present.width();
        let reference_shift = optional_reference.width();
        let second_reference = short::SECOND_REFERENCE + reference_shift;
        let prefix = second_reference + reference_width;
        let narrow_width = short::THIRD_REFERENCE - short::SECOND_REFERENCE - reference_width;
        let wide_width = long::THIRD_REFERENCE - long::SECOND_REFERENCE - reference_width;
        let field_width = if wide_field { wide_width } else { narrow_width };
        let final_reference = prefix + field_width;
        let zero_tail = final_reference + reference_width;
        Self {
            previous_history: short::PREVIOUS_HISTORY_STATE_ID + reference_shift,
            second_reference,
            prefix,
            final_reference,
            zero_tail,
            end: zero_tail
                + if wide_field {
                    long::LEN - long::ZERO_TAIL
                } else {
                    short::LEN - short::ZERO_TAIL
                },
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

    /// The length of each form.
    pub(crate) fn lengths() -> impl Iterator<Item = usize> {
        Self::forms().map(|form| form.end)
    }

    /// The previous-history offset of each form that closes at `length`.
    pub(crate) fn previous_history_offsets(length: usize) -> impl Iterator<Item = usize> {
        Self::forms()
            .filter(move |form| form.end == length)
            .map(|form| form.previous_history)
    }

    pub(crate) fn admits_length(length: usize) -> bool {
        Self::previous_history_offsets(length).next().is_some()
    }

    pub(crate) fn state_and_flags(&self) -> (usize, usize) {
        (
            crate::layout::ordinary_rigid_group_tail_76::STATE_BYTES,
            self.final_reference - 2,
        )
    }

    pub(crate) fn read(tail: &[u8]) -> Option<Self> {
        use crate::layout::ordinary_rigid_group_tail_76 as short;
        let target = |at| crate::bytes::local_reference_target(tail, at, false).is_some();
        if !tail
            .get(short::ZERO_RUN..short::STATE_BYTES)?
            .iter()
            .all(|byte| *byte == 0)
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
                            && tail
                                .get(candidate.zero_tail..candidate.end)
                                .is_some_and(|run| run.iter().all(|byte| *byte == 0))
                    })
            }),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RigidGroupLayout {
    pub(crate) members: usize,
    pub(crate) count_at: usize,
    pub(crate) pathless_reference: usize,
    pub(crate) first_reference: usize,
    pub(crate) stride: usize,
    pub(crate) empty_table: usize,
}

impl RigidGroupLayout {
    pub(crate) fn new(frame_length: u64, tail_length: u64) -> Option<Self> {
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
        let (kind_end, count_at, first_reference, stride, empty_base) =
            if OrdinaryRigidGroupTail::admits_length(usize::try_from(tail_length).ok()?) {
                (
                    ordinary::SCOPE_TAIL,
                    ordinary::LOCATOR_COUNT,
                    ordinary::FIRST_LOCATOR_REFERENCE,
                    ordinary::SECOND_LOCATOR_REFERENCE - ordinary::FIRST_LOCATOR_REFERENCE,
                    ordinary::REFERENCE_COUNT,
                )
            } else if tail_length == u64_from_index(typed::LEN - typed::SCOPE_TAIL) {
                (
                    typed::SCOPE_TAIL,
                    typed::LOCATOR_COUNT,
                    typed::FIRST_LOCATOR_REFERENCE,
                    typed::SECOND_LOCATOR_REFERENCE - typed::FIRST_LOCATOR_REFERENCE,
                    typed::REFERENCE_COUNT,
                )
            } else {
                return None;
            };
        let shift = if alternate {
            expanded::PATHLESS_LOCATOR_REFERENCE - ordinary::PATHLESS_LOCATOR_REFERENCE
        } else {
            0
        };
        let kind_end = kind_end.checked_add(shift)?;
        let base = u64_from_index(kind_end.checked_sub(2_usize.checked_mul(stride)?)?)
            .checked_add(tail_length)?;
        let member_bytes = usize::try_from(frame_length.checked_sub(base)?).ok()?;
        if !member_bytes.is_multiple_of(stride) || member_bytes / stride < 2 {
            return None;
        }
        let empty_table = empty_base
            .checked_add(shift)?
            .checked_add(member_bytes.checked_sub(2_usize.checked_mul(stride)?)?)?;
        Some(Self {
            members: member_bytes / stride,
            count_at: count_at.checked_add(shift)?,
            pathless_reference: ordinary::PATHLESS_LOCATOR_REFERENCE.checked_add(shift)?,
            first_reference: first_reference.checked_add(shift)?,
            stride,
            empty_table,
        })
    }

    pub(crate) fn prologue_matches(self, frame: cadmpeg_core::decode::View<'_>) -> bool {
        use crate::layout::assembly_alternate_rigid_group_prefix as alternate;
        use crate::layout::assembly_rigid_as_built_scope as ordinary;
        let bytes = frame.window();
        let zero = |range: std::ops::Range<usize>| {
            bytes
                .get(range)
                .is_some_and(|run| run.iter().all(|byte| *byte == 0))
        };
        if self.pathless_reference == alternate::PATHLESS_LOCATOR_REFERENCE {
            zero(alternate::ZERO_RUN_8..alternate::LEADING_BLOCK_PRESENCE)
                && bytes.get(alternate::LEADING_BLOCK_PRESENCE)
                    == Some(&alternate::LEADING_BLOCK_PRESENCE_VALUE)
                && bytes.get(alternate::PROPERTY_BLOCK_PRESENCE)
                    == Some(&alternate::PROPERTY_BLOCK_PRESENCE_VALUE)
                && cadmpeg_core::decode::View::u32_le_at(bytes, alternate::PROPERTY_COUNT)
                    == Some(alternate::PROPERTY_COUNT_VALUE)
                && bytes.get(alternate::ZERO_SEPARATOR) == Some(&alternate::ZERO_SEPARATOR_VALUE)
        } else {
            zero(ordinary::ZERO_RUN_8..ordinary::LEADING_BLOCK_PRESENCE)
                && bytes.get(ordinary::LEADING_BLOCK_PRESENCE)
                    == Some(&ordinary::LEADING_BLOCK_PRESENCE_VALUE)
                && bytes.get(ordinary::PROPERTY_BLOCK_PRESENCE)
                    == Some(&ordinary::PROPERTY_BLOCK_PRESENCE_VALUE)
                && bytes.get(ordinary::ZERO_SEPARATOR) == Some(&ordinary::ZERO_SEPARATOR_VALUE)
        }
    }

    pub(crate) fn for_scope(scope: &DesignParameterScope) -> Option<Self> {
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

#[cfg(test)]
mod tests {
    fn assert_ordinary_tail_state_layout(
        name: &str,
        length: usize,
        references: &[usize],
        prefix: usize,
    ) {
        let mut tail = [0].repeat(length);
        tail[16] = 1;
        tail[prefix] = 1;
        tail[prefix + 1] = 1;
        for &offset in references {
            tail[offset] = 1;
            tail[offset + 1] = 7;
        }
        let parsed = super::OrdinaryRigidGroupTail::read(&tail).unwrap();
        assert_eq!(parsed.final_reference, *references.last().unwrap());
        let table: toml::Value =
            toml::from_str(include_str!("../../../../../docs/layouts/f3d.toml")).unwrap();
        let record = table["record"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["name"].as_str() == Some(name))
            .unwrap();
        let fields = record["field"].as_array().unwrap();
        let zero = fields
            .iter()
            .find(|field| field["name"].as_str() == Some("zero_run"))
            .unwrap();
        assert_eq!(zero["offset"].as_integer(), Some(4));
        assert_eq!(zero["type"].as_str(), Some("bytes[12]"));
        let state = fields
            .iter()
            .find(|field| field["name"].as_str() == Some("state_bytes"))
            .unwrap();
        assert_eq!(state["offset"].as_integer(), Some(16));
        assert_eq!(state["type"].as_str(), Some("bytes[3]"));
    }

    #[test]
    fn ordinary_tail_77_absent_wide_state_matches_layout() {
        assert_ordinary_tail_state_layout("ordinary_rigid_group_tail_77", 77, &[19, 50, 64], 61);
    }

    #[test]
    fn ordinary_tail_87_present_narrow_state_matches_layout() {
        assert_ordinary_tail_state_layout(
            "ordinary_rigid_group_tail_87",
            87,
            &[19, 30, 61, 74],
            72,
        );
    }

    #[test]
    fn sole_keeps_only_the_one_item() {
        use super::sole;
        assert_eq!(sole(std::iter::empty::<u8>()), None);
        assert_eq!(sole([1].into_iter()), Some(1));
        assert_eq!(sole([1, 2].into_iter()), None);
    }

    #[test]
    fn rigid_group_tail_requires_unique_exact_closure() {
        use super::OrdinaryRigidGroupTail;
        let candidate = OrdinaryRigidGroupTail::new(super::OptionalTailReference::Absent, false);
        assert!(OrdinaryRigidGroupTail::unique_closed(76, [candidate].into_iter()).is_some());
        assert!(OrdinaryRigidGroupTail::unique_closed(77, [candidate].into_iter()).is_none());
        assert!(
            OrdinaryRigidGroupTail::unique_closed(76, [candidate, candidate].into_iter()).is_none()
        );
        for length in 0..=196 {
            let expected: &[usize] = match length {
                76 => &[30],
                77 => &[30, 31],
                78 => &[31],
                87 | 88 => &[41],
                _ => &[],
            };
            assert_eq!(
                OrdinaryRigidGroupTail::previous_history_offsets(length).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                OrdinaryRigidGroupTail::admits_length(length),
                !expected.is_empty()
            );
        }
    }

    #[test]
    fn the_short_closing_assemble_tail_has_two_associated_references_and_a_closing_reference() {
        // 77 + 2 * 11 + 10 bytes; the preceding history state follows the
        // associated references at 31 + 2 * 11. The extended form of the same
        // length keeps its own offset 41 + 11. A tail that omits the
        // reference slot is one byte shorter and stores the state one byte
        // earlier; a reference in the slot adds ten bytes to both.
        for (length, expected) in [
            (107, None),
            (108, Some(52)),
            (109, Some(53)),
            (110, None),
            (118, None),
            (119, Some(63)),
            (120, None),
        ] {
            assert_eq!(
                super::assemble_short_closing_previous_history_offset(length),
                expected,
                "{length}"
            );
        }
        assert_eq!(
            super::fixed_tail_previous_history_offset("Assemble", 109, false),
            Some(52)
        );
        for (length, valid) in [(107, false), (117, false), (119, true), (123, false)] {
            assert_eq!(
                super::parameter_scope_tail_length_is_valid("Assemble", length),
                valid,
                "{length}"
            );
        }
    }
}
