// SPDX-License-Identifier: Apache-2.0
//! Construction operand groups, paths, transforms, and identities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::extrude_roles::{
    assign_extrude_face_roles, assign_slotted_extrude_face_targets, first_target_is_absent,
};
use super::extrude_selections::parse_extrude_identity_member;
use super::face_sources::OperandHeaderIndex;
use super::tail_marker::is_following_tail_marker;
use crate::container::ContainerScan;
use crate::design::decode::mesh::MESH_OPERATION_GROUP_TYPE_GUID;
use crate::design::decode::record::{recover, DesignRecord};
use crate::design::decode::scopes::extrude::{
    extrude_reference_slots, is_class_296_two_sided_to_faces_scope,
};
use crate::design::decode::scopes::parameter_scope::payload_prologue;
use crate::design::decode::scopes::shared_frames::marked_record_reference;
use crate::design::decode::scopes::shared_frames::rigid_transform_at;
use crate::design::decode::text::design_record_id;
use crate::design::{design_feature_family, is_solid_primitive, DesignFeatureFamily};
use crate::layout::{
    construction_operand_affine_transform_frame as trailing_affine,
    construction_operand_extended_path_prefix as extended_path,
    indexed_design_record_header as indexed_header, split_body_compact_group_prefix as split_group,
};
use crate::loss::named_records::NamedRecords;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{lp_ascii_filtered_view, take_reference};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudeStart,
};
use cadmpeg_f3d_native::records::feature::mesh_operation::PLANE_CUT_KIND;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;
use cadmpeg_f3d_native::records::references::LostEdgeReference;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandIdentity, DesignConstructionOperandRole,
    DesignConstructionPersistentIdentity, DesignConstructionTrackingPath,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignOperandRole,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Cause;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

pub(super) fn reference_group_parse(
    stream_types: &crate::design::decode::meta::StreamTypes<'_>,
    record_index: u32,
    parse: impl FnOnce() -> ConstructionOperandGroupParse,
) -> ConstructionOperandGroupParse {
    use crate::design::decode::placement_construction;

    let registered = |expected: &str| {
        stream_types
            .get(u64::from(record_index))
            .is_some_and(|(type_guid, _)| type_guid.eq_ignore_ascii_case(expected))
    };
    if registered(POINT_DATA_TYPE_GUID) {
        return ConstructionOperandGroupParse::NotAGroup;
    }
    match parse() {
        ConstructionOperandGroupParse::Unclosed
            if registered(placement_construction::TYPE_GUID) =>
        {
            ConstructionOperandGroupParse::NotAGroup
        }
        read => read,
    }
}

pub(crate) fn decode_construction_operand_groups(
    scan: &ContainerScan,
    scopes: &mut [DesignParameterScope],
    headers: &OperandHeaderIndex,
    types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) -> Result<Vec<DesignConstructionOperandGroup>, CodecError> {
    let mut out = Vec::new();
    let mut record_offsets = HashMap::<&str, OnceCell<IndexedRecordOffsets>>::new();
    let mut split_metadata = HashMap::new();
    let mut stream_types = HashMap::new();
    let mut without_first_target = std::collections::HashSet::new();
    for scope in scopes.iter_mut().filter(|scope| {
        use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind as Kind;
        let kind = scope.kind();
        let family = design_feature_family(&kind);
        matches!(
            family,
            Some(
                DesignFeatureFamily::Extrude
                    | DesignFeatureFamily::Coil
                    | DesignFeatureFamily::Loft
                    | DesignFeatureFamily::Sweep
                    | DesignFeatureFamily::Pipe
                    | DesignFeatureFamily::OffsetFaces
                    | DesignFeatureFamily::Revolve
                    | DesignFeatureFamily::Shell
                    | DesignFeatureFamily::Thicken
                    | DesignFeatureFamily::Move
                    | DesignFeatureFamily::SurfacePatch
                    | DesignFeatureFamily::SurfaceRuled
                    | DesignFeatureFamily::BoundaryFill
                    | DesignFeatureFamily::Split
                    | DesignFeatureFamily::Draft
                    | DesignFeatureFamily::ReplaceFace
                    | DesignFeatureFamily::SurfaceOffset
                    | DesignFeatureFamily::SurfaceTrim
                    | DesignFeatureFamily::Scale
                    | DesignFeatureFamily::CircularPattern
                    | DesignFeatureFamily::RectangularPattern
                    | DesignFeatureFamily::Mirror
                    | DesignFeatureFamily::Fillet
                    | DesignFeatureFamily::Chamfer
            )
        ) || matches!(
            kind,
            Kind::Align
                | Kind::SplitFace
                | Kind::PathPattern
                | Kind::RemoveBody
                | Kind::ReverseNormal
                | Kind::SurfaceStitch
                | Kind::MoveFace
                | Kind::Modify
                | Kind::DeleteFace
                | Kind::SurfaceDeleteFace
                | Kind::SurfaceUntrim
                | Kind::UnStitch
                | Kind::Decal
                | Kind::Thread
                | Kind::Hole
                | Kind::BaseFlange
                | Kind::ContourFlange
                | Kind::Bend
                | Kind::ConvertToSheetMetal
                | Kind::Rip
                | Kind::CornerClosure
                | Kind::Unfold
                | Kind::EdgeFlange
                | Kind::Hem
        ) || (kind == Kind::Emboss && scope.emboss_operand_construction().is_some())
            || is_solid_primitive(&kind)
            || matches!(
                scope.payload(),
                cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::SilhouetteSplit(
                    Some(_)
                )
            )
            || scope.mesh_face_groups().is_some()
            || scope.kind_name() == PLANE_CUT_KIND
            || scope.rib_operation().is_some()
    }) {
        let scope_group_start = out.len();
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let offsets = record_offsets.entry(stream).or_default();
        let metadata = if design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Split) {
            split_metadata
                .entry(stream)
                .or_insert_with(|| {
                    crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)
                        .ok()
                        .flatten()
                })
                .as_deref()
        } else {
            None
        };
        let registered = stream_types.entry(stream).or_insert_with(|| {
            crate::design::decode::meta::stream_types_by_entity(types, &entry.name)
        });
        let mut unclosed = Vec::new();
        for (ordinal, record_index) in scope.reference_members().values().copied().enumerate() {
            if scope.kind()
                == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::SilhouetteSplit
                && ordinal != 2
            {
                continue;
            }
            if scope.emboss_operand_construction().is_some() && !matches!(ordinal, 0 | 2) {
                continue;
            }
            if scope.kind_name() == PLANE_CUT_KIND
                && registered
                    .get(u64::from(record_index))
                    .is_none_or(|(type_guid, _)| {
                        type_guid.eq_ignore_ascii_case(MESH_OPERATION_GROUP_TYPE_GUID)
                    })
            {
                continue;
            }
            let (Ok(ordinal), Some(header)) =
                (u32::try_from(ordinal), headers.get(&(stream, record_index)))
            else {
                continue;
            };
            match reference_group_parse(registered, record_index, || {
                parse_construction_operand_group_in_stream(
                    bytes,
                    scope,
                    ordinal,
                    &RecordFrame::from(*header),
                    offsets.get_or_init(|| IndexedRecordOffsets::build(bytes)),
                    metadata,
                )
            }) {
                ConstructionOperandGroupParse::Complete(group) => {
                    push_construction_operand_group(
                        &mut out,
                        group,
                        &entry.name,
                        header.byte_offset,
                    );
                }
                ConstructionOperandGroupParse::Unclosed => {
                    unclosed.push(record_index);
                }
                ConstructionOperandGroupParse::NotAGroup => {}
            }
        }
        scope.unclosed_construction_operand_groups = unclosed;
        if design_feature_family(&scope.kind()) == Some(DesignFeatureFamily::Extrude) {
            let slots = extrude_reference_slots(bytes, scope);
            let groups = &mut out[scope_group_start..];
            assign_extrude_face_roles(scope, groups, slots.and_then(|slots| slots[6]));
            assign_slotted_extrude_face_targets(scope, groups, slots);
            if first_target_is_absent(scope, groups, slots) {
                without_first_target.insert(scope.id.clone());
            }
        }
    }
    for scope in scopes.iter_mut() {
        let absent = without_first_target.contains(&scope.id);
        if let Some(extrude) = scope.extrude_mut() {
            extrude.extrude_first_target_absent = absent;
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub(super) fn push_construction_operand_group(
    out: &mut Vec<DesignConstructionOperandGroup>,
    mut group: Box<DesignConstructionOperandGroup>,
    stream: &str,
    offset: u64,
) {
    group.id = design_record_id(stream, ":design-construction-operand-group#", offset);
    out.push(*group);
}

pub(crate) enum ConstructionOperandGroupParse {
    NotAGroup,
    Unclosed,
    Complete(Box<DesignConstructionOperandGroup>),
}

impl ConstructionOperandGroupParse {
    #[cfg(test)]
    pub(super) fn complete(self) -> Option<DesignConstructionOperandGroup> {
        match self {
            Self::Complete(group) => Some(*group),
            Self::NotAGroup | Self::Unclosed => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingExtrudeRole {
    BodiesA,
    BodiesB,
    Profile,
    Faces(DesignExtrudeFaceEncoding),
}

/// Interpret the role of a counted group owned by an Extrude scope.
///
/// The `0x12` face-group role is a legacy spelling of the one-sided-to-face
/// termination group. Class-296 two-sided-to-faces scopes use the same role
/// for their termination groups. It is also a valid Thicken role, so the
/// extent and exact-layout gates are part of this admission rule rather than
/// a global role alias.
pub(crate) fn extrude_has_selected_termination(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.extrude_prologue(),
        Some(DesignExtrudePrologue::ReferenceAware {
            common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                start: DesignExtrudeStart::ProfilePlane,
                ..
            },
            extent: DesignExtrudeExtent::OneSidedToFace | DesignExtrudeExtent::TwoSidedToFaces,
            first_side_target_ordinal: None,
            ..
        })
    )
}

/// Whether `scope` has the current layout, starts at a selected face, and ends
/// each of two sides at a target face.
pub(crate) fn starts_and_ends_at_faces_of_two_sides(scope: &DesignParameterScope) -> bool {
    matches!(
        scope.extrude_prologue(),
        Some(DesignExtrudePrologue::ReferenceAware {
            common: cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                start: DesignExtrudeStart::FromFace,
                ..
            },
            extent: DesignExtrudeExtent::TwoSidedToFaces,
            ..
        })
    )
}

pub(super) fn extrude_operand_role(
    scope: &DesignParameterScope,
    role: DesignOperandRole,
) -> Option<PendingExtrudeRole> {
    if design_feature_family(&scope.kind()) != Some(DesignFeatureFamily::Extrude) {
        return None;
    }
    match role {
        DesignOperandRole::BODIES_A => Some(PendingExtrudeRole::BodiesA),
        DesignOperandRole::BODIES_B => Some(PendingExtrudeRole::BodiesB),
        DesignOperandRole::PROFILE => Some(PendingExtrudeRole::Profile),
        DesignOperandRole::FACES => {
            Some(PendingExtrudeRole::Faces(DesignExtrudeFaceEncoding::Faces))
        }
        DesignOperandRole::ROLE_0X5
            if scope.extrude_prologue().map(DesignExtrudePrologue::start)
                == Some(DesignExtrudeStart::FromFace) =>
        {
            Some(PendingExtrudeRole::Faces(
                DesignExtrudeFaceEncoding::SelectedStart,
            ))
        }
        DesignOperandRole::ROLE_0X5 if extrude_has_selected_termination(scope) => Some(
            PendingExtrudeRole::Faces(DesignExtrudeFaceEncoding::SelectedStart),
        ),
        DesignOperandRole::ROLE_0X12
            if scope
                .extrude_prologue()
                .and_then(DesignExtrudePrologue::extent)
                .is_some_and(|extent| {
                    matches!(
                        extent,
                        DesignExtrudeExtent::OneSidedToFace
                            | DesignExtrudeExtent::TwoSidedTargetToDistanceOptionZero
                            | DesignExtrudeExtent::TwoSidedToTargetsOptionZero
                            | DesignExtrudeExtent::TwoSidedToTargetsOptionTwo
                            | DesignExtrudeExtent::TwoSidedThroughAllToFace
                    )
                }) =>
        {
            Some(PendingExtrudeRole::Faces(
                DesignExtrudeFaceEncoding::LegacyTermination,
            ))
        }
        DesignOperandRole::ROLE_0X12
            if is_class_296_two_sided_to_faces_scope(scope)
                || starts_and_ends_at_faces_of_two_sides(scope) =>
        {
            Some(PendingExtrudeRole::Faces(
                DesignExtrudeFaceEncoding::LegacyTermination,
            ))
        }
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RecordFrame {
    pub(crate) record_index: u32,
    pub(crate) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(crate) byte_offset: u64,
}

impl From<&DesignRecordHeader> for RecordFrame {
    fn from(header: &DesignRecordHeader) -> Self {
        Self {
            record_index: header.record_index,
            class_tag: header.class_tag.clone(),
            byte_offset: header.byte_offset,
        }
    }
}

/// Read the construction-operand group at `header`.
///
/// The record's members are a leading-block presence byte, the property block
/// its presence byte gates, the counted member run, two optional references,
/// the counted trailing-reference run, a zero u32 and the u32 role, ten zero bytes, an
/// ordinal, a duration, and a repeat of the ordinal that one container
/// generation omits. The class-328 Move form has one null and one present
/// auxiliary reference, a zero trailing count, and a retained null trailing
/// slot before the role. The ordinary tail is a reference to record `N + 2`,
/// a flag block, a reference to record `N + 1`, a zero byte, the owning scope's
/// reference, and the same-index paired header. One container generation
/// prefixes the flag block with a further byte. A tail can reference a
/// separate status record in place of record `N + 2`.
/// Exactly one ordinal and flag combination reaches the same-index paired
/// header with the required references.
#[cfg(test)]
pub(crate) fn parse_construction_operand_group(
    bytes: &[u8],
    scope: &DesignParameterScope,
    scope_reference_ordinal: u32,
    header: &RecordFrame,
) -> ConstructionOperandGroupParse {
    let offsets = IndexedRecordOffsets::build(bytes);
    parse_construction_operand_group_with_offsets(
        bytes,
        scope,
        scope_reference_ordinal,
        header,
        &offsets,
    )
}

pub(crate) fn parse_construction_operand_group_with_offsets(
    bytes: &[u8],
    scope: &DesignParameterScope,
    scope_reference_ordinal: u32,
    header: &RecordFrame,
    offsets: &IndexedRecordOffsets,
) -> ConstructionOperandGroupParse {
    parse_construction_operand_group_in_stream(
        bytes,
        scope,
        scope_reference_ordinal,
        header,
        offsets,
        None,
    )
}

pub(super) fn parse_construction_operand_group_in_stream(
    bytes: &[u8],
    scope: &DesignParameterScope,
    scope_reference_ordinal: u32,
    header: &RecordFrame,
    offsets: &IndexedRecordOffsets,
    split_metadata: Option<&crate::metastream::MetaStream>,
) -> ConstructionOperandGroupParse {
    use ConstructionOperandGroupParse::{Complete, NotAGroup, Unclosed};

    let Ok(start) = usize::try_from(header.byte_offset) else {
        return NotAGroup;
    };
    // The indexed header is the three-digit class tag, the u64 entity id whose
    // low word is the record index, and the record's own empty name.
    let (Some(header_end), Some(empty_name_end)) =
        (start.checked_add(11_usize), start.checked_add(19_usize))
    else {
        return NotAGroup;
    };
    if bytes.get(header_end..empty_name_end) != Some(&[0; 8]) {
        return NotAGroup;
    }
    let Some(search_start) = start.checked_add(1_usize) else {
        return NotAGroup;
    };
    let end = offsets
        .first_at_or_after(search_start, header.record_index)
        .unwrap_or(bytes.len());
    let Some(record_bytes) = bytes.get(..end) else {
        return NotAGroup;
    };
    let Some(mut cursor) = payload_prologue(record_bytes, empty_name_end, end) else {
        return NotAGroup;
    };
    let member_count_at = cursor;
    let Some(member_count) = View::u32_le_at(record_bytes, cursor) else {
        return NotAGroup;
    };
    let Some(next) = cursor.checked_add(4_usize) else {
        return NotAGroup;
    };
    cursor = next;
    if end
        .checked_sub(cursor)
        .is_none_or(|remaining| index_from_u32(member_count) > remaining)
    {
        return NotAGroup;
    }
    let members_at = cursor;
    for _ in 0..member_count {
        if take_record_reference(record_bytes, &mut cursor).is_none() {
            return NotAGroup;
        }
    }
    let mut auxiliary_slots = [None; 2];
    let mut auxiliary_reference_slots = [false; 2];
    for (present, slot) in auxiliary_reference_slots
        .iter_mut()
        .zip(&mut auxiliary_slots)
    {
        if record_bytes.get(cursor) == Some(&0) {
            let Some(next) = cursor.checked_add(1_usize) else {
                return NotAGroup;
            };
            cursor = next;
            continue;
        }
        *present = true;
        let Some((record_index, offset)) = take_record_reference(record_bytes, &mut cursor) else {
            return NotAGroup;
        };

        *slot = Some(cadmpeg_f3d_native::records::identity::Located {
            value: record_index,
            offset,
        });
    }
    let Some(trailing_count) = View::u32_le_at(record_bytes, cursor) else {
        return NotAGroup;
    };
    let Some(next) = cursor.checked_add(4_usize) else {
        return NotAGroup;
    };
    cursor = next;
    if end
        .checked_sub(cursor)
        .is_none_or(|remaining| index_from_u32(trailing_count) > remaining)
    {
        return NotAGroup;
    }
    let trailing_at = cursor;
    for _ in 0..trailing_count {
        if take_record_reference(record_bytes, &mut cursor).is_none() {
            return NotAGroup;
        }
    }
    let legacy_move_class_328 = scope.kind()
        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Move
        && header.class_tag.as_str() == "328"
        && auxiliary_reference_slots == [false, true]
        && header.record_index.checked_add(13).is_some_and(|expected| {
            auxiliary_slots[1].is_some_and(|record| record.value == expected)
        })
        && trailing_count == 0;
    if legacy_move_class_328 {
        if record_bytes.get(cursor) != Some(&0) {
            return NotAGroup;
        }
        let Some(next) = cursor.checked_add(1_usize) else {
            return NotAGroup;
        };
        cursor = next;
    }
    let role_at = cursor;
    let (Some(0), Some(role)) = (
        View::u32_le_at(record_bytes, role_at),
        View::u64_le_at(record_bytes, role_at),
    ) else {
        return NotAGroup;
    };
    let role = DesignOperandRole::from_raw(role);
    let Some(next) = cursor.checked_add(8_usize) else {
        return NotAGroup;
    };
    cursor = next;
    let Some(zero_end) = cursor.checked_add(10_usize) else {
        return NotAGroup;
    };
    if record_bytes.get(cursor..zero_end) != Some(&[0; 10]) {
        return NotAGroup;
    }
    cursor = zero_end;
    let opaque_index_at = cursor;
    let Some(opaque_scalar_at) = cursor.checked_add(4_usize) else {
        return NotAGroup;
    };
    let (Some(opaque_index), Some(opaque_scalar)) = (
        View::u32_le_at(record_bytes, cursor),
        View::f64_le_at(record_bytes, opaque_scalar_at),
    ) else {
        return NotAGroup;
    };
    let Some(opaque_index) = std::num::NonZeroU32::new(opaque_index) else {
        return NotAGroup;
    };
    let Some(opaque_scalar) = cadmpeg_ir::scalar::FiniteReal::new(opaque_scalar) else {
        return NotAGroup;
    };
    let Some(next) = cursor.checked_add(12_usize) else {
        return NotAGroup;
    };
    cursor = next;

    let Some(nested_index) = header.record_index.checked_add(1) else {
        return Unclosed;
    };
    let compact_split_group = scope.kind()
        == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Split
        && member_count != 0
        && member_count_at.checked_sub(start) == Some(split_group::MEMBER_COUNT)
        && auxiliary_reference_slots == [false, false]
        && trailing_count == 1
        && match role {
            DesignOperandRole::ROLE_0X21 => scope_reference_ordinal == 0,
            DesignOperandRole::BODIES_A => scope_reference_ordinal >= 2,
            _ => false,
        };
    let mut closed = None;
    for repeats_ordinal in [true, false] {
        let mut tail = cursor;
        if repeats_ordinal {
            if View::u32_le_at(record_bytes, tail) != Some(opaque_index.get()) {
                continue;
            }
            let Some(next) = tail.checked_add(4_usize) else {
                continue;
            };
            tail = next;
        }
        let Some(close) =
            super::tail_marker::selection_close(record_bytes, tail, header.record_index, Some(end))
        else {
            continue;
        };
        if close.owner != scope.record_index {
            continue;
        }
        let flags = close.separator;
        let &[.., variant_flag, closing_byte] = flags else {
            continue;
        };
        if variant_flag > 1 || closing_byte > 1 {
            continue;
        }
        let variant = variant_flag != 0;
        let closing_flag = closing_byte != 0;
        let ordinary = Some(close.status) == header.record_index.checked_add(2);
        let Some((paired_class_tag, after_tag)) =
            lp_ascii_filtered_view(bytes, end, 3..=3, u8::is_ascii_digit)
        else {
            continue;
        };
        if View::u32_le_at(bytes, after_tag) != Some(header.record_index) {
            continue;
        }
        let compact = !ordinary
            && compact_split_group
            && repeats_ordinal
            && flags == [0, 0]
            && marked_record_reference(record_bytes, close.status_at) == Some(close.status)
            && split_metadata.is_some_and(|meta| {
                super::split_groups::registered_companion(bytes, meta, header, close.status)
            });
        if !ordinary && !compact {
            let Some(marker_after) = after_tag.checked_add(size_of::<u32>()) else {
                continue;
            };
            let separate_marker = repeats_ordinal
                && close.status > nested_index
                && is_following_tail_marker(bytes, offsets, close.status, marker_after);
            if !separate_marker {
                continue;
            }
        }
        if closed
            .replace((
                variant,
                closing_flag,
                close.paired_at,
                paired_class_tag.to_owned(),
                compact,
            ))
            .is_some()
        {
            return Unclosed;
        }
    }
    let Some((variant, closing_flag, paired_at, paired_class_tag, compact)) = closed else {
        return Unclosed;
    };

    let operand_role = match extrude_operand_role(scope, role) {
        Some(PendingExtrudeRole::BodiesA) => DesignConstructionOperandRole::ExtrudeBodiesA,
        Some(PendingExtrudeRole::BodiesB) => DesignConstructionOperandRole::ExtrudeBodiesB,
        Some(PendingExtrudeRole::Profile) => DesignConstructionOperandRole::ExtrudeProfile,
        Some(PendingExtrudeRole::Faces(_)) | None => DesignConstructionOperandRole::Other(role),
    };
    let (Ok(member_count_offset), Ok(role_offset), Ok(opaque_index_offset), Ok(paired_byte_offset)) = (
        u64::try_from(member_count_at),
        u64::try_from(role_at),
        u64::try_from(opaque_index_at),
        u64::try_from(paired_at),
    ) else {
        return Unclosed;
    };
    let Ok(paired_class_tag) =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from(paired_class_tag)
    else {
        return Unclosed;
    };
    let Ok(opaque_scalar) = cadmpeg_ir::scalar::NonNegativeReal::try_from(opaque_scalar) else {
        return Unclosed;
    };
    if trailing_count > 1 {
        return Unclosed;
    }
    let mut members = Vec::new();
    let mut cursor = members_at;
    for _ in 0..member_count {
        let Some((value, offset)) = take_record_reference(record_bytes, &mut cursor) else {
            return NotAGroup;
        };
        members.push(cadmpeg_f3d_native::records::identity::Located { value, offset });
    }
    let Some(member_take) = members.len().checked_add(1_usize) else {
        return Unclosed;
    };
    if compact
        && !scope
            .reference_members()
            .values()
            .skip(index_from_u32(scope_reference_ordinal))
            .take(member_take)
            .copied()
            .eq(std::iter::once(header.record_index)
                .chain(members.iter().map(|member| member.value)))
    {
        return Unclosed;
    }
    let auxiliary_records = auxiliary_slots.into_iter().flatten().collect::<Vec<_>>();
    let mut trailing_records = Vec::new();
    let mut cursor = trailing_at;
    for _ in 0..trailing_count {
        let Some((value, offset)) = take_record_reference(record_bytes, &mut cursor) else {
            return NotAGroup;
        };
        trailing_records.push(cadmpeg_f3d_native::records::identity::Located { value, offset });
    }
    let Some(opaque_scalar_offset) = opaque_index_offset.checked_add(4_u64) else {
        return Unclosed;
    };
    let Ok(frame) = DesignConstructionOperandGroupFrame::from_parts(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupFrameDraft {
            member_count_offset,
            auxiliary_records,
            auxiliary_paths: Vec::new(),
            trailing_records,
            trailing_transforms: Vec::new(),
            trailing_dual_transforms: Vec::new(),
            trailing_flags: Vec::new(),
            opaque_index,
            opaque_index_offset,
            opaque_scalar,
            opaque_scalar_offset,
            variant,
            closing_flag,
        },
    ) else {
        return Unclosed;
    };
    let Ok(group) = DesignConstructionOperandGroup::try_from(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
            id: String::new(),
            scope_record_index: scope.record_index,
            scope_reference_ordinal,
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            members,
            lost_edge_references: Vec::new(),
            frame,
            operand_role,
            role_offset,
            paired_class_tag,
            paired_byte_offset,
        },
    ) else {
        return Unclosed;
    };
    Complete(Box::new(group))
}

pub(super) fn construction_tracking_registry<'cache>(
    scan: &ContainerScan,
    bulk_name: &str,
    registries: &'cache mut HashMap<String, Option<super::tracking_registration::Registry>>,
) -> Result<Option<&'cache super::tracking_registration::Registry>, CodecError> {
    let registry = match registries.entry(bulk_name.to_owned()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) => slot.insert(
            crate::design::decode::meta::metadata_for_bulk_stream(scan, bulk_name)?
                .map(super::tracking_registration::Registry::new),
        ),
    };
    Ok(registry.as_ref())
}

pub(crate) fn bind_construction_operand_trailing_records(
    scan: &ContainerScan,
    groups: &mut [DesignConstructionOperandGroup],
    headers: &OperandHeaderIndex,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut registries = HashMap::new();
    for group in groups {
        group
            .frame
            .try_set_trailing_transforms(Vec::new())
            .map_err(CodecError::Malformed)?;
        group
            .frame
            .try_set_trailing_dual_transforms(Vec::new())
            .map_err(CodecError::Malformed)?;
        group
            .frame
            .try_set_trailing_flags(Vec::new())
            .map_err(CodecError::Malformed)?;
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let mut trailing_transforms = Vec::new();
        let mut trailing_dual_transforms = Vec::new();
        let mut trailing_flags = Vec::new();
        for record in group.frame.trailing_records() {
            let Some(header) = headers.get(&(stream, record.value)) else {
                continue;
            };
            if let Some(transform) = parse_construction_operand_transform(bytes, header) {
                if transform.record_index().checked_add(1)
                    != Some(transform.following_record_index())
                    && !construction_tracking_registry(scan, &entry.name, &mut registries)?
                        .is_some_and(|registry| registry.supports_transform(&transform))
                {
                    continue;
                }
                trailing_transforms.push(transform);
            } else if let Some(transform) = parse_construction_operand_dual_transform(bytes, header)
            {
                trailing_dual_transforms.push(transform);
            } else if let Some(flag) = parse_construction_operand_flag(bytes, header) {
                trailing_flags.push(flag);
            }
        }
        let group_record = DesignRecord::entity(&entry.name, group.record_index);
        let group_record = usize::try_from(group.byte_offset)
            .ok()
            .map_or(group_record, |offset| group_record.at(offset));
        let bind_trailing = (|| -> Result<(), CodecError> {
            group
                .frame
                .try_set_trailing_transforms(trailing_transforms)
                .map_err(CodecError::Malformed)?;
            group
                .frame
                .try_set_trailing_dual_transforms(trailing_dual_transforms)
                .map_err(CodecError::Malformed)?;
            group
                .frame
                .try_set_trailing_flags(trailing_flags)
                .map_err(CodecError::Malformed)?;
            Ok(())
        })();
        recover(
            bind_trailing,
            losses,
            Cause::Unreadable,
            group_record,
            format_args!(
                "Construction operand group {} in {}",
                group.record_index, entry.name
            ),
        )?;
    }
    Ok(())
}

pub(super) fn parse_construction_operand_flag(
    bytes: &[u8],
    header: &DesignRecordHeader,
) -> Option<cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandFlag> {
    let start = usize::try_from(header.byte_offset).ok()?;
    let value_at = start.checked_add(22_usize)?;
    if bytes.get(start.checked_add(11_usize)?..start.checked_add(21_usize)?)? != [0; 10]
        || bytes.get(start.checked_add(21_usize)?) != Some(&1)
        || bytes.get(start.checked_add(23_usize)?) != Some(&0)
    {
        return None;
    }
    let value = match bytes.get(value_at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    Some(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandFlag {
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            value,
            value_offset: u64::try_from(value_at).ok()?,
        },
    )
}

pub(crate) fn bind_construction_operand_paths(
    scan: &ContainerScan,
    groups: &mut [DesignConstructionOperandGroup],
    headers: &OperandHeaderIndex,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for group in groups {
        group
            .frame
            .try_set_auxiliary_paths(Vec::new())
            .map_err(CodecError::Malformed)?;
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let mut auxiliary_paths = Vec::new();
        for record in &group.frame.auxiliary_records {
            let Some(header) = headers.get(&(stream, record.value)) else {
                continue;
            };
            if let Some(path) =
                parse_construction_operand_path(bytes, group.scope_record_index, header)
            {
                auxiliary_paths.push(path);
            }
        }
        let group_record = DesignRecord::entity(&entry.name, group.record_index);
        let group_record = usize::try_from(group.byte_offset)
            .ok()
            .map_or(group_record, |offset| group_record.at(offset));
        recover(
            group
                .frame
                .try_set_auxiliary_paths(auxiliary_paths)
                .map_err(CodecError::Malformed),
            losses,
            Cause::Unreadable,
            group_record,
            format_args!(
                "Construction operand group {} in {}",
                group.record_index, entry.name
            ),
        )?;
    }
    Ok(())
}

pub(super) fn parse_construction_operand_path(
    bytes: &[u8],
    expected_scope_record_index: u32,
    header: &DesignRecordHeader,
) -> Option<cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandPath> {
    let start = usize::try_from(header.byte_offset).ok()?;
    let entity_at = if bytes.get(start.checked_add(11_usize)?..start.checked_add(21_usize)?)?
        == [0; 10]
        && bytes.get(start.checked_add(21_usize)?) == Some(&1)
    {
        start.checked_add(22_usize)?
    } else if extended_construction_path_prefix(bytes, start)? {
        start.checked_add(extended_path::ENTITY_REFERENCE)?
    } else {
        return None;
    };
    let entity_ref = View::u64_le_at(bytes, entity_at)?;
    let entity_ref_offset = u64::try_from(entity_at).ok()?;
    let placement_at = entity_at.checked_add(8_usize)?;
    let (placement, mut cursor) = if bytes.get(placement_at..placement_at.checked_add(3_usize)?)?
        == [0; 3]
    {
        let transform = rigid_transform_at(bytes, placement_at.checked_add(3_usize)?)?;
        if bytes.get(placement_at.checked_add(131_usize)?) != Some(&0) {
            return None;
        }
        (
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionPathPlacement::Transform(
                    transform,
                ),
                placement_at.checked_add(132_usize)?,
            )
    } else {
        let variant = match bytes.get(placement_at..placement_at.checked_add(4_usize)?)? {
            [0, 0, variant @ (0 | 1), 0] => *variant != 0,
            _ => return None,
        };
        (
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionPathPlacement::Compact(
                    variant,
                ),
                placement_at.checked_add(4_usize)?,
            )
    };
    let (scope_record_index, scope_record_index_offset) =
        take_record_reference(bytes, &mut cursor)?;
    if scope_record_index != expected_scope_record_index {
        return None;
    }
    let (nested_record_index, nested_record_index_offset) =
        take_record_reference(bytes, &mut cursor)?;
    if nested_record_index != header.record_index.checked_add(2)?
        || bytes.get(cursor..cursor.checked_add(6_usize)?)? != [0; 6]
    {
        return None;
    }
    let following_at = cursor.checked_add(6)?;
    let (following_class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, following_at, 3..=3, u8::is_ascii_digit)?;
    let following_record_index = View::u32_le_at(bytes, after_tag)?;
    if following_record_index != header.record_index.checked_add(1)? {
        return None;
    }
    cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandPath::try_new(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandPathDraft {
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            entity_ref,
            entity_ref_offset,
            placement,
            scope_record_index,
            scope_record_index_offset,
            nested_record_index,
            nested_record_index_offset,
            following_record_index,
            following_byte_offset: u64::try_from(following_at).ok()?,
            following_class_tag: crate::design::decode::text::class_tag_from_view(
                following_class_tag,
            )
            .ok()?,
        },
    )
    .ok()
}

pub(super) fn extended_construction_path_prefix(bytes: &[u8], start: usize) -> Option<bool> {
    let zero_run = start.checked_add(extended_path::ZERO_RUN)?;
    let prefix_value_at = start.checked_add(extended_path::PREFIX_VALUE)?;
    let trailing_zero_run = start.checked_add(extended_path::TRAILING_ZERO_RUN)?;
    let entity_marker_at = start.checked_add(extended_path::ENTITY_MARKER)?;
    Some(
        zeros_in(bytes, zero_run..prefix_value_at)
            && matches!(
                View::u32_le_at(bytes, prefix_value_at)?,
                crate::layout::assembly_locator_prefix_two::WORD_VALUE
                    | extended_path::PREFIX_VALUE_VALUE
            )
            && zeros_in(bytes, trailing_zero_run..entity_marker_at)
            && *bytes.get(entity_marker_at)? == extended_path::ENTITY_MARKER_VALUE,
    )
}

pub(super) fn parse_construction_operand_transform(
    bytes: &[u8],
    header: &DesignRecordHeader,
) -> Option<cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandTransform>
{
    let start = usize::try_from(header.byte_offset).ok()?;
    let transform_at = start.checked_add(trailing_affine::MATRIX)?;
    let following_at = start.checked_add(trailing_affine::LEN)?;
    if bytes.get(start.checked_add(indexed_header::LEN)?..transform_at)?
        != [0; trailing_affine::MATRIX - indexed_header::LEN]
        || bytes.get(start.checked_add(trailing_affine::TRAILER)?..following_at)? != [1, 0]
    {
        return None;
    }
    let transform = rigid_transform_at(bytes, transform_at)?;
    let (following_class_tag, after_tag) =
        lp_ascii_filtered_view(bytes, following_at, 3..=3, u8::is_ascii_digit)?;
    let following_record_index = View::u32_le_at(bytes, after_tag)?;
    if following_record_index <= header.record_index {
        return None;
    }
    cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandTransform::try_new(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandTransformDraft {
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            transform,
            transform_offset: u64::try_from(transform_at).ok()?,
            following_record_index,
            following_byte_offset: u64::try_from(following_at).ok()?,
            following_class_tag: crate::design::decode::text::class_tag_from_view(
                following_class_tag,
            )
            .ok()?,
        },
    )
    .ok()
}

pub(super) fn parse_construction_operand_dual_transform(
    bytes: &[u8],
    header: &DesignRecordHeader,
) -> Option<
    cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandDualTransform,
> {
    let start = usize::try_from(header.byte_offset).ok()?;
    if bytes.get(start.checked_add(11_usize)?..start.checked_add(21_usize)?)? != [0; 10]
        || bytes.get(start.checked_add(277_usize)?) != Some(&0)
    {
        return None;
    }
    let first_at = start.checked_add(21)?;
    let second_at = start.checked_add(149)?;
    Some(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandDualTransform {
            record_index: header.record_index,
            byte_offset: header.byte_offset,
            class_tag: header.class_tag.clone(),
            first_transform: rigid_transform_at(bytes, first_at)?,
            first_transform_offset: u64::try_from(first_at).ok()?,
            second_transform: rigid_transform_at(bytes, second_at)?,
            second_transform_offset: u64::try_from(second_at).ok()?,
        },
    )
}

pub(super) fn take_record_reference(bytes: &[u8], at: &mut usize) -> Option<(u32, u64)> {
    let target_at = at.checked_add(1)?;
    let reference = take_reference(bytes, at)?;
    let (target, _) = reference.local()?;
    Some((u32::try_from(target).ok()?, u64::try_from(target_at).ok()?))
}

pub(crate) fn decode_construction_operand_identities(
    scan: &ContainerScan,
    groups: &[DesignConstructionOperandGroup],
    headers: &OperandHeaderIndex,
) -> Result<(Vec<DesignConstructionOperandIdentity>, NamedRecords), CodecError> {
    let mut registries = HashMap::new();
    let mut untyped = NamedRecords::default();
    let mut out = Vec::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let Some(trailing_record_index) = group
            .frame
            .trailing_records()
            .first()
            .map(|record| &record.value)
        else {
            continue;
        };
        let Some(wrapper_header) = headers.get(&(stream, *trailing_record_index)) else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let registry = construction_tracking_registry(scan, &entry.name, &mut registries)?;
        if let Some(mut identity) =
            parse_construction_operand_identity(bytes, group, wrapper_header, registry)
        {
            if identity
                .tracking_path()
                .is_some_and(|path| registry.is_none_or(|registry| !registry.supports(path)))
            {
                untyped.push(&group.id);
                continue;
            }
            identity.id = design_record_id(
                &entry.name,
                ":design-construction-operand-identity#",
                wrapper_header.byte_offset,
            );

            out.push(identity);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|left, right| left.id == right.id);
    Ok((out, untyped))
}

pub(crate) fn untyped_tracking_path_loss(
    groups: &NamedRecords,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    crate::loss::F3dLossCode::ConstructionTrackingPathUntyped.note_records_if_any(
        groups,
        "construction tracking path reference(s) remain source-only because no matching indexed registration was admitted.",
    )
}

pub(crate) fn bind_lost_edge_groups(
    groups: &mut [DesignConstructionOperandGroup],
    identities: &[DesignConstructionOperandIdentity],
    lost_edges: &[LostEdgeReference],
) {
    let mut by_stream = std::collections::HashMap::new();
    for edge in lost_edges {
        if let Some(stream) = native_stream(&edge.id) {
            by_stream.entry(stream).or_insert_with(Vec::new).push(edge);
        }
    }
    for edges in by_stream.values_mut() {
        edges.sort_by_key(|edge| edge.record_byte_offset());
    }
    for group in groups {
        group.lost_edge_references.clear();
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let mut identity_matches = identities.iter().filter(|identity| {
            native_stream(&identity.id) == Some(stream)
                && identity.group_record_index == group.record_index
        });
        let Some(identity) = identity_matches.next() else {
            continue;
        };
        if identity_matches.next().is_some() {
            continue;
        }
        let Some(wrapper) = identity.wrappers().first() else {
            continue;
        };
        let wrapper_record_index = wrapper.record_index;
        let wrapper_byte_offset = wrapper.byte_offset;
        let wrapper_class_tag = wrapper.class_tag.as_str();
        let Some(stream_edges) = by_stream.get(stream) else {
            continue;
        };
        let mut terminal = None;
        let mut multiple_terminals = false;
        for (ordinal, edge) in stream_edges.iter().enumerate() {
            if edge.next_record_index == wrapper_record_index
                && edge.next_byte_offset() == wrapper_byte_offset
                && edge.next_class_tag.as_str() == wrapper_class_tag
                && terminal.replace(ordinal).is_some()
            {
                multiple_terminals = true;
            }
        }
        if multiple_terminals {
            continue;
        }
        let Some(terminal) = terminal else {
            continue;
        };
        let mut start = terminal;
        while let Some(previous_index) = start.checked_sub(1_usize) {
            let previous = stream_edges[previous_index];
            let current = stream_edges[start];
            if previous.next_byte_offset() != current.record_byte_offset()
                || previous.next_record_index != current.record_index
                || previous.next_class_tag != current.class_tag
            {
                break;
            }
            start = previous_index;
        }
        let run = &stream_edges[start..=terminal];
        if run.len() != group.members().len() {
            continue;
        }
        group.lost_edge_references = run.iter().map(|edge| edge.id.clone()).collect();
    }
}

pub(super) fn parse_construction_operand_identity(
    bytes: &[u8],
    group: &DesignConstructionOperandGroup,
    wrapper_header: &DesignRecordHeader,
    registry: Option<&super::tracking_registration::Registry>,
) -> Option<DesignConstructionOperandIdentity> {
    let mut current_at = usize::try_from(wrapper_header.byte_offset).ok()?;
    let mut current_record_index = wrapper_header.record_index;
    let mut current_class_tag = wrapper_header.class_tag.clone();
    let mut chain_started = false;
    if let Some(transform) = parse_construction_operand_transform(bytes, wrapper_header) {
        if transform.record_index().checked_add(1) != Some(transform.following_record_index())
            && registry.is_none_or(|registry| !registry.supports_transform(&transform))
        {
            return None;
        }
        current_at = usize::try_from(transform.following_byte_offset()).ok()?;
        current_record_index = transform.following_record_index();
        current_class_tag = transform.following_class_tag;
        chain_started = true;
    }
    let mut wrappers = Vec::new();
    let mut seen = HashSet::new();
    loop {
        if parse_construction_tracking_path(
            bytes,
            current_at,
            current_record_index,
            &current_class_tag,
        )
        .is_some()
            || bytes.get(current_at.checked_add(11_usize)?..current_at.checked_add(21_usize)?)?
                != [0; 10]
            || bytes.get(current_at.checked_add(21_usize)?..current_at.checked_add(24_usize)?)?
                != [1, 1, 0]
        {
            break;
        }
        if seen.contains(&(current_record_index, current_at)) {
            return None;
        }

        seen.insert((current_record_index, current_at));

        wrappers.push(
            cadmpeg_f3d_native::records::topology::construction::DesignIdentityWrapper {
                record_index: current_record_index,
                byte_offset: u64::try_from(current_at).ok()?,
                class_tag: current_class_tag,
            },
        );
        current_at = current_at.checked_add(24)?;
        let (next_class_tag, after_next_tag) =
            lp_ascii_filtered_view(bytes, current_at, 0..=2000, u8::is_ascii_graphic)?;
        if next_class_tag.len() != 3 {
            return None;
        }
        current_record_index = View::u32_le_at(bytes, after_next_tag)?;
        current_class_tag =
            crate::design::decode::text::class_tag_from_view(next_class_tag).ok()?;
        chain_started = true;
    }
    let tracking_path = parse_construction_tracking_path(
        bytes,
        current_at,
        current_record_index,
        &current_class_tag,
    );
    if let Some(path) = &tracking_path {
        current_at = usize::try_from(path.following_byte_offset()).ok()?;
        current_record_index = path.following_record_index();
        current_class_tag.clone_from(&path.following_class_tag);
        chain_started = true;
    }
    if !chain_started {
        return None;
    }
    let persistent_identity = match parse_extrude_identity_member(bytes, current_at, None) {
        Some(member) => DesignConstructionPersistentIdentity::try_new(
            cadmpeg_f3d_native::records::topology::construction::DesignConstructionPersistentIdentityDraft {
                local_id: member.local_id,
                local_id_offset: member.local_id_offset,
                asset_id: member.asset_id.try_into().ok()?,
                asset_id_offset: member.asset_id_offset,
                context_id: member.context_id.try_into().ok()?,
                context_id_offset: member.context_id_offset,
                tail_slot_present: member.tail_slot_present,
                tail_slot_offset: member.tail_slot_offset,
                next_record_index: member.next_record_index,
                next_byte_offset: member.next_byte_offset,
            },
        )
        .ok(),
        None => None,
    };
    DesignConstructionOperandIdentity::try_new(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandIdentityDraft {
            id: String::new(),
            group_record_index: group.record_index,
            wrappers,
            following_record_index: current_record_index,
            following_byte_offset: u64::try_from(current_at).ok()?,
            following_class_tag: current_class_tag,
            tracking_path,
            persistent_identity,
        },
    )
    .ok()
}

pub(super) fn parse_construction_tracking_path(
    bytes: &[u8],
    wrapper_at: usize,
    wrapper_record_index: u32,
    wrapper_class_tag: &cadmpeg_f3d_native::records::references::DesignClassTag,
) -> Option<DesignConstructionTrackingPath> {
    if bytes.get(wrapper_at.checked_add(11_usize)?..wrapper_at.checked_add(21_usize)?)? != [0; 10]
        || bytes.get(wrapper_at.checked_add(21_usize)?) != Some(&1)
        || View::u64_le_at(bytes, wrapper_at.checked_add(22_usize)?)?
            != u64::from(wrapper_record_index.checked_add(1)?)
        || bytes.get(wrapper_at.checked_add(30_usize)?..wrapper_at.checked_add(33_usize)?)?
            != [0; 3]
    {
        return None;
    }
    let carrier_at = wrapper_at.checked_add(33_usize)?;
    let (carrier_class_tag, after_carrier_tag) =
        lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)?;
    let carrier_record_index = View::u32_le_at(bytes, after_carrier_tag)?;
    let primary_identity_at = carrier_at.checked_add(37_usize)?;
    let selector_at = carrier_at.checked_add(57_usize)?;
    let kind_at = carrier_at.checked_add(61_usize)?;
    if carrier_record_index != wrapper_record_index.checked_add(1)?
        || bytes.get(carrier_at.checked_add(11_usize)?..carrier_at.checked_add(21_usize)?)?
            != [0; 10]
        || View::u32_le_at(bytes, carrier_at.checked_add(21_usize)?)? != 1
        || View::u32_le_at(bytes, carrier_at.checked_add(25_usize)?)? != 0
        || View::u32_le_at(bytes, carrier_at.checked_add(29_usize)?)? != 1
        || !matches!(
            View::u32_le_at(bytes, carrier_at.checked_add(33_usize)?)?,
            2 | 3
        )
        || View::u64_le_at(bytes, carrier_at.checked_add(45_usize)?)? != 0
        || View::u32_le_at(bytes, carrier_at.checked_add(53_usize)?)? != 1
        || View::u64_le_at(bytes, carrier_at.checked_add(65_usize)?)? != 0
    {
        return None;
    }
    let primary_identity = View::u64_le_at(bytes, primary_identity_at)?;
    let selector = View::i32_le_at(bytes, selector_at)?;
    let kind = View::u32_le_at(bytes, kind_at)?;
    let mut cursor = carrier_at.checked_add(73_usize)?;
    let first_related_identity = match take_optional_tracking_identity(bytes, &mut cursor) {
        TrackingIdentityField::Invalid => return None,
        TrackingIdentityField::Absent => None,
        TrackingIdentityField::Present(value) => Some(value),
    };
    let second_related_identity = match take_optional_tracking_identity(bytes, &mut cursor) {
        TrackingIdentityField::Invalid => return None,
        TrackingIdentityField::Absent => None,
        TrackingIdentityField::Present(value) => Some(value),
    };
    let following_at = cursor;
    let (following_class_tag, after_following_tag) =
        lp_ascii_filtered_view(bytes, following_at, 3..=3, u8::is_ascii_digit)?;
    let following_record_index = View::u32_le_at(bytes, after_following_tag)?;
    if following_record_index != carrier_record_index.checked_add(1)? {
        return None;
    }
    DesignConstructionTrackingPath::try_new(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionTrackingPathDraft {
            wrapper_record_index,
            wrapper_byte_offset: u64::try_from(wrapper_at).ok()?,
            wrapper_class_tag: wrapper_class_tag.clone(),
            carrier_record_index,
            carrier_byte_offset: u64::try_from(carrier_at).ok()?,
            carrier_class_tag: crate::design::decode::text::class_tag_from_view(carrier_class_tag)
                .ok()?,
            primary_identity,
            primary_identity_offset: u64::try_from(primary_identity_at).ok()?,
            selector,
            selector_offset: u64::try_from(selector_at).ok()?,
            kind,
            kind_offset: u64::try_from(kind_at).ok()?,
            first_related_identity,
            second_related_identity,
            following_record_index,
            following_byte_offset: u64::try_from(following_at).ok()?,
            following_class_tag: crate::design::decode::text::class_tag_from_view(
                following_class_tag,
            )
            .ok()?,
        },
    )
    .ok()
}

pub(super) enum TrackingIdentityField {
    Invalid,
    Absent,
    Present(cadmpeg_f3d_native::records::identity::Located<u64>),
}

pub(super) fn take_optional_tracking_identity(
    bytes: &[u8],
    cursor: &mut usize,
) -> TrackingIdentityField {
    match View::u32_le_at(bytes, *cursor) {
        Some(0) => {
            let Some(next) = (*cursor).checked_add(4) else {
                return TrackingIdentityField::Invalid;
            };
            *cursor = next;
            TrackingIdentityField::Absent
        }
        Some(1) => {
            let Some(value_at) = (*cursor).checked_add(4) else {
                return TrackingIdentityField::Invalid;
            };
            let Some(value) = View::u64_le_at(bytes, value_at) else {
                return TrackingIdentityField::Invalid;
            };
            let Some(next) = value_at.checked_add(8) else {
                return TrackingIdentityField::Invalid;
            };
            *cursor = next;
            let Ok(offset) = u64::try_from(value_at) else {
                return TrackingIdentityField::Invalid;
            };
            TrackingIdentityField::Present(cadmpeg_f3d_native::records::identity::Located {
                value,
                offset,
            })
        }
        _ => TrackingIdentityField::Invalid,
    }
}

pub(crate) fn construction_closing_flag_losses(
    groups: &[DesignConstructionOperandGroup],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    groups
        .iter()
        .filter(|group| group.frame.closing_flag)
        .map(|group| {
            crate::loss::F3dLossCode::ConstructionClosingFlagAssumed.note(format!(
                "construction group {} has closing flag 1; its interpretation assumes the flag does not change operation semantics",
                group.id
            ))
        })
        .collect()
}
