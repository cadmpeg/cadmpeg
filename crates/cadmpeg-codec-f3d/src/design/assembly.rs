// SPDX-License-Identifier: Apache-2.0

mod motion_link;
pub(crate) mod operand_keys;
pub(crate) mod rigid_group_poses;

use cadmpeg_core::decode::u64_from_index;

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::components::ComponentInserts;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::{
    assembly::{
        DesignAssemblyAlignment, DesignAssemblyAxialOperandTarget, DesignAssemblyLimitKind,
        DesignAssemblyOperandPath, DesignAssemblyOperandQualifier,
    },
    assembly_features::DesignComponentOccurrence,
    scope::DesignParameterScope,
    scope_joint::{Connector, JointForm, Operand, OperandContainer, ScopeJoint, ScopeLimits},
};

/// One exact generation of the legacy 421-byte `As-built` alignment grammar.
///
/// The scope class pair is the admission key. All other fields are part of
/// that key's grammar and must not be inferred from a neighboring generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyAsBuilt421Generation {
    Class364,
    Class420,
    Class417,
    Class457,
}

/// Operand-frame form for a non-axial `Assemble` scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssemblyOperandFrameVariant {
    Standard,
    Compact,
    Axial,
    LegacyClass388,
    /// Operand references 18 bytes before their transforms, each transform
    /// followed by an LP-UTF16 GUID (the 945-byte `Assemble` scope).
    Wide,
    /// The wide operand form five bytes earlier (the 806-, 850- and 861-byte
    /// `Assemble` scopes).
    CompactWide,
}

impl AssemblyOperandFrameVariant {
    /// Whether the scope lists its owners first and uses the wide
    /// operand-path locator.
    pub(crate) fn is_wide_family(self) -> bool {
        matches!(self, Self::Wide | Self::CompactWide)
    }
}

/// Whether a scope belongs to the variable-reference `Assemble` generation.
///
/// This generation keeps the standard operand and locator prefix while its
/// owner and reference trailers grow with additional placement and limit
/// groups. The class pair, rather than the total frame length, admits it.
pub(crate) fn variable_reference_assembly_generation(
    class_tag: &str,
    paired_class_tag: &str,
) -> bool {
    matches!(
        (class_tag, paired_class_tag),
        ("283", "264") | ("347", "260")
    )
}

/// The operand, owner-lane, and locator layout of one assembly scope.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AssemblyScopeGeneration {
    operand_frame: Option<AssemblyOperandFrameVariant>,
    alignment: AssemblyAlignmentLanes,
    locator_offsets: Option<[usize; 2]>,
}

#[derive(Debug, Clone, Copy)]
enum AssemblyAlignmentLanes {
    Fixed(Option<(usize, usize, usize)>),
    Variable(Option<(usize, usize, usize)>),
}

impl AssemblyScopeGeneration {
    /// Classify the scope's three coupled layout projections.
    pub(crate) fn new(frame_length: u64, class_tag: &str, paired_class_tag: &str) -> Self {
        use AssemblyOperandFrameVariant::{
            Axial, Compact, CompactWide, LegacyClass388, Standard, Wide,
        };
        let (operand_frame, lanes, locator_offsets) = match frame_length {
            378 => (None, Some((4, 0, 4)), Some([
                crate::layout::assembly_as_built_scope_378::FIRST_LOCATOR_REFERENCE,
                crate::layout::assembly_as_built_scope_378::SECOND_LOCATOR_REFERENCE,
            ])),
            399 => (None, Some((4, 0, 4)), Some([51, 62])),
            422 => (None, Some((6, 0, 4)), Some([
                crate::layout::assembly_as_built_scope_422::FIRST_LOCATOR_REFERENCE,
                crate::layout::assembly_as_built_scope_422::SECOND_LOCATOR_REFERENCE,
            ])),
            444 => (None, Some((7, 0, 4)), Some([
                crate::layout::assembly_as_built_scope_444::FIRST_LOCATOR_REFERENCE,
                crate::layout::assembly_as_built_scope_444::SECOND_LOCATOR_REFERENCE,
            ])),
            604 => (None, Some((8, 4, 8)), None),
            627 | 637 | 692 => (Some(Standard), Some((4, 0, 4)), Some([366, 377])),
            633 => (Some(Compact), Some((4, 0, 4)), Some([362, 373])),
            671 => ((class_tag == "406" && paired_class_tag == "261").then_some(Standard), Some((6, 4, 6)), Some([
                crate::layout::assembly_class_406_261_scope_671::FIRST_LOCATOR_REFERENCE,
                crate::layout::assembly_class_406_261_scope_671::SECOND_LOCATOR_REFERENCE,
            ])),
            705 => (Some(Axial), Some((6, 4, 6)), None),
            732 => (Some(Compact), Some((8, 4, 8)), Some([362, 373])),
            744 => ((class_tag == "430" && paired_class_tag == "262").then_some(Compact), Some((8, 4, 8)), Some([362, 373])),
            748 => ((class_tag == "430" && paired_class_tag == "262").then_some(Standard), Some((8, 4, 8)), Some([366, 377])),
            772 => (Some(Axial), Some((10, 8, 10)), None),
            806 | 861 => (Some(CompactWide), Some((4, 0, 4)), Some([534, 545])),
            850 => (Some(CompactWide), Some((6, 0, 4)), Some([556, 567])),
            945 => (Some(Wide), Some((4, 0, 4)), Some([541, 552])),
            length if length == u64_from_index(crate::layout::assembly_class_388_266_scope_968::LEN) => (
                (class_tag == "388" && paired_class_tag == "266").then_some(LegacyClass388), Some((28, 4, 8)), Some([
                    crate::layout::assembly_class_388_266_scope_968::OPERAND_PATH_LOCATOR_REFERENCES,
                    crate::layout::assembly_class_388_266_scope_968::OPERAND_PATH_LOCATOR_REFERENCES + 11,
                ])),
            length if length == u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN) => (
                (class_tag == "383" && paired_class_tag == "258").then_some(Standard), Some((20, 8, 12)), None),
            _ => (None, None, None),
        };
        if variable_reference_assembly_generation(class_tag, paired_class_tag) {
            Self {
                operand_frame: Some(Standard),
                alignment: AssemblyAlignmentLanes::Variable(lanes),
                locator_offsets: Some([366, 377]),
            }
        } else {
            Self {
                operand_frame,
                alignment: AssemblyAlignmentLanes::Fixed(lanes),
                locator_offsets,
            }
        }
    }

    pub(crate) fn for_scope(scope: &DesignParameterScope) -> Self {
        if let Some(layout) = RigidGroupLayout::for_scope(scope) {
            Self {
                operand_frame: None,
                alignment: AssemblyAlignmentLanes::Fixed(Some((0, 0, 0))),
                locator_offsets: Some([
                    layout.first_reference,
                    layout.first_reference + layout.stride,
                ]),
            }
        } else if let Some(count) = ownerless_as_built_owner_count(scope) {
            use crate::layout::assembly_ownerless_as_built_scope as layout;
            Self {
                operand_frame: None,
                alignment: AssemblyAlignmentLanes::Fixed(Some((count, 0, 0))),
                locator_offsets: Some([
                    layout::FIRST_LOCATOR_REFERENCE + 11 * count,
                    layout::SECOND_LOCATOR_REFERENCE + 11 * count,
                ]),
            }
        } else if let Some((count, shift)) = wide_placement_as_built_layout(scope) {
            use crate::layout::assembly_as_built_scope_378 as layout;
            Self {
                operand_frame: None,
                alignment: AssemblyAlignmentLanes::Fixed(Some((4 + count, 0, 4))),
                locator_offsets: Some([
                    layout::FIRST_LOCATOR_REFERENCE + 11 * count + shift,
                    layout::SECOND_LOCATOR_REFERENCE + 11 * count + shift,
                ]),
            }
        } else if let Some(shift) = compact_placement_as_built_prefix_shift(scope) {
            use crate::layout::assembly_as_built_scope_378 as layout;
            Self {
                operand_frame: None,
                alignment: AssemblyAlignmentLanes::Fixed(Some((4, 0, 4))),
                locator_offsets: Some([
                    layout::FIRST_LOCATOR_REFERENCE + shift,
                    layout::SECOND_LOCATOR_REFERENCE + shift,
                ]),
            }
        } else {
            Self::new(
                scope.frame_length(),
                scope.class_tag.as_str(),
                scope.paired_class_tag.as_str(),
            )
        }
    }

    /// Operand-frame grammar admitted by the scope classes.
    pub(crate) fn operand_frame_variant(self) -> Option<AssemblyOperandFrameVariant> {
        self.operand_frame
    }

    /// Half-open alignment range for the supplied owner count.
    pub(crate) fn alignment_lane_bounds(self, owner_count: usize) -> Option<(usize, usize)> {
        let fallback = match self.alignment {
            AssemblyAlignmentLanes::Variable(_)
                if owner_count >= 12 && matches!((owner_count - 12) % 4, 0 | 2) =>
            {
                return Some((8, 12))
            }
            AssemblyAlignmentLanes::Fixed(fallback)
            | AssemblyAlignmentLanes::Variable(fallback) => fallback,
        };
        let (count, start, end) = fallback?;
        (owner_count == count).then_some((start, end))
    }

    /// Marker offsets of the two ordered operand-path locators.
    pub(crate) fn operand_path_locator_offsets(self) -> Option<[usize; 2]> {
        self.locator_offsets
    }
}

/// Inserted-design occurrences that store the identity while a joint places
/// them. A joint names an occurrence directly, or names an inserted design
/// through an external operand container, which the neutral model cannot tie
/// to one occurrence: each distinct external document then accounts for at
/// most one identity occurrence. Their pose is the one their joints define,
/// which is not solved.
pub(crate) fn joint_placed_identity_occurrences<'a>(
    occurrences: &[cadmpeg_ir::products::Occurrence],
    containers: impl IntoIterator<Item = &'a OperandContainer>,
) -> usize {
    let mut named = std::collections::HashSet::new();
    let mut documents = Vec::new();
    for container in containers {
        match container {
            OperandContainer::Occurrence { occurrence, .. } => {
                named.insert(occurrence);
            }
            OperandContainer::External {
                document: Some(document),
            } => {
                if !documents.contains(&document) {
                    documents.push(document);
                }
            }
            OperandContainer::External { document: None } | OperandContainer::Root => {}
        }
    }
    let (direct, unnamed) = occurrences
        .iter()
        .filter(|occurrence| {
            crate::xref::is_document_definition(&occurrence.prototype)
                && occurrence.transform.unwrap_or_default().rows()
                    == cadmpeg_ir::transform::Transform::identity().rows()
        })
        .fold((0_usize, 0_usize), |(direct, unnamed), occurrence| {
            if named.contains(&occurrence.id) {
                (direct + 1, unnamed)
            } else {
                (direct, unnamed + 1)
            }
        });
    direct + unnamed.min(documents.len())
}

/// The loss note for joint-placed identity occurrences, when there are any.
pub(crate) fn joint_placed_occurrence_loss(
    joint_placed: usize,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (joint_placed != 0).then(|| {
        F3dLossCode::JointPlacedOccurrenceUnsolved.note(format!(
            "{joint_placed} inserted-design occurrence(s) store the identity and are placed by their joints; the joint-solved pose is not computed, so they are placed at the identity."
        ))
    })
}

/// The count that a joint-placed occurrence note carries.
fn joint_placed_count(note: &cadmpeg_ir::report::loss::LossNote) -> Option<usize> {
    if note.code != F3dLossCode::JointPlacedOccurrenceUnsolved.kind() {
        return None;
    }
    note.message.split(' ').next()?.parse().ok()
}

/// Remove `placed` occurrences from the joint-placed note: they left the
/// identity because their component-path carriers state a pose, so no joint
/// has to place them. A note whose count reaches zero is dropped.
pub(crate) fn release_joint_placed(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    placed: usize,
) {
    if placed == 0 {
        return;
    }
    let Some((at, count)) = losses
        .iter()
        .enumerate()
        .find_map(|(at, note)| Some((at, joint_placed_count(note)?)))
    else {
        return;
    };
    match count
        .checked_sub(placed)
        .and_then(joint_placed_occurrence_loss)
    {
        Some(note) => losses[at] = note,
        None => {
            losses.remove(at);
        }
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

#[derive(Debug, Clone, Copy)]
enum OptionalTailReference {
    Absent,
    Null,
    Present,
}

impl OptionalTailReference {
    const ALL: [Self; 3] = [Self::Absent, Self::Null, Self::Present];
}

impl OrdinaryRigidGroupTail {
    fn new(optional_reference: OptionalTailReference, wide_field: bool) -> Self {
        use crate::layout::ordinary_rigid_group_null_tail_77 as null;
        use crate::layout::ordinary_rigid_group_tail_76 as short;
        use crate::layout::ordinary_rigid_group_tail_88 as long;
        let reference_width = long::PREVIOUS_HISTORY_STATE_ID - long::ADDITIONAL_REFERENCE;
        let reference_shift = match optional_reference {
            OptionalTailReference::Absent => 0,
            OptionalTailReference::Null => null::PREVIOUS_HISTORY_STATE_ID - null::NULL_REFERENCE,
            OptionalTailReference::Present => reference_width,
        };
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
        let mut closed = candidates.filter(|candidate| candidate.end == length);
        let candidate = closed.next()?;
        closed.next().is_none().then_some(candidate)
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
                let stored = match optional {
                    OptionalTailReference::Absent => true,
                    OptionalTailReference::Null => {
                        tail.get(short::PREVIOUS_HISTORY_STATE_ID) == Some(&0)
                    }
                    OptionalTailReference::Present => target(short::PREVIOUS_HISTORY_STATE_ID),
                };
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

#[derive(Debug, Clone, Copy)]
pub(crate) struct RigidGroupLocatorLayout {
    pub(crate) length: usize,
    pub(crate) typed: bool,
    pub(crate) wide: bool,
    pub(crate) construction_reference: usize,
    pub(crate) null_construction: bool,
    pub(crate) identity_flag: usize,
    pub(crate) transform: Option<usize>,
    pub(crate) scope_backlink: usize,
    pub(crate) wrapper_reference: usize,
    pub(crate) discriminator: usize,
    pub(crate) zero_tail: usize,
}

impl RigidGroupLocatorLayout {
    pub(crate) fn admit(registered: Option<(&str, u32)>, length: usize) -> Option<Self> {
        Self::admit_form(registered, length, false)
    }

    pub(crate) fn admit_compact_as_built(
        registered: Option<(&str, u32)>,
        length: usize,
    ) -> Option<Self> {
        Self::admit(registered, length).filter(|layout| !layout.typed && !layout.wide)
    }

    pub(crate) fn admit_assemble(registered: Option<(&str, u32)>, length: usize) -> Option<Self> {
        Self::admit_form(registered, length, true)
    }

    fn admit_form(registered: Option<(&str, u32)>, length: usize, assemble: bool) -> Option<Self> {
        use crate::layout::assembly_compact_rigid_group_identity_locator as compact_identity;
        use crate::layout::assembly_compact_rigid_group_locator as compact;
        use crate::layout::assembly_null_typed_rigid_group_identity_locator as null_identity;
        use crate::layout::assembly_null_typed_rigid_group_matrix_locator as null_matrix;
        use crate::layout::assembly_operand_path_locator as ordinary;
        use crate::layout::assembly_ordinary_rigid_group_identity_locator as ordinary_identity;
        use crate::layout::assembly_typed_rigid_group_identity_locator as typed_identity;
        use crate::layout::assembly_typed_rigid_group_matrix_locator as typed_matrix;
        use crate::layout::assembly_wide_null_matrix_locator as wide_null;
        use crate::layout::assembly_wide_operand_path_identity_locator as wide_identity;
        use crate::layout::assembly_wide_operand_path_locator as wide;
        use crate::layout::assembly_wide_operand_path_matrix_locator as wide_matrix;
        let (guid, version) = registered?;
        if !guid.eq_ignore_ascii_case(OPERAND_PATH_LOCATOR_TYPE_GUID) {
            return None;
        }
        let (
            typed,
            construction_reference,
            identity_flag,
            transform,
            scope_backlink,
            wrapper_reference,
            discriminator,
            zero_tail,
        ) = match (version, length) {
            (3, compact::LEN) => (
                false,
                None,
                compact::IDENTITY_FLAG,
                Some(compact::TRANSFORM),
                compact::SCOPE_BACKLINK,
                compact::WRAPPER_REFERENCE,
                compact::DISCRIMINATOR,
                compact::ZERO_TAIL,
            ),
            (3, compact_identity::LEN) => (
                false,
                None,
                compact_identity::IDENTITY_FLAG,
                None,
                compact_identity::SCOPE_BACKLINK,
                compact_identity::WRAPPER_REFERENCE,
                compact_identity::DISCRIMINATOR,
                compact_identity::ZERO_TAIL,
            ),
            (3, ordinary::LEN) => (
                false,
                Some(ordinary_identity::CONSTRUCTION_REFERENCE),
                ordinary_identity::IDENTITY_FLAG,
                Some(ordinary::TRANSFORM),
                ordinary::SCOPE_BACKLINK,
                ordinary::WRAPPER_REFERENCE,
                ordinary::CONSTANT_TWO,
                ordinary::ZERO_TAIL_2,
            ),
            (3, ordinary_identity::LEN) => (
                false,
                Some(ordinary_identity::CONSTRUCTION_REFERENCE),
                ordinary_identity::IDENTITY_FLAG,
                None,
                ordinary_identity::SCOPE_BACKLINK,
                ordinary_identity::WRAPPER_REFERENCE,
                ordinary_identity::DISCRIMINATOR,
                ordinary_identity::ZERO_TAIL,
            ),
            (2, typed_matrix::LEN) => (
                true,
                Some(typed_identity::CONSTRUCTION_REFERENCE),
                typed_identity::IDENTITY_FLAG,
                Some(typed_matrix::TRANSFORM),
                typed_matrix::SCOPE_BACKLINK,
                typed_matrix::WRAPPER_REFERENCE,
                typed_matrix::DISCRIMINATOR,
                typed_matrix::ZERO_TAIL,
            ),
            (2, typed_identity::LEN) => (
                true,
                Some(typed_identity::CONSTRUCTION_REFERENCE),
                typed_identity::IDENTITY_FLAG,
                None,
                typed_identity::SCOPE_BACKLINK,
                typed_identity::WRAPPER_REFERENCE,
                typed_identity::DISCRIMINATOR,
                typed_identity::ZERO_TAIL,
            ),
            (2, null_matrix::LEN) => (
                true,
                None,
                null_identity::IDENTITY_FLAG,
                Some(null_matrix::TRANSFORM),
                null_matrix::SCOPE_BACKLINK,
                null_matrix::WRAPPER_REFERENCE,
                null_matrix::DISCRIMINATOR,
                null_matrix::ZERO_TAIL,
            ),
            (2, null_identity::LEN) => (
                true,
                None,
                null_identity::IDENTITY_FLAG,
                None,
                null_identity::SCOPE_BACKLINK,
                null_identity::WRAPPER_REFERENCE,
                null_identity::DISCRIMINATOR,
                null_identity::ZERO_TAIL,
            ),
            (4 | 5, wide_null::LEN) if assemble => (
                false,
                None,
                wide_null::IDENTITY_FLAG,
                Some(wide_null::TRANSFORM),
                wide_null::SCOPE_BACKLINK,
                wide_null::WRAPPER_REFERENCE,
                wide_null::DISCRIMINATOR,
                wide_null::ZERO_TAIL,
            ),
            (5, wide_identity::LEN) => (
                false,
                Some(wide::NONZERO_RECORD_REFERENCE),
                wide::IDENTITY_FLAG,
                None,
                wide_identity::SCOPE_BACKLINK,
                wide_identity::WRAPPER_REFERENCE,
                wide_identity::DISCRIMINATOR,
                wide_identity::ZERO_TAIL,
            ),
            (5, wide_matrix::LEN) => (
                false,
                Some(wide::NONZERO_RECORD_REFERENCE),
                wide::IDENTITY_FLAG,
                Some(wide_matrix::TRANSFORM),
                wide_matrix::SCOPE_BACKLINK,
                wide_matrix::WRAPPER_REFERENCE,
                wide_matrix::DISCRIMINATOR,
                wide_matrix::ZERO_TAIL,
            ),
            _ => return None,
        };
        Some(Self {
            length,
            typed,
            wide: version == 5,
            null_construction: construction_reference.is_none(),
            construction_reference: construction_reference.unwrap_or(if version == 5 {
                wide::NONZERO_RECORD_REFERENCE
            } else {
                ordinary::NONZERO_RECORD_REFERENCE
            }),
            identity_flag,
            transform,
            scope_backlink,
            wrapper_reference,
            discriminator,
            zero_tail,
        })
    }

    pub(crate) fn reference_stride(self) -> usize {
        if self.typed {
            crate::bytes::TYPED_LOCAL_REFERENCE_LEN
        } else {
            11
        }
    }

    pub(crate) fn offsets(self) -> (usize, usize, usize, usize, usize) {
        (
            self.length,
            self.scope_backlink,
            self.wrapper_reference,
            self.discriminator,
            self.zero_tail,
        )
    }
}

pub(crate) fn rigid_as_built_scope(scope: &DesignParameterScope) -> bool {
    RigidGroupLayout::for_scope(scope).is_some()
}

/// The placement-ordered `As-built` form, whose first four owners are
/// `OffsetX`, `OffsetY`, `OffsetZ`, and `AngleZ` in local order.
pub(crate) fn placement_ordered_as_built_scope(scope: &DesignParameterScope) -> bool {
    !rigid_as_built_scope(scope)
        && !ownerless_as_built_scope(scope)
        && scope.kind() == crate::records::feature::scope::DesignFeatureKind::AsBuilt
        && (compact_placement_as_built_scope(scope)
            || wide_placement_as_built_layout(scope).is_some())
}

pub(crate) fn compact_placement_as_built_scope(scope: &DesignParameterScope) -> bool {
    compact_placement_as_built_prefix_shift(scope).is_some()
}

pub(crate) fn compact_placement_as_built_prefix_shift(
    scope: &DesignParameterScope,
) -> Option<usize> {
    use crate::layout::assembly_as_built_scope_378 as layout;
    use crate::layout::assembly_as_built_scope_381_403_prefix as shifted;
    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::AsBuilt {
        return None;
    }
    let count_offset = match (
        scope.canonical_name_frame_length()?,
        scope.reference_members().len(),
    ) {
        (355, 7) | (377, 9) => layout::REFERENCE_COUNT,
        (381, 9) | (403, 11) => shifted::REFERENCE_COUNT,
        _ => return None,
    };
    (scope
        .reference_count_offset()
        .checked_sub(scope.byte_offset())
        == Some(u64_from_index(count_offset)))
    .then_some(count_offset - layout::REFERENCE_COUNT)
}

const OPERAND_PATH_LOCATOR_TYPE_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

pub(crate) const AS_BUILT_SCOPE_TYPE_GUID: &str = "AA8B3D40-B67D-4AF1-B3CF-E1E00279B5F0";

fn as_built_wrapper_skips_index(locator: u32, path: u32, wrapper: u32) -> bool {
    locator.checked_add(1) == Some(path) && path.checked_add(2) == Some(wrapper)
}

pub(crate) fn typed_as_built_path_wrapper_gap(
    locator: u32,
    path: u32,
    wrapper: u32,
    types: &std::collections::HashMap<u64, (&str, u32)>,
) -> bool {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;
    const PATH_WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";

    as_built_wrapper_skips_index(locator, path, wrapper)
        && [
            (locator, OPERAND_PATH_LOCATOR_TYPE_GUID, 3),
            (path, TYPED_OCCURRENCE_PATH_TYPE_GUID, 4),
            (wrapper, PATH_WRAPPER_TYPE_GUID, 1),
        ]
        .into_iter()
        .all(|(index, guid, version)| {
            types.get(&u64::from(index)).is_some_and(|(registered, v)| {
                *v == version && guid.eq_ignore_ascii_case(registered)
            })
        })
}

pub(crate) fn as_built_additional_owner_count(scope: &DesignParameterScope) -> Option<usize> {
    if compact_placement_as_built_scope(scope) {
        return Some(0);
    }
    wide_placement_as_built_layout(scope).map(|(count, _)| count)
}

pub(crate) fn placement_ordered_references_hold(
    scope: &DesignParameterScope,
    alignment: &DesignAssemblyAlignment,
    owners: &[(u32, u32)],
) -> bool {
    use crate::layout::assembly_as_built_scope_owner_run as layout;
    let Some(count) = as_built_additional_owner_count(scope) else {
        return false;
    };
    let Some(run) = &alignment.additional_owner_run else {
        return false;
    };
    let table = scope.reference_members();
    let compact_shift = compact_placement_as_built_prefix_shift(scope);
    let shift = compact_shift
        .or_else(|| wide_placement_as_built_layout(scope).map(|(_, shift)| shift))
        .unwrap_or_default();
    usize::try_from(run.count.value) == Ok(count)
        && run.count.offset
            == scope.byte_offset() + u64_from_index(layout::ADDITIONAL_OWNER_COUNT + shift)
        && run.references.len() == count
        && owners.len() == 4 + count
        && owners
            .iter()
            .enumerate()
            .all(|(ordinal, (local, _))| usize::try_from(*local) == Ok(ordinal))
        && alignment.owners.len() == 4
        && alignment
            .owners
            .iter()
            .zip(owners)
            .all(|(reference, (_, index))| reference.value == *index)
        && (compact_shift.is_some()
            || (table.len() == 9 + count
                && (count != 0
                    || table.values_in(5..9).is_some_and(|values| {
                        values.eq(alignment.owners.iter().map(|owner| &owner.value))
                    }))))
        && run
            .references
            .iter()
            .zip(owners.iter().skip(4))
            .enumerate()
            .all(|(ordinal, (reference, (_, index)))| {
                reference.value == *index
                    && reference.offset
                        == scope.byte_offset()
                            + u64_from_index(
                                layout::ADDITIONAL_OWNER_REFERENCES + shift + 11 * ordinal,
                            )
                    && table.values().any(|value| value == index)
            })
        && (0..table.len())
            .filter(|&start| {
                table.values_in(start..start + 4).is_some_and(|values| {
                    values.eq(alignment.owners.iter().map(|owner| &owner.value))
                })
            })
            .count()
            == 1
}

pub(crate) fn wide_placement_as_built_layout(
    scope: &DesignParameterScope,
) -> Option<(usize, usize)> {
    use crate::layout::assembly_as_built_scope_378 as layout;
    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::AsBuilt {
        return None;
    }
    let (count, shift) = match scope.canonical_name_frame_length()? {
        378 => (0, 0),
        382 => (0, 4),
        422 => (2, 0),
        426 => (2, 4),
        444 => (3, 0),
        448 => (3, 4),
        _ => return None,
    };
    (scope.reference_members().len() == 9 + count
        && scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())
            == Some(u64_from_index(layout::REFERENCE_COUNT + 11 * count + shift)))
    .then_some((count, shift))
}

pub(crate) fn ownerless_as_built_owner_count(scope: &DesignParameterScope) -> Option<usize> {
    use crate::layout::assembly_ownerless_as_built_scope as layout;
    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::AsBuilt {
        return None;
    }
    let extra = scope
        .canonical_name_frame_length()?
        .checked_sub(cadmpeg_core::decode::u64_from_index(layout::LEN))?;
    if extra % 22 != 0 {
        return None;
    }
    let count = usize::try_from(extra / 22).ok()?;
    (scope.reference_members().len() == 5 + count
        && scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())
            == Some(cadmpeg_core::decode::u64_from_index(
                layout::REFERENCE_COUNT + 11 * count,
            )))
    .then_some(count)
}

pub(crate) fn ownerless_as_built_scope(scope: &DesignParameterScope) -> bool {
    ownerless_as_built_owner_count(scope).is_some()
}

pub(crate) fn wide_as_built_scope(scope: &DesignParameterScope) -> bool {
    rigid_as_built_scope(scope)
        || ownerless_as_built_scope(scope)
        || (placement_ordered_as_built_scope(scope) && !compact_placement_as_built_scope(scope))
}

/// Admit the legacy 383/258 assembly scope only as its exact generation.
pub(super) fn legacy_class_383_258_scope(
    frame_length: u64,
    class_tag: &str,
    paired_class_tag: &str,
) -> bool {
    frame_length == u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN)
        && class_tag == "383"
        && paired_class_tag == "258"
}

impl LegacyAsBuilt421Generation {
    /// Owner-frame primary class for the six scalar lanes.
    pub(super) const fn owner_class_tag(self) -> &'static str {
        match self {
            Self::Class364 => "293",
            Self::Class420 => "378",
            Self::Class417 => "318",
            Self::Class457 => "418",
        }
    }

    /// Owner-frame paired class.
    const fn owner_paired_class_tag(self) -> &'static str {
        match self {
            Self::Class364 => "272",
            Self::Class420 => "262",
            Self::Class417 => "263",
            Self::Class457 => "258",
        }
    }

    /// Solved connector-frame primary class named by reference-table entry 8.
    pub(crate) const fn frame_class_tag(self) -> &'static str {
        match self {
            Self::Class364 => "376",
            Self::Class420 => "327",
            Self::Class417 => "448",
            Self::Class457 => "297",
        }
    }

    /// Solved connector-frame paired class.
    pub(super) const fn frame_paired_class_tag(self) -> &'static str {
        self.owner_paired_class_tag()
    }

    /// Byte length from the solved frame primary header to its paired header.
    pub(super) const fn frame_length(self) -> usize {
        match self {
            Self::Class364 => 389,
            Self::Class420 | Self::Class417 => 390,
            Self::Class457 => 385,
        }
    }

    /// Offset of the four-byte marker immediately before the solved matrix.
    pub(super) const fn matrix_prefix(self) -> usize {
        match self {
            Self::Class420 | Self::Class417 => 46,
            Self::Class364 | Self::Class457 => 45,
        }
    }

    /// Offset of the first f64 in the solved row-major matrix.
    pub(crate) const fn matrix_offset(self) -> usize {
        match self {
            Self::Class420 | Self::Class417 => 50,
            Self::Class364 | Self::Class457 => 49,
        }
    }

    /// Domain of the two limit lanes.
    pub(crate) const fn limit_kind(self) -> DesignAssemblyLimitKind {
        match self {
            Self::Class364 => DesignAssemblyLimitKind::Angular,
            Self::Class420 | Self::Class417 | Self::Class457 => DesignAssemblyLimitKind::Linear,
        }
    }

    /// Whether source limit lanes are stored maximum then minimum.
    pub(crate) const fn reverse_limit_order(self) -> bool {
        matches!(self, Self::Class420 | Self::Class417)
    }
}

/// Admit one exact 421-byte `As-built` scope generation.
pub(crate) fn legacy_as_built_421_generation(
    frame_length: u64,
    class_tag: &str,
    paired_class_tag: &str,
) -> Option<LegacyAsBuilt421Generation> {
    if frame_length != 421 {
        return None;
    }
    match (class_tag, paired_class_tag) {
        ("364", "272") => Some(LegacyAsBuilt421Generation::Class364),
        ("420", "262") => Some(LegacyAsBuilt421Generation::Class420),
        ("417", "263") => Some(LegacyAsBuilt421Generation::Class417),
        ("457", "258") => Some(LegacyAsBuilt421Generation::Class457),
        _ => None,
    }
}

/// Assembly joints and the losses of the joint scopes that do not project.
#[derive(Debug, Default)]
pub(crate) struct AssemblyJointProjection {
    pub(crate) joints: Vec<ScopeJoint>,
    pub(crate) losses: Vec<LossNote>,
    /// The losses of the values that the joint features of the design layer
    /// state: an enabled rest position, and a motion that no joint form
    /// states.
    design_stated: Vec<LossNote>,
}

impl AssemblyJointProjection {
    /// The losses of a decode to `depth`. From the design depth, the design
    /// layer states each joint as its joint feature (§6.7), or charges the
    /// feature it does not project.
    pub(crate) fn take_losses(&mut self, depth: DecodeDepth) -> Vec<LossNote> {
        let mut losses = std::mem::take(&mut self.losses);
        if depth < DecodeDepth::Design {
            losses.append(&mut self.design_stated);
        }
        losses
    }
}

/// Project assembly scopes whose connector frames and operand qualifiers are complete.
///
/// Each connector frame is in its operand's own space: the prototype of an
/// occurrence operand, the external document of an external operand, or the
/// document root. It is not composed with the occurrence placement.
///
/// Joints are product structure. They read scopes, local occurrence carriers,
/// and the `Component Insert` occurrences, and no features. A joint scope
/// whose operands, frames, limits, or alignment values do not project is
/// skipped and counted in one loss.
#[cfg(test)]
pub(crate) fn project_assembly_joints(
    scopes: &[DesignParameterScope],
    native_occurrences: &[DesignComponentOccurrence],
    inserts: &ComponentInserts,
    motions: &[crate::records::feature::joint_motion::DesignJointMotion],
) -> AssemblyJointProjection {
    project_assembly_joints_with_paths(
        scopes,
        native_occurrences,
        inserts,
        motions,
        &crate::design::components::paths::LocalOccurrencePaths::default(),
    )
}

pub(crate) fn project_assembly_joints_with_paths(
    scopes: &[DesignParameterScope],
    native_occurrences: &[DesignComponentOccurrence],
    inserts: &ComponentInserts,
    motions: &[crate::records::feature::joint_motion::DesignJointMotion],
    paths: &super::components::paths::LocalOccurrencePaths,
) -> AssemblyJointProjection {
    let mut occurrences = BTreeMap::new();
    for occurrence in native_occurrences {
        let Some(stream) = native_stream(&occurrence.id) else {
            continue;
        };
        let key = (
            stream,
            occurrence.occurrence_guid.as_str().to_ascii_lowercase(),
        );
        match occurrences.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Some(occurrence));
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                *entry.get_mut() = None;
            }
        }
    }
    let mut joints = BTreeMap::<String, ScopeJoint>::new();
    let mut unprojected = 0_usize;
    let mut partial_alignments = 0_usize;
    let mut undecoded_motions = std::collections::BTreeSet::new();
    let mut undecoded_motion_count = 0_usize;
    let mut unread_motion_count = 0_usize;
    let mut slide_axis_assumed = Vec::new();
    let mut paired_joints = 0_usize;
    let mut root_contexts = 0_usize;
    let mut unprojected_members = 0_usize;
    let mut resting_joints = 0_usize;
    let mut malformed_rest_joints = 0_usize;
    let mut native_angular_limits = 0_usize;
    let mut assumed_active = 0_usize;
    let mut native_states = 0_usize;
    let mut assumed_connector_operands = 0_usize;
    let mut assumed_additional_owner_motion = 0_usize;
    let mut assumed_extended_tails = 0_usize;
    let mut assumed_extended_typed_tails = 0_usize;
    let mut assumed_path_words = 0_usize;
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let motion = scope_joint_motion(scope, stream, motions);
        match project_assembly_joint(scope, stream, &occurrences, scopes, inserts, motion, paths) {
            Ok(Some((mut joint, undecoded))) => {
                if let Some(reference) = scope
                    .assembly_alignment()
                    .and_then(|alignment| alignment.additional_tail_reference.as_ref())
                {
                    assumed_extended_tails += 1;
                    if reference.offset.checked_sub(scope.feature_ordinal_offset()) == Some(70) {
                        assumed_extended_typed_tails += 1;
                    }
                }
                if scope.kind() == crate::records::feature::scope::DesignFeatureKind::Assemble
                    && scope.assembly_alignment().is_some_and(|alignment| {
                        alignment.additional_owner_run.as_ref().is_some_and(|run| run.count.value != 0)
                    })
                {
                    assumed_additional_owner_motion += 1;
                }
                if has_unqualified_assembly_connectors(scope) {
                    assumed_connector_operands += 1;
                }
                if scope.assembly_alignment().is_some_and(|alignment| {
                    alignment
                        .operand_path_refs()
                        .is_some_and(|paths| paths.iter().any(|path| path.is_root()))
                        || alignment.additional_members.iter().any(|member| {
                            member
                                .qualifier
                                .occurrence_path()
                                .is_some_and(DesignAssemblyOperandPath::is_root)
                        })
                }) {
                    root_contexts += 1;
                }
                let paired = scope
                    .assembly_alignment()
                    .and_then(|alignment| alignment.operand_path_refs())
                    .is_some_and(|paths| {
                        paths
                            .iter()
                            .any(|path| !path.occurrence_lists().is_empty())
                    });
                if paired {
                    paired_joints += 1;
                }
                let nonzero_word = |path: &DesignAssemblyOperandPath| {
                    path.identity_pair_words()
                        .iter()
                        .any(|word| word.value != 0)
                };
                if scope.assembly_alignment().is_some_and(|alignment| {
                    alignment
                        .operand_path_refs()
                        .is_some_and(|paths| paths.iter().any(|path| nonzero_word(path)))
                        || alignment.additional_members.iter().any(|member| {
                            member.qualifier.occurrence_path().is_some_and(nonzero_word)
                        })
                }) {
                    assumed_path_words += 1;
                }
                joint.sense = projected_frame_sense(scope);
                if motion.is_some_and(zero_lane_rotation_limits) && undecoded.is_none() {
                    native_angular_limits += 1;
                }
                // A scope with an additional-owner run (versions 4 and 5) whose
                // joint record has no decoded motion projects with the fixed
                // fallback; say so even when it has no additional owners.
                if undecoded.is_none()
                    && motion.is_none()
                    && scope
                        .assembly_alignment()
                        .is_some_and(|alignment| alignment.additional_owner_run.is_some())
                {
                    unread_motion_count += 1;
                }
                if undecoded.is_none()
                    && matches!(joint.form, JointForm::Slider { .. })
                    && motion.is_some_and(|motion| {
                        matches!(motion.freedoms.as_slice(), [freedom] if freedom.value == 6)
                    })
                    && !joints.contains_key(joint.id.as_str())
                {
                    slide_axis_assumed.push(F3dLossCode::AssemblyJointSlideAxisAssumed.note(format!(
                        "joint {}: freedom code 6 is read as a translation along the joint's local x axis, chosen over y (DR-82)",
                        joint.id
                    )));
                }
                if let Some(reason) = undecoded {
                    undecoded_motion_count += 1;
                    undecoded_motions.insert(reason);
                }
                if motion
                    .and_then(|motion| motion.limits.as_ref())
                    .is_some_and(|lanes| lanes.rest_malformed)
                {
                    malformed_rest_joints += 1;
                }
                if motion
                    .and_then(|motion| motion.limits.as_ref())
                    .and_then(|lanes| lanes.rest)
                    .is_some_and(|rest| rest.flag == 1)
                {
                    resting_joints += 1;
                }
                joints.entry(joint.id.as_str().to_owned()).or_insert(joint);
                let members =
                    rigid_group_member_joints(scope, stream, &occurrences, scopes, inserts, paths);
                let activation = assemble_joint_activation(scope, motion);
                if scope.kind() == crate::records::feature::scope::DesignFeatureKind::Assemble
                    || compact_placement_as_built_scope(scope)
                {
                    assumed_active += usize::from(activation.is_none()) + members.joints.len();
                }
                if activation.is_some_and(|activation| {
                    activation.suppressed.value
                        || activation.locked.value
                        || !activation.light_bulb.value
                }) {
                    native_states += 1;
                }
                paired_joints += members.paired;
                unprojected_members += members.unprojected;
                for member in members.joints {
                    joints
                        .entry(member.id.as_str().to_owned())
                        .or_insert(member);
                }
            }
            Ok(None) => {
                if scope.assembly_alignment().is_some_and(|alignment| alignment.frame_sense.is_some() && matches!(alignment.form, Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Frames { .. }))) {
                    partial_alignments += 1;
                }
            }
            Err(_) => unprojected += 1,
        }
    }
    let mut losses = Vec::new();
    let mut design_stated = Vec::new();
    if assumed_extended_typed_tails != 0 {
        losses.push(F3dLossCode::AssemblyExtendedTypedTailAssumed.note(format!(
            "{assumed_extended_typed_tails} Design assembly relation(s) assume the extra tail reference uses the common 51-byte typed spelling with the same role as its plain spelling; its target and location remain native."
        )));
    }
    if assumed_extended_tails != 0 {
        losses.push(F3dLossCode::AssemblyExtendedTailAssumed.note(format!(
            "{assumed_extended_tails} Design assembly relation(s) assume their extended version-three tail reference adds no neutral constraint beyond the decoded joint motion with a fixed fallback. The additional tail reference and source parameter expressions remain retained."
        )));
    }
    if assumed_additional_owner_motion != 0 {
        losses.push(F3dLossCode::AssemblyAdditionalOwnerMotionAssumed.note(format!(
            "{assumed_additional_owner_motion} Design assembly relation(s) assume no extra neutral motion constraints from their counted owner runs; the decoded joint motion supplies the relation with a fixed fallback. Additional owner roles and values remain native, and source parameter expressions remain feature source properties."
        )));
    }
    if assumed_connector_operands != 0 {
        losses.push(F3dLossCode::AssemblyConnectorOperandsAssumed.note(format!(
            "{assumed_connector_operands} Design assembly joint(s) use native scope identities and connector element paths with missing document containers; the operand context is assumed."
        )));
        losses.push(F3dLossCode::AssemblyMotionBindingAssumed.note(format!(
            "{assumed_connector_operands} Design assembly joint(s) use adjacent decoded motion when available and otherwise a fixed relation; the scope-to-motion binding is assumed."
        )));
    }
    if partial_alignments != 0 {
        losses.push(F3dLossCode::AssemblyAlignmentPartial.note(format!(
            "{partial_alignments} Design assembly joint scope(s) were retained natively with partial alignment: joint motion binding, tail activation state or operand paths are unresolved."
        )));
    }
    if undecoded_motion_count != 0 {
        let reasons = undecoded_motions.into_iter().collect::<Vec<_>>().join("; ");
        design_stated.push(F3dLossCode::AssemblyJointMotionUndecoded.note(format!(
            "{undecoded_motion_count} Design assembly joint(s) were projected as fixed: their motion does not map to a joint kind ({reasons})."
        )));
    }
    if unread_motion_count != 0 {
        losses.push(F3dLossCode::AssemblyJointMotionUndecoded.note(format!(
            "{unread_motion_count} Design assembly joint(s) were projected as fixed: the joint record's motion is not decoded."
        )));
    }
    losses.append(&mut slide_axis_assumed);
    if native_angular_limits != 0 {
        losses.push(F3dLossCode::AssemblyJointAngularLimitsNative.note(format!(
            "{native_angular_limits} projected Design assembly joint(s) retain stored angular limits natively because the zero-lane freedom value is unsettled."
        )));
    }
    if malformed_rest_joints != 0 {
        losses.push(F3dLossCode::AssemblyJointRestUnprojected.note(format!(
            "{malformed_rest_joints} projected Design assembly joint(s) have a stored rest that is malformed; the rest was refused and the limit lanes were retained."
        )));
    }
    if resting_joints != 0 {
        design_stated.push(F3dLossCode::AssemblyJointRestUnprojected.note(format!(
            "{resting_joints} projected Design assembly joint(s) enable a rest position; the neutral joint does not carry it, which is retained natively."
        )));
    }
    if root_contexts != 0 {
        losses.push(F3dLossCode::AssemblyRootPathIdentitiesNative.note(format!(
            "{root_contexts} projected Design assembly joint scope(s) retain root operand identity GUIDs natively; their meanings are not defined."
        )));
    }
    if paired_joints != 0 {
        losses.push(F3dLossCode::AssemblyOperandPathPairsNative.note(format!(
            "{paired_joints} projected Design assembly joint(s) have operand paths with occurrence identity lists whose effect on the joint is not known; the lists are retained natively."
        )));
    }
    if unprojected != 0 {
        losses.push(F3dLossCode::AssemblyJointUnprojected.note(format!(
            "{unprojected} Design assembly joint scope(s) were retained natively: their operands, connector frames, limits, or alignment values do not project."
        )));
    }
    if unprojected_members != 0 {
        losses.push(F3dLossCode::AssemblyJointUnprojected.note(format!(
            "{unprojected_members} rigid group member(s) have native locators and no assembly joint: their operands or connector frames cannot form its pair."
        )));
    }
    let (linked, unbound_links) = motion_link::project(scopes, motions, paths, &mut joints);
    if unbound_links != 0 {
        losses.push(F3dLossCode::AssemblyJointUnprojected.note(format!(
            "{unbound_links} MotionLink scope(s) retain their source relation because both revolute joints could not be bound."
        )));
    }
    assumed_active += linked;
    if assumed_active != 0 {
        losses.push(F3dLossCode::AssemblyJointActivationAssumed.note(format!(
            "{assumed_active} projected Design assembly joint(s) are assumed active: no suppression byte of their motion records was read."
        )));
    }
    if native_states != 0 {
        losses.push(F3dLossCode::AssemblyJointStateNative.note(format!(
            "{native_states} projected Design assembly joint(s) are suppressed, locked, or have their light bulb off: the assembly joint has no suppression, lock, or visibility field, and the native joint motion keeps the bytes."
        )));
    }
    if assumed_path_words != 0 {
        losses.push(F3dLossCode::AssemblyOperandPathWordAssumed.note(format!(
            "{assumed_path_words} projected Design assembly joint(s) read an operand path with a nonzero identity-pair word; the word is assumed to leave the selected occurrences unchanged."
        )));
    }
    AssemblyJointProjection {
        joints: joints.into_values().collect(),
        losses,
        design_stated,
    }
}

/// The limits of a scope's two limit owners: an angular limit in radians, a
/// linear limit converted from centimetres to millimetres.
fn scope_limits(
    limits: Option<&crate::records::feature::assembly::DesignAssemblyLimits>,
) -> Result<Option<ScopeLimits>, CodecError> {
    let Some(limits) = limits else {
        return Ok(None);
    };
    let scale = match limits.kind {
        DesignAssemblyLimitKind::Angular => 1.0,
        DesignAssemblyLimitKind::Linear => 10.0,
    };
    let (minimum, maximum) = ordered_limits(limits.minimum() * scale, limits.maximum() * scale)
        .ok_or_else(|| {
            CodecError::Malformed("joint limits minimum/maximum must be finite and ordered".into())
        })?;
    Ok(Some(ScopeLimits {
        kind: limits.kind,
        minimum,
        maximum,
    }))
}

/// Finite limits whose maximum is at or above their minimum.
fn ordered_limits(minimum: f64, maximum: f64) -> Option<(FiniteReal, FiniteReal)> {
    (minimum <= maximum)
        .then(|| Some((FiniteReal::new(minimum)?, FiniteReal::new(maximum)?)))
        .flatten()
}

/// The activation bytes of the motion record of an `Assemble` scope's joint.
pub(crate) fn assemble_joint_activation(
    scope: &DesignParameterScope,
    motion: Option<&crate::records::feature::joint_motion::DesignJointMotion>,
) -> Option<crate::records::feature::joint_motion::DesignJointActivation> {
    motion
        .and_then(|motion| motion.activation)
        .filter(|_| scope.kind() == crate::records::feature::scope::DesignFeatureKind::Assemble)
}

/// The decoded motion of an `Assemble` scope's joint: the one motion of
/// [`scope_joint_motions`].
pub(crate) fn scope_joint_motion<'a>(
    scope: &DesignParameterScope,
    stream: &str,
    motions: &'a [crate::records::feature::joint_motion::DesignJointMotion],
) -> Option<&'a crate::records::feature::joint_motion::DesignJointMotion> {
    match scope_joint_motions(scope, stream, motions).as_slice() {
        [motion] => Some(motion),
        _ => None,
    }
}

/// The decoded motions that bind to an `Assemble` scope's joint: the joint
/// record's index is one less than the scope's.
pub(crate) fn scope_joint_motions<'a>(
    scope: &DesignParameterScope,
    stream: &str,
    motions: &'a [crate::records::feature::joint_motion::DesignJointMotion],
) -> Vec<&'a crate::records::feature::joint_motion::DesignJointMotion> {
    motions
        .iter()
        .filter(|motion| {
            native_stream(&motion.id) == Some(stream)
                && motion.joint_record_index.checked_add(1) == Some(scope.record_index)
        })
        .collect()
}

/// The kind a motion's freedoms and limit lanes select, or the reason they
/// select none.
enum JointMotionKind {
    /// Rotation about the connector z axis; `turn_y_to_z` when the freedom is
    /// about the joint's local y axis.
    Revolute { turn_y_to_z: bool },
    /// Translation along the connector z axis; `turn_x_to_z` when the freedom
    /// is along the joint's local x axis.
    Slider { turn_x_to_z: bool },
    /// Rotation about and translation along the connector z axis.
    Cylindrical,
    /// Rotation about the connector origin.
    Ball,
}

pub(crate) fn zero_lane_rotation_limits(
    motion: &crate::records::feature::joint_motion::DesignJointMotion,
) -> bool {
    matches!(motion.freedoms.as_slice(), [freedom] if matches!(freedom.value, 1 | 2))
        && motion
            .entry_words
            .iter()
            .any(|entry| entry.zero_second_value)
        && motion
            .limits
            .as_ref()
            .is_some_and(|lanes| lanes.first_flag == 1 && lanes.second_flag == 1)
}

/// Whether a motion comes from joint-record lanes none of which sets a limit
/// or rest flag. A motion record has no lanes.
pub(crate) fn unlimited_lanes(
    motion: &crate::records::feature::joint_motion::DesignJointMotion,
) -> bool {
    !motion.lane_limits.is_empty() && motion.lane_limits.iter().all(|limited| !limited)
}

/// The joint kind a decoded motion selects.
fn joint_motion_kind(
    motion: &crate::records::feature::joint_motion::DesignJointMotion,
) -> Result<JointMotionKind, String> {
    if motion.lanes_malformed {
        return Err("malformed freedom lane".to_owned());
    }
    let codes = motion
        .freedoms
        .iter()
        .map(|freedom| freedom.value)
        .collect::<Vec<_>>();
    let limited = match motion
        .limits
        .as_ref()
        .map(|lanes| (lanes.first_flag, lanes.second_flag))
    {
        None | Some((0, 0)) => false,
        Some((1, 1)) => true,
        Some((first, second)) => return Err(format!("limit flags {first} {second}")),
    };
    // Rotation limits are in radians and translation limits in centimetres.
    let ordered = |scale: f64, what: &str| match motion.limits.as_ref().filter(|_| limited) {
        Some(lanes) => ordered_limits(lanes.minimum * scale, lanes.maximum * scale)
            .map(|_| ())
            .ok_or_else(|| format!("{what} limits are not ordered")),
        None => Ok(()),
    };
    match codes.as_slice() {
        [code @ (1 | 2)] => {
            ordered(1.0, "rotation")?;
            Ok(JointMotionKind::Revolute {
                turn_y_to_z: *code == 1,
            })
        }
        [code @ (6 | 8)] => {
            ordered(10.0, "translation")?;
            Ok(JointMotionKind::Slider {
                turn_x_to_z: *code == 6,
            })
        }
        // Joint-record lanes: rotation about z, then translation along it.
        // Limits are read for single-lane joints only: a cylindrical joint
        // with a limited lane is not confirmed.
        [2, 8] if unlimited_lanes(motion) => Ok(JointMotionKind::Cylindrical),
        // Joint-record lanes: the three rotations of a ball.
        // Only joint-record lanes confirm the ball's codes; a motion record
        // has no lanes.
        [3, 4, 5] if unlimited_lanes(motion) => Ok(JointMotionKind::Ball),
        codes => Err(format!("freedom codes {codes:?}")),
    }
}

/// The turn that brings the axis of a joint's freedom onto the z axis of its
/// connector frames.
#[derive(Clone, Copy)]
enum FrameTurn {
    None,
    /// The local y axis becomes the z axis.
    YToZ,
    /// The local x axis becomes the z axis.
    XToZ,
}

/// Turn a connector frame so that its local x axis becomes its z axis: the
/// new axes are (y, z, x).
fn turn_frame_x_to_z(mut rows: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    for row in &mut rows {
        let (x, y, z) = (row[0], row[1], row[2]);
        row[0] = y;
        row[1] = z;
        row[2] = x;
    }
    rows
}

/// Turn a connector frame so that its local y axis becomes its z axis: the
/// new axes are (x, -z, y).
fn turn_frame_y_to_z(mut rows: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    for row in &mut rows {
        let (y, z) = (row[1], row[2]);
        row[1] = -z;
        row[2] = y;
    }
    rows
}

fn has_unqualified_assembly_connectors(scope: &DesignParameterScope) -> bool {
    scope.kind() == crate::records::feature::scope::DesignFeatureKind::Assemble
        && scope.assembly_alignment().is_some_and(|alignment| {
            alignment.frame_sense.is_some()
                && matches!(
                    alignment.form,
                    Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Frames { .. })
                )
        })
}

fn project_assembly_joint(
    scope: &DesignParameterScope,
    stream: &str,
    occurrences: &BTreeMap<(&str, String), Option<&DesignComponentOccurrence>>,
    scopes: &[DesignParameterScope],
    inserts: &ComponentInserts,
    motion: Option<&crate::records::feature::joint_motion::DesignJointMotion>,
    paths: &super::components::paths::LocalOccurrencePaths,
) -> Result<Option<(ScopeJoint, Option<String>)>, CodecError> {
    let unresolved_rigid_group =
        || CodecError::NotImplemented("rigid group operand paths or frames are unresolved".into());
    let Some(alignment) = scope.assembly_alignment() else {
        return if rigid_as_built_scope(scope) {
            Err(unresolved_rigid_group())
        } else if scope.kind() == crate::records::feature::scope::DesignFeatureKind::Assemble {
            // A joint scope whose tail grammar does not read is a lost joint,
            // not an unrelated scope.
            Err(CodecError::NotImplemented(
                "Assemble scope tail is unresolved".into(),
            ))
        } else {
            Ok(None)
        };
    };
    let compact_as_built = compact_placement_as_built_scope(scope);
    if compact_as_built && motion.is_none_or(|motion| motion.limits.is_none()) {
        return Err(CodecError::NotImplemented(
            "As-built joint motion is unresolved".into(),
        ));
    }
    // A rigid group's joint record has a motion record with no freedom entry.
    if rigid_as_built_scope(scope) && motion.is_some_and(|motion| !motion.freedoms.is_empty()) {
        return Err(CodecError::NotImplemented(
            "rigid group joint record states a freedom".into(),
        ));
    }
    let (frames, operands, limits) = match alignment.form.as_ref() {
        Some(
            crate::records::feature::assembly::DesignAssemblyAlignmentForm::LegacyAsBuilt421 {
                carriers,
                solved_frame,
                limits,
                ..
            },
        ) => (
            carriers
                .frames(solved_frame)
                .map_err(cadmpeg_core::CodecError::NotImplemented)?,
            {
                let [first, second] = carriers.selections().map(|selection| {
                    Operand::root(
                        crate::ids::neutral_assembly_legacy_object_id(selection),
                        Vec::new(),
                    )
                });
                [first, second]
            },
            limits.as_ref(),
        ),
        Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(
            operands,
        )) => {
            let projected = project_qualified_operands(
                operands.each_ref().map(|operand| &operand.qualifier),
                operands.each_ref().map(null_construction_operand),
                stream,
                occurrences,
                scopes,
                inserts,
                paths,
            )
            .ok_or_else(|| {
                CodecError::NotImplemented(
                    "assembly joint operand names no projected occurrence or origin".into(),
                )
            })?;
            (
                operands.each_ref().map(|operand| operand.frame.clone()),
                projected,
                None,
            )
        }
        Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Frames { frames })
            if has_unqualified_assembly_connectors(scope) =>
        {
            (
                frames.clone(),
                frames.each_ref().map(|frame| {
                    Operand::external(
                        None,
                        scope.id.clone(),
                        vec![format!(
                            "construction-record#{}",
                            frame.reference_record_index
                        )],
                    )
                }),
                None,
            )
        }
        Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Frames { .. })
            if AssemblyScopeGeneration::for_scope(scope)
                .operand_frame_variant()
                .is_some_and(AssemblyOperandFrameVariant::is_wide_family) =>
        {
            return Err(CodecError::NotImplemented(
                "wide assembly joint operand paths are unresolved".into(),
            ));
        }
        _ if rigid_as_built_scope(scope) => return Err(unresolved_rigid_group()),
        _ => return Ok(None),
    };
    let limits = scope_limits(limits)?;
    if compact_as_built
        && operands
            .iter()
            .any(|operand| !paths.has_projected_joint_operand(&operand.container))
    {
        return Err(CodecError::NotImplemented(
            "As-built joint operand has no projected occurrence".into(),
        ));
    }
    let [first_operand, second_operand] = operands;
    let angle = FiniteReal::new(alignment.angle())
        .ok_or_else(|| CodecError::Malformed("joint angle must be finite".into()))?;
    let [x, y, z] = alignment.offset().map(|value| {
        FiniteReal::new(value * 10.0)
            .ok_or_else(|| CodecError::Malformed("joint translation_offset must be finite".into()))
    });
    let offset = [x?, y?, z?];
    let fixed = JointForm::Fixed {
        angle,
        offset,
        limits,
    };
    let (form, turn, undecoded) = match motion.map(joint_motion_kind) {
        None => (fixed, FrameTurn::None, None),
        Some(Err(reason)) => (fixed, FrameTurn::None, Some(reason)),
        Some(Ok(_)) if limits.is_some() => (
            fixed,
            FrameTurn::None,
            Some("scope and motion limits".to_owned()),
        ),
        Some(Ok(JointMotionKind::Revolute { turn_y_to_z })) => {
            if alignment.offset().iter().any(|value| *value != 0.0) {
                (
                    fixed,
                    FrameTurn::None,
                    Some("revolute with a translation offset".to_owned()),
                )
            } else {
                let turn = if turn_y_to_z {
                    FrameTurn::YToZ
                } else {
                    FrameTurn::None
                };
                (JointForm::Revolute { angle }, turn, None)
            }
        }
        Some(Ok(JointMotionKind::Cylindrical)) => {
            if alignment.offset()[..2].iter().any(|value| *value != 0.0) {
                (
                    fixed,
                    FrameTurn::None,
                    Some("cylindrical with an offset across its axis".to_owned()),
                )
            } else {
                (
                    JointForm::Cylindrical { angle, offset },
                    FrameTurn::None,
                    None,
                )
            }
        }
        Some(Ok(JointMotionKind::Ball)) => {
            if alignment.angle().abs() > 0.0 || alignment.offset().iter().any(|value| *value != 0.0)
            {
                (
                    fixed,
                    FrameTurn::None,
                    Some("ball with an offset".to_owned()),
                )
            } else {
                (JointForm::Ball, FrameTurn::None, None)
            }
        }
        Some(Ok(JointMotionKind::Slider { turn_x_to_z })) => {
            if alignment.angle().abs() > 0.0 {
                (
                    fixed,
                    FrameTurn::None,
                    Some("slider with an angle offset".to_owned()),
                )
            } else {
                let turn = if turn_x_to_z {
                    FrameTurn::XToZ
                } else {
                    FrameTurn::None
                };
                (JointForm::Slider { offset }, turn, None)
            }
        }
    };
    if let (true, Some(reason)) = (compact_as_built, undecoded.as_ref()) {
        return Err(CodecError::NotImplemented(reason.clone()));
    }
    let frame = |rows: [[f64; 4]; 4]| {
        super::components::neutral_transform(match turn {
            FrameTurn::None => rows,
            FrameTurn::YToZ => turn_frame_y_to_z(rows),
            FrameTurn::XToZ => turn_frame_x_to_z(rows),
        })
    };
    let first_frame = frame(frames[0].transform.rows())?;
    let second_frame = frame(frames[1].transform.rows())?;
    let joint = ScopeJoint {
        id: crate::ids::neutral_assembly_joint_id(scope),
        scope: scope.id.clone(),
        form,
        connectors: [
            Connector {
                operand: first_operand,
                frame: first_frame,
                member_root: None,
            },
            Connector {
                operand: second_operand,
                frame: second_frame,
                member_root: None,
            },
        ],
        sense: None,
        refused: false,
    };
    Ok(Some((joint, undecoded)))
}

/// The fixed joints of a rigid group's members after its first two, with the
/// number of those joints whose operand paths carry occurrence identity lists
/// and the number of members that do not project.
#[derive(Default)]
struct RigidGroupMemberJoints {
    joints: Vec<ScopeJoint>,
    paired: usize,
    unprojected: usize,
}

/// The fixed joints that tie each rigid-group member after the first two to
/// the group's first member, at their as-built relative pose. Every such joint
/// names the group's scope as its native record, as the joint between the
/// first two members does. A member whose operand or frame does not project is
/// counted and skipped; the group's other joints still project.
fn rigid_group_member_joints(
    scope: &DesignParameterScope,
    stream: &str,
    occurrences: &BTreeMap<(&str, String), Option<&DesignComponentOccurrence>>,
    scopes: &[DesignParameterScope],
    inserts: &ComponentInserts,
    paths: &super::components::paths::LocalOccurrencePaths,
) -> RigidGroupMemberJoints {
    let mut projected = RigidGroupMemberJoints::default();
    let Some(alignment) = scope.assembly_alignment() else {
        return projected;
    };
    let Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified([first, _])) =
        alignment.form.as_ref()
    else {
        return projected;
    };
    let angle = FiniteReal::new(alignment.angle());
    let offset = alignment
        .offset()
        .map(|value| FiniteReal::new(value * 10.0));
    let first_frame = super::components::neutral_transform(first.frame.transform.rows());
    let (Some(angle), [Some(x), Some(y), Some(z)], Ok(first_frame)) = (angle, offset, first_frame)
    else {
        projected.unprojected = alignment.additional_members.len();
        return projected;
    };
    let first_paired = first
        .qualifier
        .occurrence_path()
        .is_some_and(|path| !path.occurrence_lists().is_empty());
    for (ordinal, member) in alignment.additional_members.iter().enumerate() {
        let operands = project_qualified_operands(
            [&first.qualifier, &member.qualifier],
            [first, member].map(null_construction_operand),
            stream,
            occurrences,
            scopes,
            inserts,
            paths,
        );
        let member_frame = super::components::neutral_transform(member.frame.transform.rows());
        let (Some([first_operand, member_operand]), Ok(member_frame)) = (operands, member_frame)
        else {
            projected.unprojected += 1;
            continue;
        };
        let joint = ScopeJoint {
            id: crate::ids::neutral_assembly_group_joint_id(scope, ordinal + 2),
            scope: scope.id.clone(),
            form: JointForm::Fixed {
                angle,
                offset: [x, y, z],
                limits: None,
            },
            connectors: [
                Connector {
                    operand: first_operand,
                    frame: first_frame,
                    member_root: None,
                },
                Connector {
                    operand: member_operand,
                    frame: member_frame,
                    member_root: None,
                },
            ],
            sense: projected_frame_sense(scope),
            refused: false,
        };
        if first_paired
            || member
                .qualifier
                .occurrence_path()
                .is_some_and(|path| !path.occurrence_lists().is_empty())
        {
            projected.paired += 1;
        }
        projected.joints.push(joint);
    }
    projected
}

fn projected_frame_sense(
    scope: &DesignParameterScope,
) -> Option<crate::records::feature::assembly::DesignJointFrameSense> {
    if rigid_as_built_scope(scope) {
        return Some(crate::records::feature::assembly::DesignJointFrameSense::Aligned);
    }
    scope
        .assembly_alignment()
        .and_then(|alignment| alignment.frame_sense)
}

pub(super) fn compact_as_built_relation_only(
    scope: &DesignParameterScope,
    alignment: &crate::records::feature::assembly::DesignAssemblyAlignment,
    stream_types: &std::collections::HashMap<u64, (&str, u32)>,
) -> bool {
    let older_joint = scope
        .record_index
        .checked_sub(1)
        .and_then(|index| stream_types.get(&u64::from(index)))
        .is_some_and(|(guid, version)| {
            *version == 4 && guid.eq_ignore_ascii_case(super::decode::joint_motion::JOINT_TYPE_GUID)
        });
    older_joint
        || matches!(
            &alignment.form,
            Some(crate::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(operands))
                if operands.iter().any(|operand| !null_construction_operand(operand))
        )
}

fn null_construction_operand(
    operand: &crate::records::feature::assembly::DesignQualifiedAssemblyOperand,
) -> bool {
    operand.qualifier.occurrence_path().is_some_and(|path| {
        operand.frame.reference_record_index == path.link().locator_record_index
            && Some(operand.frame.reference_offset)
                == path.link().locator_byte_offset.checked_add(u64_from_index(
                    crate::layout::indexed_design_record_header::RECORD_INDEX,
                ))
    })
}

fn project_qualified_operands(
    qualifiers: [&DesignAssemblyOperandQualifier; 2],
    require_carriers: [bool; 2],
    stream: &str,
    occurrences: &BTreeMap<(&str, String), Option<&DesignComponentOccurrence>>,
    scopes: &[DesignParameterScope],
    inserts: &ComponentInserts,
    paths: &super::components::paths::LocalOccurrencePaths,
) -> Option<[Operand; 2]> {
    let project =
        |qualifier: &DesignAssemblyOperandQualifier, require_carrier: bool| -> Option<Operand> {
            match qualifier {
                DesignAssemblyOperandQualifier::OccurrencePath { path } => {
                    let root_guid = &path.occurrence_guids().first()?.value;
                    if path.is_root() {
                        return Some(Operand::root(
                            root_guid.as_str().to_owned(),
                            path.occurrence_guids()[1..]
                                .iter()
                                .map(|key| key.value.as_str().to_owned())
                                .collect(),
                        ));
                    }
                    let object = root_guid.as_str().to_ascii_lowercase();
                    let local_carrier = occurrences.get(&(stream, object.clone()));
                    let occurrence = local_carrier.copied().flatten();
                    let keys = path
                        .occurrence_guids()
                        .iter()
                        .map(|guid| guid.value.as_str().to_ascii_lowercase())
                        .collect::<Vec<_>>();
                    let link = path.link();
                    let require_complete_local_path = as_built_wrapper_skips_index(
                        link.locator_record_index,
                        path.record_index,
                        link.wrapper_record_index,
                    ) && path.two_keys_in_one_typed_record();
                    if let Some((id, consumed)) = paths.resolve(stream, &keys) {
                        if consumed != keys.len()
                            && paths.refuses_residual_keys(stream, &id, require_complete_local_path)
                        {
                            return None;
                        }
                        return Some(Operand::occurrence(id, object, keys[consumed..].to_vec()));
                    }
                    if (require_complete_local_path && local_carrier.is_some())
                        || paths.requires_external_binding(stream)
                        || paths.ambiguous(stream, &keys)
                        || require_carrier && occurrence.is_none()
                        || occurrence.is_none()
                            && !path.admitted_by_type()
                            && !matches!(path.class_tag().as_str(), "330" | "386")
                    {
                        return None;
                    }
                    let subelements = keys[1..].to_vec();
                    Some(match occurrence {
                        Some(_) => Operand::occurrence(
                            crate::ids::neutral_component_occurrence_id(root_guid),
                            object,
                            subelements,
                        ),
                        None => Operand::external(
                            NonBlankString::new(path.identity_guids().first()?.value.as_str()),
                            object,
                            subelements,
                        ),
                    })
                }
                DesignAssemblyOperandQualifier::AxialTarget { target } => match target {
                    DesignAssemblyAxialOperandTarget::ComponentInsertOccurrence {
                        component_insert_scope_record_index,
                        selectors,
                        ..
                    } => {
                        let target_scope = unique_scope(
                            scopes,
                            stream,
                            *component_insert_scope_record_index,
                            &crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
                        )?;
                        Some(Operand::occurrence(
                            inserts.occurrence(&target_scope.id)?.clone(),
                            crate::ids::neutral_assembly_axial_object_id(&selectors[0]),
                            Vec::new(),
                        ))
                    }
                    DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
                        scope_record_index,
                    } => project_joint_origin_operand(*scope_record_index, stream, scopes),
                },
                DesignAssemblyOperandQualifier::JointOrigin {
                    scope_record_index, ..
                } => project_joint_origin_operand(*scope_record_index, stream, scopes),
            }
        };
    Some([
        project(qualifiers[0], require_carriers[0])?,
        project(qualifiers[1], require_carriers[1])?,
    ])
}

/// The current-document-root operand named by a `JointOrigin` scope whose
/// solved frame projects.
fn project_joint_origin_operand(
    scope_record_index: u32,
    stream: &str,
    scopes: &[DesignParameterScope],
) -> Option<Operand> {
    let target_scope = unique_scope(
        scopes,
        stream,
        scope_record_index,
        &crate::records::feature::scope::DesignFeatureKind::JointOrigin,
    )?;
    crate::design::datum::Frame::from(target_scope.joint_origin_transform()?)
        .coordinate_system()?;
    Some(Operand::root(
        crate::ids::neutral_feature_id(target_scope)
            .as_str()
            .to_owned(),
        Vec::new(),
    ))
}

fn unique_scope<'a>(
    scopes: &'a [DesignParameterScope],
    stream: &str,
    record_index: u32,
    kind: &crate::records::feature::scope::DesignFeatureKind,
) -> Option<&'a DesignParameterScope> {
    let mut matches = scopes.iter().filter(|scope| {
        native_stream(&scope.id) == Some(stream)
            && scope.record_index == record_index
            && scope.kind() == *kind
    });
    let scope = matches.next()?;
    matches.next().is_none().then_some(scope)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::text::NonBlankString;

    use crate::records::feature::scope_joint::{JointForm, OperandContainer};

    mod lane_kinds;
    mod placement_owner_run;

    /// A linear limit owner stores centimetres and an angular one radians
    /// (f3d.md, the 421-byte `As-built` generation map).
    #[test]
    fn scope_limits_state_linear_limits_in_millimetres() {
        let limits = |kind| {
            crate::records::feature::assembly::DesignAssemblyLimits::try_from(
                crate::records::feature::assembly::DesignAssemblyLimitsWire {
                    kind,
                    minimum: -0.25,
                    maximum: 1.5,
                    owner_record_indices: [1, 2],
                    value_offsets: [0, 0],
                },
            )
            .unwrap()
        };
        for (kind, range) in [
            (DesignAssemblyLimitKind::Linear, (-2.5, 15.0)),
            (DesignAssemblyLimitKind::Angular, (-0.25, 1.5)),
        ] {
            let stored = super::scope_limits(Some(&limits(kind))).unwrap().unwrap();
            assert_eq!(stored.kind, kind);
            assert_eq!((stored.minimum.get(), stored.maximum.get()), range);
        }
    }

    #[test]
    fn null_wide_locator_admission_is_specific_to_assemble() {
        let guid = "2E3AC990-483D-4A55-8662-C064B976A957";
        let registered = Some((guid, 5));
        assert!(super::RigidGroupLocatorLayout::admit(registered, 215).is_none());
        let layout = super::RigidGroupLocatorLayout::admit_assemble(registered, 215).unwrap();
        assert_eq!(layout.offsets(), (215, 187, 198, 209, 213));
        assert_eq!(layout.transform, Some(58));
        assert!(layout.null_construction);
        assert!(super::RigidGroupLocatorLayout::admit_assemble(registered, 214).is_none());
        assert_eq!(
            super::RigidGroupLocatorLayout::admit_assemble(Some((guid, 4)), 215)
                .unwrap()
                .offsets(),
            layout.offsets()
        );
    }

    fn assert_ordinary_tail_state_layout(
        name: &str,
        length: usize,
        references: &[usize],
        prefix: usize,
    ) {
        let mut tail = vec![0; length];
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
            toml::from_str(include_str!("../../../../docs/layouts/f3d.toml")).unwrap();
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

    use cadmpeg_core::decode::{u64_from_index, DecodeDepth};

    use crate::records::feature::assembly::DesignAssemblyOperandQualifier;
    use std::collections::BTreeMap;

    use crate::records::feature::{
        assembly::{
            DesignAssemblyAxialOperandTarget, DesignAssemblyAxialSelectorIdentity,
            DesignAssemblyLimitKind,
        },
        scope::DesignParameterScope,
    };

    fn selector() -> DesignAssemblyAxialSelectorIdentity {
        DesignAssemblyAxialSelectorIdentity {
            axis_record_index: 10,
            axis_class_tag: crate::records::references::DesignClassTag::try_from("316".to_owned())
                .unwrap(),
            axis_byte_offset: 100,
            axis_paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
            axis_paired_byte_offset: 120,
            selector_record_index: 13,
            selector_class_tag: crate::records::references::DesignClassTag::try_from(
                "277".to_owned(),
            )
            .unwrap(),
            selector_byte_offset: 200,
            selector_paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
            selector_paired_byte_offset: 560,
            nested_record_index: 16,
            nested_record_index_offset: 223,
            selector_asset_id: "abcdefab-cdef-4abc-8def-abcdefabcdef"
                .to_owned()
                .try_into()
                .expect("GUID"),
            selector_asset_id_offset: 241,
            selector_context_id: "bcdefabc-defa-4bcd-8efa-bcdefabcdefa"
                .to_owned()
                .try_into()
                .expect("GUID"),
            selector_context_id_offset: 317,
            occurrence_reference: 1_001,
            occurrence_reference_offset: 402,
            external_object_reference: 2_001,
            external_object_reference_offset: 417,
            external_segment: 7,
            external_segment_offset: 426,
            external_asset_id: "abcdefab-cdef-4abc-8def-abcdefabcdef"
                .to_owned()
                .try_into()
                .expect("GUID"),
            external_asset_id_offset: 434,
            external_link_name: "component-link".into(),
            external_link_name_offset: 511,
            external_version: None,
            role_record_index: 18,
            role_class_tag: crate::records::references::DesignClassTag::try_from("298".to_owned())
                .unwrap(),
            role_byte_offset: 600,
            occurrence_role: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
                .to_owned()
                .try_into()
                .expect("GUID"),
            occurrence_role_offset: 629,
        }
    }

    fn second_selector() -> DesignAssemblyAxialSelectorIdentity {
        let mut selector = selector();
        selector.axis_record_index = 30;
        selector.axis_byte_offset = 720;
        selector.axis_paired_byte_offset = 740;
        selector.selector_record_index = 33;
        selector.selector_byte_offset = 760;
        selector.selector_paired_byte_offset = 1_120;
        selector.nested_record_index = 36;
        selector.nested_record_index_offset = 783;
        selector.selector_asset_id_offset = 801;
        selector.selector_context_id_offset = 877;
        selector.occurrence_reference = 1_002;
        selector.occurrence_reference_offset = 962;
        selector.external_object_reference_offset = 977;
        selector.external_segment_offset = 986;
        selector.external_asset_id_offset = 994;
        selector.external_link_name_offset = 1_071;
        selector.role_record_index = 38;
        selector.role_byte_offset = 1_140;
        selector.occurrence_role_offset = 1_169;
        selector
    }

    #[test]
    fn a_joint_frame_translation_overflow_skips_the_joint_with_a_loss() {
        use crate::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
            },
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let mut scopes = Vec::new();
        for index in [1, 2] {
            let mut scope = DesignParameterScope::empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{index}"),
                DesignFeatureKind::JointOrigin,
                index,
            );
            scope.with_joint_origin_transform(
                crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            );
            scopes.push(scope);
        }
        let mut rows = cadmpeg_ir::transform::Transform::identity().rows();
        rows[0][3] = f64::MAX;
        let frames = [1, 2].map(|index| DesignAssemblyOperandFrame {
            reference_record_index: index,
            reference_offset: 0,
            transform: rows.try_into().unwrap(),
            transform_offset: 0,
        });
        let qualifiers =
            [1, 2].map(
                |scope_record_index| DesignAssemblyOperandQualifier::AxialTarget {
                    target: DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
                        scope_record_index,
                    },
                },
            );
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            DesignFeatureKind::Assemble,
            3,
        );
        scope
            .try_edit(|draft| {
                draft.payload = DesignScopePayload::Assemble(Some(
                    DesignAssemblyAlignment::try_new(
                        0.0,
                        [0.0; 3],
                        Vec::new(),
                        Some(DesignAssemblyAlignmentForm::qualified(frames, qualifiers)),
                    )
                    .unwrap(),
                ));
            })
            .unwrap();
        scopes.push(scope);

        let projection = super::project_assembly_joints(
            &scopes,
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[],
        );
        assert!(projection.joints.is_empty());
        assert_eq!(
            projection
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()]
        );
    }

    #[test]
    fn a_typed_path_with_no_local_occurrence_projects_an_external_operand() {
        use crate::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
                DesignAssemblyOperandPath, DesignAssemblyOperandPathLink,
                TYPED_OCCURRENCE_PATH_TYPE_GUID,
            },
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let guid = |text: &str, offset| crate::records::identity::Located {
            value: text.to_owned().try_into().unwrap(),
            offset,
        };
        let path = |record_index: u32, typed: bool| {
            let link = DesignAssemblyOperandPathLink {
                locator_reference_offset: 0,
                locator_record_index: record_index - 1,
                locator_class_tag: "337".to_owned().try_into().unwrap(),
                locator_byte_offset: 0,
                locator_scope_reference_offset: 0,
                wrapper_record_index: record_index + 1,
                wrapper_reference_offset: 0,
                wrapper_class_tag: "341".to_owned().try_into().unwrap(),
                wrapper_byte_offset: 0,
                path_reference_offset: 0,
            };
            let typed_guid = typed.then(|| {
                TYPED_OCCURRENCE_PATH_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap()
            });
            DesignAssemblyOperandPath::try_new_typed(
                link,
                record_index,
                "384".to_owned().try_into().unwrap(),
                typed_guid,
                100,
                vec![{
                    let occurrence: crate::records::identity::Located<
                        crate::records::mesh::DesignRelaxedGuidText,
                    > = guid("11111111-1111-1111-1111-11111111111a", 200);
                    crate::records::identity::Located {
                        value: occurrence.value.into(),
                        offset: occurrence.offset,
                    }
                }],
                (0..4)
                    .map(|ordinal| guid("22222222-2222-2222-2222-22222222222b", 300 + ordinal))
                    .collect(),
            )
        };
        let scopes = |typed: bool, paired: bool| {
            let frames = [10, 20].map(|index| DesignAssemblyOperandFrame {
                reference_record_index: index,
                reference_offset: 0,
                transform: cadmpeg_ir::transform::Transform::identity()
                    .rows()
                    .try_into()
                    .unwrap(),
                transform_offset: 0,
            });
            let qualifiers = [11, 21].map(|index| {
                let mut path = path(index, typed).unwrap();
                if paired {
                    path = path
                        .with_occurrence_lists(vec![vec![
                            crate::records::identity::Located {
                                value: "43".to_owned().try_into().unwrap(),
                                offset: 400,
                            },
                            crate::records::identity::Located {
                                value: "33333333-3333-3333-3333-33333333333c"
                                    .to_owned()
                                    .try_into()
                                    .unwrap(),
                                offset: 410,
                            },
                        ]])
                        .unwrap();
                }
                DesignAssemblyOperandQualifier::OccurrencePath { path }
            });
            let mut scope = DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#3",
                DesignFeatureKind::Assemble,
                3,
            );
            scope
                .try_edit(|draft| {
                    draft.payload = DesignScopePayload::Assemble(Some(
                        DesignAssemblyAlignment::try_new(
                            0.0,
                            [0.0; 3],
                            Vec::new(),
                            Some(DesignAssemblyAlignmentForm::qualified(frames, qualifiers)),
                        )
                        .unwrap(),
                    ));
                })
                .unwrap();
            vec![scope]
        };
        let inserts = crate::design::components::ComponentInserts::default();
        let projection = super::project_assembly_joints(&scopes(true, false), &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            crate::test_support::loss_codes(&projection.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        let mut reference: crate::records::xref::XrefReference =
            json::from_value(cadmpeg_core::json!({
                "id":"f3d:xref:reference#0", "ordinal":0,
                "from":"root.f3d", "relative_path":"part.f3d",
                "neutron_role":"shared-role", "neutron_data":"",
                "placement_source": {
                    "stream":"f3d:Design/BulkStream.dat", "carrier_record_index":100,
                    "occurrence_guid":"11111111-1111-1111-1111-11111111111a"
                }
            }))
            .unwrap();
        let mut table = crate::xref::XrefTable {
            references: vec![reference.clone()],
            ..Default::default()
        };
        let instances = |references: &[crate::records::xref::XrefReference]| {
            references
                .iter()
                .map(|reference| {
                    let mut occurrence = cadmpeg_ir::products::Occurrence::new(
                        crate::ids::neutral_xref_occurrence_id(reference.ordinal, 0),
                        crate::xref::document_definition_id(reference.relative_path.as_str()),
                        Some(cadmpeg_ir::transform::Transform::identity()),
                    );
                    occurrence.native_ref =
                        cadmpeg_ir::native::native_record_id(reference.id.clone());
                    occurrence
                })
                .collect::<Vec<_>>()
        };
        let occurrences = instances(&table.references);
        let bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &table.references,
            &[],
            &occurrences,
            &[],
        );
        let typed_path = path(11, true).unwrap();
        let legacy_path = DesignAssemblyOperandPath::try_new(
            typed_path.link().clone(),
            11,
            "294".to_owned().try_into().unwrap(),
            typed_path.byte_offset(),
            typed_path.occurrence_guids().to_vec(),
            typed_path.identity_guids().to_vec(),
        )
        .unwrap();
        let legacy = DesignAssemblyOperandQualifier::OccurrencePath { path: legacy_path };
        let bound_operands = super::project_qualified_operands(
            [&legacy, &legacy],
            [false; 2],
            "f3d:Design/BulkStream.dat",
            &BTreeMap::new(),
            &[],
            &inserts,
            &bindings,
        )
        .unwrap();
        assert!(bound_operands.iter().all(|operand| {
            matches!(&operand.container,
                OperandContainer::Occurrence { occurrence, .. }
                if occurrence == &occurrences[0].id)
        }));
        for class_tag in ["294", "299"] {
            let path = DesignAssemblyOperandPath::try_new(
                typed_path.link().clone(),
                11,
                class_tag.to_owned().try_into().unwrap(),
                typed_path.byte_offset(),
                typed_path.occurrence_guids().to_vec(),
                typed_path.identity_guids().to_vec(),
            )
            .unwrap();
            let qualifier = DesignAssemblyOperandQualifier::OccurrencePath { path };
            let mut unresolved = scopes(true, false);
            unresolved[0]
                .try_edit(|draft| {
                    let DesignScopePayload::Assemble(Some(alignment)) = &mut draft.payload else {
                        panic!("alignment");
                    };
                    alignment.form = Some(DesignAssemblyAlignmentForm::qualified(
                        alignment.operand_frames().unwrap(),
                        [qualifier.clone(), qualifier],
                    ));
                })
                .unwrap();
            let refused = super::project_assembly_joints(&unresolved, &[], &inserts, &[]);
            assert!(refused.joints.is_empty(), "{class_tag}");
            assert_eq!(refused.losses.len(), 1);
            assert_eq!(
                refused.losses[0].code,
                crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
            );
            let bound = super::project_assembly_joints_with_paths(
                &unresolved,
                &[],
                &inserts,
                &[],
                &bindings,
            );
            assert_eq!(bound.joints.len(), 1);
            assert_eq!(
                crate::test_support::loss_codes(&bound.losses),
                [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
            );
            assert!(bound.joints[0].connectors.iter().all(|connector| {
                matches!(&connector.operand.container,
                    OperandContainer::Occurrence { occurrence, .. }
                    if occurrence == &occurrences[0].id)
            }));
        }
        let bound = super::project_assembly_joints_with_paths(
            &scopes(true, false),
            &[],
            &inserts,
            &[],
            &bindings,
        );
        assert_eq!(bound.joints.len(), 1);
        assert_eq!(
            crate::test_support::loss_codes(&bound.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );
        assert!(bound.joints[0].connectors.iter().all(|connector| {
            matches!(&connector.operand.container,
                OperandContainer::Occurrence { occurrence, .. }
                if occurrence == &occurrences[0].id)
        }));
        let mut omitted = table.references[0].clone();
        omitted.placement_source = None;
        let omitted_scopes = scopes(true, false);
        let native = crate::native::F3dNative {
            xref_references: vec![omitted.clone()],
            design_parameter_scopes: omitted_scopes.clone(),
            ..Default::default()
        };
        let restored: crate::native::F3dNative =
            json::from_value(json::to_value(native).unwrap()).unwrap();
        assert_eq!(restored.design_parameter_scopes, omitted_scopes);
        assert_eq!(restored.xref_references, [omitted]);
        let kept = instances(&restored.xref_references);
        let kept_bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &restored.xref_references,
            &[],
            &kept,
            &[],
        );
        assert!(!kept_bindings.requires_external_binding("f3d:Design/BulkStream.dat"));
        let kept_joint = super::project_assembly_joints_with_paths(
            &restored.design_parameter_scopes,
            &[],
            &inserts,
            &[],
            &kept_bindings,
        );
        assert_eq!(kept_joint.joints.len(), 1);
        assert_eq!(
            crate::test_support::loss_codes(&kept_joint.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );
        let bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &restored.xref_references,
            &[],
            &[],
            &[],
        );
        let refused = super::project_assembly_joints_with_paths(
            &restored.design_parameter_scopes,
            &[],
            &inserts,
            &[],
            &bindings,
        );
        assert!(refused.joints.is_empty());
        assert_eq!(refused.losses.len(), 1);
        assert_eq!(
            refused.losses[0].code,
            crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
        );
        let mut missing_child = restored.xref_references[0].clone();
        missing_child.id = "f3d:xref:reference#1".to_owned();
        missing_child.ordinal = 1;
        let mut with_child = table.references.clone();
        with_child.push(missing_child);
        let ancestor = instances(&table.references);
        let partial_bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &with_child,
            &[],
            &ancestor,
            &[],
        );
        let original = path(11, true).unwrap();
        let mut keys = original.occurrence_guids().to_vec();
        keys.push(crate::records::identity::Located {
            value: "99999999-9999-4999-8999-999999999999"
                .to_owned()
                .try_into()
                .unwrap(),
            offset: 200 + 4 + 2 * 36,
        });
        let project_descendant = |wrapper_record_index, bindings| {
            let mut link = original.link().clone();
            link.wrapper_record_index = wrapper_record_index;
            let path = DesignAssemblyOperandPath::try_new_typed(
                link,
                original.record_index,
                original.class_tag().clone(),
                Some(
                    TYPED_OCCURRENCE_PATH_TYPE_GUID
                        .to_owned()
                        .try_into()
                        .unwrap(),
                ),
                original.byte_offset(),
                keys.clone(),
                original.identity_guids().to_vec(),
            )
            .unwrap();
            let qualifier = DesignAssemblyOperandQualifier::OccurrencePath { path };
            super::project_qualified_operands(
                [&qualifier, &qualifier],
                [false; 2],
                "f3d:Design/BulkStream.dat",
                &BTreeMap::new(),
                &[],
                &inserts,
                bindings,
            )
        };
        let child = keys[1].value.as_str();
        for wrapper in [12, 13] {
            let continued = project_descendant(wrapper, &partial_bindings).unwrap();
            assert!(continued.iter().all(|operand| {
                matches!(
                    &operand.container,
                    OperandContainer::Occurrence { occurrence, .. }
                        if occurrence == &ancestor[0].id
                ) && operand.subelements == [child]
            }));
        }
        let no_bindings = super::super::components::paths::LocalOccurrencePaths::default();
        let external = project_descendant(13, &no_bindings).unwrap();
        assert!(external.iter().all(|operand| {
            matches!(
                &operand.container,
                OperandContainer::External { document: Some(document) }
                    if document.as_str() == original.identity_guids()[0].value.as_str()
            ) && operand.subelements == [child]
        }));

        let mut other_document = restored.xref_references[0].clone();
        other_document.id = "f3d:role-other/reference-0/occurrence-0@xref:reference#0".to_owned();
        let other_bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &[other_document],
            &[],
            &[],
            &[],
        );
        let independent = super::project_assembly_joints_with_paths(
            &restored.design_parameter_scopes,
            &[],
            &inserts,
            &[],
            &other_bindings,
        );
        assert_eq!(independent.joints.len(), 1);
        assert_eq!(
            crate::test_support::loss_codes(&independent.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );
        let validation = cadmpeg_ir::validate_neutral(&cadmpeg_ir::CadIr::empty()).unwrap();
        assert!(validation.is_ok(), "{validation:#?}");

        reference.id = "f3d:xref:reference#1".to_owned();
        reference.ordinal = 1;
        table.references.push(reference);
        let occurrences = instances(&table.references);
        let bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &table.references,
            &[],
            &occurrences,
            &[],
        );
        let refused = super::project_assembly_joints_with_paths(
            &scopes(true, false),
            &[],
            &inserts,
            &[],
            &bindings,
        );
        assert!(refused.joints.is_empty());
        assert_eq!(refused.losses.len(), 1);
        assert_eq!(
            refused.losses[0].code,
            crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
        );

        let external = path(11, true).unwrap();
        let root = DesignAssemblyOperandPath::try_new_typed(
            external.link().clone(),
            11,
            external.class_tag().clone(),
            Some(
                TYPED_OCCURRENCE_PATH_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap(),
            ),
            100,
            vec![crate::records::identity::Located {
                value: "00000000-0000-0000-0000-000000000000"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                offset: 200,
            }],
            external.identity_guids()[..2].to_vec(),
        )
        .unwrap();
        let qualifiers = [
            DesignAssemblyOperandQualifier::OccurrencePath { path: root },
            DesignAssemblyOperandQualifier::OccurrencePath { path: external },
        ];
        let operands = super::project_qualified_operands(
            qualifiers.each_ref(),
            [false; 2],
            "Design/BulkStream.dat",
            &std::collections::BTreeMap::new(),
            &[],
            &inserts,
            &super::super::components::paths::LocalOccurrencePaths::new(&[], &[], &[], &[], &[]),
        )
        .unwrap();
        assert!(matches!(operands[0].container, OperandContainer::Root));
        let mut rooted = scopes(true, false);
        rooted[0]
            .try_edit(|draft| {
                let DesignScopePayload::Assemble(Some(alignment)) = &mut draft.payload else {
                    panic!("alignment");
                };
                let frames = alignment.operand_frames().unwrap();
                alignment.form = Some(DesignAssemblyAlignmentForm::qualified(
                    frames,
                    qualifiers.clone(),
                ));
            })
            .unwrap();
        let projection = super::project_assembly_joints(&rooted, &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            projection.losses[0].code,
            crate::loss::F3dLossCode::AssemblyRootPathIdentitiesNative.kind()
        );

        // Occurrence identity pairs keep the joint and say it with a loss.
        let projection = super::project_assembly_joints(&scopes(true, true), &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            projection
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [
                crate::loss::F3dLossCode::AssemblyOperandPathPairsNative.kind(),
                crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind(),
            ]
        );

        // A stored frame sense is the neutral joint's frame sense.
        let mut sensed = scopes(true, false);
        sensed[0]
            .try_edit(|draft| {
                if let DesignScopePayload::Assemble(Some(alignment)) = &mut draft.payload {
                    alignment.frame_sense =
                        Some(crate::records::feature::assembly::DesignJointFrameSense::Opposed);
                }
            })
            .unwrap();
        let projection = super::project_assembly_joints(&sensed, &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            projection.joints[0].sense,
            Some(crate::records::feature::assembly::DesignJointFrameSense::Opposed)
        );
        assert_eq!(
            crate::test_support::loss_codes(&projection.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        // A rigid group's members after its first two each tie to its first
        // member, and every joint names the group's scope.
        let member =
            |qualifier| crate::records::feature::assembly::DesignQualifiedAssemblyOperand {
                frame: DesignAssemblyOperandFrame {
                    reference_record_index: 30,
                    reference_offset: 0,
                    transform: cadmpeg_ir::transform::Transform::identity()
                        .rows()
                        .try_into()
                        .unwrap(),
                    transform_offset: 0,
                },
                qualifier,
            };
        let grouped = |paired: bool, members: Vec<_>| {
            let mut group = scopes(true, paired);
            group[0]
                .try_edit(|draft| {
                    if let DesignScopePayload::Assemble(Some(alignment)) = &mut draft.payload {
                        alignment.additional_members = members;
                    }
                })
                .unwrap();
            group
        };
        let third = || {
            member(DesignAssemblyOperandQualifier::OccurrencePath {
                path: path(31, true).unwrap(),
            })
        };
        let group = grouped(false, vec![third()]);
        let projection = super::project_assembly_joints(&group, &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 2);
        assert!(projection
            .joints
            .iter()
            .all(|joint| joint.scope == group[0].id));
        assert_ne!(projection.joints[0].id, projection.joints[1].id);
        assert_eq!(
            crate::test_support::loss_codes(&projection.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        // The pairs loss counts each projected joint whose paths carry pairs.
        let projection =
            super::project_assembly_joints(&grouped(true, vec![third()]), &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 2);
        let [loss, activation] = projection.losses.as_slice() else {
            panic!("one pairs loss and one activation loss");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::AssemblyOperandPathPairsNative.kind()
        );
        assert!(loss.message.starts_with("2 projected"));
        assert_eq!(
            activation.code,
            crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()
        );
        assert!(activation.message.starts_with("2 projected"));

        // A member whose operand does not project is counted on its own, and
        // the group's other joints still project.
        let unresolved = member(DesignAssemblyOperandQualifier::JointOrigin {
            scope_record_index: 99,
            class_tag: "300".to_owned().try_into().unwrap(),
            byte_offset: 0,
            paired_class_tag: "301".to_owned().try_into().unwrap(),
            paired_byte_offset: 0,
        });
        let projection = super::project_assembly_joints(
            &grouped(false, vec![unresolved, third()]),
            &[],
            &inserts,
            &[],
        );
        assert_eq!(projection.joints.len(), 2);
        let [loss, activation] = projection.losses.as_slice() else {
            panic!("one unprojected-member loss and one activation loss");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
        );
        assert!(loss.message.starts_with("1 rigid group member(s)"));
        assert_eq!(
            activation.code,
            crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()
        );
        assert!(activation.message.starts_with("2 projected"));

        let mut null_member = third();
        null_member.frame.reference_record_index = 30;
        null_member.frame.reference_offset = 7;
        assert!(super::null_construction_operand(&null_member));
        let mut null_group = grouped(false, vec![null_member.clone(), null_member]);
        null_group[0]
            .try_edit(|draft| {
                crate::design::test_support::lengthen_scope_frame(draft, 279);
                draft.reference_count_offset = 175;
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated(Vec::new());
                draft.layout_fixture_references();
                draft.feature_ordinal_offset = 203;
                let DesignScopePayload::Assemble(alignment) = &draft.payload else {
                    panic!("alignment")
                };
                draft.payload = DesignScopePayload::AsBuilt(alignment.clone());
            })
            .unwrap();
        assert!(super::rigid_as_built_scope(&null_group[0]));
        let projection = super::project_assembly_joints(&null_group, &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        let [loss] = projection.losses.as_slice() else {
            panic!("one member loss")
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
        );
        assert_eq!(loss.message, "2 rigid group member(s) have native locators and no assembly joint: their operands or connector frames cannot form its pair.");
        let occurrences = instances(&table.references[..1]);
        let bindings = super::super::components::paths::LocalOccurrencePaths::new(
            &[],
            &table.references[..1],
            &[],
            &occurrences,
            &[],
        );
        null_group[0]
            .try_edit(|draft| {
                let DesignScopePayload::AsBuilt(Some(alignment)) = &mut draft.payload else {
                    panic!("rigid group alignment");
                };
                let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = &mut alignment.form
                else {
                    panic!("qualified group operands");
                };
                for (ordinal, operand) in operands
                    .iter_mut()
                    .chain(&mut alignment.additional_members)
                    .enumerate()
                {
                    let shift = f64::from(u32::try_from(ordinal).unwrap());
                    operand.frame.transform = [
                        [0.0, -1.0, 0.0, 2.0 + shift],
                        [1.0, 0.0, 0.0, 4.0 + shift],
                        [0.0, 0.0, 1.0, 6.0 + shift],
                        [0.0, 0.0, 0.0, 1.0],
                    ]
                    .try_into()
                    .unwrap();
                }
            })
            .unwrap();
        let projection =
            super::project_assembly_joints_with_paths(&null_group, &[], &inserts, &[], &bindings);
        assert_eq!(projection.joints.len(), 3);
        assert!(projection.losses.is_empty());
        for (ordinal, joint) in projection.joints.iter().enumerate() {
            assert_eq!(
                joint.sense,
                Some(crate::records::feature::assembly::DesignJointFrameSense::Aligned)
            );
            let frames = joint
                .connectors
                .iter()
                .map(|connector| connector.frame.rows())
                .collect::<Vec<_>>();
            assert_eq!(
                frames[0],
                [
                    [0.0, -1.0, 0.0, 20.0],
                    [1.0, 0.0, 0.0, 40.0],
                    [0.0, 0.0, 1.0, 60.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
            );
            let shift = 10.0 * f64::from(u32::try_from(ordinal + 1).unwrap());
            assert_eq!(
                frames[1],
                [
                    [0.0, -1.0, 0.0, 20.0 + shift],
                    [1.0, 0.0, 0.0, 40.0 + shift],
                    [0.0, 0.0, 1.0, 60.0 + shift],
                    [0.0, 0.0, 0.0, 1.0],
                ]
            );
        }
        assert!(projection
            .joints
            .iter()
            .all(|joint| joint.connectors.iter().all(|connector| {
                matches!(
                    connector.operand.container,
                    OperandContainer::Occurrence { .. }
                )
            })));
        let local = crate::records::feature::assembly_features::DesignComponentOccurrence::try_new(
            crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "f3d:Design/BulkStream.dat:design-component-occurrence#100".into(),
                class_tag: "380".to_owned().try_into().unwrap(),
                record_index: 100,
                byte_offset: 0,
                component_record_index: 200,
                component_guid: "22222222-2222-2222-2222-22222222222b".to_owned().try_into().unwrap(),
                occurrence_guid: "11111111-1111-1111-1111-11111111111a".to_owned().try_into().unwrap(),
                placement: crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                owner_entity: 0,
            },
        ).unwrap();
        let projection = super::project_assembly_joints(&null_group, &[local], &inserts, &[]);
        assert_eq!(projection.joints.len(), 3);
        assert!(projection.losses.is_empty());

        // The class tag alone admits no external path and no untyped arity.
        assert!(path(11, false).is_err());
    }

    #[test]
    fn joint_placed_identity_occurrences_count_each_inserted_design_once() {
        let occurrence = |id: &str, scope: &str| -> cadmpeg_ir::products::Occurrence {
            let prototype = if scope == "external" {
                crate::xref::document_definition_id(&format!("{id}.f3d"))
            } else {
                cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:product_definition#1")
                    .unwrap()
            };
            cadmpeg_ir::products::Occurrence::new(
                cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{id}")).unwrap(),
                prototype,
                Some(cadmpeg_ir::transform::Transform::identity()),
            )
        };
        let occurrences = [
            occurrence("xref-0-0", "external"),
            occurrence("xref-1-0", "external"),
            occurrence("local", "local"),
        ];
        let external = OperandContainer::External {
            document: NonBlankString::new("7b14bb25-3d8a-422c-9b0c-0805a6ef037c"),
        };
        let named = OperandContainer::Occurrence {
            occurrence: occurrences[1].id.clone(),
            occurrence_path: Vec::new(),
        };
        let missing = OperandContainer::External { document: None };
        assert_eq!(
            super::joint_placed_identity_occurrences(&occurrences, [&missing, &missing]),
            0
        );
        assert_eq!(
            super::joint_placed_identity_occurrences(&occurrences, [&missing, &named]),
            1
        );
        // One inserted design named twice accounts for one occurrence.
        assert_eq!(
            super::joint_placed_identity_occurrences(&occurrences, [&external, &external]),
            1
        );
        assert_eq!(
            super::joint_placed_identity_occurrences(&occurrences, [&named]),
            1
        );
        assert_eq!(
            super::joint_placed_identity_occurrences(&occurrences, [&named, &external]),
            2
        );
        assert_eq!(
            super::joint_placed_identity_occurrences(&occurrences, []),
            0
        );
        assert_eq!(
            super::joint_placed_occurrence_loss(1).map(|loss| loss.code),
            Some(crate::loss::F3dLossCode::JointPlacedOccurrenceUnsolved.kind())
        );
        assert!(super::joint_placed_occurrence_loss(0).is_none());
    }

    #[test]
    fn placed_occurrences_leave_the_joint_placed_count() {
        use crate::loss::F3dLossCode;
        let other = F3dLossCode::AssemblyRootPathIdentitiesNative.note("1 scope");
        let notes = |count| {
            vec![
                other.clone(),
                super::joint_placed_occurrence_loss(count).unwrap(),
            ]
        };
        let mut losses = notes(3);
        super::release_joint_placed(&mut losses, 0);
        assert_eq!(losses, notes(3));
        super::release_joint_placed(&mut losses, 2);
        assert_eq!(losses, notes(1));
        // A count that reaches zero removes the note and keeps the others.
        super::release_joint_placed(&mut losses, 4);
        assert_eq!(losses, std::slice::from_ref(&other));
        super::release_joint_placed(&mut losses, 1);
        assert_eq!(losses, [other]);
    }

    #[test]
    fn joint_motion_selects_the_projected_joint_kind() {
        use crate::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
            },
            joint_motion::{DesignJointLimitLanes, DesignJointMotion},
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let mut scopes = Vec::new();
        for index in [1, 2] {
            let mut scope = DesignParameterScope::empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{index}"),
                DesignFeatureKind::JointOrigin,
                index,
            );
            scope.with_joint_origin_transform(
                crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            );
            scopes.push(scope);
        }
        // The second connector sits 1 cm up its operand's own z axis.
        let frames = [1, 2].map(|index| {
            let mut rows = cadmpeg_ir::transform::Transform::identity().rows();
            rows[2][3] = if index == 2 { 1.0 } else { 0.0 };
            DesignAssemblyOperandFrame {
                reference_record_index: index,
                reference_offset: 0,
                transform: rows.try_into().unwrap(),
                transform_offset: 0,
            }
        });
        let qualifiers =
            [1, 2].map(
                |scope_record_index| DesignAssemblyOperandQualifier::AxialTarget {
                    target: DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
                        scope_record_index,
                    },
                },
            );
        // The joint record is 9; its Assemble scope is 10.
        let assemble = |angle| {
            let mut scope = DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#10",
                DesignFeatureKind::Assemble,
                10,
            );
            scope
                .try_edit(|draft| {
                    draft.payload = DesignScopePayload::Assemble(Some(
                        DesignAssemblyAlignment::try_new(
                            angle,
                            [0.0; 3],
                            Vec::new(),
                            Some(DesignAssemblyAlignmentForm::qualified(
                                frames.clone(),
                                qualifiers.clone(),
                            )),
                        )
                        .unwrap(),
                    ));
                })
                .unwrap();
            scope
        };
        scopes.push(assemble(0.0));
        let motion = |codes: &[u32], flags: [u8; 2]| DesignJointMotion {
            id: "f3d:Design/BulkStream.dat:design-joint-motion#900".into(),
            activation: None,
            joint_record_index: 9,
            joint_byte_offset: 800,
            motion_record_index: 20,
            motion_byte_offset: 900,
            freedoms: codes
                .iter()
                .map(|code| crate::records::identity::Located {
                    value: *code,
                    offset: 950,
                })
                .collect(),
            entry_words: Vec::new(),
            lane_limits: Vec::new(),
            lanes_malformed: false,
            limits: Some(DesignJointLimitLanes {
                flags_offset: 811,
                first_flag: flags[0],
                second_flag: flags[1],
                maximum: 0.5,
                minimum: -0.25,
                values_offset: 823,
                rest: None,
                rest_malformed: false,
            }),
        };
        let project = |motions: &[DesignJointMotion]| {
            super::project_assembly_joints(
                &scopes,
                &[],
                &crate::design::components::ComponentInserts::default(),
                motions,
            )
        };
        let kind = |projection: &super::AssemblyJointProjection| match projection.joints[0].form {
            JointForm::Fixed { .. } => "fixed",
            JointForm::Revolute { .. } => "revolute",
            JointForm::Slider { .. } => "slider",
            JointForm::Cylindrical { .. } => "cylindrical",
            JointForm::Ball => "ball",
            JointForm::Gears { .. } => "gears",
        };

        let rigid = project(&[]);
        assert_eq!(kind(&rigid), "fixed");
        // Connector frames stay in their operand's own space, in millimetres.
        let [first, second] = rigid.joints[0]
            .connectors
            .each_ref()
            .map(|connector| connector.frame.rows()[2][3]);
        assert_eq!([first, second], [0.0, 10.0]);

        let revolute = project(&[motion(&[2], [1, 1])]);
        assert_eq!(kind(&revolute), "revolute");
        assert_eq!(
            crate::test_support::loss_codes(&revolute.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        for code in [1, 2, 6, 8] {
            let mut zero_lane = motion(&[code], [1, 1]);
            zero_lane.entry_words.push(
                crate::records::feature::joint_motion::DesignJointFreedomWord {
                    word: 1,
                    zero_second_value: true,
                    value: Some(0.0),
                },
            );
            let projected = project(&[zero_lane]);
            if matches!(code, 6 | 8) {
                assert_eq!(kind(&projected), "slider");
                let mut expected = Vec::new();
                if code == 6 {
                    expected.push(crate::loss::F3dLossCode::AssemblyJointSlideAxisAssumed.kind());
                }
                expected.push(crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind());
                assert_eq!(crate::test_support::loss_codes(&projected.losses), expected);
            } else {
                assert_eq!(kind(&projected), "revolute");
                assert_eq!(
                    projected
                        .losses
                        .iter()
                        .map(|loss| loss.code.clone())
                        .collect::<Vec<_>>(),
                    [
                        crate::loss::F3dLossCode::AssemblyJointAngularLimitsNative.kind(),
                        crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind(),
                    ]
                );
            }
        }

        // Rotation about local y turns each connector frame so y becomes z.
        let turned = project(&[motion(&[1], [0, 0])]);
        assert_eq!(kind(&turned), "revolute");
        let frame = turned.joints[0].connectors[0].frame.rows();
        assert_eq!(frame[1][2], 1.0);
        assert_eq!(frame[2][1], -1.0);

        // Translation along local x turns each connector frame so x becomes z.
        let slid = project(&[motion(&[6], [0, 0])]);
        assert_eq!(kind(&slid), "slider");
        let frame = slid.joints[0].connectors[0].frame.rows();
        assert_eq!([frame[0][2], frame[1][0], frame[2][1]], [1.0, 1.0, 1.0]);

        let slide_axis = crate::loss::F3dLossCode::AssemblyJointSlideAxisAssumed.kind();
        assert_eq!(
            slid.losses
                .iter()
                .filter(|loss| loss.code == slide_axis)
                .count(),
            1
        );
        for code in [1, 2, 8] {
            assert!(project(&[motion(&[code], [0, 0])])
                .losses
                .iter()
                .all(|loss| loss.code != slide_axis));
        }

        assert_eq!(kind(&project(&[motion(&[8], [0, 0])])), "slider");
        let limited = project(&[motion(&[8], [1, 1])]);
        assert_eq!(kind(&limited), "slider");
        assert_eq!(
            crate::test_support::loss_codes(&limited.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        let stated = |suppressed: bool, locked: bool, light_bulb: bool| {
            let flag = |value, offset| crate::records::identity::Located { value, offset };
            let mut stated = motion(&[2], [1, 1]);
            stated.activation = Some(
                crate::records::feature::joint_motion::DesignJointActivation {
                    locked: flag(locked, 933),
                    suppressed: flag(suppressed, 974),
                    light_bulb: flag(light_bulb, 979),
                },
            );
            crate::test_support::loss_codes(&project(&[stated]).losses)
        };
        assert!(stated(false, false, true).is_empty());
        for (suppressed, locked, light_bulb) in [
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ] {
            assert_eq!(
                stated(suppressed, locked, light_bulb),
                [crate::loss::F3dLossCode::AssemblyJointStateNative.kind()]
            );
        }

        // Below the design depth, where no joint feature states it, an enabled
        // rest is charged; a rest value without the flag is not reported.
        let resting = |flag: u8| {
            let mut resting = motion(&[1], [1, 1]);
            if let Some(lanes) = resting.limits.as_mut() {
                lanes.rest = Some(crate::records::feature::joint_motion::DesignJointRest {
                    flag,
                    value: 0.25,
                });
            }
            project(&[resting])
        };
        let activation = crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind();
        let at = |mut projection: super::AssemblyJointProjection, depth| {
            let mut codes = crate::test_support::loss_codes(&projection.take_losses(depth));
            codes.retain(|code| *code != activation);
            codes
        };
        let rest = crate::loss::F3dLossCode::AssemblyJointRestUnprojected.kind();
        assert_eq!(kind(&resting(1)), "revolute");
        assert_eq!(at(resting(1), DecodeDepth::Geometry), [rest]);
        assert!(at(resting(1), DecodeDepth::Design).is_empty());
        assert!(at(resting(0), DecodeDepth::Geometry).is_empty());

        // An angled slider is a fixed assembly joint and a slider joint feature.
        let mut angled = scopes.clone();
        angled[2] = assemble(0.25);
        let inserts = crate::design::components::ComponentInserts::default();
        let angled =
            || super::project_assembly_joints(&angled, &[], &inserts, &[motion(&[8], [0, 0])]);
        let undecoded = crate::loss::F3dLossCode::AssemblyJointMotionUndecoded.kind();
        assert_eq!(kind(&angled()), "fixed");
        assert_eq!(at(angled(), DecodeDepth::Geometry), [undecoded]);
        assert!(at(angled(), DecodeDepth::Design).is_empty());

        // A rigid group is fixed: one whose joint record states a freedom is
        // left unprojected.
        let rigid_scopes = {
            let mut rigid_scopes = scopes.clone();
            let group = rigid_scopes.last_mut().unwrap();
            group
                .try_edit(|draft| {
                    let DesignScopePayload::Assemble(alignment) = &draft.payload else {
                        panic!("an Assemble payload");
                    };
                    draft.payload = DesignScopePayload::AsBuilt(alignment.clone());
                    crate::design::test_support::lengthen_scope_frame(draft, 257);
                    draft.reference_count_offset = draft.byte_offset + 153;
                    draft.reference_members =
                        crate::records::identity::ReferenceRun::unlocated(Vec::new());
                    draft.layout_fixture_references();
                    draft.feature_ordinal_offset = draft.paired_byte_offset - 76;
                })
                .unwrap();
            rigid_scopes
        };
        let mut unresolved = rigid_scopes.clone();
        unresolved
            .last_mut()
            .unwrap()
            .try_edit(|draft| {
                draft.payload = DesignScopePayload::AsBuilt(None);
            })
            .unwrap();
        let projection = super::project_assembly_joints(
            &unresolved,
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[],
        );
        assert!(projection.joints.is_empty());
        assert_eq!(
            projection.losses[0].code,
            crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
        );
        let project_rigid = |motions: &[DesignJointMotion]| {
            super::project_assembly_joints(
                &rigid_scopes,
                &[],
                &crate::design::components::ComponentInserts::default(),
                motions,
            )
        };
        assert_eq!(kind(&project_rigid(&[motion(&[], [0, 0])])), "fixed");
        let freed = project_rigid(&[motion(&[2], [0, 0])]);
        assert!(freed.joints.is_empty());
        assert_eq!(
            freed
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()]
        );

        // Unconfirmed codes and one-sided flags stay fixed.
        for undecoded in [
            motion(&[0], [0, 0]),
            motion(&[2, 7], [0, 0]),
            motion(&[2], [1, 0]),
            motion(&[8], [0, 1]),
            // Readable lanes of a record with a malformed lane: code `2`
            // alone would be revolute.
            DesignJointMotion {
                lanes_malformed: true,
                ..motion(&[2], [0, 0])
            },
        ] {
            let mut projection = project(&[undecoded]);
            assert_eq!(kind(&projection), "fixed");
            assert_eq!(
                crate::test_support::loss_codes(&projection.take_losses(DecodeDepth::Geometry)),
                [
                    crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind(),
                    crate::loss::F3dLossCode::AssemblyJointMotionUndecoded.kind(),
                ]
            );
        }
    }

    #[test]
    fn a_wide_scope_without_operand_qualifiers_is_an_unprojected_joint() {
        use crate::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
            },
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let frames = [17, 45].map(|index| DesignAssemblyOperandFrame {
            reference_record_index: index,
            reference_offset: 0,
            transform: cadmpeg_ir::transform::Transform::identity()
                .rows()
                .try_into()
                .unwrap(),
            transform_offset: 0,
        });
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
            DesignFeatureKind::Assemble,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.frame_length = 806;
                draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
                draft.payload = DesignScopePayload::Assemble(Some(
                    DesignAssemblyAlignment::try_new(
                        0.0,
                        [0.0; 3],
                        Vec::new(),
                        Some(DesignAssemblyAlignmentForm::Frames { frames }),
                    )
                    .unwrap(),
                ));
            })
            .unwrap();
        let projection = super::project_assembly_joints(
            &[scope],
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[],
        );
        assert!(projection.joints.is_empty());
        assert_eq!(
            projection
                .losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()]
        );
    }

    #[test]
    fn affine_projection_rejects_nonfinite_cadir_coefficients() {
        let mut transform = cadmpeg_ir::transform::Transform::identity().rows();
        transform[0][0] = f64::NAN;
        assert!(matches!(
            crate::design::components::neutral_transform(transform),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn affine_projection_rejects_translation_overflow() {
        let mut transform = cadmpeg_ir::transform::Transform::identity().rows();
        transform[0][3] = f64::MAX;
        assert!(matches!(
            crate::design::components::neutral_transform(transform),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn assembly_frame_conversion_scales_only_translation() {
        let transform = [
            [0.0, -1.0, 0.0, 1.25],
            [1.0, 0.0, 0.0, -2.5],
            [0.0, 0.0, 1.0, 3.75],
            [0.0, 0.0, 0.0, 1.0],
        ];
        assert_eq!(
            crate::design::components::neutral_transform(transform)
                .unwrap()
                .rows(),
            [
                [0.0, -1.0, 0.0, 12.5],
                [1.0, 0.0, 0.0, -25.0],
                [0.0, 0.0, 1.0, 37.5],
                [0.0, 0.0, 0.0, 1.0],
            ]
        );
    }

    #[test]
    fn legacy_as_built_421_generation_map_is_exact() {
        for (
            scope_class,
            scope_paired_class,
            owner_class,
            owner_paired_class,
            frame_class,
            frame_paired_class,
            frame_length,
            matrix_prefix,
            matrix_offset,
            limit_kind,
            reverse_limit_order,
        ) in [
            (
                "364",
                "272",
                "293",
                "272",
                "376",
                "272",
                389,
                45,
                49,
                DesignAssemblyLimitKind::Angular,
                false,
            ),
            (
                "420",
                "262",
                "378",
                "262",
                "327",
                "262",
                390,
                46,
                50,
                DesignAssemblyLimitKind::Linear,
                true,
            ),
            (
                "417",
                "263",
                "318",
                "263",
                "448",
                "263",
                390,
                46,
                50,
                DesignAssemblyLimitKind::Linear,
                true,
            ),
            (
                "457",
                "258",
                "418",
                "258",
                "297",
                "258",
                385,
                45,
                49,
                DesignAssemblyLimitKind::Linear,
                false,
            ),
        ] {
            let generation =
                super::legacy_as_built_421_generation(421, scope_class, scope_paired_class)
                    .expect("generation is admitted");
            assert_eq!(generation.owner_class_tag(), owner_class);
            assert_eq!(generation.owner_paired_class_tag(), owner_paired_class);
            assert_eq!(generation.frame_class_tag(), frame_class);
            assert_eq!(generation.frame_paired_class_tag(), frame_paired_class);
            assert_eq!(generation.frame_length(), frame_length);
            assert_eq!(generation.matrix_prefix(), matrix_prefix);
            assert_eq!(generation.matrix_offset(), matrix_offset);
            assert_eq!(generation.limit_kind(), limit_kind);
            assert_eq!(generation.reverse_limit_order(), reverse_limit_order);
        }
        assert!(super::legacy_as_built_421_generation(420, "364", "272").is_none());
        assert!(super::legacy_as_built_421_generation(421, "364", "262").is_none());
        assert!(super::legacy_as_built_421_generation(421, "999", "272").is_none());
    }

    #[test]
    fn alignment_lane_bounds_require_the_exact_frame_and_owner_count() {
        for (frame_length, owner_count, expected) in [
            (
                u64_from_index(crate::layout::assembly_class_388_266_scope_968::LEN),
                28,
                (4, 8),
            ),
            (
                u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN),
                20,
                (8, 12),
            ),
            (627, 4, (0, 4)),
            (633, 4, (0, 4)),
            (637, 4, (0, 4)),
            (692, 4, (0, 4)),
            (604, 8, (4, 8)),
            (732, 8, (4, 8)),
            (744, 8, (4, 8)),
            (748, 8, (4, 8)),
            (705, 6, (4, 6)),
            (806, 4, (0, 4)),
            (850, 6, (0, 4)),
            (861, 4, (0, 4)),
            (945, 4, (0, 4)),
            (671, 6, (4, 6)),
            (772, 10, (8, 10)),
        ] {
            assert_eq!(
                super::AssemblyScopeGeneration::new(frame_length, "", "")
                    .alignment_lane_bounds(owner_count),
                Some(expected)
            );
        }
        for (frame_length, locators) in [(806, [534, 545]), (850, [556, 567]), (861, [534, 545])] {
            assert_eq!(
                super::AssemblyScopeGeneration::new(frame_length, "", "")
                    .operand_path_locator_offsets(),
                Some(locators)
            );
        }
        for (frame_length, owner_count) in [(627, 6), (732, 6), (705, 8), (772, 8), (604, 4)] {
            assert_eq!(
                super::AssemblyScopeGeneration::new(frame_length, "", "")
                    .alignment_lane_bounds(owner_count),
                None
            );
        }
        for (class_tag, paired_class_tag) in [("283", "264"), ("347", "260")] {
            for owner_count in [12, 14, 16, 20, 22, 36, 38, 44, 60] {
                assert_eq!(
                    super::AssemblyScopeGeneration::new(
                        800 + u64_from_index(owner_count),
                        class_tag,
                        paired_class_tag
                    )
                    .alignment_lane_bounds(owner_count),
                    Some((8, 12))
                );
            }
            for owner_count in [0, 10, 13, 15] {
                assert_eq!(
                    super::AssemblyScopeGeneration::new(
                        800 + u64_from_index(owner_count),
                        class_tag,
                        paired_class_tag
                    )
                    .alignment_lane_bounds(owner_count),
                    None
                );
            }
        }
        assert_eq!(
            super::AssemblyScopeGeneration::new(869, "283", "260").alignment_lane_bounds(12),
            None
        );
    }

    #[test]
    fn operand_path_locator_offsets_follow_the_frame_layout() {
        let class_388_length = u64_from_index(crate::layout::assembly_class_388_266_scope_968::LEN);
        assert_eq!(
            super::AssemblyScopeGeneration::new(class_388_length, "388", "266")
                .operand_path_locator_offsets(),
            Some([366, 377])
        );
        for frame_length in [627, 637, 692, 748] {
            assert_eq!(
                super::AssemblyScopeGeneration::new(frame_length, "", "")
                    .operand_path_locator_offsets(),
                Some([366, 377])
            );
        }
        for frame_length in [633, 732, 744] {
            assert_eq!(
                super::AssemblyScopeGeneration::new(frame_length, "", "")
                    .operand_path_locator_offsets(),
                Some([362, 373])
            );
        }
        assert_eq!(
            super::AssemblyScopeGeneration::new(671, "406", "261").operand_path_locator_offsets(),
            Some([388, 399])
        );
        for frame_length in [604, 705, 772] {
            assert_eq!(
                super::AssemblyScopeGeneration::new(frame_length, "", "")
                    .operand_path_locator_offsets(),
                None
            );
        }
        assert_eq!(
            super::AssemblyScopeGeneration::new(869, "283", "264").operand_path_locator_offsets(),
            Some([366, 377])
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(843, "347", "260").operand_path_locator_offsets(),
            Some([366, 377])
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(869, "283", "260").operand_path_locator_offsets(),
            None
        );
    }

    #[test]
    fn operand_frames_are_scoped_by_class_pair() {
        assert_eq!(
            super::AssemblyScopeGeneration::new(
                u64_from_index(crate::layout::assembly_class_388_266_scope_968::LEN),
                "388",
                "266"
            )
            .operand_frame_variant(),
            Some(super::AssemblyOperandFrameVariant::LegacyClass388)
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(
                u64_from_index(crate::layout::assembly_class_388_266_scope_968::LEN),
                "388",
                "258"
            )
            .operand_frame_variant(),
            None
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(
                u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN),
                "383",
                "258"
            )
            .operand_frame_variant(),
            Some(super::AssemblyOperandFrameVariant::Standard)
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(
                u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN),
                "383",
                "261"
            )
            .operand_frame_variant(),
            None
        );
        assert!(super::legacy_class_383_258_scope(
            u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN),
            "383",
            "258"
        ));
        assert!(!super::legacy_class_383_258_scope(
            u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN) - 1,
            "383",
            "258"
        ));
        assert_eq!(
            super::AssemblyScopeGeneration::new(744, "430", "262").operand_frame_variant(),
            Some(super::AssemblyOperandFrameVariant::Compact)
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(748, "430", "262").operand_frame_variant(),
            Some(super::AssemblyOperandFrameVariant::Standard)
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(671, "406", "261").operand_frame_variant(),
            Some(super::AssemblyOperandFrameVariant::Standard)
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(671, "406", "258").operand_frame_variant(),
            None
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(671, "430", "261").operand_frame_variant(),
            None
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(744, "327", "262").operand_frame_variant(),
            None
        );
        assert_eq!(
            super::AssemblyScopeGeneration::new(748, "430", "261").operand_frame_variant(),
            None
        );
    }

    fn joint_origin_scope(record_index: u32, translation_x: f64) -> DesignParameterScope {
        let mut scope = DesignParameterScope::empty(
            &format!("f3d:Design/BulkStream.dat:joint-origin#{record_index}"),
            crate::records::feature::scope::DesignFeatureKind::JointOrigin,
            record_index,
        );
        scope.with_joint_origin_transform(
            [
                [1.0, 0.0, 0.0, translation_x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        );
        scope
    }

    #[test]
    fn axial_operands_project_component_and_document_root_qualifiers() {
        let mut component_scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:component-insert#200",
            crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
            200,
        );
        if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(slot) =
            component_scope.payload_mut()
        {
            slot.construction = Some(
                crate::records::feature::assembly_features::DesignComponentInsertConstruction {
                    relation_record_index: 201,
                    carrier_record_index: 202,
                    occurrence_identity: None,
                    neutron_role: "component-role".into(),
                    neutron_role_offset: 0,
                    occurrence_key: None,
                    placement: None,
                },
            );
        }
        let origin_scope = joint_origin_scope(80, 0.0);
        let targets = [
            DesignAssemblyAxialOperandTarget::ComponentInsertOccurrence {
                component_insert_scope_record_index: 200,
                construction_record_index: 70,
                construction_class_tag: crate::records::references::DesignClassTag::try_from(
                    "305".to_owned(),
                )
                .unwrap(),
                construction_byte_offset: 1_300,
                construction_transform_offset: 1_348,
                axis_record_index_offsets: [1_493, 1_509],
                construction_paired_class_tag:
                    crate::records::references::DesignClassTag::try_from("261".to_owned()).unwrap(),
                construction_paired_byte_offset: 1_680,
                selectors: Box::new([selector(), second_selector()]),
            },
            DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
                scope_record_index: 80,
            },
        ];

        let qualifiers =
            targets.map(|target| DesignAssemblyOperandQualifier::AxialTarget { target });
        let scopes = vec![component_scope.clone(), origin_scope.clone()];
        let inserts = crate::design::components::ComponentInserts::decide(
            &scopes,
            &crate::design::test_support::synthetic_feature_timelines(std::slice::from_ref(
                &component_scope,
            )),
            &[],
        );
        let project =
            |scopes: &[DesignParameterScope],
             inserts: &crate::design::components::ComponentInserts| {
                super::project_qualified_operands(
                    qualifiers.each_ref(),
                    [false; 2],
                    "f3d:Design/BulkStream.dat",
                    &BTreeMap::new(),
                    scopes,
                    inserts,
                    &crate::design::components::paths::LocalOccurrencePaths::default(),
                )
            };
        let operands = project(&scopes, &inserts).expect("complete axial operands");

        assert_eq!(
            operands[0].container,
            OperandContainer::Occurrence {
                occurrence: crate::ids::neutral_component_insert_occurrence_id(&component_scope),
                occurrence_path: Vec::new(),
            }
        );
        assert!(operands[0]
            .object
            .starts_with("f3d:feature-input:connector#"));
        assert_eq!(operands[1].container, OperandContainer::Root);
        assert_eq!(
            operands[1].object,
            crate::ids::neutral_feature_id(&origin_scope).as_str()
        );

        assert!(
            project(
                &scopes,
                &crate::design::components::ComponentInserts::default()
            )
            .is_none(),
            "an insert without a projected occurrence is no operand"
        );
        let unframed = [component_scope, joint_origin_scope(80, 1.0e308)];
        assert!(
            project(&unframed, &inserts).is_none(),
            "a JointOrigin whose frame does not project is no operand"
        );
    }

    #[test]
    fn axial_connector_identity_excludes_axis_specific_occurrence_references() {
        let first = selector();
        let mut second = first.clone();
        second.occurrence_reference += 1;
        second.occurrence_reference_offset += 100;
        second.selector_asset_id = second
            .selector_asset_id
            .as_str()
            .to_ascii_uppercase()
            .try_into()
            .expect("GUID");
        second.selector_context_id = second
            .selector_context_id
            .as_str()
            .to_ascii_uppercase()
            .try_into()
            .expect("GUID");
        second.external_asset_id = second
            .external_asset_id
            .as_str()
            .to_ascii_uppercase()
            .try_into()
            .expect("GUID");
        assert!(first.selects_same_object(&second));
        assert_eq!(
            crate::ids::neutral_assembly_axial_object_id(&first),
            crate::ids::neutral_assembly_axial_object_id(&second)
        );

        second.external_object_reference += 1;
        assert_ne!(
            crate::ids::neutral_assembly_axial_object_id(&first),
            crate::ids::neutral_assembly_axial_object_id(&second)
        );
    }
}
