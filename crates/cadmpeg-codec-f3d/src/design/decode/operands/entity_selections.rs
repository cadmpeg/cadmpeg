// SPDX-License-Identifier: Apache-2.0
//! Entity selection operands and work point sketch point frames.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::face_sources::OperandHeaderIndex;
use crate::container::ContainerScan;
use crate::design::decode::meta::StreamTypes;
use crate::design::decode::text::{design_record_id, unbraced_guid};
use crate::layout::{
    coil_compact_face_selection_prefix as coil_face_sel,
    coil_compact_persistent_selection_prefix as coil_persist_sel,
    coil_modern_selection_prefix as coil_modern_sel,
    indexed_design_record_header as indexed_header, marked_sketch_curve_identity as marked_curve,
    sketch_item_placement_transform as plane_frame,
    typed_persistent_selection_prefix as typed_persist_sel,
    work_point_sketch_point_compact_identity as compact_identity,
    work_point_sketch_point_identity as sketch_point_identity,
};
use crate::metastream::{
    indexed_record_header_at, next_indexed_record_offset, IndexedRecordOffsets,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::zeros_in;
use cadmpeg_f3d_native::bytes::{is_guid_relaxed, lp_ascii_filtered_view, lp_utf16_bounded};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::coil::DesignCoilSelection;
use cadmpeg_f3d_native::records::feature::mirror::{DesignMirrorPlaneFrame, PLANE_FRAME_TYPE};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignWorkPlaneInputSelection,
};
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointSketchPointIdentityForm;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandIdentity,
};
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignEntitySelectionOperand, SelectionSerializationForm,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

pub(crate) fn tracking_path_record_indices(
    identities: &[DesignConstructionOperandIdentity],
) -> impl Iterator<Item = (&str, u32)> {
    identities.iter().flat_map(|identity| {
        native_stream(&identity.id)
            .zip(identity.tracking_path())
            .into_iter()
            .flat_map(|(stream, path)| {
                [
                    path.wrapper_record_index(),
                    path.carrier_record_index(),
                    path.following_record_index(),
                ]
                .map(move |record_index| (stream, record_index))
            })
    })
}

pub(crate) fn decode_entity_selection_operands(
    scan: &ContainerScan,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    headers: &OperandHeaderIndex,
) -> Result<Vec<DesignEntitySelectionOperand>, CodecError> {
    let mut out = Vec::new();
    for group in groups {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let loft_point_group = is_loft_point_group(group, scopes);
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        for (ordinal, record_index) in group
            .members()
            .iter()
            .map(|member| member.value)
            .enumerate()
        {
            let Ok(ordinal) = u32::try_from(ordinal) else {
                continue;
            };
            let Some(header) = headers.get(&(stream, record_index)) else {
                continue;
            };
            if let Some(mut operand) =
                parse_entity_selection_operand_with(bytes, group, ordinal, header, loft_point_group)
            {
                operand.id = design_record_id(
                    &entry.name,
                    ":design-entity-selection-operand#",
                    header.byte_offset,
                );

                out.push(operand);
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Whether `group` is a role-`0x21` group whose one owning scope is a Loft, so
/// that its members can carry the compact sketch-point identity.
pub(crate) fn is_loft_point_group(
    group: &DesignConstructionOperandGroup,
    scopes: &[DesignParameterScope],
) -> bool {
    let mut owners = scopes.iter().filter(|scope| {
        scope.record_index == group.scope_record_index
            && native_stream(&scope.id) == native_stream(&group.id)
    });
    group.role() == DesignOperandRole::ROLE_0X21
        && owners.next().is_some_and(|scope| {
            matches!(
                crate::design::design_feature_family(&scope.kind()),
                Some(crate::design::DesignFeatureFamily::Loft)
            )
        })
        && owners.next().is_none()
}

pub(in crate::design::decode) fn parse_entity_selection_operand(
    bytes: &[u8],
    group: &DesignConstructionOperandGroup,
    group_member_ordinal: u32,
    header: &DesignRecordHeader,
) -> Option<DesignEntitySelectionOperand> {
    parse_entity_selection_operand_with(bytes, group, group_member_ordinal, header, false)
}

pub(super) fn parse_entity_selection_operand_with(
    bytes: &[u8],
    group: &DesignConstructionOperandGroup,
    group_member_ordinal: u32,
    header: &DesignRecordHeader,
    sketch_point: bool,
) -> Option<DesignEntitySelectionOperand> {
    let frame = parse_entity_selection_frame_with(
        bytes,
        header.record_index,
        header.byte_offset,
        header.class_tag.as_str(),
        sketch_point,
    )
    .or_else(|| {
        parse_compact_three_record_entity_selection_frame(
            bytes,
            header.record_index,
            header.byte_offset,
            header.class_tag.as_str(),
        )
    })?;
    DesignEntitySelectionOperand::try_new(
        cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperandDraft {
            id: String::new(),
            scope_record_index: group.scope_record_index,
            group_record_index: group.record_index,
            group_member_ordinal,
            record_index: frame.record_index,
            byte_offset: frame.byte_offset,
            class_tag: frame.class_tag,
            asset_id: frame.asset_id.try_into().ok()?,
            asset_id_offset: frame.asset_id_offset,
            context_id: frame.context_id.try_into().ok()?,
            context_id_offset: frame.context_id_offset,
            serialization_form: frame.serialization_form,
            identity_record_index: frame.identity_record_index,
            identity_record_offset: frame.identity_record_offset,
            primary_identity: frame.primary_identity,
            primary_identity_offset: frame.primary_identity_offset,
            secondary: frame.secondary,
            historical_edge_candidates: Vec::new(),
            historical_face_candidates: Vec::new(),
            resolved_edge_slot: None,
            next_record_index: frame.next_record_index,
            next_byte_offset: frame.next_byte_offset,
        },
    )
    .ok()
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::design::decode) struct EntitySelectionFrame {
    pub(in crate::design::decode) record_index: u32,
    pub(in crate::design::decode) byte_offset: u64,
    pub(super) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(in crate::design::decode) asset_id: String,
    pub(in crate::design::decode) asset_id_offset: u64,
    pub(in crate::design::decode) context_id: String,
    pub(in crate::design::decode) context_id_offset: u64,
    pub(in crate::design::decode) serialization_form: SelectionSerializationForm,
    pub(in crate::design::decode) identity_record_index: u32,
    pub(in crate::design::decode) identity_record_offset: u64,
    pub(in crate::design::decode) primary_identity: u64,
    pub(in crate::design::decode) primary_identity_offset: u64,
    pub(in crate::design::decode) secondary: Option<
        cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity<
            cadmpeg_f3d_native::records::identity::Located<u64>,
        >,
    >,
    pub(in crate::design::decode) next_record_index: u32,
    pub(in crate::design::decode) next_byte_offset: u64,
}

pub(in crate::design::decode) struct EntitySelectionPrefix {
    pub(in crate::design::decode) asset_id: String,
    pub(in crate::design::decode) asset_id_offset: u64,
    pub(in crate::design::decode) context_id: String,
    pub(in crate::design::decode) context_id_offset: u64,
    pub(in crate::design::decode) serialization_form: SelectionSerializationForm,
    pub(super) after_context_id: usize,
}

pub(in crate::design::decode) fn parse_entity_selection_prefix(
    bytes: &[u8],
    start: usize,
    record_index: u32,
) -> Option<EntitySelectionPrefix> {
    // Persistent selections use a ten-byte prelude and a u32 presence value.
    // Face-recipe selections add two prelude bytes, encode presence as one
    // byte, and add three zero bytes before the first UTF-16 length.
    let asset_start = if bytes.get(
        start.checked_add(11_usize)?
            ..start.checked_add(coil_persist_sel::NESTED_SELECTION_MARKER)?,
    )? == [0; 10]
        && bytes.get(start.checked_add(coil_persist_sel::NESTED_SELECTION_MARKER)?) == Some(&1)
        && View::u32_le_at(
            bytes,
            start.checked_add(coil_persist_sel::NESTED_RECORD_INDEX)?,
        )? == record_index.checked_add(3)?
        && bytes.get(
            start.checked_add(26_usize)?..start.checked_add(coil_persist_sel::ASSET_PRESENCE)?,
        )? == [0; 6]
        && View::u32_le_at(bytes, start.checked_add(coil_persist_sel::ASSET_PRESENCE)?)? == 1
    {
        start.checked_add(coil_persist_sel::ASSET_UUID_LENGTH)?
    } else if let Some(asset_start) = typed_nested_selection_asset_start(bytes, start, record_index)
    {
        asset_start
    } else if bytes.get(
        start.checked_add(11_usize)?
            ..start.checked_add(coil_modern_sel::NESTED_SELECTION_MARKER)?,
    )? == [0; 11]
        && bytes.get(start.checked_add(coil_modern_sel::NESTED_SELECTION_MARKER)?) == Some(&1)
        && View::u32_le_at(
            bytes,
            start.checked_add(coil_modern_sel::NESTED_RECORD_INDEX)?,
        )? == record_index.checked_add(3)?
        && bytes.get(
            start
                .checked_add(coil_modern_sel::NESTED_RECORD_INDEX)?
                .checked_add(4_usize)?
                ..start.checked_add(coil_modern_sel::ASSET_PRESENCE)?,
        )? == [0; 6]
        && View::u32_le_at(bytes, start.checked_add(coil_modern_sel::ASSET_PRESENCE)?)? == 1
    {
        start.checked_add(coil_modern_sel::ASSET_UUID_LENGTH)?
    } else if bytes.get(
        start.checked_add(11_usize)?..start.checked_add(coil_face_sel::NESTED_SELECTION_MARKER)?,
    )? == [0; 12]
        && bytes.get(start.checked_add(coil_face_sel::NESTED_SELECTION_MARKER)?) == Some(&1)
        && View::u32_le_at(
            bytes,
            start.checked_add(coil_face_sel::NESTED_RECORD_INDEX)?,
        )? == record_index.checked_add(3)?
        && bytes
            .get(start.checked_add(28_usize)?..start.checked_add(coil_face_sel::ASSET_PRESENCE)?)?
            == [0; 6]
        && bytes.get(start.checked_add(coil_face_sel::ASSET_PRESENCE)?) == Some(&1)
    {
        start.checked_add(coil_face_sel::ASSET_UUID_LENGTH)?
    } else if bytes.get(
        start.checked_add(typed_persist_sel::ZERO_RUN_10)?
            ..start.checked_add(typed_persist_sel::NESTED_REFERENCE)?,
    )? == [0; 10]
        && cadmpeg_f3d_native::bytes::typed_local_reference_target(
            bytes,
            start.checked_add(typed_persist_sel::NESTED_REFERENCE)?,
        ) == Some(record_index.checked_add(3)?)
        && View::u32_le_at(bytes, start.checked_add(typed_persist_sel::ASSET_PRESENCE)?)? == 1
    {
        start.checked_add(typed_persist_sel::ASSET_UUID_LENGTH)?
    } else {
        return None;
    };
    let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, asset_start, 1..=256)?;
    let (context_text, after_context_id) = lp_utf16_bounded(bytes, after_asset_id, 1..=256)?;
    let (context_id, context_units_at) =
        unbraced_guid(context_text, after_asset_id.checked_add(4)?)?;
    let serialization_form = SelectionSerializationForm::try_from(View::u32_le_at(
        bytes,
        after_context_id.checked_add(4)?,
    )?)
    .ok()?;
    if !is_guid_relaxed(&asset_id)
        || !is_guid_relaxed(&context_id)
        || View::u32_le_at(bytes, after_context_id)? != 2
    {
        return None;
    }
    Some(EntitySelectionPrefix {
        asset_id,
        asset_id_offset: u64::try_from(asset_start.checked_add(4)?).ok()?,
        context_id,
        context_id_offset: u64::try_from(context_units_at).ok()?,
        serialization_form,
        after_context_id,
    })
}

/// The frame that the plane selection of `header` stores: the one reference
/// after its prefix names a record of type [`PLANE_FRAME_TYPE`].
pub(in crate::design::decode) fn selection_plane_frame(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    header: &DesignRecordHeader,
    stream_types: &StreamTypes<'_>,
) -> Option<DesignMirrorPlaneFrame> {
    let start = usize::try_from(header.byte_offset).ok()?;
    let prefix = parse_entity_selection_prefix(bytes, start, header.record_index)?;
    let count_at = prefix.after_context_id.checked_add(8)?;
    if View::u32_le_at(bytes, count_at)? != 1 {
        return None;
    }
    let mut cursor = count_at.checked_add(4)?;
    let (target, _) =
        cadmpeg_f3d_native::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    if stream_types.version_of(target, PLANE_FRAME_TYPE.0) != Some(PLANE_FRAME_TYPE.1) {
        return None;
    }
    let record_index = u32::try_from(target).ok()?;
    let frame_at = records.sole_start(bytes, record_index)?;
    let frame = bytes.get(frame_at..frame_at.checked_add(plane_frame::LEN)?)?;
    if frame.get(plane_frame::ZERO_RUN..plane_frame::ORIGIN)? != [0; 11]
        || frame.get(plane_frame::MARKER) != Some(&1)
    {
        return None;
    }
    let vector = |at: usize| {
        Some(Vector3::new(
            View::f64_le_at(frame, at)?,
            View::f64_le_at(frame, at.checked_add(8_usize)?)?,
            View::f64_le_at(frame, at.checked_add(16_usize)?)?,
        ))
    };
    let origin = vector(plane_frame::ORIGIN)?;
    let stored = DesignMirrorPlaneFrame {
        record_index,
        origin_offset: u64::try_from(frame_at.checked_add(plane_frame::ORIGIN)?).ok()?,
        origin: FinitePoint3::new(Point3::new(origin.x, origin.y, origin.z))?,
        u_axis: UnitVector3::new(vector(plane_frame::FIRST_AXIS)?)?,
        v_axis: UnitVector3::new(vector(plane_frame::SECOND_AXIS)?)?,
    };
    stored.normal().is_some().then_some(stored)
}

/// The byte after the selection's inline-typed nested reference, where the
/// asset UUID length starts. A container generation whose references carry
/// inline type GUIDs writes the reference to record `N+3` as a typed
/// reference: the persistent-prefix reference with its LP-ASCII target type
/// GUID after the u64 target entity ID.
fn typed_nested_selection_asset_start(
    bytes: &[u8],
    start: usize,
    record_index: u32,
) -> Option<usize> {
    if bytes.get(
        start.checked_add(11_usize)?
            ..start.checked_add(coil_persist_sel::NESTED_SELECTION_MARKER)?,
    )? != [0; 10]
        || bytes.get(start.checked_add(coil_persist_sel::NESTED_SELECTION_MARKER)?) != Some(&1)
        || View::u32_le_at(
            bytes,
            start.checked_add(coil_persist_sel::NESTED_RECORD_INDEX)?,
        )? != record_index.checked_add(3)?
    {
        return None;
    }
    let nested_record_at = start.checked_add(coil_persist_sel::NESTED_RECORD_INDEX)?;
    let type_guid_at = nested_record_at.checked_add(8_usize)?;
    if bytes.get(nested_record_at.checked_add(4_usize)?..type_guid_at)? != [0; 4] {
        return None;
    }
    let (type_guid, after_type_guid) =
        lp_ascii_filtered_view(bytes, type_guid_at, 36..=37, u8::is_ascii_graphic)?;
    if !is_guid_relaxed(type_guid)
        || bytes.get(after_type_guid..after_type_guid.checked_add(2)?)? != [0; 2]
        || View::u32_le_at(bytes, after_type_guid.checked_add(2)?)? != 1
    {
        return None;
    }
    after_type_guid.checked_add(6)
}

struct NestedIdentity {
    identity_at: usize,
    next_at: usize,
    next_record_index: u32,
}

fn nested_identity<const NESTED: u32>(
    bytes: &[u8],
    after_context_id: usize,
    record_index: u32,
) -> Option<NestedIdentity> {
    let mut identity_at = next_indexed_record_offset(bytes, after_context_id.checked_add(8)?)?;
    for ordinal in 0..=NESTED {
        if ordinal > 0 {
            identity_at =
                next_indexed_record_offset(bytes, identity_at.checked_add(indexed_header::LEN)?)?;
        }
        if indexed_record_header_at(bytes, identity_at)?.record_index
            != record_index.checked_add(ordinal)?
        {
            return None;
        }
    }
    let next_at = next_indexed_record_offset(bytes, identity_at.checked_add(indexed_header::LEN)?)?;
    Some(NestedIdentity {
        identity_at,
        next_at,
        next_record_index: indexed_record_header_at(bytes, next_at)?.record_index,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WorkPointSketchPointFrame {
    pub(super) asset_id: String,
    pub(super) asset_id_offset: u64,
    pub(super) context_id: String,
    pub(super) context_id_offset: u64,
    pub(super) serialization_form: SelectionSerializationForm,
    pub(super) identity_record_index: u32,
    pub(super) identity_record_offset: u64,
    pub(super) identity_form: DesignWorkPointSketchPointIdentityForm,
    pub(super) sketch_record_index: u32,
    pub(super) sketch_record_index_offset: u64,
    pub(super) point_persistent_id: u64,
    pub(super) point_persistent_id_offset: u64,
    pub(super) next_record_index: u32,
    pub(super) next_byte_offset: u64,
}

/// Parse the direct sketch-point identity variant of a `WorkPoint` input.
///
/// The outer prefix is shared with persistent entity selections. Its identity
/// record is a separate four-record envelope. The marked identity stores nine
/// zero bytes, a one-byte presence marker, and two marked `u32` slots
/// separated by zero `u32` values; the compact identity stores ten zero bytes
/// and two `u64` slots. The stream can leave out record indices after the
/// identity record.
pub(super) fn parse_work_point_sketch_point_frame(
    bytes: &[u8],
    record_index: u32,
    byte_offset: u64,
) -> Option<WorkPointSketchPointFrame> {
    let start = usize::try_from(byte_offset).ok()?;
    let prefix = parse_entity_selection_prefix(bytes, start, record_index)?;
    let NestedIdentity {
        identity_at,
        next_at,
        next_record_index,
    } = nested_identity::<3>(bytes, prefix.after_context_id, record_index)?;
    if next_record_index <= record_index.checked_add(3)? {
        return None;
    }
    let (identity_form, sketch_record_index, point_persistent_id) =
        if identity_at.checked_add(sketch_point_identity::LEN)? == next_at {
            let sketch_at = identity_at.checked_add(sketch_point_identity::SKETCH_RECORD_INDEX)?;
            if empty_prologue_end(bytes, identity_at)? != sketch_at
                || View::u32_le_at(bytes, sketch_at.checked_add(4_usize)?)? != 0
            {
                return None;
            }
            (
                DesignWorkPointSketchPointIdentityForm::Marked,
                View::u32_le_at(bytes, sketch_at)?,
                u64::from(View::u32_le_at(
                    bytes,
                    identity_at.checked_add(sketch_point_identity::POINT_PERSISTENT_ID)?,
                )?),
            )
        } else if identity_at.checked_add(compact_identity::LEN)? == next_at {
            let sketch_at = identity_at.checked_add(compact_identity::SKETCH_RECORD_INDEX)?;
            if empty_prologue_end(bytes, identity_at)? != sketch_at {
                return None;
            }
            (
                DesignWorkPointSketchPointIdentityForm::Compact,
                u32::try_from(View::u64_le_at(bytes, sketch_at)?).ok()?,
                View::u64_le_at(
                    bytes,
                    identity_at.checked_add(compact_identity::POINT_PERSISTENT_ID)?,
                )?,
            )
        } else {
            return None;
        };
    Some(WorkPointSketchPointFrame {
        asset_id: prefix.asset_id,
        asset_id_offset: prefix.asset_id_offset,
        context_id: prefix.context_id,
        context_id_offset: prefix.context_id_offset,
        serialization_form: prefix.serialization_form,
        identity_record_index: record_index.checked_add(3)?,
        identity_record_offset: u64::try_from(identity_at).ok()?,
        identity_form,
        sketch_record_index,
        sketch_record_index_offset: u64::try_from(
            identity_at.checked_add(identity_form.sketch_record_index_offset())?,
        )
        .ok()?,
        point_persistent_id,
        point_persistent_id_offset: u64::try_from(
            identity_at.checked_add(identity_form.point_persistent_id_offset())?,
        )
        .ok()?,
        next_record_index,
        next_byte_offset: u64::try_from(next_at).ok()?,
    })
}

impl EntitySelectionFrame {
    /// The frame as the persistent selection of a Coil.
    pub(in crate::design::decode) fn coil_selection(self) -> Option<DesignCoilSelection> {
        Some(DesignCoilSelection::Persistent {
            asset_id: self.asset_id.try_into().ok()?,
            context_id: self.context_id.try_into().ok()?,
            serialization_form: self.serialization_form,
            identity_record_index: self.identity_record_index,
            primary_identity: self.primary_identity,
            secondary: self.secondary.map(|identity| {
                cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                    identity: identity.identity.value,
                    curve_identity: identity.curve_identity.map(|value| value.value),
                }
            }),
        })
    }
}

pub(in crate::design::decode) fn parse_entity_selection_frame(
    bytes: &[u8],
    record_index: u32,
    byte_offset: u64,
    class_tag: &str,
) -> Option<EntitySelectionFrame> {
    parse_entity_selection_frame_with(bytes, record_index, byte_offset, class_tag, false)
}

pub(in crate::design::decode) fn sole_identity_selection(
    bytes: &[u8],
    record_index: u32,
    start: usize,
) -> Option<DesignWorkPlaneInputSelection> {
    let header = indexed_record_header_at(bytes, start)
        .filter(|header| header.record_index == record_index)?;
    let frame = parse_entity_selection_frame(
        bytes,
        record_index,
        u64::try_from(start).ok()?,
        header.class_tag.as_str(),
    )?;
    frame
        .secondary
        .is_none()
        .then_some(DesignWorkPlaneInputSelection {
            record_index,
            primary_identity: frame.primary_identity,
            primary_identity_offset: frame.primary_identity_offset,
        })
}

pub(in crate::design::decode) fn parse_entity_selection_frame_with(
    bytes: &[u8],
    record_index: u32,
    byte_offset: u64,
    class_tag: &str,
    sketch_point: bool,
) -> Option<EntitySelectionFrame> {
    let start = usize::try_from(byte_offset).ok()?;
    let prefix = parse_entity_selection_prefix(bytes, start, record_index)?;
    let NestedIdentity {
        identity_at,
        next_at,
        next_record_index,
    } = nested_identity::<3>(bytes, prefix.after_context_id, record_index)?;
    let prologue_end = empty_prologue_end(bytes, identity_at)?;
    let unmarked =
        identity_at.checked_add(compact_identity::SKETCH_RECORD_INDEX) == Some(prologue_end);
    let (primary_identity_offset, primary_identity, secondary) = if !unmarked
        && zeros_in(
            bytes,
            prologue_end..identity_at.checked_add(marked_curve::OWNER_RECORD_INDEX)?,
        )
        && View::u32_le_at(
            bytes,
            identity_at.checked_add(marked_curve::OWNER_HIGH_ZERO)?,
        )? == 0
        && View::u32_le_at(
            bytes,
            identity_at.checked_add(marked_curve::CURVE_HIGH_ZERO)?,
        )? == 0
        && identity_at.checked_add(marked_curve::LEN)? == next_at
    {
        let owner_at = identity_at.checked_add(marked_curve::OWNER_RECORD_INDEX)?;
        let curve_at = identity_at.checked_add(marked_curve::CURVE_PERSISTENT_ID)?;
        let primary_identity = u64::from(View::u32_le_at(bytes, owner_at)?);
        let secondary_identity = u64::from(View::u32_le_at(bytes, curve_at)?);
        (
            owner_at,
            primary_identity,
            Some(
                cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                    identity: cadmpeg_f3d_native::records::identity::Located {
                        value: secondary_identity,
                        offset: u64::try_from(curve_at).ok()?,
                    },
                    curve_identity: None,
                },
            ),
        )
    } else if unmarked && identity_at.checked_add(45)? == next_at {
        let curve_secondary_identity_offset = identity_at.checked_add(21)?;
        let primary_identity_offset = identity_at.checked_add(29)?;
        let secondary_identity_offset = identity_at.checked_add(37)?;
        (
            primary_identity_offset,
            View::u64_le_at(bytes, primary_identity_offset)?,
            Some(
                cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                    identity: cadmpeg_f3d_native::records::identity::Located {
                        value: View::u64_le_at(bytes, secondary_identity_offset)?,
                        offset: u64::try_from(secondary_identity_offset).ok()?,
                    },
                    curve_identity: Some(cadmpeg_f3d_native::records::identity::Located {
                        value: View::u64_le_at(bytes, curve_secondary_identity_offset)?,
                        offset: u64::try_from(curve_secondary_identity_offset).ok()?,
                    })
                    .filter(|identity| identity.value != 0),
                },
            ),
        )
    } else if sketch_point && unmarked && identity_at.checked_add(compact_identity::LEN)? == next_at
    {
        let primary_identity_offset =
            identity_at.checked_add(compact_identity::SKETCH_RECORD_INDEX)?;
        let secondary_identity_offset =
            identity_at.checked_add(compact_identity::POINT_PERSISTENT_ID)?;
        (
            primary_identity_offset,
            View::u64_le_at(bytes, primary_identity_offset)?,
            Some(
                cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                    identity: cadmpeg_f3d_native::records::identity::Located {
                        value: View::u64_le_at(bytes, secondary_identity_offset)?,
                        offset: u64::try_from(secondary_identity_offset).ok()?,
                    },
                    curve_identity: None,
                },
            ),
        )
    } else if unmarked && identity_at.checked_add(29)? == next_at {
        let primary_identity_offset = identity_at.checked_add(21)?;
        (
            primary_identity_offset,
            View::u64_le_at(bytes, primary_identity_offset)?,
            None,
        )
    } else {
        return None;
    };
    Some(EntitySelectionFrame {
        record_index,
        byte_offset,
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        asset_id: prefix.asset_id,
        asset_id_offset: prefix.asset_id_offset,
        context_id: prefix.context_id,
        context_id_offset: prefix.context_id_offset,
        serialization_form: prefix.serialization_form,
        identity_record_index: record_index.checked_add(3)?,
        identity_record_offset: u64::try_from(identity_at).ok()?,
        primary_identity,
        primary_identity_offset: u64::try_from(primary_identity_offset).ok()?,
        secondary,
        next_record_index,
        next_byte_offset: u64::try_from(next_at).ok()?,
    })
}

/// Parse the compact three-record persistent-entity selection frame where the
/// nested identity record sits at `record_index + 2` (omitting the second
/// intermediate nested record) and stores one 29-byte primary record identity.
pub(in crate::design::decode) fn parse_compact_three_record_entity_selection_frame(
    bytes: &[u8],
    record_index: u32,
    byte_offset: u64,
    class_tag: &str,
) -> Option<EntitySelectionFrame> {
    let start = usize::try_from(byte_offset).ok()?;
    let identity_record_index = record_index.checked_add(2)?;
    let next_expected = record_index.checked_add(3)?;
    if bytes.get(
        start.checked_add(11_usize)?
            ..start.checked_add(coil_persist_sel::NESTED_SELECTION_MARKER)?,
    )? != [0; 10]
        || bytes.get(start.checked_add(coil_persist_sel::NESTED_SELECTION_MARKER)?) != Some(&1)
        || View::u32_le_at(
            bytes,
            start.checked_add(coil_persist_sel::NESTED_RECORD_INDEX)?,
        )? != identity_record_index
        || bytes.get(
            start.checked_add(26_usize)?..start.checked_add(coil_persist_sel::ASSET_PRESENCE)?,
        )? != [0; 6]
        || View::u32_le_at(bytes, start.checked_add(coil_persist_sel::ASSET_PRESENCE)?)? != 1
    {
        return None;
    }
    let asset_start = start.checked_add(coil_persist_sel::ASSET_UUID_LENGTH)?;
    let (asset_id, after_asset_id) = lp_utf16_bounded(bytes, asset_start, 1..=256)?;
    let (context_text, after_context_id) = lp_utf16_bounded(bytes, after_asset_id, 1..=256)?;
    let (context_id, context_units_at) =
        unbraced_guid(context_text, after_asset_id.checked_add(4)?)?;
    let serialization_form = SelectionSerializationForm::try_from(View::u32_le_at(
        bytes,
        after_context_id.checked_add(4)?,
    )?)
    .ok()?;
    if !is_guid_relaxed(&asset_id)
        || !is_guid_relaxed(&context_id)
        || View::u32_le_at(bytes, after_context_id)? != 2
    {
        return None;
    }
    let NestedIdentity {
        identity_at,
        next_at,
        next_record_index,
    } = nested_identity::<2>(bytes, after_context_id, record_index)?;
    if next_record_index != next_expected
        || bytes.get(identity_at.checked_add(11_usize)?..identity_at.checked_add(21_usize)?)?
            != [0; 10]
        || identity_at.checked_add(29)? != next_at
    {
        return None;
    }
    let primary_identity_offset = identity_at.checked_add(21)?;
    let primary_identity = View::u64_le_at(bytes, primary_identity_offset)?;
    Some(EntitySelectionFrame {
        record_index,
        byte_offset,
        class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
        asset_id,
        asset_id_offset: u64::try_from(asset_start.checked_add(4)?).ok()?,
        context_id,
        context_id_offset: u64::try_from(context_units_at).ok()?,
        serialization_form,
        identity_record_index,
        identity_record_offset: u64::try_from(identity_at).ok()?,
        primary_identity,
        primary_identity_offset: u64::try_from(primary_identity_offset).ok()?,
        secondary: None,
        next_record_index,
        next_byte_offset: u64::try_from(next_at).ok()?,
    })
}
