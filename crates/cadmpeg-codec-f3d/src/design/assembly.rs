// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod motion_link;
pub(crate) mod rigid_group_poses;
pub(crate) mod separate_joint;

use cadmpeg_core::decode::u64_from_index;

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::shared::JointMotion;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design::components::ComponentInserts;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::feature::{
    assembly::{
        DesignAssemblyAlignment, DesignAssemblyAxialOperandTarget, DesignAssemblyLimitKind,
        DesignAssemblyOperandFrame, DesignAssemblyOperandPath, DesignAssemblyOperandQualifier,
    },
    assembly_features::DesignComponentOccurrence,
    scope::DesignParameterScope,
    scope_joint::{
        Connector, JointForm, Operand, OperandContainer, ScopeJoint, ScopeLimits, ScopeMotion,
    },
    scope_layout::RigidGroupLayout,
};
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssemblyOperandFrameVariant {
    Standard,
    /// The standard operand frames in a scope whose reference table has no
    /// fixed length.
    VariableReference,
    LegacyClass383,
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
    pub(crate) fn is_wide_family(self) -> bool {
        matches!(self, Self::Wide | Self::CompactWide)
    }

    /// The offsets of the first operand reference and transform and of the
    /// second operand reference and transform.
    pub(crate) fn frame_offsets(self) -> [usize; 4] {
        use crate::layout::assembly_compact_wide_scope as compact_wide;
        match self {
            Self::Standard
            | Self::VariableReference
            | Self::LegacyClass383
            | Self::LegacyClass388 => [28, 40, 168, 180],
            Self::Compact => [24, 36, 164, 176],
            Self::Axial => [28, 39, 167, 178],
            Self::Wide => [37, 55, 259, 277],
            Self::CompactWide => [
                compact_wide::FIRST_OPERAND_REFERENCE,
                compact_wide::FIRST_OPERAND_TRANSFORM,
                compact_wide::SECOND_OPERAND_REFERENCE,
                compact_wide::SECOND_OPERAND_TRANSFORM,
            ],
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AlignmentLanes {
    owner_count: usize,
    start: usize,
    end: usize,
    limit_owners: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct AssemblyScopeGeneration {
    operand_frame: Option<AssemblyOperandFrameVariant>,
    /// The owner count, alignment owner bounds, and trailing limit owner count.
    alignment: Option<AlignmentLanes>,
    locator_offsets: Option<[usize; 2]>,
}

const LEGACY_388_SECOND_LOCATOR_REFERENCE: usize =
    crate::layout::assembly_class_388_266_scope_968::OPERAND_PATH_LOCATOR_REFERENCES + 11;

impl AssemblyScopeGeneration {
    fn of_length(scope: &DesignParameterScope) -> Self {
        use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt;
        use AssemblyOperandFrameVariant::{
            Axial, Compact, CompactWide, LegacyClass383, LegacyClass388, Standard,
            VariableReference, Wide,
        };
        let classes = (scope.class_tag.as_str(), scope.paired_class_tag.as_str());
        let of_classes = |stated, variant| (classes == stated).then_some(variant);
        let (operand_frame, lanes, locator_offsets) = match scope.frame_length() {
            378 => (
                None,
                Some((4, 0, 4)),
                Some([
                    crate::layout::assembly_as_built_scope_378::FIRST_LOCATOR_REFERENCE,
                    crate::layout::assembly_as_built_scope_378::SECOND_LOCATOR_REFERENCE,
                ]),
            ),
            399 => (None, Some((4, 0, 4)), Some([51, 62])),
            422 => (
                None,
                Some((6, 0, 4)),
                Some([
                    crate::layout::assembly_as_built_scope_422::FIRST_LOCATOR_REFERENCE,
                    crate::layout::assembly_as_built_scope_422::SECOND_LOCATOR_REFERENCE,
                ]),
            ),
            444 => (
                None,
                Some((7, 0, 4)),
                Some([
                    crate::layout::assembly_as_built_scope_444::FIRST_LOCATOR_REFERENCE,
                    crate::layout::assembly_as_built_scope_444::SECOND_LOCATOR_REFERENCE,
                ]),
            ),
            604 => (None, Some((8, 4, 8)), None),
            627 | 637 | 692 => (Some(Standard), Some((4, 0, 4)), Some([366, 377])),
            633 => (Some(Compact), Some((4, 0, 4)), Some([362, 373])),
            671 => (
                of_classes(("406", "261"), Standard),
                Some((6, 4, 6)),
                Some([
                    crate::layout::assembly_class_406_261_scope_671::FIRST_LOCATOR_REFERENCE,
                    crate::layout::assembly_class_406_261_scope_671::SECOND_LOCATOR_REFERENCE,
                ]),
            ),
            705 => (Some(Axial), Some((6, 4, 6)), None),
            732 => (Some(Compact), Some((8, 4, 8)), Some([362, 373])),
            744 => (
                of_classes(("430", "262"), Compact),
                Some((8, 4, 8)),
                Some([362, 373]),
            ),
            748 => (
                of_classes(("430", "262"), Standard),
                Some((8, 4, 8)),
                Some([366, 377]),
            ),
            772 => (Some(Axial), Some((10, 8, 10)), None),
            806 | 861 => (Some(CompactWide), Some((4, 0, 4)), Some([534, 545])),
            850 => (Some(CompactWide), Some((6, 0, 4)), Some([556, 567])),
            945 => (Some(Wide), Some((4, 0, 4)), Some([541, 552])),
            length
                if length
                    == u64_from_index(crate::layout::assembly_class_388_266_scope_968::LEN) =>
            {
                (of_classes(("388", "266"), LegacyClass388), Some((28, 4, 8)), Some([
                    crate::layout::assembly_class_388_266_scope_968::OPERAND_PATH_LOCATOR_REFERENCES,
                    LEGACY_388_SECOND_LOCATOR_REFERENCE,
                ]))
            }
            length
                if length
                    == u64_from_index(crate::layout::assembly_class_383_258_scope_1011::LEN) =>
            {
                (
                    of_classes(("383", "258"), LegacyClass383),
                    Some((20, 8, 12)),
                    None,
                )
            }
            _ => (None, None, None),
        };
        let (operand_frame, locator_offsets) = match classes {
            ("283", "264") | ("347", "260") => (Some(VariableReference), Some([366, 377])),
            _ => (operand_frame, locator_offsets),
        };
        let states_lanes = match scope.frame_length() {
            422 | 444 => scope.kind() == AsBuilt,
            671 | 744 | 748 => operand_frame.is_some(),
            _ => true,
        };
        let alignment = lanes
            .filter(|_| states_lanes)
            .and_then(|(owner_count, start, end)| {
                Some(AlignmentLanes {
                    owner_count,
                    start,
                    end,
                    limit_owners: owner_count.checked_sub(end)?,
                })
            });
        Self {
            operand_frame,
            alignment,
            locator_offsets,
        }
    }

    pub(crate) fn for_scope(scope: &DesignParameterScope) -> Self {
        if let Some(layout) = RigidGroupLayout::for_scope(scope) {
            let locator_offsets = layout
                .first_reference
                .checked_add(layout.stride)
                .map(|second| [layout.first_reference, second]);
            Self {
                operand_frame: None,
                alignment: Some(AlignmentLanes {
                    owner_count: 0,
                    start: 0,
                    end: 0,
                    limit_owners: 0,
                }),
                locator_offsets,
            }
        } else if let Some(count) = ownerless_as_built_owner_count(scope) {
            use crate::layout::assembly_ownerless_as_built_scope as layout;
            let locator_offsets = count.checked_mul(11_usize).and_then(|extra| {
                Some([
                    layout::FIRST_LOCATOR_REFERENCE.checked_add(extra)?,
                    layout::SECOND_LOCATOR_REFERENCE.checked_add(extra)?,
                ])
            });
            Self {
                operand_frame: None,
                alignment: Some(AlignmentLanes {
                    owner_count: count,
                    start: 0,
                    end: 0,
                    limit_owners: count,
                }),
                locator_offsets,
            }
        } else if let Some((count, shift)) = wide_placement_as_built_layout(scope) {
            use crate::layout::assembly_as_built_scope_378 as layout;
            let alignment = count
                .checked_add(4_usize)
                .map(|owner_count| AlignmentLanes {
                    owner_count,
                    start: 0,
                    end: 4,
                    limit_owners: count,
                });
            let locator_offsets = count
                .checked_mul(11_usize)
                .and_then(|extra| extra.checked_add(shift))
                .and_then(|offset| {
                    Some([
                        layout::FIRST_LOCATOR_REFERENCE.checked_add(offset)?,
                        layout::SECOND_LOCATOR_REFERENCE.checked_add(offset)?,
                    ])
                });
            Self {
                operand_frame: None,
                alignment,
                locator_offsets,
            }
        } else if let Some(shift) = compact_placement_as_built_prefix_shift(scope) {
            use crate::layout::assembly_as_built_scope_378 as layout;
            let locator_offsets = layout::FIRST_LOCATOR_REFERENCE
                .checked_add(shift)
                .zip(layout::SECOND_LOCATOR_REFERENCE.checked_add(shift))
                .map(|(first, second)| [first, second]);
            Self {
                operand_frame: None,
                alignment: Some(AlignmentLanes {
                    owner_count: 4,
                    start: 0,
                    end: 4,
                    limit_owners: 0,
                }),
                locator_offsets,
            }
        } else {
            Self::of_length(scope)
        }
    }

    pub(crate) fn operand_frame_variant(self) -> Option<AssemblyOperandFrameVariant> {
        self.operand_frame
    }

    pub(crate) fn alignment_lane_bounds(self, owner_count: usize) -> Option<(usize, usize)> {
        if self.operand_frame == Some(AssemblyOperandFrameVariant::VariableReference)
            && owner_count
                .checked_sub(12_usize)
                .and_then(|extra| extra.checked_rem(4_usize))
                .is_some_and(|rem| matches!(rem, 0 | 2))
        {
            return Some((8, 12));
        }
        let lanes = self.alignment?;
        (owner_count == lanes.owner_count).then_some((lanes.start, lanes.end))
    }

    /// The owners that follow the alignment owners: a joint's limits.
    pub(crate) fn limit_owner_count(self) -> usize {
        self.alignment.map_or(0, |lanes| lanes.limit_owners)
    }

    pub(crate) fn operand_path_locator_offsets(self) -> Option<[usize; 2]> {
        self.locator_offsets
    }
}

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
    let mut unnamed_budget = documents.len();
    occurrences
        .iter()
        .filter(|occurrence| {
            crate::xref::is_document_definition(&occurrence.prototype)
                && occurrence.transform.unwrap_or_default().rows()
                    == cadmpeg_ir::transform::Transform::identity().rows()
        })
        .filter(|occurrence| {
            if named.contains(&occurrence.id) {
                true
            } else if let Some(remaining) = unnamed_budget.checked_sub(1_usize) {
                unnamed_budget = remaining;
                true
            } else {
                false
            }
        })
        .count()
}

/// What the joint-placed loss of a document is about: the root of that document.
/// A member that joins an archive moves the subject with its other ids, so the
/// loss of the member is about another root than the loss of the host.
const JOINT_PLACED_ROOT: &str = "f3d:model:product-definition#root";

pub(crate) fn joint_placed_occurrence_loss(
    joint_placed: usize,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (joint_placed != 0).then(|| {
        F3dLossCode::JointPlacedOccurrenceUnsolved.note(format!(
            "{joint_placed} inserted-design occurrence(s) store the identity and are placed by their joints; the joint-solved pose is not computed, so they are placed at the identity."
        )).about(JOINT_PLACED_ROOT).with_tally(joint_placed)
    })
}

fn joint_placed_count(note: &cadmpeg_ir::report::loss::LossNote) -> Option<usize> {
    if note.code != F3dLossCode::JointPlacedOccurrenceUnsolved.kind()
        || !note.is_about(JOINT_PLACED_ROOT)
    {
        return None;
    }
    note.tally()
}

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
        use crate::layout::assembly_wide_null_identity_87 as wide_null_identity;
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
            (5, wide_null_identity::LEN) if assemble => (
                false,
                None,
                wide_null_identity::IDENTITY_FLAG,
                None,
                wide_null_identity::SCOPE_BACKLINK,
                wide_null_identity::WRAPPER_REFERENCE,
                wide_null_identity::DISCRIMINATOR,
                wide_null_identity::ZERO_TAIL,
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
            cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN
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

const RIGID_JOINT_CODE: u32 = 0;
const RIGID_GROUP_CODE: u32 = 11;

const JOINT_CODE_ASSUMED_VERSION: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RigidAsBuilt {
    Joint,
    /// Two members with the kind code of a joint in a version-3 joint record,
    /// read as a joint.
    JointAssumed,
    Group,
    PairAssumed,
    GroupAgainstCode,
}

impl RigidAsBuilt {
    pub(crate) fn is_group(self) -> bool {
        !matches!(self, Self::Joint | Self::JointAssumed)
    }
}

pub(crate) fn rigid_as_built_kind(
    scope: &DesignParameterScope,
    joint_version: Option<u32>,
) -> Option<RigidAsBuilt> {
    if !rigid_as_built_scope(scope) {
        return None;
    }
    let alignment = scope.assembly_alignment();
    let code = alignment
        .and_then(|alignment| alignment.joint_code)
        .map(|code| code.value);
    if alignment.is_some_and(|alignment| !alignment.additional_members.is_empty()) {
        return Some(match code {
            None | Some(RIGID_GROUP_CODE) => RigidAsBuilt::Group,
            Some(_) => RigidAsBuilt::GroupAgainstCode,
        });
    }
    Some(match code {
        Some(RIGID_JOINT_CODE) if joint_version == Some(JOINT_CODE_ASSUMED_VERSION) => {
            RigidAsBuilt::JointAssumed
        }
        Some(RIGID_JOINT_CODE) => RigidAsBuilt::Joint,
        Some(RIGID_GROUP_CODE) => RigidAsBuilt::Group,
        _ => RigidAsBuilt::PairAssumed,
    })
}

pub(crate) fn joint_code_holds(scope: &DesignParameterScope) -> bool {
    scope
        .assembly_alignment()
        .is_none_or(|alignment| alignment.joint_code.is_none())
        || rigid_as_built_scope(scope)
}

pub(crate) fn placement_ordered_as_built_scope(scope: &DesignParameterScope) -> bool {
    !rigid_as_built_scope(scope)
        && !ownerless_as_built_scope(scope)
        && scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt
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
    if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt {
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
    .then(|| count_offset.checked_sub(layout::REFERENCE_COUNT))
    .flatten()
}

pub(crate) const OPERAND_PATH_LOCATOR_TYPE_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

pub(crate) const AS_BUILT_SCOPE_TYPE_GUID: &str = "AA8B3D40-B67D-4AF1-B3CF-E1E00279B5F0";

fn path_wrapper_skips_index(locator: u32, path: u32, wrapper: u32) -> bool {
    locator.checked_add(1) == Some(path) && path.checked_add(2) == Some(wrapper)
}

pub(crate) fn typed_path_wrapper_gap(
    scope: &DesignParameterScope,
    locator: u32,
    path: u32,
    wrapper: u32,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> bool {
    use super::decode::occurrence_path::{
        PATH_WRAPPER_TYPE_GUID, PATH_WRAPPER_VERSION, TYPED_OCCURRENCE_PATH_VERSION,
    };
    use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;

    let registered = |index: u32| types.get(u64::from(index));
    let locator_versions = if rigid_as_built_scope(scope) || compact_placement_as_built_scope(scope)
    {
        3..=3
    } else if super::decode::scopes::assembly_v3::registered(scope, types)
        && registered(scope.record_index).is_some_and(|(_, version)| version == 3)
        && path
            .checked_add(1)
            .is_some_and(|skipped| registered(skipped).is_none())
    {
        2..=3
    } else {
        return false;
    };
    path_wrapper_skips_index(locator, path, wrapper)
        && [
            (locator, OPERAND_PATH_LOCATOR_TYPE_GUID, locator_versions),
            (
                path,
                TYPED_OCCURRENCE_PATH_TYPE_GUID,
                TYPED_OCCURRENCE_PATH_VERSION..=TYPED_OCCURRENCE_PATH_VERSION,
            ),
            (
                wrapper,
                PATH_WRAPPER_TYPE_GUID,
                PATH_WRAPPER_VERSION..=PATH_WRAPPER_VERSION,
            ),
        ]
        .into_iter()
        .all(|(index, guid, versions)| {
            registered(index).is_some_and(|(type_guid, version)| {
                versions.contains(&version) && guid.eq_ignore_ascii_case(type_guid)
            })
        })
}

pub(crate) fn path_keys_allow_wrapper_gap(
    scope: &DesignParameterScope,
    path: &DesignAssemblyOperandPath,
) -> bool {
    if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble {
        one_typed_record(path) && path.occurrence_guids().len() >= 2
    } else {
        path.two_keys_in_one_typed_record()
    }
}

pub(crate) fn path_has_wrapper_gap(
    scope: &DesignParameterScope,
    path: &DesignAssemblyOperandPath,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> bool {
    let link = path.link();
    path_keys_allow_wrapper_gap(scope, path)
        && typed_path_wrapper_gap(
            scope,
            link.locator_record_index,
            path.record_index,
            link.wrapper_record_index,
            types,
        )
}

fn one_typed_record(path: &DesignAssemblyOperandPath) -> bool {
    path.admitted_by_type() && path.identity_guids().len() == 4
}

fn one_record_path_wrapper_gap(path: &DesignAssemblyOperandPath) -> bool {
    let link = path.link();
    one_typed_record(path)
        && path_wrapper_skips_index(
            link.locator_record_index,
            path.record_index,
            link.wrapper_record_index,
        )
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
        && Some(run.count.offset)
            == layout::ADDITIONAL_OWNER_COUNT
                .checked_add(shift)
                .and_then(|offset| scope.byte_offset().checked_add(u64_from_index(offset)))
        && run.references.len() == count
        && Some(owners.len()) == count.checked_add(4_usize)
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
            || (Some(table.len()) == count.checked_add(9_usize)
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
                    && Some(reference.offset)
                        == ordinal.checked_mul(11_usize).and_then(|step| {
                            let offset = layout::ADDITIONAL_OWNER_REFERENCES
                                .checked_add(shift)?
                                .checked_add(step)?;
                            scope.byte_offset().checked_add(u64_from_index(offset))
                        })
                    && scope.names_record(*index)
            })
        && (0..table.len())
            .filter(|&start| {
                start
                    .checked_add(4_usize)
                    .and_then(|end| table.values_in(start..end))
                    .is_some_and(|values| {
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
    if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt {
        return None;
    }
    let (count, shift): (usize, usize) = match scope.canonical_name_frame_length()? {
        378 => (0, 0),
        382 => (0, 4),
        422 => (2, 0),
        426 => (2, 4),
        444 => (3, 0),
        448 => (3, 4),
        _ => return None,
    };
    (Some(scope.reference_members().len()) == count.checked_add(9_usize)
        && scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())
            == count
                .checked_mul(11_usize)
                .and_then(|extra| {
                    layout::REFERENCE_COUNT
                        .checked_add(extra)?
                        .checked_add(shift)
                })
                .map(u64_from_index))
    .then_some((count, shift))
}

pub(crate) fn ownerless_as_built_owner_count(scope: &DesignParameterScope) -> Option<usize> {
    use crate::layout::assembly_ownerless_as_built_scope as layout;
    if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt {
        return None;
    }
    let extra = scope
        .canonical_name_frame_length()?
        .checked_sub(cadmpeg_core::decode::u64_from_index(layout::LEN))?;
    if extra.checked_rem(22_u64) != Some(0_u64) {
        return None;
    }
    let count = usize::try_from(extra.checked_div(22_u64)?).ok()?;
    (Some(scope.reference_members().len()) == count.checked_add(5_usize)
        && scope
            .reference_count_offset()
            .checked_sub(scope.byte_offset())
            == count
                .checked_mul(11_usize)
                .and_then(|offset| layout::REFERENCE_COUNT.checked_add(offset))
                .map(cadmpeg_core::decode::u64_from_index))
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

impl LegacyAsBuilt421Generation {
    pub(crate) fn for_scope(scope: &DesignParameterScope) -> Option<Self> {
        if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::AsBuilt
            || scope.frame_length() != 421
        {
            return None;
        }
        match (scope.class_tag.as_str(), scope.paired_class_tag.as_str()) {
            ("364", "272") => Some(Self::Class364),
            ("420", "262") => Some(Self::Class420),
            ("417", "263") => Some(Self::Class417),
            ("457", "258") => Some(Self::Class457),
            _ => None,
        }
    }

    pub(super) const fn owner_class_tag(self) -> &'static str {
        match self {
            Self::Class364 => "293",
            Self::Class420 => "378",
            Self::Class417 => "318",
            Self::Class457 => "418",
        }
    }

    const fn owner_paired_class_tag(self) -> &'static str {
        match self {
            Self::Class364 => "272",
            Self::Class420 => "262",
            Self::Class417 => "263",
            Self::Class457 => "258",
        }
    }

    pub(crate) const fn frame_class_tag(self) -> &'static str {
        match self {
            Self::Class364 => "376",
            Self::Class420 => "327",
            Self::Class417 => "448",
            Self::Class457 => "297",
        }
    }

    pub(super) const fn frame_paired_class_tag(self) -> &'static str {
        self.owner_paired_class_tag()
    }

    pub(super) const fn frame_length(self) -> usize {
        match self {
            Self::Class364 => 389,
            Self::Class420 | Self::Class417 => 390,
            Self::Class457 => 385,
        }
    }

    pub(super) const fn matrix_prefix(self) -> usize {
        match self {
            Self::Class420 | Self::Class417 => 46,
            Self::Class364 | Self::Class457 => 45,
        }
    }

    pub(crate) const fn matrix_offset(self) -> usize {
        match self {
            Self::Class420 | Self::Class417 => 50,
            Self::Class364 | Self::Class457 => 49,
        }
    }

    pub(crate) const fn limit_kind(self) -> DesignAssemblyLimitKind {
        match self {
            Self::Class364 => DesignAssemblyLimitKind::Angular,
            Self::Class420 | Self::Class417 | Self::Class457 => DesignAssemblyLimitKind::Linear,
        }
    }

    pub(crate) const fn reverse_limit_order(self) -> bool {
        matches!(self, Self::Class420 | Self::Class417)
    }
}

#[derive(Debug, Default)]
pub(crate) struct AssemblyJointProjection {
    pub(crate) joints: Vec<ScopeJoint>,
    pub(crate) losses: Vec<LossNote>,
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

#[cfg(test)]
pub(crate) fn project_assembly_joints(
    scopes: &[DesignParameterScope],
    native_occurrences: &[DesignComponentOccurrence],
    inserts: &ComponentInserts,
    motions: &[cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion],
) -> AssemblyJointProjection {
    project_assembly_joints_with_paths(
        scopes,
        native_occurrences,
        inserts,
        motions,
        &crate::design::components::paths::LocalOccurrencePaths::default(),
        &[],
    )
}

fn names_component_body_context(
    path: &DesignAssemblyOperandPath,
    stream: &str,
    naming_spaces: &[DesignComponentNamingSpace],
) -> bool {
    path.identity_guids().get(1).is_some_and(|identity| {
        naming_spaces.iter().any(|space| {
            native_stream(&space.id) == Some(stream)
                && space.body_context.as_ref().is_some_and(|context| {
                    context
                        .uuid
                        .as_str()
                        .eq_ignore_ascii_case(identity.value.as_str())
                })
        })
    })
}

pub(crate) fn project_assembly_joints_with_paths(
    scopes: &[DesignParameterScope],
    native_occurrences: &[DesignComponentOccurrence],
    inserts: &ComponentInserts,
    motions: &[cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion],
    paths: &super::components::paths::LocalOccurrencePaths,
    naming_spaces: &[DesignComponentNamingSpace],
) -> AssemblyJointProjection {
    let occurrences = cadmpeg_core::decode::unique_btree_index(
        native_occurrences.iter().filter_map(|occurrence| {
            let stream = native_stream(&occurrence.id)?;
            Some((
                (
                    stream,
                    occurrence.occurrence_guid.as_str().to_ascii_lowercase(),
                ),
                occurrence,
            ))
        }),
    );
    let mut joints = BTreeMap::<String, ScopeJoint>::new();
    let mut unprojected = NamedRecords::default();
    let mut partial_alignments = NamedRecords::default();
    let mut undecoded_motions = std::collections::BTreeSet::new();
    let mut undecoded_motion_joints = NamedRecords::default();
    let mut unread_motion_joints = NamedRecords::default();
    let mut paired_joints = NamedRecords::default();
    let mut root_contexts = NamedRecords::default();
    let mut unprojected_members = NamedRecords::default();
    let mut resting_joints = NamedRecords::default();
    let mut malformed_rest_joints = NamedRecords::default();
    let mut native_angular_limits = NamedRecords::default();
    let mut assumed_active = NamedRecords::default();
    let mut native_states = NamedRecords::default();
    let mut assumed_connector_operands = NamedRecords::default();
    let mut assumed_additional_owner_motion = NamedRecords::default();
    let mut assumed_path_words = NamedRecords::default();
    for scope in scopes {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let motion = scope_joint_motion(scope, stream, motions);
        let paths = paths.of_scope(scope);
        match project_assembly_joint(scope, stream, &occurrences, scopes, inserts, motion, paths) {
            Ok(Some(mut joint)) => {
                if scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
                    && scope.assembly_alignment().is_some_and(|alignment| {
                        alignment.additional_owner_run.as_ref().is_some_and(|run| run.count.value != 0)
                    })
                {
                    assumed_additional_owner_motion.push(&scope.id);
                }
                let native_connectors = joint.has_native_connector();
                if native_connectors {
                    assumed_connector_operands.push(&scope.id);
                }
                let projected_paths = scope
                    .assembly_alignment()
                    .filter(|_| !native_connectors);
                if projected_paths.is_some_and(|alignment| {
                    let operands = alignment.operand_path_refs();
                    let members = alignment
                        .additional_members
                        .iter()
                        .filter_map(|member| member.qualifier.occurrence_path());
                    operands
                        .into_iter()
                        .flatten()
                        .chain(members)
                        .any(|path| {
                            path.is_root()
                                && !names_component_body_context(path, stream, naming_spaces)
                        })
                }) {
                    root_contexts.push(&scope.id);
                }
                let paired = projected_paths
                    .and_then(|alignment| alignment.operand_path_refs())
                    .is_some_and(|paths| {
                        paths
                            .iter()
                            .any(|path| !path.occurrence_lists().is_empty())
                    });
                if paired {
                    paired_joints.push(&scope.id);
                }
                let nonzero_word = |path: &DesignAssemblyOperandPath| {
                    path.identity_pair_words()
                        .iter()
                        .any(|word| word.value != 0)
                };
                if projected_paths.is_some_and(|alignment| {
                    alignment
                        .operand_path_refs()
                        .is_some_and(|paths| paths.iter().any(|path| nonzero_word(path)))
                        || alignment.additional_members.iter().any(|member| {
                            member.qualifier.occurrence_path().is_some_and(nonzero_word)
                        })
                }) {
                    assumed_path_words.push(&scope.id);
                }
                joint.sense = projected_frame_sense(scope);
                if motion.is_some_and(conflicting_rotation_limits) {
                    native_angular_limits.push(&scope.id);
                }
                if motion.is_none()
                    && scope
                        .assembly_alignment()
                        .is_some_and(|alignment| alignment.additional_owner_run.is_some())
                {
                    unread_motion_joints.push(&scope.id);
                }
                if let JointForm::Motion(ScopeMotion {
                    kind: JointMotion::Native(codes),
                    ..
                }) = &joint.form
                {
                    undecoded_motion_joints.push(&scope.id);
                    undecoded_motions.insert(codes.as_str().to_owned());
                }
                let lanes = || {
                    motion.into_iter().flat_map(|motion| {
                        motion.limits.iter().chain(motion.lanes.iter().flatten())
                    })
                };
                if lanes().any(|lanes| lanes.rest_malformed) {
                    malformed_rest_joints.push(&scope.id);
                }
                if lanes().any(|lanes| lanes.rest.is_some_and(|rest| rest.flag == 1)) {
                    resting_joints.push(&scope.id);
                }
                joints.entry(joint.id.as_str().to_owned()).or_insert(joint);
                let members =
                    rigid_group_member_joints(scope, stream, &occurrences, scopes, inserts, paths);
                let activation = assemble_joint_activation(scope, motion);
                if activation.is_none()
                    && scope.stated_suppression().or(scope.configured_suppression) != Some(true)
                {
                    assumed_active.push(&scope.id);
                    for member in &members.joints {
                        assumed_active.push(member.id.as_str());
                    }
                }
                if activation.is_some_and(|activation| {
                    activation.suppressed.value
                        || activation.locked.is_some_and(|lock| lock.value)
                        || !activation.light_bulb.value
                }) {
                    native_states.push(&scope.id);
                }
                for joint in &members.paired {
                    paired_joints.push(joint);
                }
                for ordinal in members.unprojected {
                    unprojected_members.push(&format!("{} member ordinal {ordinal}", scope.id));
                }
                for member in members.joints {
                    joints
                        .entry(member.id.as_str().to_owned())
                        .or_insert(member);
                }
            }
            Ok(None) => {
                if scope.assembly_alignment().is_some_and(|alignment| alignment.frame_sense.is_some() && matches!(alignment.form, Some(cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Frames { .. }))) {
                    partial_alignments.push(&scope.id);
                }
            }
            Err(_) => unprojected.push(&scope.id),
        }
    }
    let mut losses = Vec::new();
    if !assumed_additional_owner_motion.is_empty() {
        losses.push(F3dLossCode::AssemblyAdditionalOwnerMotionAssumed.note_records(
            &assumed_additional_owner_motion,
            "Design assembly relation(s) assume no extra neutral motion constraints from their counted owner runs; the decoded joint motion supplies the relation with a fixed fallback. Additional owner roles and values remain native, and source parameter expressions remain feature source properties.",
        ));
    }
    if !assumed_connector_operands.is_empty() {
        losses.push(F3dLossCode::AssemblyConnectorOperandsAssumed.note_records(
            &assumed_connector_operands,
            "Design assembly joint(s) use native scope identities and connector element paths with missing document containers; the operand context is assumed.",
        ));
        losses.push(F3dLossCode::AssemblyMotionBindingAssumed.note_records(
            &assumed_connector_operands,
            "Design assembly joint(s) use adjacent decoded motion when available and otherwise a fixed relation; the scope-to-motion binding is assumed.",
        ));
    }
    if !partial_alignments.is_empty() {
        losses.push(F3dLossCode::AssemblyAlignmentPartial.note_records(
            &partial_alignments,
            "Design assembly joint scope(s) were retained natively with partial alignment: joint motion binding, tail activation state or operand paths are unresolved.",
        ));
    }
    if !undecoded_motion_joints.is_empty() {
        let reasons = undecoded_motions.into_iter().collect::<Vec<_>>().join("; ");
        losses.push(F3dLossCode::AssemblyJointMotionUndecoded.note_records(
            &undecoded_motion_joints,
            &format!("Design assembly joint(s) have a motion that does not map to a joint kind ({reasons})."),
        ));
    }
    if !unread_motion_joints.is_empty() {
        losses.push(F3dLossCode::AssemblyJointMotionUndecoded.note_records(
            &unread_motion_joints,
            "Design assembly joint(s) were projected as fixed: the joint record's motion is not decoded.",
        ));
    }
    if !native_angular_limits.is_empty() {
        losses.push(F3dLossCode::AssemblyJointAngularLimitsNative.note_records(
            &native_angular_limits,
            "projected Design assembly joint(s) retain stored angular limits natively because the freedom entry and the joint record store different maxima.",
        ));
    }
    if !malformed_rest_joints.is_empty() {
        losses.push(F3dLossCode::AssemblyJointRestUnprojected.note_records(
            &malformed_rest_joints,
            "projected Design assembly joint(s) have a stored rest that is malformed; the rest was refused and the limit lanes were retained.",
        ));
    }
    let mut design_stated = Vec::new();
    if !resting_joints.is_empty() {
        design_stated.push(F3dLossCode::AssemblyJointRestUnprojected.note_records(
            &resting_joints,
            "projected Design assembly joint(s) enable a rest position; the neutral joint does not carry it, which is retained natively.",
        ));
    }
    if !root_contexts.is_empty() {
        losses.push(F3dLossCode::AssemblyRootPathIdentitiesNative.note_records(
            &root_contexts,
            "projected Design assembly joint scope(s) retain root operand identity GUIDs natively; the second GUID is the body context of no component.",
        ));
    }
    if !paired_joints.is_empty() {
        losses.push(F3dLossCode::AssemblyOperandPathPairsNative.note_records(
            &paired_joints,
            "projected Design assembly joint(s) have operand paths with occurrence identity lists whose effect on the joint is not known; the lists are retained natively.",
        ));
    }
    if !unprojected.is_empty() {
        losses.push(F3dLossCode::AssemblyJointUnprojected.note_records(
            &unprojected,
            "Design assembly joint scope(s) were retained natively: their operands, connector frames, limits, or alignment values do not project.",
        ));
    }
    if !unprojected_members.is_empty() {
        losses.push(F3dLossCode::AssemblyJointUnprojected.note_records(
            &unprojected_members,
            "rigid group member(s) have native locators and no assembly joint: their operands or connector frames cannot form its pair.",
        ));
    }
    let (linked, unbound_links) = motion_link::project(scopes, motions, paths, &mut joints);
    if !unbound_links.is_empty() {
        losses.push(F3dLossCode::AssemblyJointUnprojected.note_records(
            &unbound_links.into_iter().collect(),
            "MotionLink scope(s) retain their source relation because their two joints could not be bound, or because both joints translate and no coupling states the ratio of two translations.",
        ));
    }
    if !linked.is_empty() {
        losses.push(F3dLossCode::AssemblyMotionLinkDirectionAssumed.note_records(
            &linked.iter().copied().collect(),
            "MotionLink scope(s) are assumed to move both joints in the positive sense of their own motions, or in opposite senses where the link is reversed (open item DR-4590).",
        ));
    }
    for scope in linked {
        assumed_active.push(scope);
    }
    if !assumed_active.is_empty() {
        losses.push(F3dLossCode::AssemblyJointActivationAssumed.note_records(
            &assumed_active,
            "projected Design assembly joint(s) are assumed active: no suppression byte of their motion records was read.",
        ));
    }
    if !native_states.is_empty() {
        design_stated.push(F3dLossCode::AssemblyJointStateNative.note_records(
            &native_states,
            "projected Design assembly joint(s) are suppressed, locked, or have their light bulb off: the assembly joint has no suppression, lock, or visibility field, and the native joint motion keeps the bytes.",
        ));
    }
    if !assumed_path_words.is_empty() {
        losses.push(F3dLossCode::AssemblyOperandPathWordAssumed.note_records(
            &assumed_path_words,
            "projected Design assembly joint(s) read an operand path with a nonzero identity-pair word; the word is assumed to leave the selected occurrences unchanged.",
        ));
    }
    AssemblyJointProjection {
        joints: joints.into_values().collect(),
        losses,
        design_stated,
    }
}

fn scope_limits(
    limits: Option<&cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyLimits>,
) -> Result<Option<ScopeLimits>, CodecError> {
    let Some(limits) = limits else {
        return Ok(None);
    };
    let scale = match limits.kind {
        DesignAssemblyLimitKind::Angular => 1.0,
        DesignAssemblyLimitKind::Linear => crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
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

fn ordered_limits(minimum: f64, maximum: f64) -> Option<(FiniteReal, FiniteReal)> {
    (minimum <= maximum)
        .then(|| Some((FiniteReal::new(minimum)?, FiniteReal::new(maximum)?)))
        .flatten()
}

pub(crate) fn assemble_joint_activation(
    scope: &DesignParameterScope,
    motion: Option<&cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion>,
) -> Option<cadmpeg_f3d_native::records::feature::joint_motion::DesignJointActivation> {
    motion.and_then(|motion| motion.activation).filter(|_| {
        super::design_feature_family(&scope.kind()) == Some(super::DesignFeatureFamily::Assemble)
    })
}

pub(crate) fn scope_joint_motion<'a>(
    scope: &DesignParameterScope,
    stream: &str,
    motions: &'a [cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion],
) -> Option<&'a cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion> {
    match scope_joint_motions(scope, stream, motions).as_slice() {
        [motion] => Some(motion),
        _ => None,
    }
}

pub(crate) fn scope_joint_motions<'a>(
    scope: &DesignParameterScope,
    stream: &str,
    motions: &'a [cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion],
) -> Vec<&'a cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion> {
    let joint = separate_joint::joint_record(scope);
    motions
        .iter()
        .filter(|motion| {
            native_stream(&motion.id) == Some(stream) && Some(motion.joint_record_index) == joint
        })
        .collect()
}

pub(crate) fn conflicting_rotation_limits(
    motion: &cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion,
) -> bool {
    match motion.freedoms.as_slice() {
        [freedom] => conflicting_rotation_lane(
            freedom.value,
            motion.entry_words.first(),
            motion.limits.as_ref(),
        ),
        _ => false,
    }
}

pub(crate) fn conflicting_rotation_lane(
    code: u32,
    entry: Option<&cadmpeg_f3d_native::records::feature::joint_motion::DesignJointFreedomWord>,
    lanes: Option<&cadmpeg_f3d_native::records::feature::joint_motion::DesignJointLimitLanes>,
) -> bool {
    matches!(code, 0..=2)
        && lanes.is_some_and(|lanes| {
            lanes.first_flag == 1
                && lanes.second_flag == 1
                && entry
                    .and_then(|entry| entry.maximum)
                    .is_some_and(|maximum| maximum.to_bits() != lanes.maximum.to_bits())
        })
}

fn has_unqualified_assembly_connectors(scope: &DesignParameterScope) -> bool {
    scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
        && scope.assembly_alignment().is_some_and(|alignment| {
            alignment.frame_sense.is_some()
                && matches!(
                    alignment.form,
                    Some(cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Frames { .. })
                )
        })
}

fn project_assembly_joint(
    scope: &DesignParameterScope,
    stream: &str,
    occurrences: &BTreeMap<(&str, String), Option<&DesignComponentOccurrence>>,
    scopes: &[DesignParameterScope],
    inserts: &ComponentInserts,
    motion: Option<&cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion>,
    paths: &super::components::paths::LocalOccurrencePaths,
) -> Result<Option<ScopeJoint>, CodecError> {
    let unresolved_rigid_group =
        || CodecError::NotImplemented("rigid group operand paths or frames are unresolved".into());
    let Some(alignment) = scope.assembly_alignment() else {
        return if rigid_as_built_scope(scope) {
            Err(unresolved_rigid_group())
        } else if scope.kind()
            == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
        {
            Err(CodecError::NotImplemented(
                "Assemble scope tail is unresolved".into(),
            ))
        } else {
            Ok(None)
        };
    };
    let compact_as_built = compact_placement_as_built_scope(scope);
    let kind = motion.map_or(
        JointMotion::Rigid,
        cadmpeg_f3d_native::records::feature::joint_motion::DesignJointMotion::kind,
    );
    if compact_as_built
        && motion.is_none_or(|motion| motion.limits.is_none())
        && !matches!(kind, JointMotion::Native(_))
    {
        return Err(CodecError::NotImplemented(
            "As-built joint motion is unresolved".into(),
        ));
    }
    if rigid_as_built_scope(scope) && motion.is_some_and(|motion| !motion.freedoms.is_empty()) {
        return Err(CodecError::NotImplemented(
            "rigid group joint record states a freedom".into(),
        ));
    }
    let native_connectors = |frames: &[DesignAssemblyOperandFrame; 2]| {
        frames
            .each_ref()
            .map(|frame| Operand::native_connector(scope.id.clone(), frame.reference_record_index))
    };
    let (frames, operands, limits) = match alignment.form.as_ref() {
        Some(
            cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Solved {
                carriers: Some(carriers),
                solved_frame,
                limits,
            },
        ) => (
            carriers.operands.frames(solved_frame),
            {
                let [first, second] = carriers.operands.selections().map(|selection| {
                    Operand::root(
                        crate::record_ids::neutral_assembly_legacy_object_id(selection),
                        Vec::new(),
                    )
                });
                [first, second]
            },
            limits.as_ref(),
        ),
        Some(
            cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(
                operands,
            ),
        ) => {
            let projected = project_qualified_operands(
                operands.each_ref().map(|operand| &operand.qualifier),
                operands.each_ref().map(null_construction_operand),
                stream,
                occurrences,
                scopes,
                inserts,
                paths,
            );
            let frames = operands.each_ref().map(|operand| operand.frame.clone());
            let skips_index = scope.kind()
                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble
                && operands.iter().any(|operand| {
                    operand
                        .qualifier
                        .occurrence_path()
                        .is_some_and(one_record_path_wrapper_gap)
                });
            let projected = if skips_index {
                let complete = projected.filter(|operands| {
                    operands.iter().all(|operand| {
                        operand.subelements.is_empty()
                            && paths.has_projected_joint_operand(&operand.container)
                    })
                });
                complete.unwrap_or_else(|| native_connectors(&frames))
            } else {
                projected.ok_or_else(|| {
                    CodecError::NotImplemented(
                        "assembly joint operand names no projected occurrence or origin".into(),
                    )
                })?
            };
            (frames, projected, None)
        }
        Some(
            cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Frames {
                frames,
            },
        ) if has_unqualified_assembly_connectors(scope) => {
            (frames.clone(), native_connectors(frames), None)
        }
        Some(
            cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Frames {
                ..
            },
        ) if AssemblyScopeGeneration::for_scope(scope)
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
    let [first_origin, second_origin] = root_path_joint_origins(scope, stream, scopes);
    let angle = FiniteReal::new(alignment.angle())
        .ok_or_else(|| CodecError::Malformed("joint angle must be finite".into()))?;
    let [x, y, z] = alignment.offset().map(|value| {
        FiniteReal::new(value * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE)
            .ok_or_else(|| CodecError::Malformed("joint translation_offset must be finite".into()))
    });
    let offset = [x?, y?, z?];
    let first_frame = super::components::neutral_transform(frames[0].transform.rows())?;
    let second_frame = super::components::neutral_transform(frames[1].transform.rows())?;
    let joint = ScopeJoint {
        id: crate::record_ids::neutral_assembly_joint_id(scope),
        scope: scope.id.clone(),
        form: JointForm::Motion(ScopeMotion {
            kind,
            angle,
            offset,
            limits,
        }),
        connectors: [
            Connector {
                operand: first_operand,
                frame: first_frame,
                member_root: None,
                origin: None,
                joint_origin: first_origin,
            },
            Connector {
                operand: second_operand,
                frame: second_frame,
                member_root: None,
                origin: None,
                joint_origin: second_origin,
            },
        ],
        sense: None,
        refused: false,
    };
    Ok(Some(joint))
}

#[derive(Default)]
struct RigidGroupMemberJoints {
    joints: Vec<ScopeJoint>,
    paired: Vec<String>,
    unprojected: Vec<usize>,
}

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
    let Some(
        cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(
            [first, _],
        ),
    ) = alignment.form.as_ref()
    else {
        return projected;
    };
    let angle = FiniteReal::new(alignment.angle());
    let offset = alignment.offset().map(|value| {
        FiniteReal::new(value * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE)
    });
    let first_frame = super::components::neutral_transform(first.frame.transform.rows());
    let (Some(angle), [Some(x), Some(y), Some(z)], Ok(first_frame)) = (angle, offset, first_frame)
    else {
        projected.unprojected = (2_usize..)
            .take(alignment.additional_members.len())
            .collect();
        return projected;
    };
    let first_paired = first
        .qualifier
        .occurrence_path()
        .is_some_and(|path| !path.occurrence_lists().is_empty());
    for (slot, member) in (2_usize..).zip(&alignment.additional_members) {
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
            projected.unprojected.push(slot);
            continue;
        };
        let joint = ScopeJoint {
            id: crate::record_ids::neutral_assembly_group_joint_id(scope, slot),
            scope: scope.id.clone(),
            form: JointForm::Motion(ScopeMotion {
                angle,
                offset: [x, y, z],
                ..ScopeMotion::RIGID
            }),
            connectors: [
                Connector {
                    operand: first_operand,
                    frame: first_frame,
                    member_root: None,
                    origin: None,
                    joint_origin: None,
                },
                Connector {
                    operand: member_operand,
                    frame: member_frame,
                    member_root: None,
                    origin: None,
                    joint_origin: None,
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
            projected.paired.push(joint.id.as_str().to_owned());
        }
        projected.joints.push(joint);
    }
    projected
}

fn projected_frame_sense(
    scope: &DesignParameterScope,
) -> Option<cadmpeg_f3d_native::records::feature::assembly::DesignJointFrameSense> {
    if rigid_as_built_scope(scope) {
        return Some(
            cadmpeg_f3d_native::records::feature::assembly::DesignJointFrameSense::Aligned,
        );
    }
    scope
        .assembly_alignment()
        .and_then(|alignment| alignment.frame_sense)
}

pub(super) fn compact_as_built_relation_only(
    scope: &DesignParameterScope,
    alignment: &cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignment,
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
) -> bool {
    let older_joint = scope
        .record_index
        .checked_sub(1)
        .and_then(|index| stream_types.get(u64::from(index)))
        .is_some_and(|(guid, version)| {
            version == 4 && guid.eq_ignore_ascii_case(super::decode::joint_motion::JOINT_TYPE_GUID)
        });
    older_joint
        || matches!(
            &alignment.form,
            Some(cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(operands))
                if operands.iter().any(|operand| !null_construction_operand(operand))
        )
}

fn null_construction_operand(
    operand: &cadmpeg_f3d_native::records::feature::assembly::DesignQualifiedAssemblyOperand,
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
    let project = |qualifier: &DesignAssemblyOperandQualifier,
                   require_carrier: bool|
     -> Option<Operand> {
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
                let require_complete_local_path = path_wrapper_skips_index(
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
                        && !matches!(path.class_tag().as_str(), "330" | "359" | "386")
                {
                    return None;
                }
                let subelements = keys[1..].to_vec();
                Some(match occurrence {
                    Some(_) => Operand::occurrence(
                        crate::record_ids::neutral_component_occurrence_id(root_guid),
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
                            &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::ComponentInsert,
                        )?;
                    Some(Operand::occurrence(
                        inserts.occurrence(&target_scope.id)?.clone(),
                        crate::record_ids::neutral_assembly_axial_object_id(&selectors[0]),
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

/// The feature of the `JointOrigin` scope that each side of the `Assemble`
/// scope `scope` with a root path names by its connector reference.
fn root_path_joint_origins(
    scope: &DesignParameterScope,
    stream: &str,
    scopes: &[DesignParameterScope],
) -> [Option<String>; 2] {
    use cadmpeg_f3d_native::records::feature::{
        assembly::DesignAssemblyAlignmentForm, scope::DesignFeatureKind,
    };
    let form = scope
        .assembly_alignment()
        .filter(|_| scope.kind() == DesignFeatureKind::Assemble)
        .and_then(|alignment| alignment.form.as_ref());
    let Some(DesignAssemblyAlignmentForm::Qualified(operands)) = form else {
        return [None, None];
    };
    operands.each_ref().map(|operand| {
        operand
            .qualifier
            .occurrence_path()
            .filter(|path| path.is_root())?;
        let origin =
            project_joint_origin_operand(operand.frame.reference_record_index, stream, scopes)?;
        Some(origin.object)
    })
}

fn project_joint_origin_operand(
    scope_record_index: u32,
    stream: &str,
    scopes: &[DesignParameterScope],
) -> Option<Operand> {
    let target_scope = unique_scope(
        scopes,
        stream,
        scope_record_index,
        &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::JointOrigin,
    )?;
    let frame = crate::design::datum::Frame::from(target_scope.joint_origin_transform()?);
    frame.origin()?;
    frame.is_right_handed().then(|| {
        Operand::root(
            crate::record_ids::neutral_feature_id(target_scope)
                .as_str()
                .to_owned(),
            Vec::new(),
        )
    })
}

fn unique_scope<'a>(
    scopes: &'a [DesignParameterScope],
    stream: &str,
    record_index: u32,
    kind: &cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
) -> Option<&'a DesignParameterScope> {
    sole(scopes.iter().filter(|scope| {
        native_stream(&scope.id) == Some(stream)
            && scope.record_index == record_index
            && scope.kind() == *kind
    }))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    use cadmpeg_f3d_native::records::feature::scope_joint::OperandContainer;

    mod frame_conversion;
    mod joint_placed_count;
    mod root_path_joint_origin;
    mod scope_lanes;

    use cadmpeg_core::decode::DecodeDepth;

    use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandQualifier;
    use std::collections::BTreeMap;

    use cadmpeg_f3d_native::records::feature::{
        assembly::{DesignAssemblyAxialOperandTarget, DesignAssemblyAxialSelectorIdentity},
        combine::{DesignExternalDocument, DesignExternalSelectorHead},
        scope::DesignParameterScope,
    };

    fn selector() -> DesignAssemblyAxialSelectorIdentity {
        DesignAssemblyAxialSelectorIdentity {
            axis_record_index: 10,
            axis_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "316".to_owned(),
            )
            .unwrap(),
            axis_byte_offset: 100,
            axis_paired_class_tag:
                cadmpeg_f3d_native::records::references::DesignClassTag::try_from("261".to_owned())
                    .unwrap(),
            axis_paired_byte_offset: 120,
            selector_record_index: 13,
            selector_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "277".to_owned(),
            )
            .unwrap(),
            selector_byte_offset: 200,
            selector_paired_class_tag:
                cadmpeg_f3d_native::records::references::DesignClassTag::try_from("261".to_owned())
                    .unwrap(),
            selector_paired_byte_offset: 560,
            nested_record_index: 16,
            nested_record_index_offset: 223,
            selector: DesignExternalSelectorHead {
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
            },
            external_object_reference: 2_001,
            external_object_reference_offset: 417,
            document: DesignExternalDocument {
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
            },
            role_record_index: 18,
            role_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "298".to_owned(),
            )
            .unwrap(),
            role_byte_offset: 600,
            occurrence_role: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
                .to_owned()
                .try_into()
                .expect("GUID"),
            occurrence_role_offset: 629,
        }
    }

    #[test]
    fn a_joint_frame_translation_overflow_skips_the_joint_with_a_loss() {
        use cadmpeg_f3d_native::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
            },
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let mut scopes = Vec::new();
        for index in [1, 2] {
            let mut scope = DesignParameterScope::try_empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{index}"),
                DesignFeatureKind::JointOrigin,
                index,
            )
            .unwrap();
            scope.with_joint_origin_transform(
                cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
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
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            DesignFeatureKind::Assemble,
            3,
        )
        .unwrap();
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
        use cadmpeg_f3d_native::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
                DesignAssemblyOperandPath, DesignAssemblyOperandPathLink,
                TYPED_OCCURRENCE_PATH_TYPE_GUID,
            },
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let guid = |text: &str, offset| cadmpeg_f3d_native::records::identity::Located {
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
                    let occurrence: cadmpeg_f3d_native::records::identity::Located<
                        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
                    > = guid("11111111-1111-1111-1111-11111111111a", 200);
                    cadmpeg_f3d_native::records::identity::Located {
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
                            cadmpeg_f3d_native::records::identity::Located {
                                value: "43".to_owned().try_into().unwrap(),
                                offset: 400,
                            },
                            cadmpeg_f3d_native::records::identity::Located {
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
            let mut scope = DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#3",
                DesignFeatureKind::Assemble,
                3,
            )
            .unwrap();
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

        let mut reference: cadmpeg_f3d_native::records::xref::XrefReference =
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
        let instances = |references: &[cadmpeg_f3d_native::records::xref::XrefReference]| {
            references
                .iter()
                .map(|reference| {
                    let mut occurrence = cadmpeg_ir::products::Occurrence::new(
                        cadmpeg_f3d_native::ids::neutral_xref_occurrence_id(reference.ordinal, 0),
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
                &[],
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
            &[],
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
        let native = cadmpeg_f3d_native::native::F3dNative {
            xref_references: vec![omitted.clone()],
            design_parameter_scopes: omitted_scopes.clone(),
            ..Default::default()
        };
        let restored: cadmpeg_f3d_native::native::F3dNative =
            cadmpeg_f3d_native::native::native_from_json_value(
                cadmpeg_f3d_native::native::native_to_json_value(&native).unwrap(),
            )
            .unwrap();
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
            &[],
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
            &[],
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
        keys.push(cadmpeg_f3d_native::records::identity::Located {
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
            &[],
        );
        assert_eq!(independent.joints.len(), 1);
        assert_eq!(
            crate::test_support::loss_codes(&independent.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );
        let validation =
            cadmpeg_check::validate::validate_neutral(&cadmpeg_ir::CadIr::empty()).unwrap();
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
            &[],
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
            vec![cadmpeg_f3d_native::records::identity::Located {
                value: "00000000-0000-0000-0000-000000000000"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                offset: 200,
            }],
            vec![
                cadmpeg_f3d_native::records::identity::Located {
                    value: "33333333-3333-4333-8333-333333333333"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    offset: external.identity_guids()[0].offset,
                },
                external.identity_guids()[1].clone(),
            ],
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
        let component = |stream: &str, uuid: &str| {
            let mut space = crate::design::test_support::component_naming_space(6, uuid);
            space.id = format!("{stream}:component-naming-space#6");
            space.body_context = Some(
                cadmpeg_f3d_native::records::recipes::DesignComponentBodyContext {
                    definition_record_index: 5,
                    uuid: uuid.to_owned().try_into().unwrap(),
                    uuid_offset: 0,
                    blob_names: Vec::new(),
                },
            );
            space
        };
        let stream = cadmpeg_f3d_native::ids::native_stream(&rooted[0].id).unwrap();
        let [asset, context] = [0, 1].map(|at| {
            qualifiers[0].occurrence_path().unwrap().identity_guids()[at]
                .value
                .as_str()
        });
        assert_ne!(asset, context);
        let mut unnamed = component(stream, context);
        unnamed.body_context = None;
        for (space, named) in [
            (component(stream, context), true),
            (component(stream, &context.to_uppercase()), true),
            (component(stream, asset), false),
            (component("f3d:Other/BulkStream.dat", context), false),
            (unnamed, false),
        ] {
            let projection = super::project_assembly_joints_with_paths(
                &rooted,
                &[],
                &inserts,
                &[],
                &super::super::components::paths::LocalOccurrencePaths::default(),
                &[space],
            );
            assert_eq!(projection.joints.len(), 1);
            assert_eq!(
                crate::test_support::loss_codes(&projection.losses)
                    .contains(&crate::loss::F3dLossCode::AssemblyRootPathIdentitiesNative.kind()),
                !named
            );
        }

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

        let mut sensed = scopes(true, false);
        sensed[0]
            .try_edit(|draft| {
                if let DesignScopePayload::Assemble(Some(alignment)) = &mut draft.payload {
                    alignment.frame_sense =
                        Some(cadmpeg_f3d_native::records::feature::assembly::DesignJointFrameSense::Opposed);
                }
            })
            .unwrap();
        let projection = super::project_assembly_joints(&sensed, &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        assert_eq!(
            projection.joints[0].sense,
            Some(cadmpeg_f3d_native::records::feature::assembly::DesignJointFrameSense::Opposed)
        );
        assert_eq!(
            crate::test_support::loss_codes(&projection.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        let member = |qualifier| {
            cadmpeg_f3d_native::records::feature::assembly::DesignQualifiedAssemblyOperand {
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
            }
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
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new());
                draft.layout_fixture_references();
                draft.feature_ordinal_offset = 203;
                let DesignScopePayload::Assemble(alignment) = &draft.payload else {
                    panic!("alignment")
                };
                draft.payload = DesignScopePayload::AsBuilt(alignment.clone());
            })
            .unwrap();
        assert!(super::rigid_as_built_scope(&null_group[0]));
        for (code, version, group, pair) in [
            (
                None,
                4,
                super::RigidAsBuilt::Group,
                super::RigidAsBuilt::PairAssumed,
            ),
            (
                Some(0),
                3,
                super::RigidAsBuilt::GroupAgainstCode,
                super::RigidAsBuilt::JointAssumed,
            ),
            (
                Some(0),
                4,
                super::RigidAsBuilt::GroupAgainstCode,
                super::RigidAsBuilt::Joint,
            ),
            (
                Some(0),
                6,
                super::RigidAsBuilt::GroupAgainstCode,
                super::RigidAsBuilt::Joint,
            ),
            (
                Some(11),
                3,
                super::RigidAsBuilt::Group,
                super::RigidAsBuilt::Group,
            ),
            (
                Some(11),
                6,
                super::RigidAsBuilt::Group,
                super::RigidAsBuilt::Group,
            ),
            (
                Some(5),
                3,
                super::RigidAsBuilt::GroupAgainstCode,
                super::RigidAsBuilt::PairAssumed,
            ),
            (
                Some(5),
                6,
                super::RigidAsBuilt::GroupAgainstCode,
                super::RigidAsBuilt::PairAssumed,
            ),
        ] {
            let kind = |scope: &super::DesignParameterScope| {
                super::rigid_as_built_kind(scope, Some(version))
            };
            let mut scope = null_group[0].clone();
            let alignment = scope.assembly_alignment_mut().unwrap();
            alignment.joint_code = code
                .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 90 });
            assert!(super::joint_code_holds(&scope), "{code:?}");
            assert_eq!(kind(&scope), Some(group), "{code:?} {version}");
            let alignment = scope.assembly_alignment_mut().unwrap();
            alignment.additional_members.clear();
            assert!(super::joint_code_holds(&scope), "{code:?}");
            assert_eq!(kind(&scope), Some(pair), "{code:?} {version}");
        }
        let mut assemble = group[0].clone();
        assert!(super::joint_code_holds(&assemble));
        assemble.assembly_alignment_mut().unwrap().joint_code =
            Some(cadmpeg_f3d_native::records::identity::Located {
                value: 0,
                offset: 90,
            });
        assert!(!super::joint_code_holds(&assemble));
        assert_eq!(super::rigid_as_built_kind(&assemble, Some(6)), None);
        let projection = super::project_assembly_joints(&null_group, &[], &inserts, &[]);
        assert_eq!(projection.joints.len(), 1);
        let [loss, activation] = projection.losses.as_slice() else {
            panic!("one member loss and one activation loss")
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::AssemblyJointUnprojected.kind()
        );
        let unstated = crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind();
        assert_eq!(activation.code, unstated);
        let members = super::rigid_group_member_joints(
            &null_group[0],
            cadmpeg_f3d_native::ids::native_stream(&null_group[0].id).unwrap(),
            &std::collections::BTreeMap::new(),
            &null_group,
            &inserts,
            &super::super::components::paths::LocalOccurrencePaths::default(),
        );
        assert_eq!(members.unprojected, [2, 3]);
        assert!(members.paired.is_empty());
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
        let projection = super::project_assembly_joints_with_paths(
            &null_group,
            &[],
            &inserts,
            &[],
            &bindings,
            &[],
        );
        assert_eq!(projection.joints.len(), 3);
        assert!(matches!(projection.losses.as_slice(), [loss] if loss.code == unstated));
        for (ordinal, joint) in projection.joints.iter().enumerate() {
            assert_eq!(
                joint.sense,
                Some(
                    cadmpeg_f3d_native::records::feature::assembly::DesignJointFrameSense::Aligned
                )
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
        let local = cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence::try_new(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: "f3d:Design/BulkStream.dat:design-component-occurrence#100".into(),
                class_tag: "380".to_owned().try_into().unwrap(),
                record_index: 100,
                byte_offset: 0,
                component_record_index: 200,
                component_guid: "22222222-2222-2222-2222-22222222222b".to_owned().try_into().unwrap(),
                occurrence_guid: "11111111-1111-1111-1111-11111111111a".to_owned().try_into().unwrap(),
                placement: cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                owner_entity: 0,
            },
        ).unwrap();
        let projection = super::project_assembly_joints(&null_group, &[local], &inserts, &[]);
        assert_eq!(projection.joints.len(), 3);
        assert!(matches!(projection.losses.as_slice(), [loss] if loss.code == unstated));

        assert!(!path(11, false).unwrap().admitted_by_type());
    }

    #[test]
    fn joint_motion_selects_the_joint_kind_also_of_a_compact_as_built_joint() {
        use cadmpeg_ir::design::construction::FrameAxis;
        use cadmpeg_ir::design::ops::shared::JointMotion;

        use cadmpeg_f3d_native::records::feature::{
            assembly::{
                DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
            },
            joint_motion::{DesignJointLimitLanes, DesignJointMotion},
            scope::{DesignFeatureKind, DesignScopePayload},
        };
        let mut scopes = Vec::new();
        for index in [1, 2] {
            let mut scope = DesignParameterScope::try_empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{index}"),
                DesignFeatureKind::JointOrigin,
                index,
            )
            .unwrap();
            scope.with_joint_origin_transform(
                cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            );
            scopes.push(scope);
        }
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
        let assemble = |angle| {
            let mut scope = DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:design-parameter-scope#10",
                DesignFeatureKind::Assemble,
                10,
            )
            .unwrap();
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
                .map(|code| cadmpeg_f3d_native::records::identity::Located {
                    value: *code,
                    offset: 950,
                })
                .collect(),
            entry_words: Vec::new(),
            lanes: Vec::new(),
            lanes_malformed: false,
            instances: Vec::new(),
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
        let kind = |projection: &super::AssemblyJointProjection| {
            projection.joints[0].motion().unwrap().kind.clone()
        };
        let revolute = |axis| JointMotion::Revolute { axis };
        let slider = |axis| JointMotion::Slider { axis };

        let rigid = project(&[]);
        assert_eq!(kind(&rigid), JointMotion::Rigid);
        let [first, second] = rigid.joints[0]
            .connectors
            .each_ref()
            .map(|connector| connector.frame.rows()[2][3]);
        assert_eq!([first, second], [0.0, 10.0]);

        let hinge = project(&[motion(&[2], [1, 1])]);
        assert_eq!(kind(&hinge), revolute(FrameAxis::Z));
        assert_eq!(
            crate::test_support::loss_codes(&hinge.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        for (code, expected) in [
            (1, revolute(FrameAxis::Y)),
            (2, revolute(FrameAxis::Z)),
            (6, slider(FrameAxis::X)),
            (8, slider(FrameAxis::Z)),
        ] {
            let mut zero_lane = motion(&[code], [1, 1]);
            zero_lane.entry_words.push(
                cadmpeg_f3d_native::records::feature::joint_motion::DesignJointFreedomWord {
                    word: 1,
                    maximum: Some(0.0),
                    value: Some(0.0),
                    expression: None,
                },
            );
            let projected = project(&[zero_lane]);
            assert_eq!(kind(&projected), expected);
            for (connector, stored) in projected.joints[0]
                .connectors
                .iter()
                .zip(&rigid.joints[0].connectors)
            {
                assert_eq!(connector.frame, stored.frame);
            }
            if matches!(code, 6 | 8) {
                assert_eq!(
                    crate::test_support::loss_codes(&projected.losses),
                    [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
                );
            } else {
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

        let limited = project(&[motion(&[8], [1, 1])]);
        assert_eq!(kind(&limited), slider(FrameAxis::Z));
        assert_eq!(
            crate::test_support::loss_codes(&limited.losses),
            [crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind()]
        );

        let stated = |suppressed: bool, locked: bool, light_bulb: bool| {
            let flag =
                |value, offset| cadmpeg_f3d_native::records::identity::Located { value, offset };
            let mut stated = motion(&[2], [1, 1]);
            stated.activation = Some(
                cadmpeg_f3d_native::records::feature::joint_motion::DesignJointActivation {
                    locked: Some(flag(locked, 933)),
                    suppressed: flag(suppressed, 974),
                    light_bulb: flag(light_bulb, 979),
                },
            );
            let at = |depth| {
                let mut projection = project(std::slice::from_ref(&stated));
                crate::test_support::loss_codes(&projection.take_losses(depth))
            };
            assert!(at(DecodeDepth::Design).is_empty());
            at(DecodeDepth::Geometry)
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

        let resting = |flag: u8| {
            let mut resting = motion(&[1], [1, 1]);
            if let Some(lanes) = resting.limits.as_mut() {
                lanes.rest = Some(
                    cadmpeg_f3d_native::records::feature::joint_motion::DesignJointRest {
                        flag,
                        value: 0.25,
                    },
                );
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
        assert_eq!(kind(&resting(1)), revolute(FrameAxis::Y));
        assert_eq!(at(resting(1), DecodeDepth::Geometry), [rest]);
        assert!(at(resting(1), DecodeDepth::Design).is_empty());
        assert!(at(resting(0), DecodeDepth::Geometry).is_empty());

        let mut angled = scopes.clone();
        angled[2] = assemble(0.25);
        let inserts = crate::design::components::ComponentInserts::default();
        let angled =
            super::project_assembly_joints(&angled, &[], &inserts, &[motion(&[8], [0, 0])]);
        assert_eq!(kind(&angled), slider(FrameAxis::Z));
        let angle = angled.joints[0].motion().unwrap().angle.get();
        assert!((angle - 0.25).abs() < f64::EPSILON);
        assert!(at(angled, DecodeDepth::Geometry).is_empty());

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
                        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new());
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
        assert_eq!(
            kind(&project_rigid(&[motion(&[], [0, 0])])),
            JointMotion::Rigid
        );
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

        for (codes, flags, expected) in [
            (&[0][..], [0, 0], revolute(FrameAxis::X)),
            (&[2][..], [1, 0], revolute(FrameAxis::Z)),
            (&[8][..], [0, 1], slider(FrameAxis::Z)),
            (
                &[2, 7][..],
                [0, 0],
                JointMotion::PinSlot {
                    axis: FrameAxis::Z,
                    slide: FrameAxis::Y,
                },
            ),
        ] {
            let projection = project(&[motion(codes, flags)]);
            assert_eq!(kind(&projection), expected);
            assert!(at(projection, DecodeDepth::Geometry).is_empty());
        }

        let undecoded = crate::loss::F3dLossCode::AssemblyJointMotionUndecoded.kind();
        for unmapped in [
            motion(&[6, 7], [0, 0]),
            DesignJointMotion {
                lanes_malformed: true,
                ..motion(&[2], [0, 0])
            },
        ] {
            for depth in [DecodeDepth::Geometry, DecodeDepth::Design] {
                let projection = project(std::slice::from_ref(&unmapped));
                assert!(matches!(kind(&projection), JointMotion::Native(_)));
                assert_eq!(at(projection, depth), std::slice::from_ref(&undecoded));
            }
        }

        let mut compact = scopes.clone();
        compact
            .last_mut()
            .unwrap()
            .try_edit(|draft| {
                let DesignScopePayload::Assemble(alignment) = &draft.payload else {
                    panic!("an Assemble payload");
                };
                draft.payload = DesignScopePayload::AsBuilt(alignment.clone());
                crate::design::test_support::lengthen_scope_frame(draft, 355);
                draft.reference_count_offset = draft.byte_offset
                    + cadmpeg_core::decode::u64_from_index(
                        crate::layout::assembly_as_built_scope_378::REFERENCE_COUNT,
                    );
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        (20..27).collect(),
                    );
                draft.layout_fixture_references();
                draft.feature_ordinal_offset = draft.paired_byte_offset - 76;
            })
            .unwrap();
        assert!(super::compact_placement_as_built_scope(
            compact.last().unwrap()
        ));
        let projection = super::project_assembly_joints(
            &compact,
            &[],
            &crate::design::components::ComponentInserts::default(),
            &[DesignJointMotion {
                limits: None,
                ..motion(&[6, 7], [0, 0])
            }],
        );
        assert!(matches!(kind(&projection), JointMotion::Native(_)));
        assert_eq!(at(projection, DecodeDepth::Geometry), [undecoded]);
    }

    #[test]
    fn axial_connector_identity_excludes_axis_specific_occurrence_references() {
        let first = selector();
        let mut second = first.clone();
        second.selector.occurrence_reference += 1;
        second.selector.occurrence_reference_offset += 100;
        second.selector.selector_asset_id = second
            .selector
            .selector_asset_id
            .as_str()
            .to_ascii_uppercase()
            .try_into()
            .expect("GUID");
        second.selector.selector_context_id = second
            .selector
            .selector_context_id
            .as_str()
            .to_ascii_uppercase()
            .try_into()
            .expect("GUID");
        second.document.external_asset_id = second
            .document
            .external_asset_id
            .as_str()
            .to_ascii_uppercase()
            .try_into()
            .expect("GUID");
        assert!(first.selects_same_object(&second));
        assert_eq!(
            crate::record_ids::neutral_assembly_axial_object_id(&first),
            crate::record_ids::neutral_assembly_axial_object_id(&second)
        );

        second.external_object_reference += 1;
        assert_ne!(
            crate::record_ids::neutral_assembly_axial_object_id(&first),
            crate::record_ids::neutral_assembly_axial_object_id(&second)
        );
    }
}
