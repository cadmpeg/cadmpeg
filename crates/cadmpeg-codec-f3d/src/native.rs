// SPDX-License-Identifier: Apache-2.0
//! Autodesk Fusion native design and construction-history records.

#![deny(clippy::disallowed_methods)]

use cadmpeg_core::text::hex_value;
use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::{parallelism, Schedule};

#[cfg(test)]
thread_local! {
    static LOAD_HOOK: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_load_hook(hook: Option<fn()>) -> Option<fn()> {
    LOAD_HOOK.replace(hook)
}

use serde::{Deserialize, Serialize};

use cadmpeg_ir::native::catalogue::{Catalogue, FamilyRow, Phase};

use crate::history_records::fast_map::FastMap;
use crate::history_records::{
    AsmBulletinBoard, AsmDeltaState, AsmHistoricalTransition, AsmHistory,
};
use crate::records::{
    act::{ActComponentLink, ActEntity, ActGuid, ActRegistryChannel, ActTableReference},
    bodies::{BodyVisibility, DesignBodyBinding, DesignBodyBounds, DesignBodyMember},
    cam::{ManufacturingOperation, ManufacturingSetup, ManufacturingTool},
    canvas::DesignCanvasImage,
    configuration::DesignConfiguration,
    decal::{DesignDecalImage, DesignRecordHeader},
    design_intent::DesignIntentFailure,
    dimension_locus_arenas::{DesignDimensionLocusPairs, DesignDimensionNullLocusPairs},
    dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionLocusGroup,
        DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
    },
    entity_header::{DesignEntityHeader, DesignFeatureTimeline, SegmentType},
    feature::{
        assembly_features::DesignComponentOccurrence, new_component::DesignNewComponent,
        scope::DesignParameterScope, surface_ops::DesignSurfaceTrimOperation,
        timeline_group::DesignTimelineGroup, work_geometry::DesignEdgeTreatmentVertexOperand,
    },
    inline_mesh::DesignInlineMesh,
    mesh::DesignMeshFeature,
    parameters::{DesignParameter, DesignParameterCompanion, DesignParameterOwner},
    placement_construction::DesignPlacementConstruction,
    recipes::{ConstructionRecipe, CreationTimestamp, DesignComponentNamingSpace},
    references::{DesignMaterialAssignment, LostEdgeReference, PersistentReference},
    sketch_geometry::{
        SketchCurveIdentity, SketchDerivation, SketchGeometryGroup, SketchPoint, SketchSurface,
        SketchText,
    },
    sketch_links::{PersistentDesignLink, PersistentSubentityTag, SketchCurveLink},
    sketch_placement::DesignSketchPlacement,
    sketch_relations::{SketchRelation, SketchRelationSerde},
    topology::{
        body_recipe::DesignBodyRecipeOperand, construction::DesignConstructionOperandGroup,
        construction::DesignConstructionOperandIdentity, edge_identity::DesignEdgeIdentityOperand,
        edge_identity::DesignEdgeOperand, entity_selection::DesignEntitySelectionOperand,
        entity_selection::DesignLoftLegacyBodyCarrier,
        extrude_selection::DesignExtrudeSelectionGroup,
        extrude_selection::DesignExtrudeSelectionMember, face::DesignFaceOperand,
        face::DesignFaceSourceGroup, fillet::DesignFilletRadiusGroup,
    },
    xref::{DerivedReference, XrefDesign, XrefReference},
};
use cadmpeg_asm::brep::records::{
    BodyNativeKey, EdgeContinuity, EdgeOwnership, FaceNativeKey, FaceSidedness,
    MeshSurfaceSentinel, TolerantCoedgeParameters, TolerantEdgeTail, TolerantVertexTail,
    TransformHints, VertexOwnership, WireTopology,
};

fn owner_indices<'a>(ids: impl ExactSizeIterator<Item = &'a str>) -> FastMap<&'a str, usize> {
    let mut indexed =
        FastMap::with_capacity_and_hasher(ids.len(), std::hash::BuildHasherDefault::default());
    for (ordinal, id) in ids.enumerate() {
        indexed.insert(id, ordinal);
    }
    indexed
}

fn group_by_owner_map<T, K, S>(
    records: Vec<T>,
    owners: &HashMap<K, usize, S>,
    owner_count: usize,
    id: impl Fn(&T) -> &str,
    owner: impl Fn(&T) -> &str,
    mut skipped: Option<&mut Vec<String>>,
) -> Result<Vec<Vec<T>>, cadmpeg_ir::NativeConvertError>
where
    K: std::borrow::Borrow<str> + Eq + std::hash::Hash,
    S: std::hash::BuildHasher,
{
    let mut grouped = (0..owner_count).map(|_| Vec::new()).collect::<Vec<_>>();
    for record in records {
        let parent = owner(&record);
        let Some(ordinal) = owners.get(parent) else {
            let reason = format!("orphaned or ambiguously parented records: child {} refers to missing parent {parent}", id(&record));
            if let Some(skipped) = skipped.as_deref_mut() {
                skipped.push(reason);
                continue;
            }
            return Err(cadmpeg_ir::NativeConvertError::InvalidOwner(reason));
        };
        grouped[*ordinal].push(record);
    }
    Ok(grouped)
}

pub(crate) const F3D_ARENA_NAMES: &[&str] = &[
    "act_component_links",
    "act_entities",
    "act_guids",
    "act_registry_channels",
    "act_table_references",
    "asm_bulletin_boards",
    "asm_delta_states",
    "asm_entity_changes",
    "asm_face_boundaries",
    "asm_histories",
    "asm_history_records",
    "body_native_keys",
    "body_visibilities",
    "cam_operation_definitions",
    "cam_operations",
    "cam_parameters",
    "cam_setup_definitions",
    "cam_setups",
    "cam_tool_definitions",
    "cam_tool_documents",
    "cam_tools",
    "construction_recipes",
    "creation_timestamps",
    "derived_references",
    "design_body_bindings",
    "design_body_bounds",
    "design_body_members",
    "design_body_recipe_operands",
    "design_body_reference_tails",
    "design_canvas_images",
    "design_component_naming_spaces",
    "design_component_occurrences",
    "design_component_paths",
    "design_configurations",
    "design_construction_operand_groups",
    "design_construction_operand_identities",
    "design_decal_images",
    "design_dimension_annotation_frames",
    "design_dimension_locus_groups",
    "design_dimension_locus_pairs",
    "design_dimension_null_locus_pairs",
    "design_dimension_presentation_frames",
    "design_dimension_recipe_records",
    "design_edge_identity_operands",
    "design_edge_operands",
    "design_edge_treatment_vertex_operands",
    "design_entity_headers",
    "design_entity_selection_operands",
    "design_extrude_selection_groups",
    "design_extrude_selection_members",
    "design_face_operands",
    "design_face_source_groups",
    "design_feature_timelines",
    "design_fillet_radius_groups",
    "design_hidden_occurrences",
    "design_inline_meshes",
    "design_intent_failures",
    "design_joint_motions",
    "design_loft_legacy_body_carriers",
    "design_material_assignments",
    "design_mesh_features",
    "design_new_components",
    "design_parameter_companions",
    "design_parameter_owners",
    "design_parameter_scopes",
    "design_parameters",
    "design_placement_constructions",
    "design_profile_curve_selections",
    "design_record_headers",
    "design_sheet_metal_settings",
    "design_sketch_placements",
    "design_surface_trim_operations",
    "design_timeline_groups",
    "design_types",
    "display_poses",
    "edge_continuities",
    "edge_ownerships",
    "face_native_keys",
    "face_sidedness",
    "lost_edge_references",
    "mesh_surface_sentinels",
    "persistent_design_links",
    "persistent_references",
    "persistent_subentity_tags",
    "sketch_curve_identities",
    "sketch_curve_links",
    "sketch_derivations",
    "sketch_geometry_groups",
    "sketch_points",
    "sketch_relations",
    "sketch_surfaces",
    "sketch_texts",
    "tolerant_coedge_parameters",
    "tolerant_edge_tails",
    "tolerant_vertex_tails",
    "transform_hints",
    "vertex_ownerships",
    "wire_topologies",
    "xref_designs",
    "xref_references",
];

type F3dFamilyRow = FamilyRow<F3dNative, (), cadmpeg_ir::NativeNamespace, ()>;

#[derive(Serialize)]
struct FlatAsmHistory<'a> {
    id: &'a str,
    byte_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_entry_count: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    binding_budget_exceeded: bool,
    #[serde(skip_serializing_if = "crate::history_records::is_default")]
    topology_scope: crate::history_records::AsmTopologyScope,
    states: EmptyList,
}

impl<'a> From<&'a AsmHistory> for FlatAsmHistory<'a> {
    fn from(history: &'a AsmHistory) -> Self {
        Self {
            id: &history.id,
            byte_offset: history.byte_offset,
            stream_size: history.stream_size(),
            history_entry_count: history.history_entry_count(),
            binding_budget_exceeded: history.binding_budget_exceeded,
            topology_scope: history.topology_scope,
            states: EmptyList,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct FlatAsmDeltaState<'a> {
    id: &'a str,
    bulletin_boards: EmptyList,
    byte_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_ref: Option<i64>,
    node_index: i64,
    owner_ref: i64,
    parent: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    partner_ref: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_ref: Option<i64>,
    records: EmptyList,
    state_flag: i64,
    state_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    transition: Option<&'a AsmHistoricalTransition>,
    version_flag: i64,
}

impl<'a> From<&'a AsmDeltaState> for FlatAsmDeltaState<'a> {
    fn from(state: &'a AsmDeltaState) -> Self {
        Self {
            id: &state.id,
            parent: &state.parent,
            byte_offset: state.byte_offset,
            state_id: state.state_id,
            version_flag: state.version_flag,
            state_flag: state.state_flag,
            previous_ref: state.previous_ref,
            next_ref: state.next_ref,
            node_index: state.node_index,
            partner_ref: state.partner_ref,
            owner_ref: state.owner_ref,
            bulletin_boards: EmptyList,
            records: EmptyList,
            transition: state.transition.as_ref(),
        }
    }
}

impl<'a> FlatAsmDeltaState<'a> {
    fn header_only(state: &'a AsmDeltaState) -> Self {
        Self {
            transition: None,
            ..Self::from(state)
        }
    }
}

#[derive(Serialize)]
struct FlatAsmBulletinBoard<'a> {
    id: &'a str,
    byte_offset: u64,
    changes: EmptyList,
    number: i64,
    owner_ref: i64,
    parent: &'a str,
}

impl<'a> From<&'a AsmBulletinBoard> for FlatAsmBulletinBoard<'a> {
    fn from(board: &'a AsmBulletinBoard) -> Self {
        Self {
            id: &board.id,
            parent: &board.parent,
            byte_offset: board.byte_offset,
            owner_ref: board.owner_ref,
            number: board.number,
            changes: EmptyList,
        }
    }
}

#[inline]
fn take_unescaped_json_str(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    let end = memchr::memchr2(b'"', b'\\', bytes)?;
    if bytes[end] == b'\\' || bytes[..end].iter().any(|&b| b < 0x20) {
        return None;
    }
    Some((&input[..end], &input[end + 1..]))
}

#[inline]
fn push_u64(out: &mut String, mut value: u64) {
    let mut buf = [0_u8; 20];
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if let Ok(text) = std::str::from_utf8(&buf[pos..]) {
        out.push_str(text);
    }
}

#[inline]
fn push_i64(out: &mut String, value: i64) {
    if value < 0 {
        out.push('-');
    }
    push_u64(out, value.unsigned_abs());
}

#[inline]
fn push_hex_bytes(out: &mut String, raw: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = [0_u8; 256];
    for chunk in raw.chunks(128) {
        for (i, &byte) in chunk.iter().enumerate() {
            buf[i * 2] = HEX[usize::from(byte >> 4)];
            buf[i * 2 + 1] = HEX[usize::from(byte & 0x0f)];
        }
        if let Ok(text) = std::str::from_utf8(&buf[..chunk.len() * 2]) {
            out.push_str(text);
        }
    }
}

#[inline]
fn take_json_integer<T: std::str::FromStr>(input: &str) -> Option<(T, &str)> {
    let bytes = input.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'-') {
        i = 1;
    }
    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let digit_len = i - digits_start;
    if digit_len == 0 || (digit_len > 1 && bytes[digits_start] == b'0') {
        return None;
    }
    let val = input[..i].parse::<T>().ok()?;
    Some((val, &input[i..]))
}

fn try_parse_canonical_asm_entity_change(
    json: &str,
) -> Option<crate::history_records::AsmEntityChange> {
    let rest = json.strip_prefix("{\"id\":\"")?;
    let (id, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"byte_offset\":")?;
    let (byte_offset, rest) = take_json_integer::<u64>(rest)?;
    let rest = rest.strip_prefix(",\"kind\":\"")?;
    let (kind, rest) = if let Some(rest) = rest.strip_prefix("insert\",\"new_ref\":") {
        let (new, rest) = take_json_integer::<i64>(rest)?;
        (
            crate::history_records::AsmEntityChangeKind::Insert { new },
            rest,
        )
    } else if let Some(rest) = rest.strip_prefix("delete\",\"old_ref\":") {
        let (old, rest) = take_json_integer::<i64>(rest)?;
        (
            crate::history_records::AsmEntityChangeKind::Delete { old },
            rest,
        )
    } else {
        let rest = rest.strip_prefix("update\",\"new_ref\":")?;
        let (new, rest) = take_json_integer::<i64>(rest)?;
        let rest = rest.strip_prefix(",\"old_ref\":")?;
        let (old, rest) = take_json_integer::<i64>(rest)?;
        (
            crate::history_records::AsmEntityChangeKind::Update { old, new },
            rest,
        )
    };
    let rest = rest.strip_prefix(",\"parent\":\"")?;
    let (parent, rest) = take_unescaped_json_str(rest)?;
    if rest != "}" {
        return None;
    }
    Some(crate::history_records::AsmEntityChange {
        id: id.into(),
        parent: parent.into(),
        byte_offset,
        kind,
    })
}

fn try_parse_canonical_asm_history_record(
    json: &str,
) -> Option<crate::history_records::AsmHistoryRecord> {
    let rest = json.strip_prefix("{\"id\":\"")?;
    let (id, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"byte_offset\":")?;
    let (byte_offset, mut rest) = take_json_integer::<u64>(rest)?;
    let mut entity_references = Vec::new();
    if let Some(mut arr) = rest.strip_prefix(",\"entity_references\":[") {
        if let Some(after) = arr.strip_prefix(']') {
            rest = after;
        } else {
            loop {
                let (val, after) = take_json_integer::<i64>(arr)?;
                entity_references.push(val);
                if let Some(next) = after.strip_prefix(',') {
                    arr = next;
                } else {
                    rest = after.strip_prefix(']')?;
                    break;
                }
            }
        }
    }
    let rest = rest.strip_prefix(",\"index\":")?;
    let (index, rest) = take_json_integer::<u64>(rest)?;
    let rest = rest.strip_prefix(",\"name\":\"")?;
    let (name, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"parent\":\"")?;
    let (parent, rest) = take_unescaped_json_str(rest)?;
    let rest = rest.strip_prefix(",\"raw_bytes\":\"")?;
    let (hex_str, mut rest) = take_unescaped_json_str(rest)?;
    let hex_bytes = hex_str.as_bytes();
    if !hex_bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut raw_bytes = Vec::new();
    for pair in hex_bytes.chunks_exact(2) {
        raw_bytes.push((hex_value(pair[0])? << 4) | hex_value(pair[1])?);
    }
    let revision_id = if let Some(after) = rest.strip_prefix(",\"revision_id\":") {
        let (rev, after) = take_json_integer::<i64>(after)?;
        rest = after;
        Some(rev)
    } else {
        None
    };
    if rest != "}" {
        return None;
    }
    Some(crate::history_records::AsmHistoryRecord {
        id: id.into(),
        parent: parent.into(),
        revision_id,
        byte_offset,
        framing: crate::history_records::AsmHistoryRecordFraming::Framed {
            index,
            name: name.to_owned(),
            entity_references,
        },
        raw_bytes: raw_bytes.into(),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct EmptyList;

impl Serialize for EmptyList {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(std::iter::empty::<()>())
    }
}

fn emit_asm_histories(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &F3dNative,
    row: &F3dFamilyRow,
    namespace: &mut cadmpeg_ir::NativeNamespace,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    namespace.set_arena_from(
        ctx,
        row.arena,
        model.asm_histories.iter().map(FlatAsmHistory::from),
    )
}

fn emit_asm_delta_states_inner(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &F3dNative,
    arena: &str,
    namespace: &mut cadmpeg_ir::NativeNamespace,
    include_transitions: bool,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let map_state = if include_transitions {
        FlatAsmDeltaState::from
    } else {
        FlatAsmDeltaState::header_only
    };
    let states = model
        .asm_histories
        .iter()
        .flat_map(crate::history_records::AsmHistory::states)
        .map(map_state)
        .collect::<Vec<_>>();
    namespace.set_arena_forked(ctx, Schedule::at_once(parallelism()), arena, &states, 1)
}

fn emit_asm_delta_states(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &F3dNative,
    row: &F3dFamilyRow,
    namespace: &mut cadmpeg_ir::NativeNamespace,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    emit_asm_delta_states_inner(ctx, model, row.arena, namespace, true)
}

fn emit_asm_bulletin_boards(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &F3dNative,
    row: &F3dFamilyRow,
    namespace: &mut cadmpeg_ir::NativeNamespace,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    namespace.set_arena_from(
        ctx,
        row.arena,
        model
            .asm_histories
            .iter()
            .flat_map(crate::history_records::AsmHistory::states)
            .flat_map(|state| &state.bulletin_boards)
            .map(FlatAsmBulletinBoard::from),
    )
}

fn shared_identity(
    id: &crate::history_records::SharedText,
) -> Result<cadmpeg_ir::ids::Identity, cadmpeg_ir::NativeConvertError> {
    cadmpeg_ir::ids::Identity::from_shared(id.shared())
        .map_err(cadmpeg_ir::NativeConvertError::InvalidIdentity)
}

fn emit_asm_entity_changes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &F3dNative,
    row: &F3dFamilyRow,
    namespace: &mut cadmpeg_ir::NativeNamespace,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let mut out = Vec::new();
    for (ordinal, change) in model
        .asm_histories
        .iter()
        .flat_map(crate::history_records::AsmHistory::states)
        .flat_map(|state| &state.bulletin_boards)
        .flat_map(|board| &board.changes)
        .enumerate()
    {
        let mut json = String::with_capacity(change.id.len() + change.parent.len() + 96);
        json.push_str("{\"id\":");
        cadmpeg_ir::native::push_json_str(&mut json, &change.id);
        json.push_str(",\"byte_offset\":");
        push_u64(&mut json, change.byte_offset);
        json.push_str(",\"kind\":");
        match change.kind {
            crate::history_records::AsmEntityChangeKind::Insert { new } => {
                json.push_str("\"insert\",\"new_ref\":");
                push_i64(&mut json, new);
            }
            crate::history_records::AsmEntityChangeKind::Delete { old } => {
                json.push_str("\"delete\",\"old_ref\":");
                push_i64(&mut json, old);
            }
            crate::history_records::AsmEntityChangeKind::Update { old, new } => {
                json.push_str("\"update\",\"new_ref\":");
                push_i64(&mut json, new);
                json.push_str(",\"old_ref\":");
                push_i64(&mut json, old);
            }
        }
        json.push_str(",\"parent\":");
        cadmpeg_ir::native::push_json_str(&mut json, &change.parent);
        json.push('}');
        let record = match shared_identity(&change.id)
            .and_then(|id| cadmpeg_ir::NativeRecord::from_canonical_identity(ctx, id, json, 1))
        {
            Ok(record) => record,
            Err(source)
                if matches!(
                    source,
                    cadmpeg_ir::NativeConvertError::Resource(
                        cadmpeg_core::CodecError::ResourceLimit(_)
                    )
                ) =>
            {
                return Err(source);
            }
            Err(source) => {
                return Err(cadmpeg_ir::NativeConvertError::Arena {
                    arena: row.arena.to_owned(),
                    source: Box::new(cadmpeg_ir::NativeConvertError::WriteRecord {
                        ordinal,
                        source: Box::new(source),
                    }),
                });
            }
        };
        out.push(record);
    }
    namespace.set_arena_records(row.arena, out)?;
    Ok(())
}

fn emit_asm_history_records(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model: &F3dNative,
    row: &F3dFamilyRow,
    namespace: &mut cadmpeg_ir::NativeNamespace,
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    let mut out = Vec::new();
    for (ordinal, record) in model
        .asm_histories
        .iter()
        .flat_map(crate::history_records::AsmHistory::states)
        .flat_map(|state| &state.records)
        .enumerate()
    {
        let (index, name, framing_error, entity_references) = match &record.framing {
            crate::history_records::AsmHistoryRecordFraming::Framed {
                index,
                name,
                entity_references,
            } => (*index, name.as_str(), None, entity_references.as_slice()),
            crate::history_records::AsmHistoryRecordFraming::Opaque { error } => {
                (0, "opaque_history_payload", Some(error.as_str()), &[][..])
            }
        };
        let raw = record.raw_bytes.as_slice();
        let mut json = String::with_capacity(
            record.id.len()
                + record.parent.len()
                + name.len()
                + raw.len() * 2
                + entity_references.len() * 6
                + 128,
        );
        json.push_str("{\"id\":");
        cadmpeg_ir::native::push_json_str(&mut json, &record.id);
        json.push_str(",\"byte_offset\":");
        push_u64(&mut json, record.byte_offset);
        let depth = if entity_references.is_empty() {
            1
        } else {
            json.push_str(",\"entity_references\":[");
            for (i, &r) in entity_references.iter().enumerate() {
                if i > 0 {
                    json.push(',');
                }
                push_i64(&mut json, r);
            }
            json.push(']');
            2
        };
        if let Some(error) = framing_error {
            json.push_str(",\"framing_error\":");
            cadmpeg_ir::native::push_json_str(&mut json, error);
        }
        json.push_str(",\"index\":");
        push_u64(&mut json, index);
        json.push_str(",\"name\":");
        cadmpeg_ir::native::push_json_str(&mut json, name);
        json.push_str(",\"parent\":");
        cadmpeg_ir::native::push_json_str(&mut json, &record.parent);
        json.push_str(",\"raw_bytes\":\"");
        push_hex_bytes(&mut json, raw);
        json.push('"');
        if let Some(revision_id) = record.revision_id {
            json.push_str(",\"revision_id\":");
            push_i64(&mut json, revision_id);
        }
        json.push('}');
        let native_record = match shared_identity(&record.id)
            .and_then(|id| cadmpeg_ir::NativeRecord::from_canonical_identity(ctx, id, json, depth))
        {
            Ok(native_record) => native_record,
            Err(source)
                if matches!(
                    source,
                    cadmpeg_ir::NativeConvertError::Resource(
                        cadmpeg_core::CodecError::ResourceLimit(_)
                    )
                ) =>
            {
                return Err(source);
            }
            Err(source) => {
                return Err(cadmpeg_ir::NativeConvertError::Arena {
                    arena: row.arena.to_owned(),
                    source: Box::new(cadmpeg_ir::NativeConvertError::WriteRecord {
                        ordinal,
                        source: Box::new(source),
                    }),
                });
            }
        };
        out.push(native_record);
    }
    namespace.set_arena_records(row.arena, out)?;
    Ok(())
}

fn store_rows<T: Serialize + Sync>(
    namespace: &mut cadmpeg_ir::NativeNamespace,
    ctx: &DecodeContext<'_>,
    name: &str,
    rows: &[T],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    const BATCH: usize = 256;
    let batch = if rows.len() < 2 * BATCH { 1 } else { BATCH };
    namespace.set_arena_forked(ctx, Schedule::at_once(parallelism()), name, rows, batch)
}

const F3D_FAMILIES: &[F3dFamilyRow] = &[
    F3dFamilyRow {
        arena: "cam_setups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_setups.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_setups)
            }
        },
        len: |model| model.cam_setups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_operations",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_operations.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_operations)
            }
        },
        len: |model| model.cam_operations.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_tools",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_tools.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_tools)
            }
        },
        len: |model| model.cam_tools.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_parameters",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_parameters.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_parameters)
            }
        },
        len: |model| model.cam_parameters.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_tool_definitions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_tool_definitions.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_tool_definitions)
            }
        },
        len: |model| model.cam_tool_definitions.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_operation_definitions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_operation_definitions.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_operation_definitions)
            }
        },
        len: |model| model.cam_operation_definitions.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_setup_definitions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_setup_definitions.is_empty() {
                Ok(())
            } else {
                store_rows(namespace, ctx, row.arena, &model.cam_setup_definitions)
            }
        },
        len: |model| model.cam_setup_definitions.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "cam_tool_documents",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            if model.cam_tool_documents.is_empty() {
                namespace.arenas_mut().remove(row.arena);
                return Ok(());
            }
            store_rows(namespace, ctx, row.arena, &model.cam_tool_documents)
        },
        len: |model| model.cam_tool_documents.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "act_entities",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.act_entities)
        },
        len: |model| model.act_entities.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "act_guids",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| store_rows(namespace, ctx, row.arena, &model.act_guids),
        len: |model| model.act_guids.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "act_registry_channels",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.act_registry_channels)
        },
        len: |model| model.act_registry_channels.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "act_component_links",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.act_component_links)
        },
        len: |model| model.act_component_links.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "act_table_references",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.act_table_references)
        },
        len: |model| model.act_table_references.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "body_native_keys",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.body_native_keys)
        },
        len: |model| model.body_native_keys.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "body_visibilities",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.body_visibilities)
        },
        len: |model| model.body_visibilities.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_types",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_types)
        },
        len: |model| model.design_types.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_canvas_images",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_canvas_images)
        },
        len: |model| model.design_canvas_images.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_decal_images",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_decal_images)
        },
        len: |model| model.design_decal_images.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_inline_meshes",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_inline_meshes)
        },
        len: |model| model.design_inline_meshes.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_mesh_features",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_mesh_features)
        },
        len: |model| model.design_mesh_features.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_component_occurrences",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_component_occurrences,
            )
        },
        len: |model| model.design_component_occurrences.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_component_paths",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_component_paths)
        },
        len: |model| model.design_component_paths.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_component_naming_spaces",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_component_naming_spaces,
            )
        },
        len: |model| model.design_component_naming_spaces.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_body_recipe_operands",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_body_recipe_operands,
            )
        },
        len: |model| model.design_body_recipe_operands.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_body_reference_tails",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_body_reference_tails,
            )
        },
        len: |model| model.design_body_reference_tails.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_loft_legacy_body_carriers",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_loft_legacy_body_carriers,
            )
        },
        len: |model| model.design_loft_legacy_body_carriers.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_dimension_annotation_frames",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_dimension_annotation_frames,
            )
        },
        len: |model| model.design_dimension_annotation_frames.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_dimension_locus_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_dimension_locus_groups,
            )
        },
        len: |model| model.design_dimension_locus_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_dimension_locus_pairs",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_dimension_locus_pairs,
            )
        },
        len: |model| model.design_dimension_locus_pairs.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_dimension_null_locus_pairs",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            namespace.set_arena_from(
                ctx,
                row.arena,
                model
                    .design_dimension_null_locus_pairs
                    .iter()
                    .map(crate::records::dimension_null_locus_wire::BorrowedWire::from),
            )
        },
        len: |model| model.design_dimension_null_locus_pairs.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_dimension_presentation_frames",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_dimension_presentation_frames,
            )
        },
        len: |model| model.design_dimension_presentation_frames.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_dimension_recipe_records",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_dimension_recipe_records,
            )
        },
        len: |model| model.design_dimension_recipe_records.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_edge_operands",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_edge_operands)
        },
        len: |model| model.design_edge_operands.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_edge_treatment_vertex_operands",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_edge_treatment_vertex_operands,
            )
        },
        len: |model| model.design_edge_treatment_vertex_operands.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_edge_identity_operands",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_edge_identity_operands,
            )
        },
        len: |model| model.design_edge_identity_operands.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_entity_selection_operands",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_entity_selection_operands,
            )
        },
        len: |model| model.design_entity_selection_operands.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_face_operands",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_face_operands)
        },
        len: |model| model.design_face_operands.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_face_source_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_face_source_groups)
        },
        len: |model| model.design_face_source_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_construction_operand_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_construction_operand_groups,
            )
        },
        len: |model| model.design_construction_operand_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_construction_operand_identities",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_construction_operand_identities,
            )
        },
        len: |model| model.design_construction_operand_identities.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_extrude_selection_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_extrude_selection_groups,
            )
        },
        len: |model| model.design_extrude_selection_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_extrude_selection_members",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_extrude_selection_members,
            )
        },
        len: |model| model.design_extrude_selection_members.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_feature_timelines",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_feature_timelines)
        },
        len: |model| model.design_feature_timelines.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_new_components",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_new_components)
        },
        len: |model| model.design_new_components.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_timeline_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_timeline_groups)
        },
        len: |model| model.design_timeline_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_fillet_radius_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_fillet_radius_groups,
            )
        },
        len: |model| model.design_fillet_radius_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_intent_failures",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_intent_failures)
        },
        len: |model| model.design_intent_failures.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_profile_curve_selections",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_profile_curve_selections,
            )
        },
        len: |model| model.design_profile_curve_selections.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_parameter_companions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_parameter_companions,
            )
        },
        len: |model| model.design_parameter_companions.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_parameter_owners",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_parameter_owners)
        },
        len: |model| model.design_parameter_owners.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_parameter_scopes",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_parameter_scopes)
        },
        len: |model| model.design_parameter_scopes.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_joint_motions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_joint_motions)
        },
        len: |model| model.design_joint_motions.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_hidden_occurrences",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_hidden_occurrences)
        },
        len: |model| model.design_hidden_occurrences.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_sheet_metal_settings",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_sheet_metal_settings,
            )
        },
        len: |model| model.design_sheet_metal_settings.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_surface_trim_operations",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_surface_trim_operations,
            )
        },
        len: |model| model.design_surface_trim_operations.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_parameters",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_parameters)
        },
        len: |model| model.design_parameters.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_entity_headers",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_entity_headers)
        },
        len: |model| model.design_entity_headers.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_record_headers",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_record_headers)
        },
        len: |model| model.design_record_headers.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_placement_constructions",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_placement_constructions,
            )
        },
        len: |model| model.design_placement_constructions.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_sketch_placements",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_sketch_placements)
        },
        len: |model| model.design_sketch_placements.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_body_bindings",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_body_bindings)
        },
        len: |model| model.design_body_bindings.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_body_bounds",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_body_bounds)
        },
        len: |model| model.design_body_bounds.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_body_members",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_body_members)
        },
        len: |model| model.design_body_members.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_configurations",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.design_configurations)
        },
        len: |model| model.design_configurations.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "design_material_assignments",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(
                namespace,
                ctx,
                row.arena,
                &model.design_material_assignments,
            )
        },
        len: |model| model.design_material_assignments.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "edge_continuities",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.edge_continuities)
        },
        len: |model| model.edge_continuities.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "edge_ownerships",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.edge_ownerships)
        },
        len: |model| model.edge_ownerships.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "face_sidedness",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.face_sidedness)
        },
        len: |model| model.face_sidedness.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "face_native_keys",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.face_native_keys)
        },
        len: |model| model.face_native_keys.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "construction_recipes",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.construction_recipes)
        },
        len: |model| model.construction_recipes.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "creation_timestamps",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.creation_timestamps)
        },
        len: |model| model.creation_timestamps.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "persistent_design_links",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.persistent_design_links)
        },
        len: |model| model.persistent_design_links.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "persistent_references",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.persistent_references)
        },
        len: |model| model.persistent_references.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "persistent_subentity_tags",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.persistent_subentity_tags)
        },
        len: |model| model.persistent_subentity_tags.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_curve_links",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_curve_links)
        },
        len: |model| model.sketch_curve_links.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_relations",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_relations)
        },
        len: |model| model.sketch_relations.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_derivations",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_derivations)
        },
        len: |model| model.sketch_derivations.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_geometry_groups",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_geometry_groups)
        },
        len: |model| model.sketch_geometry_groups.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_points",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_points)
        },
        len: |model| model.sketch_points.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_curve_identities",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_curve_identities)
        },
        len: |model| model.sketch_curve_identities.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_surfaces",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_surfaces)
        },
        len: |model| model.sketch_surfaces.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "sketch_texts",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.sketch_texts)
        },
        len: |model| model.sketch_texts.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "lost_edge_references",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.lost_edge_references)
        },
        len: |model| model.lost_edge_references.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "mesh_surface_sentinels",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.mesh_surface_sentinels)
        },
        len: |model| model.mesh_surface_sentinels.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "vertex_ownerships",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.vertex_ownerships)
        },
        len: |model| model.vertex_ownerships.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "tolerant_coedge_parameters",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.tolerant_coedge_parameters)
        },
        len: |model| model.tolerant_coedge_parameters.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "tolerant_edge_tails",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.tolerant_edge_tails)
        },
        len: |model| model.tolerant_edge_tails.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "tolerant_vertex_tails",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.tolerant_vertex_tails)
        },
        len: |model| model.tolerant_vertex_tails.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "transform_hints",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.transform_hints)
        },
        len: |model| model.transform_hints.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "wire_topologies",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.wire_topologies)
        },
        len: |model| model.wire_topologies.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "display_poses",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.display_poses)
        },
        len: |model| model.display_poses.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "derived_references",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.derived_references)
        },
        len: |model| model.derived_references.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "xref_designs",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.xref_designs)
        },
        len: |model| model.xref_designs.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "xref_references",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.xref_references)
        },
        len: |model| model.xref_references.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "asm_histories",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: emit_asm_histories,
        len: |model| model.asm_histories.len(),
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "asm_delta_states",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: emit_asm_delta_states,
        len: |model| {
            model
                .asm_histories
                .iter()
                .map(|history| history.states().len())
                .sum()
        },
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "asm_bulletin_boards",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: emit_asm_bulletin_boards,
        len: |model| {
            model
                .asm_histories
                .iter()
                .flat_map(crate::history_records::AsmHistory::states)
                .map(|state| state.bulletin_boards.len())
                .sum()
        },
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "asm_entity_changes",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: emit_asm_entity_changes,
        len: |model| {
            model
                .asm_histories
                .iter()
                .flat_map(crate::history_records::AsmHistory::states)
                .flat_map(|state| &state.bulletin_boards)
                .map(|board| board.changes.len())
                .sum()
        },
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "asm_history_records",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: emit_asm_history_records,
        len: |model| {
            model
                .asm_histories
                .iter()
                .flat_map(crate::history_records::AsmHistory::states)
                .map(|state| state.records.len())
                .sum()
        },
        counts_toward_emptiness: true,
    },
    F3dFamilyRow {
        arena: "asm_face_boundaries",
        exactness: (),
        phase: Phase::ArenaOnly,
        emit: |ctx, model, row, namespace| {
            store_rows(namespace, ctx, row.arena, &model.asm_face_boundaries)
        },
        len: |model| model.asm_face_boundaries.len(),
        counts_toward_emptiness: true,
    },
];

const F3D_CATALOGUE: Catalogue<'static, F3dNative, (), cadmpeg_ir::NativeNamespace, ()> =
    Catalogue::new(F3D_FAMILIES);

/// Autodesk Fusion records retained outside the format-neutral model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct F3dNative {
    #[serde(default)]
    pub(crate) cam_setups: Vec<ManufacturingSetup>,
    #[serde(default)]
    pub(crate) cam_operations: Vec<ManufacturingOperation>,
    #[serde(default)]
    pub(crate) cam_tools: Vec<ManufacturingTool>,
    #[serde(default)]
    pub(crate) cam_parameters: Vec<serde_json::Value>,
    #[serde(default)]
    pub(crate) cam_tool_definitions: Vec<serde_json::Value>,
    #[serde(default)]
    pub(crate) cam_operation_definitions: Vec<serde_json::Value>,
    #[serde(default)]
    pub(crate) cam_setup_definitions: Vec<serde_json::Value>,
    #[serde(default)]
    pub(crate) cam_tool_documents: Vec<crate::records::cam::CamToolDocument>,
    /// Fusion ACT change-tracking table entities.
    #[serde(default)]
    pub(crate) act_entities: Vec<ActEntity>,
    /// Fusion ACT stream-wide asset/change-version GUID pool.
    #[serde(default)]
    pub(crate) act_guids: Vec<ActGuid>,
    /// Fusion ACT stream-wide named channel registry.
    #[serde(default)]
    pub(crate) act_registry_channels: Vec<ActRegistryChannel>,
    /// Fusion ACT component-to-registry links.
    #[serde(default)]
    pub(crate) act_component_links: Vec<ActComponentLink>,
    /// Fusion ACT table references between the GUID pool and channel registry.
    #[serde(default)]
    pub(crate) act_table_references: Vec<ActTableReference>,
    /// Native Design-join keys stored on ASM bodies.
    #[serde(default)]
    pub(crate) body_native_keys: Vec<BodyNativeKey>,
    /// Design browser-node visibility joined to solved ASM bodies.
    #[serde(default)]
    pub(crate) body_visibilities: Vec<BodyVisibility>,
    /// Design `MetaStream` type-table entries.
    #[serde(default)]
    pub(crate) design_types: Vec<SegmentType>,
    /// Whole-body operands joined to persistent body construction recipes.
    #[serde(default)]
    pub(crate) design_body_recipe_operands: Vec<DesignBodyRecipeOperand>,
    /// Independent reference runs after whole-body operand UUIDs.
    #[serde(default)]
    pub(crate) design_body_reference_tails:
        Vec<crate::records::body_reference_tail::DesignBodyReferenceTail>,
    /// Exact role-less body carriers paired with legacy Boolean-Loft groups.
    #[serde(default)]
    pub(crate) design_loft_legacy_body_carriers: Vec<DesignLoftLegacyBodyCarrier>,
    /// Exact image-plane bindings owned by Canvas timeline objects.
    #[serde(default)]
    pub(crate) design_canvas_images: Vec<DesignCanvasImage>,
    /// Exact image and target bindings owned by Decal timeline objects.
    #[serde(default)]
    pub(crate) design_decal_images: Vec<DesignDecalImage>,
    /// Complete typed `Base Mesh Feature` Design graphs.
    #[serde(default)]
    pub(crate) design_mesh_features: Vec<DesignMeshFeature>,
    /// Triangle meshes that `Mesh` scopes store in their Design streams.
    #[serde(default)]
    pub(crate) design_inline_meshes: Vec<DesignInlineMesh>,
    /// Exact local component-definition and placed-occurrence carriers.
    #[serde(default)]
    pub(crate) design_component_occurrences: Vec<DesignComponentOccurrence>,
    /// Component-path carriers whose elements are all local records.
    #[serde(default)]
    pub(crate) design_component_paths: Vec<crate::records::component_path::DesignComponentPath>,
    /// Component-local entity naming spaces selected by context UUID.
    #[serde(default)]
    pub(crate) design_component_naming_spaces: Vec<DesignComponentNamingSpace>,
    /// Annotated paired dimension frames governing parameter companions.
    #[serde(default)]
    pub(crate) design_dimension_annotation_frames: Vec<DesignDimensionAnnotationFrame>,
    /// Fusion presentation frames governing parameter companions.
    #[serde(default)]
    pub(crate) design_dimension_presentation_frames: Vec<DesignDimensionPresentationFrame>,
    /// Typed paired loci recovered from dimensional companion graphs.
    #[serde(default)]
    pub(crate) design_dimension_locus_pairs: DesignDimensionLocusPairs,
    /// Counted typed loci recovered from dimensional companion graphs.
    #[serde(default)]
    pub(crate) design_dimension_locus_groups: Vec<DesignDimensionLocusGroup>,
    /// Null-plus-typed loci recovered from dimensional companion graphs.
    #[serde(default)]
    pub(crate) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
    /// Indexed records containing dimension-owned construction recipes.
    #[serde(default)]
    pub(crate) design_dimension_recipe_records: Vec<DesignDimensionRecipeRecord>,
    /// Edge-selection operands recovered from Fillet and Chamfer scopes.
    #[serde(default)]
    pub(crate) design_edge_operands: Vec<DesignEdgeOperand>,
    /// Corner-vertex operands recovered from edge-treatment groups.
    #[serde(default)]
    pub(crate) design_edge_treatment_vertex_operands: Vec<DesignEdgeTreatmentVertexOperand>,
    /// Persistent selection identities recovered from Fillet and Chamfer groups.
    #[serde(default)]
    pub(crate) design_edge_identity_operands: Vec<DesignEdgeIdentityOperand>,
    /// Face-selection operands recovered from Extrude construction groups.
    #[serde(default)]
    pub(crate) design_face_operands: Vec<DesignFaceOperand>,
    /// Ordered persistent source identities recovered from Face operations.
    #[serde(default)]
    pub(crate) design_face_source_groups: Vec<DesignFaceSourceGroup>,
    /// Counted Design scope lists in authored feature order.
    #[serde(default)]
    pub(crate) design_feature_timelines: Vec<DesignFeatureTimeline>,
    /// New-component groups joined to their occurrence steps.
    #[serde(default)]
    pub(crate) design_new_components: Vec<DesignNewComponent>,
    /// Timeline groups with their member items.
    #[serde(default)]
    pub(crate) design_timeline_groups: Vec<DesignTimelineGroup>,
    /// Counted construction-operand groups owned by feature parameter scopes.
    #[serde(default)]
    pub(crate) design_construction_operand_groups: Vec<DesignConstructionOperandGroup>,
    /// Persistent identity frames named by construction-operand groups.
    #[serde(default)]
    pub(crate) design_construction_operand_identities: Vec<DesignConstructionOperandIdentity>,
    /// Counted selection groups owned by Extrude parameter scopes.
    #[serde(default)]
    pub(crate) design_extrude_selection_groups: Vec<DesignExtrudeSelectionGroup>,
    /// Fixed-width members named by Extrude selection groups.
    #[serde(default)]
    pub(crate) design_extrude_selection_members: Vec<DesignExtrudeSelectionMember>,
    /// Nested persistent-entity operands named by counted construction groups.
    #[serde(default)]
    pub(crate) design_entity_selection_operands: Vec<DesignEntitySelectionOperand>,
    /// Radius parameters paired with counted Fillet edge groups.
    #[serde(default)]
    pub(crate) design_fillet_radius_groups: Vec<DesignFilletRadiusGroup>,
    /// Contained design-intent decode failures. A document with one holds
    /// none of the records design-intent decoding produces.
    #[serde(default)]
    pub(crate) design_intent_failures: Vec<DesignIntentFailure>,
    /// Typed-reference profile selections that list Sketch curve loops.
    #[serde(default)]
    pub(crate) design_profile_curve_selections:
        Vec<crate::records::topology::entity_selection::DesignProfileCurveSelection>,
    /// Fixed prefixes of indexed records paired with parameter owners.
    #[serde(default)]
    pub(crate) design_parameter_companions: Vec<DesignParameterCompanion>,
    /// Same-index-delimited owner frames for indexed Design parameters.
    #[serde(default)]
    pub(crate) design_parameter_owners: Vec<DesignParameterOwner>,
    /// Sketch and construction-operation records that scope parameters.
    #[serde(default)]
    pub(crate) design_parameter_scopes: Vec<DesignParameterScope>,
    /// Freedoms and limits of assembly joints with relative motion.
    #[serde(default)]
    pub(crate) design_joint_motions: Vec<crate::records::feature::joint_motion::DesignJointMotion>,
    /// Hidden-occurrence records resolved against the occurrence carriers of
    /// their stream.
    #[serde(default)]
    pub(crate) design_hidden_occurrences:
        Vec<crate::records::hidden_occurrences::DesignHiddenOccurrence>,
    /// MetaStream-bounded common sheet-metal settings frames.
    #[serde(default)]
    pub(crate) design_sheet_metal_settings:
        Vec<crate::records::sheet_metal_settings::DesignSheetMetalSettings>,
    /// Exact BRep-cell carriers owned by `SurfaceTrim` operations.
    #[serde(default)]
    pub(crate) design_surface_trim_operations: Vec<DesignSurfaceTrimOperation>,
    /// Indexed Design parameter and expression records.
    #[serde(default)]
    pub(crate) design_parameters: Vec<DesignParameter>,
    /// Local-to-model placement frames for Design sketches.
    #[serde(default)]
    pub(crate) design_sketch_placements: Vec<DesignSketchPlacement>,
    /// Versioned placement members and their exact reference encodings.
    #[serde(default)]
    pub(crate) design_placement_constructions: Vec<DesignPlacementConstruction>,
    /// Self-validating per-entity headers from the Design `BulkStream`.
    #[serde(default)]
    pub(crate) design_entity_headers: Vec<DesignEntityHeader>,
    /// Indexed dynamic-class record headers from the Design `BulkStream`.
    #[serde(default)]
    pub(crate) design_record_headers: Vec<DesignRecordHeader>,
    /// `BodiesRoot` list members from the Design `BulkStream`.
    #[serde(default)]
    pub(crate) design_body_members: Vec<DesignBodyMember>,
    /// Ordered BREP body-map pairs from Design streams.
    #[serde(default)]
    pub(crate) design_body_bindings: Vec<DesignBodyBinding>,
    /// Triplicated axis-aligned bounds cached by Design body containers.
    #[serde(default)]
    pub(crate) design_body_bounds: Vec<DesignBodyBounds>,
    /// Design configuration tables and rules with complete JSON payloads.
    #[serde(default)]
    pub(crate) design_configurations: Vec<DesignConfiguration>,
    /// Design entity-to-material assignment records.
    #[serde(default)]
    pub(crate) design_material_assignments: Vec<DesignMaterialAssignment>,
    /// Kernel continuity classifications stored on solved ASM edges.
    #[serde(default)]
    pub(crate) edge_continuities: Vec<EdgeContinuity>,
    /// Native owner-coedge selectors stored on ASM edges.
    #[serde(default)]
    pub(crate) edge_ownerships: Vec<EdgeOwnership>,
    /// Native single/double-sided classifications stored on ASM faces.
    #[serde(default)]
    pub(crate) face_sidedness: Vec<FaceSidedness>,
    /// Native Design-join keys stored on solved ASM faces.
    #[serde(default)]
    pub(crate) face_native_keys: Vec<FaceNativeKey>,
    /// Parametric regeneration recipes from the Design `BulkStream`.
    #[serde(default)]
    pub(crate) construction_recipes: Vec<ConstructionRecipe>,
    /// Original authoring times attached to solved entities.
    #[serde(default)]
    pub(crate) creation_timestamps: Vec<CreationTimestamp>,
    /// Persistent Fusion design identifiers attached to solved B-rep entities.
    #[serde(default)]
    pub(crate) persistent_design_links: Vec<PersistentDesignLink>,
    /// Persistent point/curve references from Design construction records.
    #[serde(default)]
    pub(crate) persistent_references: Vec<PersistentReference>,
    /// Variable-width persistent tag groups attached to solved faces and edges.
    #[serde(default)]
    pub(crate) persistent_subentity_tags: Vec<PersistentSubentityTag>,
    /// Provenance links from sketch curves to generated B-rep coedges.
    #[serde(default)]
    pub(crate) sketch_curve_links: Vec<SketchCurveLink>,
    /// Bidirectional relations owned by sketch containers.
    #[serde(default)]
    pub(crate) sketch_relations: Vec<SketchRelation>,
    /// Persistent source sketch points.
    #[serde(default)]
    pub(crate) sketch_points: Vec<SketchPoint>,
    /// Persistent identity pairs attached to source sketch-curve records.
    #[serde(default)]
    pub(crate) sketch_curve_identities: Vec<SketchCurveIdentity>,
    /// Persistent tensor-product surfaces owned by spatial sketches.
    #[serde(default)]
    pub(crate) sketch_surfaces: Vec<SketchSurface>,
    #[serde(default)]
    pub(crate) sketch_geometry_groups: Vec<SketchGeometryGroup>,
    /// The projections, inclusions and intersections of model geometry
    /// into sketches.
    #[serde(default)]
    pub(crate) sketch_derivations: Vec<SketchDerivation>,
    /// Persistent text entities owned by planar sketches.
    #[serde(default)]
    pub(crate) sketch_texts: Vec<SketchText>,
    /// Construction-history edge selections that Fusion could not re-resolve.
    #[serde(default)]
    pub(crate) lost_edge_references: Vec<LostEdgeReference>,
    /// Zero-payload ASM mesh-surface sentinels linked to unknown exact surfaces.
    #[serde(default)]
    pub(crate) mesh_surface_sentinels: Vec<MeshSurfaceSentinel>,
    /// Native owner-edge and endpoint-slot fields stored on ASM vertices.
    #[serde(default)]
    pub(crate) vertex_ownerships: Vec<VertexOwnership>,
    /// Native parameter intervals stored on tolerant ASM coedges.
    #[serde(default)]
    pub(crate) tolerant_coedge_parameters: Vec<TolerantCoedgeParameters>,
    /// Native trailing LONG slots stored on tolerant ASM edges.
    #[serde(default)]
    pub(crate) tolerant_edge_tails: Vec<TolerantEdgeTail>,
    /// Native trailing f32 slots stored on tolerant ASM vertices.
    #[serde(default)]
    pub(crate) tolerant_vertex_tails: Vec<TolerantVertexTail>,
    /// Native transform rotation/reflection/shear classifications.
    #[serde(default)]
    pub(crate) transform_hints: Vec<TransformHints>,
    /// Native wire records and their side classifications.
    #[serde(default)]
    pub(crate) wire_topologies: Vec<WireTopology>,
    /// Container external-reference design entries
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default)]
    pub(crate) xref_designs: Vec<XrefDesign>,
    #[serde(default)]
    pub(crate) derived_references: Vec<DerivedReference>,
    #[serde(default)]
    pub(crate) display_poses: Vec<crate::records::scene::DisplayPose>,
    /// Container outgoing XREF placements
    /// ([spec §1.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#14-external-references)).
    #[serde(default)]
    pub(crate) xref_references: Vec<XrefReference>,
    /// ASM construction-history containers and their linked delta states.
    #[serde(default)]
    pub(crate) asm_histories: Vec<AsmHistory>,
    /// Historical face boundaries named by edge-recipe reference contexts.
    #[serde(default)]
    pub(crate) asm_face_boundaries:
        Vec<crate::records::topology::historical_context::AsmFaceBoundary>,
}

impl F3dNative {
    fn entity_record_header_count(&self) -> usize {
        let mut parameter_records = std::collections::HashSet::new();
        let mut note = |id: &str, record_index: u32| {
            if let Some(stream) = crate::ids::native_stream(id) {
                parameter_records.insert((stream.to_owned(), record_index));
            }
        };
        for scope in &self.design_parameter_scopes {
            note(&scope.id, scope.record_index);
        }
        for parameter in &self.design_parameters {
            note(&parameter.id, parameter.record_index);
        }
        for owner in &self.design_parameter_owners {
            note(owner.id(), owner.record_index());
        }
        for companion in &self.design_parameter_companions {
            note(companion.id(), companion.record_index());
        }
        self.design_record_headers
            .iter()
            .filter(|header| {
                crate::ids::native_stream(&header.id).is_none_or(|stream| {
                    !parameter_records.contains(&(stream.to_owned(), header.record_index))
                })
            })
            .count()
    }

    pub(crate) fn geometry_record_count(&self) -> usize {
        self.design_feature_timelines
            .iter()
            .map(|timeline| timeline.frame().items().len())
            .sum::<usize>()
            + self.entity_record_header_count()
            + self.design_sketch_placements.len()
            + self.design_placement_constructions.len()
            + self.sketch_points.len()
            + self.sketch_curve_identities.len()
            + self.sketch_surfaces.len()
            + self.sketch_geometry_groups.len()
            + self.sketch_derivations.len()
            + self.sketch_texts.len()
            + self.sketch_relations.len()
            + self.design_component_occurrences.len()
            + self.design_component_paths.len()
            + self.design_mesh_features.len()
            + self.design_inline_meshes.len()
            + self.design_joint_motions.len()
            + self.design_surface_trim_operations.len()
            + self.design_sheet_metal_settings.len()
            + self.construction_recipes.len()
            + self.persistent_references.len()
            + self.design_body_bounds.len()
            + self.design_body_recipe_operands.len()
            + self.design_loft_legacy_body_carriers.len()
            + self.design_edge_operands.len()
            + self.design_edge_treatment_vertex_operands.len()
            + self.design_edge_identity_operands.len()
            + self.design_face_operands.len()
            + self.design_face_source_groups.len()
            + self.design_profile_curve_selections.len()
            + self.design_construction_operand_groups.len()
            + self.design_construction_operand_identities.len()
            + self.design_extrude_selection_groups.len()
            + self.design_extrude_selection_members.len()
            + self.design_entity_selection_operands.len()
            + self.design_fillet_radius_groups.len()
            + self.design_dimension_annotation_frames.len()
            + self.design_dimension_presentation_frames.len()
            + self.design_dimension_locus_pairs.len()
            + self.design_dimension_locus_groups.len()
            + self.design_dimension_null_locus_pairs.len()
            + self.design_dimension_recipe_records.len()
    }

    pub(crate) fn load_inner(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_impl(
            ctx,
            namespace,
            None,
            Self::is_namespace_compacted(namespace),
            false,
        )
    }

    pub(crate) fn load_with_options(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        skip_pipe_admit: bool,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_impl(ctx, namespace, None, skip_pipe_admit, false)
    }

    pub(crate) fn is_compacted_validation_arena(name: &str) -> bool {
        matches!(
            name,
            "asm_histories"
                | "construction_recipes"
                | "design_configurations"
                | "design_dimension_locus_groups"
                | "design_dimension_locus_pairs"
                | "design_dimension_null_locus_pairs"
                | "design_entity_headers"
                | "design_face_source_groups"
                | "design_intent_failures"
                | "design_parameter_companions"
                | "design_parameter_owners"
                | "design_parameter_scopes"
                | "design_parameters"
                | "design_record_headers"
                | "design_sketch_placements"
                | "design_types"
                | "persistent_design_links"
                | "persistent_subentity_tags"
                | "sketch_curve_identities"
                | "sketch_points"
                | "sketch_relations"
                | "sketch_surfaces"
        )
    }

    pub(crate) fn load_for_compacted_validation(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        Self::load_impl(ctx, namespace, None, true, true)
    }

    pub(crate) fn load_fragment(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> Result<(Self, Vec<String>), cadmpeg_ir::NativeConvertError> {
        let mut skipped = Vec::new();
        let native = Self::load_impl(
            ctx,
            namespace,
            Some(&mut skipped),
            Self::is_namespace_compacted(namespace),
            false,
        )?;
        Ok((native, skipped))
    }

    fn read_arena<T: serde::de::DeserializeOwned + Send>(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        name: &str,
        skipped: Option<&mut Vec<String>>,
    ) -> Result<Vec<T>, cadmpeg_ir::NativeConvertError> {
        let Some(skipped) = skipped else {
            return namespace.arena_as_for_decode_par(ctx, name);
        };
        let mut records = Vec::new();
        for record in namespace.arena_iter_as_for_decode(ctx, name) {
            match record {
                Ok(record) => records.push(record),
                Err(error) if ctx.resource_refusal().is_some() => return Err(error),
                Err(error) => skipped.push(format!("{name}: {error}")),
            }
        }
        Ok(records)
    }

    fn load_impl(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        mut skipped: Option<&mut Vec<String>>,
        skip_pipe_admit: bool,
        compacted_only: bool,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        let mut native =
            Self::load_non_history_arenas(ctx, namespace, skipped.as_deref_mut(), compacted_only)?;
        let states: Vec<crate::history_records::AsmDeltaState> =
            Self::read_arena(ctx, namespace, "asm_delta_states", skipped.as_deref_mut())?;
        let has_arena = |target: &str| {
            namespace
                .arenas()
                .iter()
                .any(|(name, records)| name.as_str() == target && !records.is_empty())
        };
        let load_history_children = !compacted_only
            || has_arena("asm_bulletin_boards")
            || has_arena("asm_entity_changes")
            || has_arena("asm_history_records");
        let attached_states = if load_history_children {
            let boards: Vec<crate::history_records::AsmBulletinBoard> = Self::read_arena(
                ctx,
                namespace,
                "asm_bulletin_boards",
                skipped.as_deref_mut(),
            )?;
            let changes: Vec<crate::history_records::AsmEntityChange> = {
                let mut records = Vec::new();
                for record in namespace.arena_iter_as_for_decode_fast(
                    ctx,
                    "asm_entity_changes",
                    try_parse_canonical_asm_entity_change,
                ) {
                    match record {
                        Ok(record) => records.push(record),
                        Err(error) if ctx.resource_refusal().is_some() => return Err(error),
                        Err(error) => match skipped.as_deref_mut() {
                            Some(skipped) => skipped.push(format!("asm_entity_changes: {error}")),
                            None => return Err(error),
                        },
                    }
                }
                records
            };
            let records: Vec<crate::history_records::AsmHistoryRecord> = {
                let mut records = Vec::new();
                for record in namespace.arena_iter_as_for_decode_fast(
                    ctx,
                    "asm_history_records",
                    try_parse_canonical_asm_history_record,
                ) {
                    match record {
                        Ok(record) => records.push(record),
                        Err(error) if ctx.resource_refusal().is_some() => return Err(error),
                        Err(error) => match skipped.as_deref_mut() {
                            Some(skipped) => skipped.push(format!("asm_history_records: {error}")),
                            None => return Err(error),
                        },
                    }
                }
                records
            };
            let board_indices = owner_indices(boards.iter().map(|board| board.id.as_str()));
            let changes_by_board = group_by_owner_map(
                changes,
                &board_indices,
                boards.len(),
                |change| &change.id,
                |change| &change.parent,
                skipped.as_deref_mut(),
            )?;
            let mut attached_boards = Vec::new();
            for (mut board, mut changes) in boards.into_iter().zip(changes_by_board) {
                for change in &mut changes {
                    change.parent = board.id.clone();
                }
                board.changes = changes;
                attached_boards.push(board);
            }
            let boards = attached_boards;
            let state_indices = owner_indices(states.iter().map(|state| state.id.as_str()));
            let boards_by_state = group_by_owner_map(
                boards,
                &state_indices,
                states.len(),
                |board| &board.id,
                |board| &board.parent,
                skipped.as_deref_mut(),
            )?;
            let records_by_state = group_by_owner_map(
                records,
                &state_indices,
                states.len(),
                |record| &record.id,
                |record| &record.parent,
                skipped.as_deref_mut(),
            )?;
            let mut attached_states = Vec::new();
            for ((mut state, bulletin_boards), records) in states
                .into_iter()
                .zip(boards_by_state)
                .zip(records_by_state)
            {
                state.bulletin_boards = bulletin_boards;
                state.records = records;
                attached_states.push(state);
            }
            attached_states
        } else {
            states
        };
        let states = attached_states;
        let history_indices = owner_indices(
            native
                .asm_histories
                .iter()
                .map(|history| history.id.as_str()),
        );
        let states_by_history = group_by_owner_map(
            states,
            &history_indices,
            native.asm_histories.len(),
            |state| &state.id,
            |state| &state.parent,
            skipped.as_deref_mut(),
        )?;
        for (history, states) in native.asm_histories.iter_mut().zip(states_by_history) {
            *history.states_mut() = states;
        }
        if !skip_pipe_admit {
            if let Err(error) = crate::records::feature::path_features::pipe::admit_scopes(
                &native.design_parameter_scopes,
                &native.design_types,
                &native.design_record_headers,
                &native.design_parameter_owners,
                &native.design_construction_operand_groups,
            ) {
                match skipped {
                    Some(skipped) => skipped.push(format!("pipe stream admission: {error}")),
                    None => return Err(error),
                }
            }
        }
        Ok(native)
    }

    fn load_non_history_arenas(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::NativeNamespace,
        mut skipped: Option<&mut Vec<String>>,
        compacted_only: bool,
    ) -> Result<Self, cadmpeg_ir::NativeConvertError> {
        type Assign = Box<dyn FnOnce(&mut F3dNative) + Send>;
        type Reader = fn(
            &DecodeContext<'_>,
            &cadmpeg_ir::NativeNamespace,
            Option<&mut Vec<String>>,
        ) -> Result<Assign, cadmpeg_ir::NativeConvertError>;
        let sketch_relations = {
            let wires: Vec<SketchRelationSerde> =
                Self::read_arena(ctx, namespace, "sketch_relations", skipped.as_deref_mut())?;

            let mut relations = Vec::new();

            for wire in wires {
                relations.push(SketchRelation::try_from(wire).map_err(|error| {
                    cadmpeg_ir::NativeConvertError::InvalidCollection(
                        cadmpeg_core::CodecError::Malformed(error.to_string()).to_string(),
                    )
                })?);
            }
            relations
        };
        let null_locus_entries: Vec<crate::records::dimension_null_locus_wire::Entry> =
            Self::read_arena(
                ctx,
                namespace,
                "design_dimension_null_locus_pairs",
                skipped.as_deref_mut(),
            )?;
        #[cfg(test)]
        if let Some(hook) = LOAD_HOOK.get() {
            hook();
        }
        let mut native = Self {
            sketch_relations,
            ..Self::default()
        };
        macro_rules! fields {
            ($($field:ident),+ $(,)?) => {{
                let entries: &[(&str, Reader)] = &[$(
                    (
                        stringify!($field),
                        |ctx, namespace, skipped| {
                            let rows = Self::read_arena(ctx, namespace, stringify!($field), skipped)?;
                            Ok(Box::new(move |native| native.$field = rows))
                        },
                    )
                ),+];
                let readers: Vec<Reader> = entries
                    .iter()
                    .filter(|(name, _)| !compacted_only || Self::is_compacted_validation_arena(name))
                    .map(|(_, read)| *read)
                    .collect();
                let on_forks = if skipped.is_none() {
                    ctx.fork_prefix(parallelism(), &readers, |ctx, read| {
                        read(ctx, namespace, None).ok()
                    })
                } else {
                    Vec::new()
                };
                let rest = &readers[on_forks.len()..];
                for set in on_forks {
                    set(&mut native);
                }
                for read in rest {
                    read(ctx, namespace, skipped.as_deref_mut())?(&mut native);
                }
            }};
        }
        fields!(
            cam_setups,
            cam_operations,
            cam_tools,
            cam_parameters,
            cam_tool_definitions,
            cam_operation_definitions,
            cam_setup_definitions,
            cam_tool_documents,
            act_entities,
            act_guids,
            act_registry_channels,
            act_component_links,
            act_table_references,
            body_native_keys,
            body_visibilities
        );
        native.design_types =
            Self::read_arena(ctx, namespace, "design_types", skipped.as_deref_mut())?;
        native
            .design_types
            .sort_by(|a, b| a.table_position().cmp(&b.table_position()));
        fields!(
            design_canvas_images,
            design_decal_images,
            design_mesh_features,
            design_inline_meshes,
            design_component_occurrences,
            design_component_paths,
            design_component_naming_spaces,
            design_body_recipe_operands,
            design_body_reference_tails,
            design_loft_legacy_body_carriers,
            design_dimension_annotation_frames,
            design_dimension_presentation_frames,
            design_dimension_locus_groups
        );
        native.design_dimension_locus_pairs =
            DesignDimensionLocusPairs::try_from(Self::read_arena(
                ctx,
                namespace,
                "design_dimension_locus_pairs",
                skipped.as_deref_mut(),
            )?)
            .map_err(<serde_json::Error as serde::de::Error>::custom)?;
        native.design_dimension_null_locus_pairs =
            DesignDimensionNullLocusPairs::from_entries(null_locus_entries)?;
        fields!(
            design_dimension_recipe_records,
            design_edge_operands,
            design_edge_treatment_vertex_operands,
            design_edge_identity_operands,
            design_entity_selection_operands,
            design_face_operands,
            design_face_source_groups,
            design_feature_timelines,
            design_new_components,
            design_timeline_groups,
            design_construction_operand_groups,
            design_construction_operand_identities,
            design_extrude_selection_groups,
            design_extrude_selection_members,
            design_fillet_radius_groups,
            design_intent_failures,
            design_profile_curve_selections,
            design_parameter_companions,
            design_parameter_owners,
            design_parameter_scopes,
            design_sheet_metal_settings,
            design_joint_motions,
            design_hidden_occurrences,
            design_surface_trim_operations,
            design_parameters,
            design_entity_headers,
            design_record_headers,
            design_sketch_placements,
            design_placement_constructions,
            design_body_bindings,
            design_body_bounds,
            design_body_members,
            design_configurations,
            design_material_assignments,
            edge_continuities,
            edge_ownerships,
            face_sidedness,
            face_native_keys,
            construction_recipes,
            creation_timestamps,
            persistent_design_links,
            persistent_references,
            persistent_subentity_tags,
            sketch_curve_links,
            sketch_points,
            sketch_curve_identities,
            sketch_surfaces,
            sketch_geometry_groups,
            sketch_derivations,
            sketch_texts,
            lost_edge_references,
            mesh_surface_sentinels,
            vertex_ownerships,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            transform_hints,
            wire_topologies,
            derived_references,
            display_poses,
            xref_designs,
            xref_references,
            asm_histories,
            asm_face_boundaries
        );
        Ok(native)
    }

    pub(crate) fn store_history_children(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        for row in F3D_FAMILIES.iter().filter(|row| {
            matches!(
                row.arena,
                "asm_bulletin_boards" | "asm_entity_changes" | "asm_history_records"
            )
        }) {
            (row.emit)(ctx, self, row, namespace)?;
        }
        Ok(())
    }

    pub(crate) fn store_projection_inputs(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
        archive: bool,
        assembly: bool,
        reads_arena: impl Fn(&str) -> bool,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        use cadmpeg_core::decode::Product;
        for row in F3D_FAMILIES {
            let needed = match row.arena {
                "xref_designs"
                | "xref_references"
                | "design_component_occurrences"
                | "design_component_naming_spaces" => true,
                "design_types" => archive || assembly,
                "design_decal_images" => true,
                "design_parameter_scopes" => {
                    archive || assembly || ctx.wants(Product::ModelingHistory)
                }
                "design_configurations" | "design_parameters" => {
                    ctx.depth() == cadmpeg_core::decode::DecodeDepth::Design
                }
                "design_feature_timelines"
                | "design_new_components"
                | "design_timeline_groups"
                | "design_parameter_owners"
                | "design_joint_motions"
                | "design_body_bindings"
                | "body_visibilities" => {
                    ctx.wants(Product::ModelingHistory)
                        || (archive && ctx.depth() == cadmpeg_core::decode::DecodeDepth::Design)
                }
                _ => ctx.wants(Product::ModelingHistory) && reads_arena(row.arena),
            };
            if needed {
                if row.arena == "asm_delta_states" {
                    emit_asm_delta_states_inner(ctx, self, row.arena, namespace, false)?;
                } else {
                    (row.emit)(ctx, self, row, namespace)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn is_generate_retained_arena(name: &str) -> bool {
        matches!(
            name,
            "body_native_keys"
                | "construction_recipes"
                | "design_body_members"
                | "design_configurations"
                | "design_entity_headers"
                | "design_face_source_groups"
                | "design_parameter_companions"
                | "design_parameter_owners"
                | "design_parameter_scopes"
                | "design_parameters"
                | "design_record_headers"
                | "design_types"
                | "persistent_design_links"
                | "persistent_subentity_tags"
                | "sketch_curve_identities"
                | "sketch_points"
                | "sketch_relations"
                | "sketch_texts"
        )
    }

    pub(crate) fn is_standalone_only_source_backed(name: &str) -> bool {
        matches!(
            name,
            "body_visibilities"
                | "creation_timestamps"
                | "edge_continuities"
                | "edge_ownerships"
                | "face_sidedness"
                | "lost_edge_references"
                | "mesh_surface_sentinels"
                | "persistent_references"
                | "sketch_curve_links"
                | "tolerant_coedge_parameters"
                | "tolerant_edge_tails"
                | "tolerant_vertex_tails"
                | "transform_hints"
                | "vertex_ownerships"
                | "wire_topologies"
        )
    }

    pub(crate) fn is_source_backed_arena(name: &str) -> bool {
        matches!(name, n if F3D_ARENA_NAMES.contains(&n))
            && !matches!(
                name,
                "asm_histories" | "asm_delta_states" | "design_intent_failures"
            )
            && !Self::is_generate_retained_arena(name)
    }

    pub(crate) fn is_never_linked_source_backed(name: &str) -> bool {
        matches!(
            name,
            "cam_parameters"
                | "cam_tool_definitions"
                | "cam_operation_definitions"
                | "cam_setup_definitions"
                | "cam_tool_documents"
                | "asm_bulletin_boards"
                | "asm_entity_changes"
                | "asm_history_records"
                | "asm_face_boundaries"
                | "body_visibilities"
                | "creation_timestamps"
                | "edge_continuities"
                | "edge_ownerships"
                | "face_native_keys"
                | "face_sidedness"
                | "lost_edge_references"
                | "mesh_surface_sentinels"
                | "persistent_references"
                | "sketch_curve_links"
                | "tolerant_coedge_parameters"
                | "tolerant_edge_tails"
                | "tolerant_vertex_tails"
                | "transform_hints"
                | "vertex_ownerships"
                | "wire_topologies"
                | "act_component_links"
                | "act_entities"
                | "act_guids"
                | "act_registry_channels"
                | "act_table_references"
                | "derived_references"
                | "design_body_bindings"
                | "design_body_bounds"
                | "design_body_recipe_operands"
                | "design_body_reference_tails"
                | "design_component_naming_spaces"
                | "design_component_paths"
                | "design_construction_operand_groups"
                | "design_construction_operand_identities"
                | "design_dimension_recipe_records"
                | "design_edge_identity_operands"
                | "design_edge_operands"
                | "design_edge_treatment_vertex_operands"
                | "design_entity_selection_operands"
                | "design_extrude_selection_groups"
                | "design_extrude_selection_members"
                | "design_face_operands"
                | "design_fillet_radius_groups"
                | "design_hidden_occurrences"
                | "design_joint_motions"
                | "design_loft_legacy_body_carriers"
                | "design_material_assignments"
                | "design_placement_constructions"
                | "design_profile_curve_selections"
                | "design_surface_trim_operations"
                | "design_timeline_groups"
                | "display_poses"
                | "sketch_derivations"
                | "sketch_geometry_groups"
                | "xref_designs"
        )
    }

    pub(crate) fn kept_until_standalone_compact(name: &str) -> bool {
        matches!(
            name,
            "body_visibilities"
                | "design_component_naming_spaces"
                | "display_poses"
                | "xref_designs"
        )
    }

    pub(crate) fn kept_until_f3z_compact(name: &str) -> bool {
        Self::is_standalone_only_source_backed(name)
            || Self::kept_until_standalone_compact(name)
            || matches!(
                name,
                "design_body_bindings"
                    | "design_body_recipe_operands"
                    | "design_construction_operand_groups"
                    | "design_dimension_recipe_records"
                    | "design_edge_identity_operands"
                    | "design_edge_operands"
                    | "design_edge_treatment_vertex_operands"
                    | "design_entity_selection_operands"
                    | "design_face_operands"
                    | "design_fillet_radius_groups"
                    | "design_joint_motions"
                    | "design_placement_constructions"
                    | "design_profile_curve_selections"
                    | "design_surface_trim_operations"
                    | "design_timeline_groups"
                    | "sketch_derivations"
            )
    }

    pub(crate) fn is_namespace_compacted(namespace: &cadmpeg_ir::NativeNamespace) -> bool {
        !namespace.arenas().iter().any(|(name, records)| {
            let arena_name = name.as_str();
            if records.is_empty() || !Self::is_never_linked_source_backed(arena_name) {
                return false;
            }
            if Self::is_standalone_only_source_backed(arena_name) {
                records
                    .iter()
                    .any(|record| crate::ids::is_root_identity(record.id()))
            } else {
                true
            }
        })
    }

    pub(crate) fn is_source_image_compacted(
        _baseline: &Self,
        namespace: &cadmpeg_ir::NativeNamespace,
    ) -> bool {
        Self::is_namespace_compacted(namespace)
    }

    pub(crate) fn store_decoded_with_filter(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
        keep: impl Fn(&str) -> bool,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        for row in F3D_FAMILIES {
            if !keep(row.arena) {
                continue;
            }
            if row.arena == "asm_delta_states" {
                emit_asm_delta_states_inner(ctx, self, row.arena, namespace, false)?;
            } else {
                (row.emit)(ctx, self, row, namespace)?;
            }
        }
        Ok(())
    }

    pub(crate) fn merge_missing_source_backed(&mut self, baseline: &Self) {
        fn merge_by_id<T: Clone>(target: &mut Vec<T>, source: &[T], id: impl Fn(&T) -> &str) {
            if source.is_empty() {
                return;
            }
            if target.is_empty() {
                target.extend(source.iter().cloned());
                return;
            }
            let mut by_id: std::collections::BTreeMap<String, T> = target
                .drain(..)
                .map(|item| (id(&item).to_owned(), item))
                .collect();
            for base in source {
                let key = id(base);
                if let Some(current) = by_id.remove(key) {
                    target.push(current);
                } else {
                    target.push(base.clone());
                }
            }
            target.extend(by_id.into_values());
        }
        macro_rules! adopt_empty {
            ($($field:ident),+ $(,)?) => {
                $(
                    if self.$field.is_empty() && !baseline.$field.is_empty() {
                        self.$field.clone_from(&baseline.$field);
                    }
                )+
            };
        }
        adopt_empty!(
            cam_parameters,
            cam_tool_definitions,
            cam_operation_definitions,
            cam_setup_definitions,
            cam_tool_documents,
            act_entities,
            act_guids,
            act_registry_channels,
            act_component_links,
            act_table_references,
            design_body_recipe_operands,
            design_body_reference_tails,
            design_loft_legacy_body_carriers,
            design_component_paths,
            design_component_naming_spaces,
            design_dimension_recipe_records,
            design_edge_operands,
            design_edge_treatment_vertex_operands,
            design_edge_identity_operands,
            design_face_operands,
            design_timeline_groups,
            design_construction_operand_groups,
            design_construction_operand_identities,
            design_extrude_selection_groups,
            design_extrude_selection_members,
            design_entity_selection_operands,
            design_fillet_radius_groups,
            design_profile_curve_selections,
            design_joint_motions,
            design_hidden_occurrences,
            design_surface_trim_operations,
            design_placement_constructions,
            design_body_bindings,
            design_body_bounds,
            design_material_assignments,
            face_native_keys,
            sketch_geometry_groups,
            sketch_derivations,
            derived_references,
            display_poses,
            xref_designs,
            asm_face_boundaries,
            body_visibilities,
            creation_timestamps,
            edge_continuities,
            edge_ownerships,
            face_sidedness,
            lost_edge_references,
            mesh_surface_sentinels,
            persistent_references,
            sketch_curve_links,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            transform_hints,
            vertex_ownerships,
            wire_topologies,
        );
        merge_by_id(&mut self.sketch_surfaces, &baseline.sketch_surfaces, |r| {
            &r.id
        });
        merge_by_id(
            &mut self.design_sketch_placements,
            &baseline.design_sketch_placements,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_feature_timelines,
            &baseline.design_feature_timelines,
            |r| r.id(),
        );
        merge_by_id(
            &mut self.design_new_components,
            &baseline.design_new_components,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_sheet_metal_settings,
            &baseline.design_sheet_metal_settings,
            |r| r.id(),
        );
        merge_by_id(
            &mut self.design_canvas_images,
            &baseline.design_canvas_images,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_decal_images,
            &baseline.design_decal_images,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_inline_meshes,
            &baseline.design_inline_meshes,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_mesh_features,
            &baseline.design_mesh_features,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_component_occurrences,
            &baseline.design_component_occurrences,
            |r| &r.id,
        );
        merge_by_id(&mut self.xref_references, &baseline.xref_references, |r| {
            &r.id
        });
        merge_by_id(
            &mut self.design_dimension_annotation_frames,
            &baseline.design_dimension_annotation_frames,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_dimension_presentation_frames,
            &baseline.design_dimension_presentation_frames,
            |r| &r.id,
        );
        merge_by_id(
            &mut self.design_dimension_locus_groups,
            &baseline.design_dimension_locus_groups,
            |r| &r.id,
        );
        if !baseline.design_dimension_locus_pairs.is_empty() {
            let mut merged: Vec<_> = std::mem::take(&mut self.design_dimension_locus_pairs).into();
            merge_by_id(&mut merged, &baseline.design_dimension_locus_pairs, |r| {
                &r.id
            });
            if let Ok(pairs) = merged.try_into() {
                self.design_dimension_locus_pairs = pairs;
            }
        }
        if !baseline.design_dimension_null_locus_pairs.is_empty() {
            let mut merged: Vec<_> =
                std::mem::take(&mut self.design_dimension_null_locus_pairs).into_inner();
            merge_by_id(
                &mut merged,
                &baseline.design_dimension_null_locus_pairs,
                |r| &r.id,
            );
            if let Ok(pairs) = merged.try_into() {
                self.design_dimension_null_locus_pairs = pairs;
            }
        }
        merge_by_id(&mut self.cam_setups, &baseline.cam_setups, |r| {
            r.id.as_str()
        });
        merge_by_id(&mut self.cam_operations, &baseline.cam_operations, |r| {
            r.id.as_str()
        });
        merge_by_id(&mut self.cam_tools, &baseline.cam_tools, |r| r.id.as_str());
    }

    pub(crate) fn store(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        namespace: &mut cadmpeg_ir::NativeNamespace,
    ) -> Result<(), cadmpeg_ir::NativeConvertError> {
        F3D_CATALOGUE.emit_all(ctx, self, namespace)
    }
}

macro_rules! arena_loaders {
    ($($fn_name:ident => $arena:expr => $record:ty;)+) => {
        $(
            pub(crate) fn $fn_name(
                ctx: &DecodeContext<'_>,
                namespace: &cadmpeg_ir::NativeNamespace,
            ) -> Result<Vec<$record>, cadmpeg_ir::NativeConvertError> {
                namespace.arena_as_for_decode(ctx, $arena)
            }
        )+
    };
}

macro_rules! arena_iters {
    ($($fn_name:ident => $arena:expr => $record:ty;)+) => {
        $(
            pub(crate) fn $fn_name<'a>(
                ctx: &'a DecodeContext<'_>,
                namespace: &'a cadmpeg_ir::NativeNamespace,
            ) -> impl Iterator<Item = Result<$record, cadmpeg_ir::NativeConvertError>> + 'a {
                namespace.arena_iter_as_for_decode(ctx, $arena)
            }
        )+
    };
}

arena_loaders! {
    load_asm_histories => "asm_histories" => AsmHistory;
    load_construction_recipes => "construction_recipes" => ConstructionRecipe;
    load_persistent_design_links => "persistent_design_links" => PersistentDesignLink;
    load_design_feature_timelines => "design_feature_timelines" => DesignFeatureTimeline;
    load_design_new_components => "design_new_components" => DesignNewComponent;
    load_design_timeline_groups => "design_timeline_groups" => DesignTimelineGroup;
    load_design_types => "design_types" => SegmentType;
    load_design_parameter_owners => "design_parameter_owners" => DesignParameterOwner;
    load_design_parameters => "design_parameters" => DesignParameter;
    load_design_parameter_scopes => "design_parameter_scopes" => DesignParameterScope;
    load_design_dimension_annotation_frames => "design_dimension_annotation_frames" => DesignDimensionAnnotationFrame;
    load_design_dimension_presentation_frames => "design_dimension_presentation_frames" => DesignDimensionPresentationFrame;
    load_design_dimension_locus_pairs => "design_dimension_locus_pairs" => crate::records::dimensions::DesignDimensionLocusPair;
    load_design_dimension_null_locus_pairs => "design_dimension_null_locus_pairs" => crate::records::dimension_null_locus_wire::Entry;
    load_design_construction_operand_groups => "design_construction_operand_groups" => DesignConstructionOperandGroup;
    load_design_face_operands => "design_face_operands" => DesignFaceOperand;
    load_design_body_recipe_operands => "design_body_recipe_operands" => DesignBodyRecipeOperand;
    load_design_face_source_groups => "design_face_source_groups" => DesignFaceSourceGroup;
    load_design_entity_selection_operands => "design_entity_selection_operands" => DesignEntitySelectionOperand;
    load_design_profile_curve_selections => "design_profile_curve_selections" => crate::records::topology::entity_selection::DesignProfileCurveSelection;
    load_design_edge_identity_operands => "design_edge_identity_operands" => DesignEdgeIdentityOperand;
    load_design_edge_operands => "design_edge_operands" => DesignEdgeOperand;
    load_design_edge_treatment_vertex_operands => "design_edge_treatment_vertex_operands" => DesignEdgeTreatmentVertexOperand;
    load_design_fillet_radius_groups => "design_fillet_radius_groups" => DesignFilletRadiusGroup;
    load_design_surface_trim_operations => "design_surface_trim_operations" => DesignSurfaceTrimOperation;
    load_design_placement_constructions => "design_placement_constructions" => DesignPlacementConstruction;
    load_design_sketch_placements => "design_sketch_placements" => DesignSketchPlacement;
    load_sketch_curve_identities => "sketch_curve_identities" => SketchCurveIdentity;
    load_sketch_points => "sketch_points" => SketchPoint;
    load_sketch_texts => "sketch_texts" => SketchText;
    load_sketch_surfaces => "sketch_surfaces" => SketchSurface;
    load_sketch_relations => "sketch_relations" => SketchRelation;
    load_sketch_derivations => "sketch_derivations" => SketchDerivation;
    load_design_parameter_companions => "design_parameter_companions" => DesignParameterCompanion;
    load_design_dimension_locus_groups => "design_dimension_locus_groups" => DesignDimensionLocusGroup;
    load_design_dimension_recipe_records => "design_dimension_recipe_records" => DesignDimensionRecipeRecord;
    load_design_sheet_metal_settings => "design_sheet_metal_settings" => crate::records::sheet_metal_settings::DesignSheetMetalSettings;
    load_design_body_bindings => "design_body_bindings" => DesignBodyBinding;
    load_design_joint_motions => "design_joint_motions" => crate::records::feature::joint_motion::DesignJointMotion;
    load_design_canvas_images => "design_canvas_images" => DesignCanvasImage;
    load_design_decal_images => "design_decal_images" => DesignDecalImage;
    load_design_mesh_features => "design_mesh_features" => DesignMeshFeature;
    load_design_inline_meshes => "design_inline_meshes" => DesignInlineMesh;
    load_design_component_occurrences => "design_component_occurrences" => DesignComponentOccurrence;
    load_design_component_naming_spaces => "design_component_naming_spaces" => DesignComponentNamingSpace;
    load_design_configurations => "design_configurations" => DesignConfiguration;
    load_xref_references => "xref_references" => XrefReference;
    load_xref_designs => "xref_designs" => XrefDesign;
    load_body_visibilities => "body_visibilities" => BodyVisibility;
    load_cam_setups => "cam_setups" => ManufacturingSetup;
    load_cam_operations => "cam_operations" => ManufacturingOperation;
    load_cam_tools => "cam_tools" => ManufacturingTool;
    load_display_poses => "display_poses" => crate::records::scene::DisplayPose;
}

arena_iters! {
    iter_component_occurrences => "design_component_occurrences" => DesignComponentOccurrence;
    iter_xref_references => "xref_references" => XrefReference;
    iter_xref_designs => "xref_designs" => XrefDesign;
    iter_parameter_scopes => "design_parameter_scopes" => DesignParameterScope;
    iter_parameters => "design_parameters" => DesignParameter;
    iter_design_types => "design_types" => SegmentType;
    iter_component_naming_spaces => "design_component_naming_spaces" => DesignComponentNamingSpace;
}

cadmpeg_core::named_optional_field!(
    deserialize_scope_row_label,
    crate::records::identity::Located<String>,
    "label"
);

/// Minimal projection of a `design_parameter_scopes` row used by external-derive joins.
#[derive(Deserialize)]
pub(crate) struct ScopeRow {
    pub(crate) id: String,
    pub(crate) record_index: u64,
    #[serde(default)]
    pub(crate) kind: String,
    /// The custom label that the scope tail stores.
    #[serde(default, deserialize_with = "deserialize_scope_row_label")]
    pub(crate) label: Option<crate::records::identity::Located<String>>,
}

pub(crate) fn load_scope_rows(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<ScopeRow>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as_for_decode(ctx, "design_parameter_scopes")
}

fn reload_arena_for_validate<T: serde::de::DeserializeOwned>(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    name: &str,
    fragment: bool,
) -> Result<Vec<T>, cadmpeg_core::CodecError> {
    if !fragment {
        return namespace
            .arena_as_for_decode(decode, name)
            .map_err(Into::into);
    }
    let mut records = Vec::new();
    for record in namespace.arena_iter_as_for_decode(decode, name) {
        match record {
            Ok(record) => records.push(record),
            Err(error) => {
                let error = cadmpeg_core::CodecError::from(error);
                if matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
            }
        }
    }
    Ok(records)
}

pub(crate) fn load_face_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignFaceOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_face_operands", fragment)
}

pub(crate) fn load_edge_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignEdgeOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_edge_operands", fragment)
}

pub(crate) fn load_edge_treatment_vertex_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignEdgeTreatmentVertexOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(
        decode,
        namespace,
        "design_edge_treatment_vertex_operands",
        fragment,
    )
}

pub(crate) fn load_edge_identity_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignEdgeIdentityOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_edge_identity_operands", fragment)
}

pub(crate) fn load_body_recipe_operands_for_validate(
    decode: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::NativeNamespace,
    fragment: bool,
) -> Result<Vec<DesignBodyRecipeOperand>, cadmpeg_core::CodecError> {
    reload_arena_for_validate(decode, namespace, "design_body_recipe_operands", fragment)
}

#[cfg(test)]
pub(crate) fn load_body_visibilities_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<BodyVisibility>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("body_visibilities")
}

#[cfg(test)]
pub(crate) fn load_configurations_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<DesignConfiguration>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("design_configurations")
}

#[cfg(test)]
pub(crate) fn load_xref_references_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<XrefReference>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("xref_references")
}

#[cfg(test)]
pub(crate) fn load_component_occurrences_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<DesignComponentOccurrence>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("design_component_occurrences")
}

#[cfg(test)]
pub(crate) fn load_cam_tool_documents_raw(
    namespace: &cadmpeg_ir::NativeNamespace,
) -> Result<Vec<crate::records::cam::CamToolDocument>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as("cam_tool_documents")
}

#[cfg(test)]
pub(crate) fn arena_json_values(
    namespace: &cadmpeg_ir::NativeNamespace,
    name: &str,
) -> Result<Vec<serde_json::Value>, cadmpeg_ir::NativeConvertError> {
    namespace.arena_as(name)
}

#[cfg(test)]
pub(crate) fn native_to_json_value(
    native: &F3dNative,
) -> Result<serde_json::Value, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_value(native)
}

#[cfg(test)]
pub(crate) fn native_from_json_value(
    value: serde_json::Value,
) -> Result<F3dNative, serde_json::Error> {
    cadmpeg_core::serde_erase::json::from_value(value)
}

#[cfg(test)]
pub(crate) fn native_to_json_string(native: &F3dNative) -> Result<String, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_string(native)
}

#[cfg(test)]
pub(crate) fn native_from_json_str(json: &str) -> Result<F3dNative, serde_json::Error> {
    serde_json::from_str(json)
}

#[cfg(test)]
pub(crate) fn parameter_scopes_to_json_value(
    scopes: &[DesignParameterScope],
) -> Result<serde_json::Value, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_value(scopes)
}

#[cfg(test)]
pub(crate) fn parameter_scope_to_json_value(
    scope: &DesignParameterScope,
) -> Result<serde_json::Value, serde_json::Error> {
    cadmpeg_core::serde_erase::json::to_value(scope)
}

#[cfg(test)]
pub(crate) fn parameter_scope_from_json_value(
    value: serde_json::Value,
) -> Result<DesignParameterScope, serde_json::Error> {
    cadmpeg_core::serde_erase::json::from_value(value)
}

#[cfg(test)]
pub(crate) fn set_parameter_scopes_arena(
    ctx: &DecodeContext<'_>,
    namespace: &mut cadmpeg_ir::NativeNamespace,
    scopes: &[DesignParameterScope],
) -> Result<(), cadmpeg_ir::NativeConvertError> {
    namespace.set_arena(ctx, "design_parameter_scopes", scopes)
}

#[cfg(test)]
pub(crate) fn f3d_family_names() -> Vec<&'static str> {
    F3D_FAMILIES.iter().map(|row| row.arena).collect()
}

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
