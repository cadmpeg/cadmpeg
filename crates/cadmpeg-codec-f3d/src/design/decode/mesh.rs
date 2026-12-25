// SPDX-License-Identifier: Apache-2.0
//! Join mesh-geometry containers to their bodies through the Design segment.
//!
//! A mesh body's geometry lives in a `.paramesh` container ([spec §1.1.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#112-mesh-geometry-containers)),
//! and a typed Design graph joins the container, mesh body, owning feature,
//! optional texture resources, and Scene state ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

mod frames;

use crate::bytes::lp_utf16_bounded;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;

use crate::bytes::{lp_ascii_strict, take_reference};
use crate::container::ContainerScan;
#[cfg(test)]
use crate::design::decode::meta::design_primary_frames;
use crate::design::decode::meta::{
    metadata_for_bulk_stream, scan_design_primary_frames, typed_primary_frames_from,
    DesignPrimaryFrame, TypedPrimaryFrame,
};
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::metastream::IndexedRecordOffsets;

use crate::layout::indexed_design_record_header as indexed_header;
use crate::layout::paramesh_body_wrapper as body_wrapper;
use crate::layout::paramesh_collection_owner_backlink_prefix as collection_owner;
use crate::layout::paramesh_collection_owner_v17 as collection_owner_v17;
use crate::layout::paramesh_collection_owner_v21 as collection_owner_v21;
use crate::layout::paramesh_compact_v6_body_prefix as compact_v6_body;
use crate::layout::paramesh_entry_name_prefix as entry_name_prefix;
use crate::layout::paramesh_feature_scope_base as feature_scope_base;
use crate::layout::paramesh_feature_scope_prefix as feature_scope;
use crate::layout::paramesh_flagged_feature_scope_prefix as flagged_scope;
use crate::layout::paramesh_flagged_mesh_body_join_prefix as flagged_body;
use crate::layout::paramesh_flagged_mesh_collection_prefix as flagged_collection;
use crate::layout::paramesh_guid_join_prefix as guid_join;
use crate::layout::paramesh_mesh_body_join_prefix as mesh_body;
use crate::layout::paramesh_mesh_collection_base_prefix as mesh_collection_base;
use crate::layout::paramesh_mesh_collection_prefix as mesh_collection;
use crate::layout::paramesh_operation_member_prefix as operation_member;
use crate::layout::paramesh_scene_node as scene_node;
use crate::layout::paramesh_scene_node_placed as placed_scene_node;
use crate::layout::paramesh_scene_state as scene_state;
use crate::layout::paramesh_texture_filename_prefix as texture_filename;
use crate::layout::paramesh_texture_table_prefix as texture_table;
use crate::paramesh::{decode_mesh_container, MeshAttribute, MeshAttributeDomain, MeshContainer};
use crate::records::mesh::{
    DesignGuidText, DesignMeshBody, DesignMeshBodyWords, DesignMeshCollection,
    DesignMeshCollectionOwner, DesignMeshEntryName, DesignMeshFeature, DesignMeshFixedRecord,
    DesignMeshFlaggedCollection, DesignMeshFlaggedEntry, DesignMeshGuid, DesignMeshOperationBody,
    DesignMeshOperationInput, DesignMeshPlacement, DesignMeshRecordIdentity, DesignMeshSceneBounds,
    DesignMeshSceneLink, DesignMeshSceneNode, DesignMeshSceneState, DesignMeshScope,
    DesignMeshSourceRecord, DesignMeshTextureResource, DesignMeshTextureTable,
    DesignMeshUnjoinedBody, MeshAffineTransform, MeshBodyLayout, VariableMeshBodyLayout,
    MESH_COLLECTION_ENTRY_NAME, MESH_GUID_BASE_TYPE_GUID, MESH_GUID_TYPE_GUID,
    MESH_GUID_TYPE_VERSION,
};
use cadmpeg_core::decode::{bounded_len, u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::tessellation::{
    ChannelAddressing, Tessellation, TessellationChannel, TessellationId, TessellationMesh,
    TessellationTriangleGroup,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector3;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(super) const PARAMESH_MODULE: &str = "ParaMesh";
const COMMON_DATA_MODULE: &str = "CommonData";
const DATA_MODEL_MODULE: &str = "DataModel";
pub(super) const FUSION_MODULE: &str = "Fusion";
const SCENE_MODULE: &str = "Scene";
const MESH_ENTRY_NAME_TYPE_GUID: &str = "A1BAA3F6-4B67-4A0D-BACC-75F38A2230F3";
const MESH_ENTRY_NAME_BASE_TYPE_GUID: &str = "130A0711-4E92-4FCD-AADE-B9C82238BB27";
const MESH_ENTRY_NAME_TYPE_VERSION: u32 = 0;
pub(super) const MESH_BODY_TYPE_GUID: &str = "EA90DA22-556C-4C61-89BB-20C2681B7A9D";
pub(super) const MESH_BODY_BASE_TYPE_GUID: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";
const MESH_BODY_TYPE_VERSION: u32 = 7;
const MESH_BODY_PRESENTATION_PREFIX_BYTES: usize = 15;
const MESH_COLLECTION_TYPE_GUID: &str = "443807AD-8025-41A3-8A50-5157579C3D78";
const MESH_COLLECTION_BASE_TYPE_GUID: &str = "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081";
const MESH_COLLECTION_TYPE_VERSION: u32 = 0;
const MESH_COLLECTION_BASE_BASE_TYPE_GUID: &str = "834C9DEF-4C39-4587-A08D-A5BD1267B7B4";
const MESH_COLLECTION_BASE_TYPE_VERSION: u32 = 0;
const MESH_TEXTURE_TABLE_TYPE_GUID: &str = "6FC173DC-C7E3-402C-A8C0-891A26DADF8D";
const MESH_TEXTURE_TABLE_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
const MESH_TEXTURE_TABLE_TYPE_VERSION: u32 = 0;
const MESH_WRAPPER_TYPE_GUID: &str = "E5B3F49A-D8D0-4EEF-BC2B-FCDDAEF9745E";
const MESH_WRAPPER_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
const MESH_WRAPPER_TYPE_VERSION: u32 = 0;
const MESH_FEATURE_SCOPE_TYPE_GUID: &str = "99F6967E-ED35-4222-B906-5CCF0AC70B53";
const MESH_FEATURE_SCOPE_BASE_TYPE_GUID: &str = "2FCB0587-233E-449B-9724-9AAE5AA23647";
const MESH_FEATURE_SCOPE_TYPE_VERSION: u32 = 0;
const MESH_SCOPE_BASE_RECORD_TYPE_GUID: &str = "CB844AB6-240D-4FC9-9C9F-3679DC896D6F";
const MESH_SCOPE_BASE_RECORD_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
const MESH_SCOPE_BASE_RECORD_TYPE_VERSION: u32 = 1;
const MESH_SCENE_STATE_TYPE_GUID: &str = "F85F2E62-7627-4922-A16D-53E1275D2AAC";
const MESH_SCENE_STATE_BASE_TYPE_GUID: &str = "D0EDEF7C-5879-45A4-9651-900659CC4FDD";
const MESH_SCENE_STATE_TYPE_VERSION: u32 = 0;
/// The Scene state that a mesh body names without a Scene node.
const MESH_BODY_SCENE_STATE_TYPE_GUID: &str = "4912A0EC-8A3D-4FE2-9F0F-A5C2CB493A07";
const MESH_BODY_SCENE_STATE_BASE_TYPE_GUID: &str = "804A1AC8-DCA8-4204-AED5-1E64BE8B7CAB";
const SCENE_NODE_TYPE_GUID: &str = "702B9CD2-537C-429E-8CC4-22BEEEB98C37";
const SCENE_NODE_BASE_TYPE_GUID: &str = "EB7847AF-E60D-4AB0-A736-4AC00C1F1D21";
const SCENE_NODE_TYPE_VERSION: u32 = 1;
const SCENE_AUXILIARY_TYPE_GUID: &str = "2343B7AB-A2E0-4C66-8B74-99A05E4C670B";
const SCENE_AUXILIARY_BASE_TYPE_GUID: &str = "74D7FEF9-44E9-494D-A25D-81EC33D2841E";
const SCENE_AUXILIARY_TYPE_VERSION: u32 = 1;
const MESH_TEXTURE_FILENAME_TYPE_GUID: &str = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573";
const MESH_TEXTURE_FILENAME_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
const MESH_TEXTURE_FILENAME_TYPE_VERSION: u32 = 0;
const MESH_COLLECTION_OWNER_TYPE_GUID: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const MESH_COLLECTION_OWNER_BASE_TYPE_GUID: &str = "42054630-20A0-40E1-B969-CFE9E742F5C9";
const MESH_COLLECTION_OWNER_TYPE_VERSIONS: [u32; 8] = [15, 17, 23, 21, 22, 19, 20, 16];
const MESH_BODY_OWNER_TYPE_GUID: &str = "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA";
const MESH_BODY_OWNER_BASE_TYPE_GUID: &str = "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081";
const MESH_BODY_OWNER_TYPE_VERSION: u32 = 4;
const MESH_CUT_SCOPE_TYPE_GUID: &str = "E3EB3760-4362-48D6-ABF3-698B0C12C5A9";
const MESH_CUT_SCOPE_BASE_TYPE_GUID: &str = "90B8D2C6-05BB-4D0F-89EF-83AAC46CA1FF";
/// The scope types and type versions of the mesh operations that store the GUID
/// record of the geometry state that they make before that of the state that
/// they take.
const MESH_STATE_SCOPE_TYPES: [(&str, &[u32]); 8] = [
    // MeshPlaneCut
    (MESH_CUT_SCOPE_TYPE_GUID, &[1]),
    // MeshCombine
    ("EE0E56E8-5894-4D65-BAF4-9DAAF811307F", &[1, 2]),
    // MeshReduce
    ("BE693D4C-741E-4794-A93E-5BFED71E9E13", &[2]),
    // MeshRepair
    ("68691143-5EE3-428E-9CD3-F728E4718559", &[4]),
    // MeshRemesh
    ("828DDA62-2750-447D-8728-06C9B7C2B117", &[2]),
    // MeshSmooth
    ("F84CD988-9696-458D-8AF3-795D12E6B9EF", &[2]),
    // MeshShell
    ("1514CDB8-BB81-4895-A953-7B12F4504F99", &[2]),
    // MeshReverseNormals
    ("4AB7A6BD-C40C-4C44-B7CA-0D415B6E4412", &[0]),
];
pub(super) const MESH_OPERATION_GROUP_TYPE_GUID: &str = "22975A91-16AD-4CC9-A5E4-B4F8B4C27881";
pub(super) const MESH_OPERATION_GROUP_BASE_TYPE_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
pub(super) const MESH_OPERATION_MEMBER_TYPE_GUID: &str = "1AA9CC7B-5C34-45DA-AE14-0444E7F966F2";
pub(super) const MESH_OPERATION_MEMBER_BASE_TYPE_GUID: &str =
    "6144EA59-3ACA-4172-9F14-A6531E94D69B";
const MESH_BODY_OWNER_ALTERNATE_TYPE_GUID: &str = "3A8E00DC-E342-4C03-8521-846BD9F7513E";
const MESH_BODY_OWNER_ALTERNATE_BASE_TYPE_GUID: &str = "A193F53F-86D7-4F45-A01C-51F5ECEEFC0E";
const MESH_BODY_OWNER_ALTERNATE_TYPE_VERSION: u32 = 3;

/// Row-major 4x4 f64 matrix byte length.
#[cfg(test)]
const MATRIX_BYTES: usize = 128;
const SAME_SEGMENT_REFERENCE_BYTES: usize = indexed_header::LEN;
const SCENE_FOOTER_BYTES: usize = scene_state::LEN - scene_state::FOOTER_MARKER;

/// One mesh body's geometry, in model millimetres.
pub(crate) struct MeshBody {
    /// The placed mesh, with an identifier keyed by the mesh-body record.
    pub(crate) tessellation: Tessellation,
    /// One texture-table selector per triangle, when authored.
    pub(crate) texture_ids: Option<Vec<u32>>,
    /// The number of attributes in each domain that give no channel.
    pub(crate) unresolved_attributes: BTreeMap<MeshAttributeDomain, usize>,
}

impl MeshAffineTransform {
    fn parse(bytes: &[u8], at: usize) -> Option<Self> {
        Self::new(View::f64s_le_at(bytes, at)?).ok()
    }

    /// The map from container coordinates to model millimetres.
    fn placement(self) -> Option<Transform> {
        Transform::affine(
            self.transform().affine_rows().map(|row| {
                row.map(|centimetres| centimetres * cadmpeg_asm::nurbs::reader::LEN_TO_MM)
            }),
        )
    }
}

/// The two equal affine maps stored by a mesh-body class record.
fn mesh_body_transform(payload: &[u8], layout: MeshBodyLayout) -> Option<MeshAffineTransform> {
    let first = MeshAffineTransform::parse(payload, layout.first_transform)?;
    let second = MeshAffineTransform::parse(payload, layout.second_transform)?;
    (first == second).then_some(first)
}

/// Result of decoding and joining one `.paramesh` entry.
pub(crate) enum MeshContainerOutcome {
    /// Geometry and its Design body record were decoded and joined.
    Joined(Box<MeshBody>),
    /// The container decoded, but no complete Design join named it.
    Unjoined {
        /// Native archive entry name.
        entry_name: String,
    },
    /// Reading or parsing the container failed independently of other entries.
    Failed {
        /// Native archive entry name.
        entry_name: String,
        /// Exact read or parse failure.
        error: CodecError,
    },
    /// The container decoded, but placing it through one joined Design body
    /// record failed, so that mesh body is dropped.
    Unplaced {
        /// Native archive entry name.
        entry_name: String,
        /// Id of the dropped mesh body.
        body_id: String,
        /// Exact placement failure.
        error: CodecError,
    },
    /// A complete Design mesh body names no archive entry.
    Missing {
        /// Entry basename stored by the Design record.
        entry_name: String,
    },
}

/// The mesh graph of one Design stream.
struct MeshGraph {
    features: Vec<DesignMeshFeature>,
    /// Container entry names of the GUID records that no current body names.
    unnamed_entries: Vec<String>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Whether every mesh collection of the stream forms a feature.
    collections_joined: bool,
}

/// Complete mesh decode: per-container outcomes plus typed Design features.
pub(crate) struct MeshDecode {
    pub(crate) body_count: Option<usize>,
    /// Whether each body that a mesh collection lists joined its records.
    pub(crate) joined: bool,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) outcomes: Vec<MeshContainerOutcome>,
    pub(crate) features: Vec<DesignMeshFeature>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshEntryNameRecord {
    entry: DesignMeshEntryName,
    guid_record_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshGuidRecord {
    guid: DesignMeshGuid,
    entry_name_record_index: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct MeshBodyRecord {
    placement: DesignMeshPlacement,
    words: DesignMeshBodyWords,
    /// The place in its collection that a completely read frame states.
    received: Option<frames::ReceivedBody>,
    guid_record_index: u32,
    scope_record_index: Option<u32>,
    wrapper_record_index: u32,
    owner_record_index: u32,
    scene_node_record_index: u32,
    collection_record_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshCollectionRecord {
    collection: DesignMeshCollection,
    texture_table_record_index: u32,
    body_records: Vec<u32>,
    owner_record_index: u32,
}

/// A mesh collection that lists bodies, or an empty `ParaMesh` registry.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MeshCollectionForm {
    Listed(MeshCollectionRecord),
    Empty { texture_table_record_index: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshTextureMapEntry {
    ordinal: u32,
    resource_guid: DesignGuidText,
    value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshTextureFilenameEntry {
    ordinal: u32,
    resource_guid: DesignGuidText,
    filename_record_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshTextureTableRecord {
    identity: DesignMeshRecordIdentity,
    flags: Vec<MeshTextureMapEntry>,
    filenames: Vec<MeshTextureFilenameEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshWrapperRecord {
    identity: DesignMeshRecordIdentity,
    opaque_tail: Option<cadmpeg_ir::native::bytes::NativeBytes>,
    body_record_index: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct MeshSceneNodeRecord {
    node: DesignMeshSceneNode,
    state_record_index: u32,
    auxiliary_record_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshScopeRecord {
    scope: DesignMeshScope,
    body_records: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MeshCollectionOwnerRecord {
    owner: DesignMeshCollectionOwner,
    collection_record_index: u32,
}

fn mesh_body_id(entry_name: &str, body_byte_offset: u64) -> String {
    format!(
        "{}:mesh-body#{body_byte_offset}",
        crate::ids::native_scope(entry_name)
    )
}

impl MeshBody {
    /// Project one decoded container through its joined Design body record.
    fn from_container(
        entry_name: &str,
        body_byte_offset: u64,
        transform: MeshAffineTransform,
        container: MeshContainer,
    ) -> Result<Self, CodecError> {
        let MeshContainer {
            fusion_uuid: _,
            mesh_uuid: _,
            split_streams: _,
            face_group_metadata: _,
            vertices,
            triangles,
            feature_edges,
            corner_normals,
            triangle_groups,
            texture_ids,
            attributes,
        } = container;
        let placement = transform
            .placement()
            .ok_or_else(|| CodecError::malformed("the placement in millimetres is not finite"))?;
        let mut unresolved_attributes = BTreeMap::new();
        let channels = mesh_attribute_channels(
            &attributes,
            vertices.len(),
            &triangles,
            &mut unresolved_attributes,
        )?;
        let corner_normals =
            corner_normals.map(|normals| normals.into_iter().map(FiniteVector3::from).collect());
        let mesh = TessellationMesh::from_corner_lanes(vertices, triangles, corner_normals)
            .map_err(CodecError::malformed)?;
        let triangle_groups = triangle_groups
            .into_iter()
            .map(|group| TessellationTriangleGroup::new(Some(group.source_id), group.triangles))
            .collect();
        let tessellation = Tessellation::from_parts(
            TessellationId::mint(mesh_body_id(entry_name, body_byte_offset))
                .map_err(CodecError::malformed)?,
            mesh,
            channels,
        )
        .and_then(|mesh| mesh.with_feature_edges(feature_edges))
        .and_then(|mesh| mesh.with_triangle_groups(triangle_groups))
        .map_err(CodecError::malformed)?
        .placed(placement)
        .map_err(CodecError::malformed)?;
        Ok(Self {
            tessellation,
            texture_ids,
            unresolved_attributes,
        })
    }
}

/// The channel's codec-qualified kind: the registry role and element code.
///
/// The element code is the layout of the bytes, not a flag word, so it is
/// part of the kind.
fn mesh_attribute_kind(attribute: &MeshAttribute) -> Option<cadmpeg_ir::design::names::CodecName> {
    cadmpeg_ir::design::names::CodecName::new(
        &cadmpeg_ir::codec_id!("f3d"),
        &format!(
            "role-{}-element-{}",
            attribute.role,
            attribute.element_code()
        ),
    )
}

/// Project channels with a settled element layout and count unresolved channels
/// by domain.
///
/// An indexed channel stores one default value per vertex followed by values
/// selected at the explicit corner positions in its index stream. The IR keeps
/// the value table and expands those selections into one selector per triangle
/// corner.
fn mesh_attribute_channels(
    attributes: &[MeshAttribute],
    vertices: usize,
    triangles: &[[u32; 3]],
    unresolved: &mut BTreeMap<MeshAttributeDomain, usize>,
) -> Result<Vec<TessellationChannel>, CodecError> {
    let mut channels = Vec::new();
    for attribute in attributes {
        let Some(kind) = mesh_attribute_kind(attribute) else {
            *unresolved.entry(attribute.addressing.domain()).or_default() += 1;
            continue;
        };
        match (
            attribute.addressing.domain(),
            attribute.item_size(),
            attribute.count(),
        ) {
            (MeshAttributeDomain::Vertex, Some(item_size), Some(_)) => {
                match TessellationChannel::new(
                    ChannelAddressing::Vertex {},
                    item_size,
                    kind.clone(),
                    None,
                    attribute.values().to_vec(),
                ) {
                    Ok(channel) => {
                        channels.push(channel);
                    }
                    Err(_) => *unresolved.entry(MeshAttributeDomain::Vertex).or_default() += 1,
                }
            }
            (MeshAttributeDomain::Corner, Some(item_size), Some(_)) => {
                let Some(selectors) = attribute.corner_selectors(vertices, triangles) else {
                    *unresolved.entry(MeshAttributeDomain::Corner).or_default() += 1;
                    continue;
                };
                match TessellationChannel::new(
                    ChannelAddressing::Corner { indices: selectors },
                    item_size,
                    kind.clone(),
                    None,
                    attribute.values().to_vec(),
                ) {
                    Ok(channel) => {
                        channels.push(channel);
                    }
                    Err(_) => *unresolved.entry(MeshAttributeDomain::Corner).or_default() += 1,
                }
            }
            (MeshAttributeDomain::Triangle, Some(item_size), Some(count))
                if usize::try_from(count) == Ok(triangles.len()) && item_size == 4 =>
            {
                if u32::try_from(triangles.len()).is_err() {
                    *unresolved.entry(MeshAttributeDomain::Triangle).or_default() += 1;
                    continue;
                }

                let mut indices = Vec::new();

                for index in 0..triangles.len() {
                    indices.push(u32::try_from(index).map_err(|_| {
                        CodecError::Malformed("F3D mesh triangle selector exceeds u32".into())
                    })?);
                }
                match TessellationChannel::new(
                    ChannelAddressing::Triangle { indices },
                    item_size,
                    kind.clone(),
                    None,
                    attribute.values().to_vec(),
                ) {
                    Ok(channel) => {
                        channels.push(channel);
                    }
                    Err(_) => *unresolved.entry(MeshAttributeDomain::Triangle).or_default() += 1,
                }
            }
            (domain, _, _) => *unresolved.entry(domain).or_default() += 1,
        }
    }
    Ok(channels)
}

fn validate_mesh_registration(
    frame: TypedPrimaryFrame<'_>,
    expected_version: u32,
    expected_base_type_guid: &str,
    expected_module: &str,
    record_kind: &str,
) -> Result<(), CodecError> {
    if frame.design_type.version != expected_version {
        return Err(CodecError::NotImplemented(format!(
            "F3D Design {record_kind} record version {} is unsupported",
            frame.design_type.version
        )));
    }
    if frame.design_type.module != expected_module
        || !frame
            .design_type
            .base_type_guid
            .value()
            .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
            .is_some_and(|base| base.eq_ignore_ascii_case(expected_base_type_guid))
    {
        return Err(crate::design::text::malformed_design(format_args!(
            "F3D Design {record_kind} entity {} has incompatible registration metadata",
            frame.entity_id
        )));
    }
    Ok(())
}

fn exact_record_index(
    record: &[u8],
    frame: TypedPrimaryFrame<'_>,
    record_kind: &str,
) -> Result<u32, CodecError> {
    View::u32_le_at(record, 7)
        .filter(|record_index| u64::from(*record_index) == frame.entity_id)
        .ok_or_else(|| {
            crate::design::text::malformed_design(format_args!(
                "F3D Design {record_kind} entity {} has an invalid record index",
                frame.entity_id
            ))
        })
}

fn malformed_frame(record_kind: &str, entity_id: u64) -> CodecError {
    crate::design::text::malformed_design(format_args!(
        "F3D Design {record_kind} entity {entity_id} has an invalid primary frame"
    ))
}

fn source_offset(frame_start: usize, relative: usize) -> Option<u64> {
    u64::try_from(frame_start.checked_add(relative)?).ok()
}

fn indexed_class_tag(
    record: &[u8],
    at: usize,
) -> Option<crate::records::references::DesignClassTag> {
    (View::u32_le_at(record, at) == Some(3)).then_some(())?;
    let tag = std::str::from_utf8(record.get(at.checked_add(4)?..at.checked_add(7)?)?).ok()?;
    crate::records::references::DesignClassTag::try_from(tag.to_owned()).ok()
}

fn record_identity(
    record: &[u8],
    frame: TypedPrimaryFrame<'_>,
    record_kind: &str,
) -> Result<DesignMeshRecordIdentity, CodecError> {
    let record_index = exact_record_index(record, frame, record_kind)?;
    let class_tag = indexed_class_tag(record, 0)
        .ok_or_else(|| malformed_frame(record_kind, frame.entity_id))?;
    DesignMeshRecordIdentity::new(
        class_tag,
        record_index,
        u64::try_from(frame.start).map_err(|_| malformed_frame(record_kind, frame.entity_id))?,
        u64::try_from(
            frame
                .end
                .checked_sub(frame.start)
                .ok_or_else(|| malformed_frame(record_kind, frame.entity_id))?,
        )
        .map_err(|_| malformed_frame(record_kind, frame.entity_id))?,
    )
    .map_err(|_| malformed_frame(record_kind, frame.entity_id))
}

fn validate_design_type(
    design_type: &crate::records::entity_header::SegmentTypeData,
    expected_type_guid: &str,
    expected_base_type_guid: &str,
    expected_version: u32,
    expected_modules: &[&str],
) -> bool {
    design_type
        .type_guid
        .as_str()
        .eq_ignore_ascii_case(expected_type_guid)
        && design_type.version == expected_version
        && expected_modules.contains(&design_type.module.as_str())
        && design_type
            .base_type_guid
            .value()
            .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
            .is_some_and(|base| base.eq_ignore_ascii_case(expected_base_type_guid))
}

#[derive(Clone, Copy)]
struct MeshRecordType<'a> {
    type_guid: &'a str,
    base_type_guid: &'a str,
    version: u32,
    modules: &'a [&'a str],
}

#[derive(Clone, Copy)]
struct NestedMeshRecordFrame {
    frame_start: usize,
    at: usize,
    end: usize,
    record_index: u32,
}

fn nested_record_identity(
    record: &[u8],
    frame: NestedMeshRecordFrame,
    meta: &crate::metastream::MetaStream,
    input: MeshRecordType<'_>,
) -> Option<DesignMeshRecordIdentity> {
    let NestedMeshRecordFrame {
        frame_start,
        at,
        end,
        record_index,
    } = frame;
    let MeshRecordType {
        type_guid: expected_type_guid,
        base_type_guid: expected_base_type_guid,
        version: expected_version,
        modules: expected_modules,
    } = input;
    let class_tag = indexed_class_tag(record, at)?;
    (View::u32_le_at(record, at.checked_add(indexed_header::RECORD_INDEX)?) == Some(record_index))
        .then_some(())?;
    let (_, design_type) = meta.tagged_type(class_tag.as_str())?;
    validate_design_type(
        design_type,
        expected_type_guid,
        expected_base_type_guid,
        expected_version,
        expected_modules,
    )
    .then_some(())?;
    DesignMeshRecordIdentity::new(
        class_tag,
        record_index,
        source_offset(frame_start, at)?,
        u64::try_from(end.checked_sub(at)?).ok()?,
    )
    .ok()
}

fn exact_local_record_index(record: &[u8], at: usize) -> Option<u32> {
    let mut cursor = at;
    let reference = take_reference(record, &mut cursor)?;
    if cursor != at.checked_add(SAME_SEGMENT_REFERENCE_BYTES)? {
        return None;
    }
    u32::try_from(reference.local()?.0)
        .ok()
        .filter(|target| *target != 0)
}

fn counted_local_record_indices(record: &[u8], count_at: usize) -> Option<(Vec<u32>, usize)> {
    let raw_count = View::u32_le_at(record, count_at)?;
    let mut at = count_at.checked_add(4)?;
    let count = record.len().checked_sub(at).and_then(|remaining| {
        bounded_len(
            u64::from(raw_count),
            SAME_SEGMENT_REFERENCE_BYTES,
            remaining,
        )
    })?;

    let mut references = Vec::new();
    for _ in 0..count {
        let index = exact_local_record_index(record, at)?;
        references.push(index);
        let next_at = at.checked_add(SAME_SEGMENT_REFERENCE_BYTES)?;
        at = next_at;
    }
    Some((references, at))
}

fn parse_mesh_entry_name_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshEntryNameRecord, CodecError> {
    validate_mesh_registration(
        frame,
        MESH_ENTRY_NAME_TYPE_VERSION,
        MESH_ENTRY_NAME_BASE_TYPE_GUID,
        PARAMESH_MODULE,
        "mesh-entry-name",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-entry-name")?;
    if record.get(entry_name_prefix::ZERO_RUN_10..entry_name_prefix::GUID_RECORD_REFERENCE)
        != Some(&[0; 10])
    {
        return Err(malformed_frame("mesh-entry-name", frame.entity_id));
    }
    let guid_record_index =
        exact_local_record_index(record, entry_name_prefix::GUID_RECORD_REFERENCE)
            .ok_or_else(|| malformed_frame("mesh-entry-name", frame.entity_id))?;
    let (entry_name, _) = lp_utf16_bounded(record, entry_name_prefix::LEN, 1..=1024)
        .ok_or_else(|| malformed_frame("mesh-entry-name", frame.entity_id))?;
    Ok(MeshEntryNameRecord {
        entry: DesignMeshEntryName::new(identity, entry_name)
            .map_err(|_| malformed_frame("mesh-entry-name", frame.entity_id))?,
        guid_record_index,
    })
}

fn parse_mesh_guid_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshGuidRecord, CodecError> {
    validate_mesh_registration(
        frame,
        MESH_GUID_TYPE_VERSION,
        MESH_GUID_BASE_TYPE_GUID,
        PARAMESH_MODULE,
        "mesh-GUID",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-GUID")?;
    let parsed = (|| {
        (record.get(guid_join::ZERO_RUN_10..guid_join::OPAQUE_RUN_11) == Some(&[0; 10]))
            .then_some(())?;
        let opaque_run: [u8; 11] = record
            .get(guid_join::OPAQUE_RUN_11..guid_join::FUSION_UUID)?
            .try_into()
            .ok()?;
        let opaque_run = (opaque_run != [0; 11]).then_some(opaque_run);
        let (fusion_uuid, end) = lp_ascii_strict(record, guid_join::FUSION_UUID, 36..=36)?;
        (end == guid_join::ENTRY_NAME_BACKLINK).then_some(())?;
        cadmpeg_core::text::is_guid_hyphenated(fusion_uuid).then_some(())?;
        let entry_name_record_index =
            exact_local_record_index(record, guid_join::ENTRY_NAME_BACKLINK)?;
        Some((fusion_uuid, opaque_run, entry_name_record_index))
    })();
    let (guid, opaque_run, entry_name_record_index) =
        parsed.ok_or_else(|| malformed_frame("mesh-GUID", frame.entity_id))?;
    let guid = DesignGuidText::try_from(guid.to_owned())
        .map_err(|_| malformed_frame("mesh-GUID", frame.entity_id))?;
    Ok(MeshGuidRecord {
        guid: DesignMeshGuid::new(identity, guid, opaque_run)
            .map_err(|_| malformed_frame("mesh-GUID", frame.entity_id))?,
        entry_name_record_index,
    })
}

fn parse_mesh_body_record(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshBodyRecord, CodecError> {
    validate_mesh_registration(
        frame,
        if frame.design_type.version == 6 {
            6
        } else {
            MESH_BODY_TYPE_VERSION
        },
        MESH_BODY_BASE_TYPE_GUID,
        PARAMESH_MODULE,
        "mesh-body",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-body")?;
    let parsed = (|| {
        let version_six = frame.design_type.version == 6;
        let flagged = record.get(flagged_body::FLAG) == Some(&flagged_body::FLAG_VALUE);
        (record.get(flagged_body::FLAG).copied()? <= 1).then_some(())?;
        let zero_run = if flagged {
            flagged_body::ZERO_RUN_9..flagged_body::FLAG
        } else {
            mesh_body::ZERO_RUN_10..mesh_body::ZERO_RUN_10 + 10
        };
        record
            .get(zero_run)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())?;
        let layout = MeshBodyLayout::of(flagged && !version_six);
        let transform = mesh_body_transform(record, layout)?;
        let words = mesh_body_words(record, flagged)?;
        let placement =
            DesignMeshPlacement::new(identity, transform, flagged && !version_six).ok()?;
        let placement = if version_six {
            let (name, end) = lp_utf16_bounded(record, layout.len, 0..=record.len())?;
            (end <= record.len().checked_sub(SAME_SEGMENT_REFERENCE_BYTES)?).then_some(())?;
            let mut storage = match ctx.alloc_filled(record.len(), 0u8, "F3D mesh body frame") {
                Ok(storage) => storage,
                Err(error) => return Some(Err(error)),
            };
            storage.copy_from_slice(record);
            placement
                .with_native_frame(name, cadmpeg_ir::native::bytes::NativeBytes::new(storage))
                .ok()?
        } else {
            placement
        };
        let scope_record_index = exact_local_record_index(record, layout.feature_scope_reference)?;
        let wrapper_record_index = exact_local_record_index(record, layout.wrapper_reference)?;
        let owner_record_index = exact_local_record_index(record, layout.body_owner_reference)?;
        let guid_record_index = exact_local_record_index(record, layout.container_guid_reference)?;
        let scene_node_record_index =
            exact_local_record_index(record, layout.scene_node_reference)?;
        let collection_reference_at = record.len().checked_sub(SAME_SEGMENT_REFERENCE_BYTES)?;
        let collection_record_index = exact_local_record_index(record, collection_reference_at)?;
        Some(Ok(MeshBodyRecord {
            placement,
            words,
            received: received_body(record, frame),
            guid_record_index,
            scope_record_index: Some(scope_record_index),
            wrapper_record_index,
            owner_record_index,
            scene_node_record_index,
            collection_record_index,
        }))
    })();
    match parsed {
        Some(body) => body,
        None => parse_variable_mesh_body_record(ctx, bytes, frame),
    }
}

fn parse_mesh_body_owner(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<DesignMeshRecordIdentity, CodecError> {
    let (version, base) = if frame
        .design_type
        .type_guid
        .as_str()
        .eq_ignore_ascii_case(MESH_BODY_OWNER_ALTERNATE_TYPE_GUID)
    {
        (
            MESH_BODY_OWNER_ALTERNATE_TYPE_VERSION,
            MESH_BODY_OWNER_ALTERNATE_BASE_TYPE_GUID,
        )
    } else {
        (MESH_BODY_OWNER_TYPE_VERSION, MESH_BODY_OWNER_BASE_TYPE_GUID)
    };
    parse_typed_identity(bytes, frame, version, base, "Body", "mesh-body-owner")
}

fn received_body(record: &[u8], frame: TypedPrimaryFrame<'_>) -> Option<frames::ReceivedBody> {
    (frame.design_type.version == MESH_BODY_TYPE_VERSION)
        .then(|| frames::received_body(record))
        .flatten()
}

/// States the received ordinal of each of `bodies` whose frame agrees with
/// `collection`: the collection received at least that many bodies, no other
/// of its bodies has the ordinal, and it lists exactly the bodies that say so.
fn settle_received_bodies(
    collection: &MeshCollectionRecord,
    bodies: &mut HashMap<u32, MeshBodyRecord>,
) {
    if collection.collection.flagged_data.is_some() {
        return;
    }
    let listed_count = u32::try_from(collection.body_records.len()).ok();
    let Some(received) = collection.collection.received_count().or(listed_count) else {
        return;
    };
    let collection_index = collection.collection.record().record_index();
    let mut places = HashMap::<_, Vec<_>>::new();
    for (index, body) in &*bodies {
        if let Some(place) = body
            .received
            .filter(|_| body.collection_record_index == collection_index)
        {
            places
                .entry(place.ordinal)
                .or_default()
                .push((*index, place.listed));
        }
    }
    for (ordinal, places) in places {
        let [(index, listed)] = places.as_slice() else {
            continue;
        };
        if ordinal.get() <= received && *listed == collection.body_records.contains(index) {
            if let Some(body) = bodies.get_mut(index) {
                body.words = DesignMeshBodyWords::Received { ordinal };
            }
        }
    }
}

fn mesh_body_words(record: &[u8], flagged: bool) -> Option<DesignMeshBodyWords> {
    Some(if flagged {
        DesignMeshBodyWords::Flagged {
            flagged_word: View::u32_le_at(record, flagged_body::FLAGGED_WORD)?,
            body_word: View::u32_le_at(record, flagged_body::BODY_WORD)?,
        }
    } else {
        DesignMeshBodyWords::Plain {
            body_word: View::u32_le_at(record, mesh_body::BODY_WORD)?,
        }
    })
}

fn parse_variable_mesh_body_record(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshBodyRecord, CodecError> {
    let record = &bytes[frame.start..frame.end];
    let flagged = record.get(flagged_body::FLAG) == Some(&flagged_body::FLAG_VALUE);
    let first = if flagged && frame.design_type.version != 6 {
        flagged_body::FIRST_PRESENCE
    } else {
        mesh_body::FIRST_PRESENCE
    };
    let compact =
        (frame.design_type.version == 6 && !flagged).then_some(compact_v6_body::FIRST_PRESENCE);
    for first_presence in [Some(first), compact].into_iter().flatten() {
        if let Some(body) = parse_variable_mesh_body_at(ctx, bytes, frame, first_presence)? {
            return Ok(body);
        }
    }
    Err(malformed_frame("mesh-body", frame.entity_id))
}

fn parse_variable_mesh_body_at(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
    first_presence: usize,
) -> Result<Option<MeshBodyRecord>, CodecError> {
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-body")?;
    let parsed = (|| {
        let byte_at = |position| {
            let mut view = View::over_retained(record);
            view.seek(position)?;
            view.u8()
        };
        let flagged = byte_at(flagged_body::FLAG) == Some(flagged_body::FLAG_VALUE);
        let zero_run = if flagged {
            flagged_body::ZERO_RUN_9..flagged_body::FLAG
        } else {
            mesh_body::ZERO_RUN_10..mesh_body::ZERO_RUN_10 + 10
        };
        let mut view = View::over_retained(record);
        view.seek(zero_run.start)?;
        view.take(zero_run.len())?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())?;
        let shifted = flagged && frame.design_type.version != 6;
        let mut at = first_presence;
        let mut presence = [0_u64; 2];
        let mut transforms = [None; 2];
        for ordinal in 0..2 {
            presence[ordinal] = u64_from_index(at);
            let marker = byte_at(at)?;
            at = at.checked_add(1)?;
            transforms[ordinal] = Some(match marker {
                0 => {
                    let transform = MeshAffineTransform::parse(record, at)?;
                    at = at.checked_add(16 * 8)?;
                    transform
                }
                1 => MeshAffineTransform::identity(),
                _ => return None,
            });
        }
        let transform = transforms[0]?;
        (transforms[1]? == transform).then_some(())?;
        let guid_at = at.checked_add(MESH_BODY_PRESENTATION_PREFIX_BYTES)?;
        let (first_guid, after_first) = lp_utf16_bounded(record, guid_at, 36..=36)?;
        cadmpeg_core::text::is_guid_hyphenated(&first_guid).then_some(())?;
        let (library, after_library) = lp_utf16_bounded(record, after_first, 36..=36)?;
        (library.eq_ignore_ascii_case(crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID)
            && View::u32_le_at(record, after_library) == Some(0))
        .then_some(())?;
        let (_, after_preset) =
            lp_utf16_bounded(record, after_library.checked_add(4)?, 0..=record.len())?;
        let mut reference_at = after_preset;
        let mut offsets = [0_u64; 5];
        let mut ids = [None; 5];
        for ordinal in 0..5 {
            if ordinal == 4 {
                (byte_at(reference_at)? == 0).then_some(())?;
                reference_at = reference_at.checked_add(1)?;
            }
            offsets[ordinal] = u64_from_index(reference_at);
            if ordinal == 0 && byte_at(reference_at)? == 0 {
                reference_at = reference_at.checked_add(1)?;
                continue;
            }
            ids[ordinal] = Some(exact_local_record_index(record, reference_at)?);
            reference_at = reference_at.checked_add(SAME_SEGMENT_REFERENCE_BYTES)?;
        }
        let (name, end) = lp_utf16_bounded(record, reference_at, 0..=record.len())?;
        (end <= record.len().checked_sub(SAME_SEGMENT_REFERENCE_BYTES)?).then_some(())?;
        let collection_at = record.len().checked_sub(SAME_SEGMENT_REFERENCE_BYTES)?;
        let collection_record_index = exact_local_record_index(record, collection_at)?;
        let words = mesh_body_words(record, flagged)?;
        let mut storage = match ctx.alloc_filled(record.len(), 0u8, "F3D variable mesh body frame")
        {
            Ok(storage) => storage,
            Err(error) => return Some(Err(error)),
        };
        storage.copy_from_slice(record);
        let placement = DesignMeshPlacement::new_variable(
            identity,
            transform,
            shifted,
            name,
            cadmpeg_ir::native::bytes::NativeBytes::new(storage),
            VariableMeshBodyLayout {
                presence_offsets: presence,
                reference_offsets: offsets,
            },
        )
        .ok()?;
        Some(Ok(MeshBodyRecord {
            placement,
            words,
            received: received_body(record, frame),
            scope_record_index: ids[0],
            wrapper_record_index: ids[1]?,
            owner_record_index: ids[2]?,
            guid_record_index: ids[3]?,
            scene_node_record_index: ids[4]?,
            collection_record_index,
        }))
    })();
    parsed.transpose()
}

/// Parse one mesh-collection record. `None` for an empty collection, an empty
/// `ParaMesh` registry with no mesh graph.
fn parse_mesh_collection_record(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshCollectionForm, CodecError> {
    validate_mesh_registration(
        frame,
        MESH_COLLECTION_TYPE_VERSION,
        MESH_COLLECTION_BASE_TYPE_GUID,
        PARAMESH_MODULE,
        "mesh-collection",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-collection")?;
    let flagged = record.get(flagged_collection::FLAG) == Some(&flagged_collection::FLAG_VALUE);
    let (prefix_len, zero_run, constant_at, texture_at) = if flagged {
        (
            flagged_collection::LEN,
            flagged_collection::ZERO_RUN_9..flagged_collection::FLAG,
            flagged_collection::CONSTANT_01_01,
            flagged_collection::TEXTURE_TABLE_REFERENCE,
        )
    } else {
        (
            mesh_collection::LEN,
            mesh_collection::ZERO_RUN_10..mesh_collection::BODY_COUNT,
            mesh_collection::CONSTANT_01_01,
            mesh_collection::TEXTURE_TABLE_REFERENCE,
        )
    };
    let counted_bodies =
        counted_local_record_indices(record, prefix_len + mesh_collection_base::BODY_COUNT);
    let parsed = (|| {
        record
            .get(zero_run)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())?;
        (record.get(constant_at..texture_at) == Some(&[1, 1])).then_some(())?;
        let first_count =
            usize::try_from(View::u32_le_at(record, mesh_collection::BODY_COUNT)?).ok()?;
        let texture_table_record_index = exact_local_record_index(record, texture_at)?;
        let base_record = nested_record_identity(
            record,
            crate::design::decode::mesh::NestedMeshRecordFrame {
                frame_start: frame.start,
                at: prefix_len,
                end: record.len(),
                record_index: identity.record_index(),
            },
            meta,
            crate::design::decode::mesh::MeshRecordType {
                type_guid: MESH_COLLECTION_BASE_TYPE_GUID,
                base_type_guid: MESH_COLLECTION_BASE_BASE_TYPE_GUID,
                version: MESH_COLLECTION_BASE_TYPE_VERSION,
                modules: &[COMMON_DATA_MODULE],
            },
        )?;
        (record.get(
            prefix_len + mesh_collection_base::ZERO_RUN_9
                ..prefix_len + mesh_collection_base::BODY_COUNT,
        ) == Some(&[0; 9]))
        .then_some(())?;
        let (body_records, owner_at) = counted_bodies?;
        (if flagged {
            first_count == 0
        } else {
            first_count >= body_records.len()
        })
        .then_some(())?;
        let mut flagged_entries = Vec::new();
        let owner_at = if flagged
            && !body_records.is_empty()
            && record.len().checked_sub(owner_at) != Some(SAME_SEGMENT_REFERENCE_BYTES)
        {
            let entry_count = usize::try_from(View::u32_le_at(record, owner_at)?).ok()?;
            (entry_count == 0 || entry_count == body_records.len()).then_some(())?;
            let mut at = owner_at.checked_add(4)?;
            let mut remaining_bodies: HashSet<_> = body_records.iter().copied().collect();
            for _ in 0..entry_count {
                let body = exact_local_record_index(record, at)?;
                remaining_bodies.remove(&body).then_some(())?;
                let reference_offset = source_offset(frame.start, at)?;
                at = at.checked_add(SAME_SEGMENT_REFERENCE_BYTES)?;
                let value = View::u32_le_at(record, at)?;
                (value == 1).then_some(())?;
                flagged_entries.push(DesignMeshFlaggedEntry {
                    body_record_index: body,
                    reference_offset,
                    value,
                    value_offset: source_offset(frame.start, at)?,
                });
                at = at.checked_add(4)?;
            }
            at
        } else {
            owner_at
        };
        let counted_entries = flagged && !body_records.is_empty();
        let owner_at = if !counted_entries && View::u32_le_at(record, owner_at) == Some(0) {
            owner_at.checked_add(4)?
        } else {
            owner_at
        };
        let owner_record_index = exact_local_record_index(record, owner_at)?;
        (owner_at.checked_add(SAME_SEGMENT_REFERENCE_BYTES)? == record.len()).then_some(())?;
        if body_records.is_empty() {
            return Some(MeshCollectionForm::Empty {
                texture_table_record_index,
            });
        }
        let collection = DesignMeshCollection::new(
            identity,
            base_record,
            u32::try_from(body_records.len()).ok()?,
            if flagged {
                Some(DesignMeshFlaggedCollection {
                    word: View::u32_le_at(record, flagged_collection::FLAGGED_WORD)?,
                    word_offset: source_offset(frame.start, flagged_collection::FLAGGED_WORD)?,
                    entries: flagged_entries,
                })
            } else {
                None
            },
        )
        .ok()?;
        let collection = if flagged {
            collection
        } else {
            collection
                .with_received_count(u32::try_from(first_count).ok()?)
                .ok()?
        };
        Some(MeshCollectionForm::Listed(MeshCollectionRecord {
            collection,
            texture_table_record_index,
            body_records,
            owner_record_index,
        }))
    })();
    parsed.ok_or_else(|| malformed_frame("mesh-collection", frame.entity_id))
}

fn parse_mesh_texture_table_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshTextureTableRecord, CodecError> {
    validate_mesh_registration(
        frame,
        MESH_TEXTURE_TABLE_TYPE_VERSION,
        MESH_TEXTURE_TABLE_BASE_TYPE_GUID,
        PARAMESH_MODULE,
        "mesh-texture-table",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-texture-table")?;
    let parsed = (|| -> Result<Option<MeshTextureTableRecord>, CodecError> {
        if record.get(texture_table::ZERO_RUN_10..texture_table::FLAGS_MAP_COUNT)
            != Some(&[0; 10][..])
        {
            return Ok(None);
        }
        let Some(raw_flags_count) = View::u32_le_at(record, texture_table::FLAGS_MAP_COUNT) else {
            return Ok(None);
        };
        let Some(mut at) = texture_table::FLAGS_MAP_COUNT.checked_add(4) else {
            return Ok(None);
        };
        let Some(flags_count) = record
            .len()
            .checked_sub(at)
            .and_then(|remaining| bounded_len(u64::from(raw_flags_count), 44, remaining))
        else {
            return Ok(None);
        };

        let mut flags = Vec::new();

        let mut flag_keys = HashSet::new();
        for ordinal in 0..flags_count {
            let Some((resource_guid, end)) = lp_ascii_strict(record, at, 36..=36) else {
                return Ok(None);
            };
            if !cadmpeg_core::text::is_guid_hyphenated(resource_guid) {
                return Ok(None);
            }
            let key: [u8; 36] = resource_guid
                .as_bytes()
                .try_into()
                .map_err(|_| CodecError::malformed("mesh resource GUID width"))?;
            let key = key.map(|byte| byte.to_ascii_uppercase());
            let resource_guid = DesignGuidText::try_from(resource_guid.to_owned())
                .map_err(CodecError::malformed)?;
            if !flag_keys.insert(key) {
                return Ok(None);
            }
            at = end;
            let Some(value) = View::u32_le_at(record, at) else {
                return Ok(None);
            };
            let Some(next_at) = at.checked_add(4) else {
                return Ok(None);
            };
            at = next_at;
            let Ok(ordinal) = u32::try_from(ordinal) else {
                return Ok(None);
            };
            flags.push(MeshTextureMapEntry {
                ordinal,
                resource_guid,
                value,
            });
        }
        let Some(raw_filename_count) = View::u32_le_at(record, at) else {
            return Ok(None);
        };
        let Some(next_at) = at.checked_add(4) else {
            return Ok(None);
        };
        at = next_at;
        let Some(filename_count) = record
            .len()
            .checked_sub(at)
            .and_then(|remaining| bounded_len(u64::from(raw_filename_count), 51, remaining))
        else {
            return Ok(None);
        };

        let mut filenames = Vec::new();

        let mut filename_keys = HashSet::new();
        for ordinal in 0..filename_count {
            let Some((resource_guid, end)) = lp_ascii_strict(record, at, 36..=36) else {
                return Ok(None);
            };
            if !cadmpeg_core::text::is_guid_hyphenated(resource_guid) {
                return Ok(None);
            }
            let key: [u8; 36] = resource_guid
                .as_bytes()
                .try_into()
                .map_err(|_| CodecError::malformed("mesh resource GUID width"))?;
            let key = key.map(|byte| byte.to_ascii_uppercase());
            let resource_guid = DesignGuidText::try_from(resource_guid.to_owned())
                .map_err(CodecError::malformed)?;
            if !filename_keys.insert(key) {
                return Ok(None);
            }
            at = end;
            let Some(filename_record_index) = exact_local_record_index(record, at) else {
                return Ok(None);
            };
            let Some(next_at) = at.checked_add(SAME_SEGMENT_REFERENCE_BYTES) else {
                return Ok(None);
            };
            at = next_at;
            let Ok(ordinal) = u32::try_from(ordinal) else {
                return Ok(None);
            };
            filenames.push(MeshTextureFilenameEntry {
                ordinal,
                resource_guid,
                filename_record_index,
            });
        }
        if at != record.len() || flag_keys != filename_keys {
            return Ok(None);
        }
        Ok(Some(MeshTextureTableRecord {
            identity,
            flags,
            filenames,
        }))
    })()?;
    parsed.ok_or_else(|| malformed_frame("mesh-texture-table", frame.entity_id))
}

fn parse_mesh_wrapper_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshWrapperRecord, CodecError> {
    validate_mesh_registration(
        frame,
        MESH_WRAPPER_TYPE_VERSION,
        MESH_WRAPPER_BASE_TYPE_GUID,
        PARAMESH_MODULE,
        "mesh-wrapper",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-wrapper")?;
    let parsed = (|| {
        (record.get(body_wrapper::ZERO_RUN_10..body_wrapper::BODY_REFERENCE) == Some(&[0; 10]))
            .then_some(())?;
        let body_record_index = exact_local_record_index(record, body_wrapper::BODY_REFERENCE)?;
        (record.get(body_wrapper::ZERO_TAIL_8..body_wrapper::LEN) == Some(&[0; 8])).then_some(())?;
        let tail = record.get(body_wrapper::LEN..)?;
        let opaque_tail = if tail.is_empty() {
            None
        } else {
            let mut storage = Vec::new();
            storage.try_reserve_exact(tail.len()).ok()?;
            storage.extend_from_slice(tail);
            Some(cadmpeg_ir::native::bytes::NativeBytes::new(storage))
        };
        Some(MeshWrapperRecord {
            identity,
            opaque_tail,
            body_record_index,
        })
    })();
    parsed.ok_or_else(|| malformed_frame("mesh-wrapper", frame.entity_id))
}

fn scene_state_mask_is_exact(mask: &[u8]) -> bool {
    mask.len() == 49
        && mask.iter().enumerate().all(|(index, byte)| {
            *byte
                == match index {
                    6 | 14 | 22 | 30 | 38 | 46 => 0xef,
                    31 | 39 | 47 => 0x7f,
                    48 => 0x01,
                    _ => 0xff,
                }
        })
}

enum SceneBoundsPayload {
    Invalid,
    Absent,
    Present(DesignMeshSceneBounds),
}

fn parse_scene_footer(record: &[u8], at: usize) -> SceneBoundsPayload {
    if at.checked_add(SCENE_FOOTER_BYTES) != Some(record.len()) || record.get(at) != Some(&1) {
        return SceneBoundsPayload::Invalid;
    }
    let Some(payload_at) = at.checked_add(1) else {
        return SceneBoundsPayload::Invalid;
    };
    parse_scene_bounds_payload(record, payload_at)
}

fn parse_scene_bounds_payload(record: &[u8], payload_at: usize) -> SceneBoundsPayload {
    let Some(payload) = record.get(payload_at..) else {
        return SceneBoundsPayload::Invalid;
    };
    if scene_state_mask_is_exact(payload) {
        return SceneBoundsPayload::Absent;
    }
    if payload.len() != 49 || payload[48] != 1 {
        return SceneBoundsPayload::Invalid;
    }
    let mut values = [0.0; 6];
    for (ordinal, value) in values.iter_mut().enumerate() {
        let Some(offset) = ordinal
            .checked_mul(8)
            .and_then(|relative| payload_at.checked_add(relative))
        else {
            return SceneBoundsPayload::Invalid;
        };
        let Some(parsed) = View::f64_le_at(record, offset) else {
            return SceneBoundsPayload::Invalid;
        };
        *value = parsed;
    }
    match DesignMeshSceneBounds::new(
        [values[0], values[1], values[2]],
        [values[3], values[4], values[5]],
    ) {
        Ok(bounds) => SceneBoundsPayload::Present(bounds),
        Err(_) => SceneBoundsPayload::Invalid,
    }
}

fn parse_mesh_scene_state_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<DesignMeshSceneState, CodecError> {
    let base_type_guid = if frame
        .design_type
        .type_guid
        .as_str()
        .eq_ignore_ascii_case(MESH_BODY_SCENE_STATE_TYPE_GUID)
    {
        MESH_BODY_SCENE_STATE_BASE_TYPE_GUID
    } else {
        MESH_SCENE_STATE_BASE_TYPE_GUID
    };
    validate_mesh_registration(
        frame,
        MESH_SCENE_STATE_TYPE_VERSION,
        base_type_guid,
        SCENE_MODULE,
        "mesh-scene-state",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity =
        DesignMeshFixedRecord::try_from(record_identity(record, frame, "mesh-scene-state")?)
            .map_err(|_| malformed_frame("mesh-scene-state", frame.entity_id))?;
    if record.get(scene_state::ZERO_RUN_34..scene_state::FOOTER_MARKER) != Some(&[0; 34]) {
        return Err(malformed_frame("mesh-scene-state", frame.entity_id));
    }
    let bounds = match parse_scene_footer(record, scene_state::FOOTER_MARKER) {
        SceneBoundsPayload::Invalid => {
            return Err(malformed_frame("mesh-scene-state", frame.entity_id))
        }
        SceneBoundsPayload::Absent => None,
        SceneBoundsPayload::Present(bounds) => Some(bounds),
    };
    Ok(DesignMeshSceneState::new(identity, bounds))
}

fn parse_scene_node_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshSceneNodeRecord, CodecError> {
    validate_mesh_registration(
        frame,
        SCENE_NODE_TYPE_VERSION,
        SCENE_NODE_BASE_TYPE_GUID,
        SCENE_MODULE,
        "mesh-scene-node",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-scene-node")?;
    let parsed = (|| {
        (record.get(scene_node::ZERO_RUN_14..scene_node::CONSTANT_TWO_A) == Some(&[0; 14])
            && View::u32_le_at(record, scene_node::CONSTANT_TWO_A) == Some(2)
            && View::u32_le_at(record, scene_node::CONSTANT_TWO_B) == Some(2)
            && View::u32_le_at(record, scene_node::CONSTANT_THREE) == Some(3))
        .then_some(())?;
        let (bounds, transform) = if record.len() == scene_node::LEN
            && record.get(scene_node::ZERO_RUN_24..scene_node::FOOTER_MARKER) == Some(&[0; 24])
        {
            (parse_scene_footer(record, scene_node::FOOTER_MARKER), None)
        } else if record.len() == placed_scene_node::LEN
            && record.get(placed_scene_node::ZERO_RUN_25..placed_scene_node::TRANSFORM)
                == Some(&[0; 25])
        {
            (
                parse_scene_bounds_payload(record, placed_scene_node::FOOTER_MASK),
                Some(MeshAffineTransform::parse(
                    record,
                    placed_scene_node::TRANSFORM,
                )?),
            )
        } else {
            return None;
        };
        let bounds = match bounds {
            SceneBoundsPayload::Invalid => return None,
            SceneBoundsPayload::Absent => None,
            SceneBoundsPayload::Present(bounds) => Some(bounds),
        };
        Some(MeshSceneNodeRecord {
            node: DesignMeshSceneNode::new(identity, bounds, transform).ok()?,
            state_record_index: exact_local_record_index(
                record,
                scene_node::SCENE_STATE_REFERENCE,
            )?,
            auxiliary_record_index: exact_local_record_index(
                record,
                scene_node::AUXILIARY_RECORD_REFERENCE,
            )?,
        })
    })();
    parsed.ok_or_else(|| malformed_frame("mesh-scene-node", frame.entity_id))
}

fn parse_typed_identity(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
    expected_version: u32,
    expected_base_type_guid: &str,
    expected_module: &str,
    record_kind: &str,
) -> Result<DesignMeshRecordIdentity, CodecError> {
    validate_mesh_registration(
        frame,
        expected_version,
        expected_base_type_guid,
        expected_module,
        record_kind,
    )?;
    record_identity(&bytes[frame.start..frame.end], frame, record_kind)
}

fn parse_mesh_scope_record(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    records: &IndexedRecordOffsets,
    frame: TypedPrimaryFrame<'_>,
) -> Result<MeshScopeRecord, CodecError> {
    validate_mesh_registration(
        frame,
        MESH_FEATURE_SCOPE_TYPE_VERSION,
        MESH_FEATURE_SCOPE_BASE_TYPE_GUID,
        FUSION_MODULE,
        "mesh-feature-scope",
    )?;
    let record = &bytes[frame.start..frame.end];
    let identity = record_identity(record, frame, "mesh-feature-scope")?;
    let parsed = (|| {
        let flagged = record.get(flagged_scope::FLAG) == Some(&flagged_scope::FLAG_VALUE);
        let (count_at, flagged_word) = if flagged {
            (record.get(flagged_scope::ZERO_RUN_9..flagged_scope::FLAG) == Some(&[0; 9]))
                .then_some(())?;
            (
                flagged_scope::BODY_COUNT,
                Some(View::u32_le_at(record, flagged_scope::FLAGGED_WORD)?),
            )
        } else {
            (record.get(feature_scope::ZERO_RUN_10..feature_scope::BODY_COUNT) == Some(&[0; 10]))
                .then_some(())?;
            (feature_scope::BODY_COUNT, None)
        };
        let (body_records, body_list_end) = counted_local_record_indices(record, count_at)?;
        let scope = match parse_parameter_scope_with_type_guid(
            bytes,
            records,
            identity.record_index(),
            identity.class_tag(),
            u64::try_from(frame.start).ok()?,
            Some(frame.design_type.type_guid.as_str()),
        ) {
            Ok(Some(scope)) => scope,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        (scope.kind() == crate::records::feature::scope::DesignFeatureKind::BaseMeshFeature
            && scope.byte_offset() == u64::try_from(frame.start).ok()?)
        .then_some(())?;
        let paired_at = usize::try_from(scope.paired_byte_offset()).ok()?;
        let paired_relative = paired_at.checked_sub(frame.start)?;
        (body_list_end <= paired_relative
            && paired_relative.checked_add(feature_scope_base::LEN) == Some(record.len()))
        .then_some(())?;
        let base_record = nested_record_identity(
            record,
            crate::design::decode::mesh::NestedMeshRecordFrame {
                frame_start: frame.start,
                at: paired_relative,
                end: record.len(),
                record_index: identity.record_index(),
            },
            meta,
            crate::design::decode::mesh::MeshRecordType {
                type_guid: MESH_SCOPE_BASE_RECORD_TYPE_GUID,
                base_type_guid: MESH_SCOPE_BASE_RECORD_BASE_TYPE_GUID,
                version: MESH_SCOPE_BASE_RECORD_TYPE_VERSION,
                modules: &[DATA_MODEL_MODULE, COMMON_DATA_MODULE],
            },
        )?;
        (record.get(
            paired_relative + feature_scope_base::ZERO_RUN_8
                ..paired_relative + feature_scope_base::SCOPE_OWNER_REFERENCE,
        ) == Some(&[0; 8]))
        .then_some(())?;
        let owner_at = paired_relative.checked_add(feature_scope_base::SCOPE_OWNER_REFERENCE)?;
        let owner_record_index = exact_local_record_index(record, owner_at)?;
        Some(Ok(MeshScopeRecord {
            scope: DesignMeshScope::new(identity, base_record, owner_record_index, flagged_word)
                .ok()?,
            body_records,
        }))
    })();
    parsed
        .transpose()?
        .ok_or_else(|| malformed_frame("mesh-feature-scope", frame.entity_id))
}

fn named_collection_owner_reference(record: &[u8]) -> Result<Option<(usize, u32)>, CodecError> {
    let mut found = None;
    for at in 0..record.len() {
        if View::u32_le_at(record, at) != Some(17) {
            continue;
        }
        let Some((name, reference_at)) = lp_utf16_bounded(record, at, 17..=17) else {
            continue;
        };
        if name != MESH_COLLECTION_ENTRY_NAME {
            continue;
        }
        let Some(target) = exact_local_record_index(record, reference_at) else {
            continue;
        };
        if found.replace((reference_at, target)).is_some() {
            return Err(CodecError::malformed(
                "F3D mesh collection owner has multiple named collection entries",
            ));
        }
    }
    Ok(found)
}

fn parse_mesh_collection_owner_record(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<Option<MeshCollectionOwnerRecord>, CodecError> {
    let admitted_version =
        if MESH_COLLECTION_OWNER_TYPE_VERSIONS.contains(&frame.design_type.version) {
            frame.design_type.version
        } else {
            MESH_COLLECTION_OWNER_TYPE_VERSIONS[2]
        };
    let identity = parse_typed_identity(
        bytes,
        frame,
        admitted_version,
        MESH_COLLECTION_OWNER_BASE_TYPE_GUID,
        FUSION_MODULE,
        "mesh-collection-owner",
    )?;
    let record = &bytes[frame.start..frame.end];
    if let Some((backlink_at, collection_record_index)) = named_collection_owner_reference(record)?
    {
        let mut storage = ctx.alloc_filled(record.len(), 0u8, "F3D mesh collection owner frame")?;
        storage.copy_from_slice(record);
        return Ok(Some(MeshCollectionOwnerRecord {
            owner: DesignMeshCollectionOwner::new_named(
                identity,
                source_offset(frame.start, backlink_at)
                    .ok_or_else(|| malformed_frame("mesh-collection-owner", frame.entity_id))?,
                cadmpeg_ir::native::bytes::NativeBytes::new(storage),
            )
            .map_err(|_| malformed_frame("mesh-collection-owner", frame.entity_id))?,
            collection_record_index,
        }));
    }
    if matches!(frame.design_type.version, 19 | 20) {
        return Ok(None);
    }
    let Some((backlink_at, name_count)) = (match frame.design_type.version {
        15 => record.len().checked_sub(11).map(|at| (at, None)),
        17 if record.len() >= collection_owner_v17::LEN => {
            Some((collection_owner_v17::COLLECTION_BACKLINK, None))
        }
        21 => lp_utf16_bounded(record, collection_owner_v21::NAME_COUNT, 0..=record.len())
            .and_then(|(_, end)| {
                let count = View::u32_le_at(record, collection_owner_v21::NAME_COUNT)?;
                let name_bytes = end.checked_sub(collection_owner_v21::NAME_COUNT)?;
                Some((
                    collection_owner::COLLECTION_BACKLINK.checked_add(name_bytes)?,
                    Some(count),
                ))
            }),
        22 | 23 => Some((collection_owner::COLLECTION_BACKLINK, None)),
        _ => None,
    }) else {
        return Ok(None);
    };
    let Some(collection_record_index) = exact_local_record_index(record, backlink_at) else {
        return Ok(None);
    };
    Ok(Some(MeshCollectionOwnerRecord {
        owner: DesignMeshCollectionOwner::new(
            identity,
            source_offset(frame.start, backlink_at)
                .ok_or_else(|| malformed_frame("mesh-collection-owner", frame.entity_id))?,
            name_count,
        )
        .map_err(|_| malformed_frame("mesh-collection-owner", frame.entity_id))?,
        collection_record_index,
    }))
}

fn parse_mesh_texture_filename_record(
    bytes: &[u8],
    frame: TypedPrimaryFrame<'_>,
) -> Result<(DesignMeshRecordIdentity, String), CodecError> {
    let identity = parse_typed_identity(
        bytes,
        frame,
        MESH_TEXTURE_FILENAME_TYPE_VERSION,
        MESH_TEXTURE_FILENAME_BASE_TYPE_GUID,
        "",
        "mesh-texture-filename",
    )?;
    let record = &bytes[frame.start..frame.end];
    if record.get(texture_filename::ZERO_RUN_10..texture_filename::BASENAME_CODE_UNIT_COUNT)
        != Some(&[0; 10])
    {
        return Err(malformed_frame("mesh-texture-filename", frame.entity_id));
    }
    let (filename, end) =
        lp_utf16_bounded(record, texture_filename::BASENAME_CODE_UNIT_COUNT, 1..=1024)
            .ok_or_else(|| malformed_frame("mesh-texture-filename", frame.entity_id))?;
    if end != record.len() {
        return Err(malformed_frame("mesh-texture-filename", frame.entity_id));
    }
    Ok((identity, filename))
}

/// The name and the asset of the texture file `stored_name` that the archive
/// does not hold. The folders of a stored path can name a person, so the name
/// is the file name alone, and the asset tells two paths apart by a digest.
fn external_texture(
    source_entry_name: &str,
    stored_name: &str,
) -> (String, cadmpeg_ir::assets::AssetId) {
    let name = crate::xref::file_name(stored_name)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("unnamed texture");
    let digest = cadmpeg_ir::hash::digest::Sha256Digest::digest(stored_name.as_bytes());
    let asset = crate::ids::neutral_asset_id(&format!("{source_entry_name}/{}", digest.as_str()));
    (name.to_owned(), asset)
}

fn unique_record_map<T>(
    records: Vec<T>,
    record_index: impl Fn(&T) -> u32,
    record_kind: &str,
) -> Result<HashMap<u32, T>, CodecError> {
    let mut out = HashMap::new();

    for record in records {
        let index = record_index(&record);
        if out.insert(index, record).is_some() {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design {record_kind} record index {index} is not unique"
            )));
        }
    }
    Ok(out)
}

fn typed_frame_map<'a>(
    frames: Vec<TypedPrimaryFrame<'a>>,
    record_kind: &str,
) -> Result<HashMap<u32, TypedPrimaryFrame<'a>>, CodecError> {
    let mut out = HashMap::new();

    for frame in frames {
        let index = u32::try_from(frame.entity_id).map_err(|_| {
            crate::design::text::malformed_design(format_args!(
                "F3D Design {record_kind} entity {} exceeds the indexed-record domain",
                frame.entity_id
            ))
        })?;
        if out.insert(index, frame).is_some() {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design {record_kind} record index {index} is not unique"
            )));
        }
    }
    Ok(out)
}

struct MeshOperationContext<'a> {
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    scopes: HashMap<u32, TypedPrimaryFrame<'a>>,
    groups: HashMap<u32, TypedPrimaryFrame<'a>>,
    members: HashMap<u32, TypedPrimaryFrame<'a>>,
}

struct MeshOperationRelation {
    scope: DesignMeshSourceRecord,
    group: DesignMeshSourceRecord,
    member: DesignMeshSourceRecord,
    scope_group_reference_offset: u64,
    group_member_reference_offset: u64,
    member_body_reference_offset: u64,
    inputs: Vec<DesignMeshOperationInput>,
}

fn mesh_source_record(
    bytes: &[u8],
    identity: DesignMeshRecordIdentity,
    type_guid: &str,
) -> Option<DesignMeshSourceRecord> {
    let start = usize::try_from(identity.byte_offset()).ok()?;
    let end = start.checked_add(usize::try_from(identity.frame_length()).ok()?)?;
    Some(DesignMeshSourceRecord {
        record: identity,
        type_guid: DesignGuidText::try_from(type_guid.to_owned()).ok()?,
        bytes: cadmpeg_ir::native::bytes::NativeBytes::new(bytes.get(start..end)?.to_vec()),
    })
}

fn mesh_operation_relation(
    context: &MeshOperationContext<'_>,
    body: &MeshBodyRecord,
    guids: &HashMap<u32, MeshGuidRecord>,
    entries: &HashMap<u32, MeshEntryNameRecord>,
) -> Result<Option<MeshOperationRelation>, CodecError> {
    let Some(scope_record_index) = body.scope_record_index else {
        return Ok(None);
    };
    let Some(scope_frame) = context.scopes.get(&scope_record_index).copied() else {
        return Ok(None);
    };
    validate_mesh_registration(
        scope_frame,
        1,
        MESH_CUT_SCOPE_BASE_TYPE_GUID,
        FUSION_MODULE,
        "mesh-cut-scope",
    )?;
    let scope_record = &context.bytes[scope_frame.start..scope_frame.end];
    let scope_identity = record_identity(scope_record, scope_frame, "mesh-cut-scope")?;
    let Some(scope) = parse_parameter_scope_with_type_guid(
        context.bytes,
        context.records,
        scope_record_index,
        scope_identity.class_tag(),
        scope_identity.byte_offset(),
        Some(MESH_CUT_SCOPE_TYPE_GUID),
    )?
    else {
        return Ok(None);
    };
    let mut relation = None;
    for (ordinal, reference) in scope
        .reference_members()
        .located_rows()
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        let Some(group_frame) = context.groups.get(&reference.value).copied() else {
            continue;
        };
        validate_mesh_registration(
            group_frame,
            0,
            MESH_OPERATION_GROUP_BASE_TYPE_GUID,
            FUSION_MODULE,
            "mesh-operation-group",
        )?;
        let group_record = &context.bytes[group_frame.start..group_frame.end];
        let group_identity = record_identity(group_record, group_frame, "mesh-operation-group")?;
        let header = crate::design::decode::operands::construction_groups::RecordFrame {
            record_index: reference.value,
            class_tag: group_identity.class_tag().clone(),
            byte_offset: group_identity.byte_offset(),
        };
        let crate::design::decode::operands::construction_groups::ConstructionOperandGroupParse::Complete(group) =
            crate::design::decode::operands::construction_groups::parse_construction_operand_group(
                context.bytes,
                &scope,
                u32::try_from(ordinal)
                    .map_err(|_| malformed_frame("mesh-operation-group", group_frame.entity_id))?,
                &header,
            )
        else {
            continue;
        };
        for member in group.members() {
            let Some(member_frame) = context.members.get(&member.value).copied() else {
                continue;
            };
            validate_mesh_registration(
                member_frame,
                0,
                MESH_OPERATION_MEMBER_BASE_TYPE_GUID,
                FUSION_MODULE,
                "mesh-operation-member",
            )?;
            let raw = &context.bytes[member_frame.start..member_frame.end];
            if raw.len() < operation_member::LEN
                || raw
                    .get(operation_member::INDEXED_HEADER..operation_member::ZERO_RUN_10)
                    .is_none()
                || raw.get(operation_member::ZERO_RUN_10..operation_member::BODY_REFERENCE)
                    != Some(&[0; 10])
                || exact_local_record_index(raw, operation_member::BODY_REFERENCE)
                    != Some(body.placement.record().record_index())
            {
                continue;
            }
            let member_identity = record_identity(raw, member_frame, "mesh-operation-member")?;
            let found = MeshOperationRelation {
                scope: mesh_source_record(
                    context.bytes,
                    scope_identity.clone(),
                    MESH_CUT_SCOPE_TYPE_GUID,
                )
                .ok_or_else(|| malformed_frame("mesh-cut-scope", scope_frame.entity_id))?,
                group: mesh_source_record(
                    context.bytes,
                    group_identity.clone(),
                    MESH_OPERATION_GROUP_TYPE_GUID,
                )
                .ok_or_else(|| malformed_frame("mesh-operation-group", group_frame.entity_id))?,
                member: mesh_source_record(
                    context.bytes,
                    member_identity,
                    MESH_OPERATION_MEMBER_TYPE_GUID,
                )
                .ok_or_else(|| malformed_frame("mesh-operation-member", member_frame.entity_id))?,
                scope_group_reference_offset: reference.offset,
                group_member_reference_offset: member.offset,
                member_body_reference_offset: u64_from_index(
                    member_frame.start + operation_member::BODY_REFERENCE,
                ),
                inputs: Vec::new(),
            };
            if relation.replace(found).is_some() {
                return Err(malformed_frame(
                    "mesh-operation-member",
                    member_frame.entity_id,
                ));
            }
        }
    }
    let Some(mut relation) = relation else {
        return Ok(None);
    };
    let reference_end = scope_frame
        .end
        .checked_sub(SAME_SEGMENT_REFERENCE_BYTES - 1)
        .ok_or_else(|| malformed_frame("mesh-cut-scope", scope_frame.entity_id))?;
    for at in scope_frame.start..reference_end {
        let Some(index) = exact_local_record_index(context.bytes, at) else {
            continue;
        };
        let Some(guid) = guids.get(&index) else {
            continue;
        };
        let Some(entry) = entries
            .get(&guid.entry_name_record_index)
            .filter(|entry| entry.guid_record_index == index)
        else {
            continue;
        };
        if relation
            .inputs
            .iter()
            .any(|input| input.guid.record.record_index() == index)
        {
            continue;
        }
        relation.inputs.push(DesignMeshOperationInput {
            scope_reference_offset: u64_from_index(at),
            guid: mesh_source_record(
                context.bytes,
                guid.guid.record().clone(),
                MESH_GUID_TYPE_GUID,
            )
            .ok_or_else(|| malformed_frame("mesh-GUID", u64::from(index)))?,
            entry: mesh_source_record(
                context.bytes,
                entry.entry.record().clone(),
                MESH_ENTRY_NAME_TYPE_GUID,
            )
            .ok_or_else(|| {
                malformed_frame("mesh-entry-name", u64::from(guid.entry_name_record_index))
            })?,
        });
    }
    Ok(Some(relation))
}

/// The Fusion scopes that name mesh geometry states, by the GUID record of the
/// state.
#[derive(Default)]
struct MeshStateScopes {
    /// The operation scope that made the state.
    made: HashMap<u32, u32>,
    /// The first scope that names the state and whose effect on it is not
    /// settled.
    unsettled: HashMap<u32, u32>,
}

/// A scope of [`MESH_STATE_SCOPE_TYPES`] names the state that it makes, then
/// the state that it takes. The effect of such a scope in another version, of a
/// face-group scope, and of any other record that names two states, is not
/// settled.
fn mesh_state_scopes(
    bytes: &[u8],
    primary_frames: &[DesignPrimaryFrame<'_>],
    guids: &HashMap<u32, MeshGuidRecord>,
) -> MeshStateScopes {
    let mut scopes = MeshStateScopes::default();
    for frame in primary_frames {
        if frame.design_type.module != FUSION_MODULE {
            continue;
        }
        let Some(record) = bytes.get(frame.start..frame.end) else {
            continue;
        };
        let Ok(scope) = u32::try_from(frame.entity_id) else {
            continue;
        };
        let states = (0..record.len())
            .filter_map(|at| exact_local_record_index(record, at))
            .filter(|index| guids.contains_key(index))
            .collect::<Vec<_>>();
        let Some(first) = states.first().copied() else {
            continue;
        };
        let several = states.iter().any(|state| *state != first);
        let type_guid = frame.design_type.type_guid.as_str();
        let operation = MESH_STATE_SCOPE_TYPES
            .iter()
            .find(|(listed, _)| type_guid.eq_ignore_ascii_case(listed));
        if operation.is_some_and(|(_, versions)| versions.contains(&frame.design_type.version)) {
            if several {
                scopes.made.insert(first, scope);
            }
        } else if several
            || operation.is_some()
            || crate::records::feature::mesh_face_groups::SCOPE_TYPES
                .iter()
                .any(|(listed, _, _)| type_guid.eq_ignore_ascii_case(listed))
        {
            for state in states {
                scopes.unsettled.entry(state).or_insert(scope);
            }
        }
    }
    scopes
}

fn malformed_mesh_graph(stream: &str, invariant: &str) -> CodecError {
    crate::design::text::malformed_design(format_args!(
        "F3D Design mesh feature graph violates `{invariant}` in {stream}"
    ))
}

/// The mesh records of one Design stream that the decoder could not read.
#[derive(Default)]
struct UnreadMeshRecords(Vec<(&'static str, CodecError)>);

impl UnreadMeshRecords {
    /// Parse each frame. A frame that does not parse leaves the graph and
    /// keeps its error here.
    fn parse<'a, T>(
        &mut self,
        frames: Vec<TypedPrimaryFrame<'a>>,
        kind: &'static str,
        parse: impl Fn(TypedPrimaryFrame<'a>) -> Result<T, CodecError>,
    ) -> Result<Vec<T>, CodecError> {
        let mut records = Vec::new();
        for frame in frames {
            match parse(frame) {
                Ok(record) => records.push(record),
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => self.0.push((kind, error)),
            }
        }
        Ok(records)
    }
}

/// The records that a mesh body names, each owned by one body except the GUID,
/// entry-name and `Body` owner records.
struct MeshBodyParts<'a> {
    bytes: &'a [u8],
    guids: HashMap<u32, MeshGuidRecord>,
    entry_names: HashMap<u32, MeshEntryNameRecord>,
    wrappers: HashMap<u32, MeshWrapperRecord>,
    scene_nodes: HashMap<u32, MeshSceneNodeRecord>,
    states: HashMap<u32, DesignMeshSceneState>,
    /// Scene states that a mesh body names without a Scene node.
    body_states: HashMap<u32, DesignMeshSceneState>,
    scene_auxiliary_frames: HashMap<u32, TypedPrimaryFrame<'a>>,
    body_owner_frames: HashMap<u32, TypedPrimaryFrame<'a>>,
    state_scopes: MeshStateScopes,
}

impl MeshBodyParts<'_> {
    /// The Scene state and the auxiliary record that a Scene node names.
    fn scene_link(
        &mut self,
        stream: &str,
        node_record_index: u32,
    ) -> Result<(DesignMeshSceneState, DesignMeshSceneLink), CodecError> {
        let stream_error = |invariant| malformed_mesh_graph(stream, invariant);
        let scene_node = self
            .scene_nodes
            .remove(&node_record_index)
            .ok_or_else(|| stream_error("each mesh body has one unused Scene node"))?;
        let scene_state = self
            .states
            .remove(&scene_node.state_record_index)
            .ok_or_else(|| stream_error("each Scene node has one unused Scene state"))?;
        let scene_auxiliary_frame = self
            .scene_auxiliary_frames
            .remove(&scene_node.auxiliary_record_index)
            .ok_or_else(|| stream_error("each Scene node has one unused Scene auxiliary record"))?;
        let auxiliary_record = parse_typed_identity(
            self.bytes,
            scene_auxiliary_frame,
            SCENE_AUXILIARY_TYPE_VERSION,
            SCENE_AUXILIARY_BASE_TYPE_GUID,
            SCENE_MODULE,
            "mesh-scene-auxiliary",
        )?;
        Ok((
            scene_state,
            DesignMeshSceneLink {
                node: scene_node.node,
                auxiliary_record,
            },
        ))
    }

    /// Join `body` to the records that it names.
    fn join(
        &mut self,
        stream: &str,
        body: MeshBodyRecord,
        scope_body_ordinal: Option<u32>,
    ) -> Result<DesignMeshBody, CodecError> {
        let stream_error = |invariant| malformed_mesh_graph(stream, invariant);
        let wrapper = self
            .wrappers
            .remove(&body.wrapper_record_index)
            .filter(|wrapper| wrapper.body_record_index == body.placement.record().record_index())
            .ok_or_else(|| stream_error("each mesh body has one unused reciprocal wrapper"))?;
        let guid = self
            .guids
            .get(&body.guid_record_index)
            .cloned()
            .ok_or_else(|| stream_error("each mesh body has a GUID record"))?;
        let entry_name = self
            .entry_names
            .get(&guid.entry_name_record_index)
            .filter(|entry| entry.guid_record_index == guid.guid.record().record_index())
            .cloned()
            .ok_or_else(|| stream_error("each mesh GUID has a reciprocal entry-name record"))?;
        let (scene_state, scene_link) =
            if let Some(state) = self.body_states.remove(&body.scene_node_record_index) {
                (state, None)
            } else {
                let (state, link) = self.scene_link(stream, body.scene_node_record_index)?;
                (state, Some(link))
            };
        let body_owner_frame = self
            .body_owner_frames
            .get(&body.owner_record_index)
            .copied()
            .ok_or_else(|| stream_error("each mesh body references a typed Body owner"))?;
        let owner_record = parse_mesh_body_owner(self.bytes, body_owner_frame)?;
        let index = body.placement.record().record_index();
        let made_by = self.state_scopes.made.get(&body.guid_record_index).copied();
        // A copy of the made state is newer than the operation, and so is the
        // feature scope of the copy.
        let disordered = made_by.filter(|made_by| {
            index > *made_by
                && body
                    .scope_record_index
                    .is_some_and(|scope| scope < *made_by)
        });
        Ok(DesignMeshBody {
            scope_record_index: body.scope_record_index,
            scope_body_ordinal,
            geometry_scope_record_index: made_by.filter(|made_by| index < *made_by),
            unsettled_scope_record_index: self
                .state_scopes
                .unsettled
                .get(&body.guid_record_index)
                .copied()
                .or(disordered),
            words: body.words,
            split_streams: Vec::new(),
            face_group_metadata: None,
            placement: body.placement,
            entry: entry_name.entry,
            guid: guid.guid,
            wrapper_record: wrapper.identity,
            wrapper_opaque_tail: wrapper.opaque_tail,
            scene_state,
            scene_link,
            owner_record,
            container_mesh_uuid: None,
            tessellation_id: None,
        })
    }
}

/// The record indices of the mesh records that no joined mesh collection uses
/// and that no other loss names.
#[derive(Default)]
struct MeshLeftovers {
    entry_names: Vec<u32>,
    guids: Vec<u32>,
    bodies: Vec<u32>,
    texture_tables: Vec<u32>,
    wrappers: Vec<u32>,
    scopes: Vec<u32>,
}

impl MeshLeftovers {
    /// The wrappers and scopes that do not belong to a parsed mesh body. The
    /// mesh or the loss of a body stands for the wrapper and the scope that
    /// the body names back. A scope without a body imports nothing.
    fn unowned(
        bodies: &HashMap<u32, MeshBodyRecord>,
        wrappers: &HashMap<u32, MeshWrapperRecord>,
        scopes: &HashMap<u32, MeshScopeRecord>,
    ) -> Self {
        Self {
            wrappers: wrappers
                .iter()
                .filter(|(index, wrapper)| {
                    bodies
                        .get(&wrapper.body_record_index)
                        .is_none_or(|body| body.wrapper_record_index != **index)
                })
                .map(|(index, _)| *index)
                .collect(),
            scopes: scopes
                .iter()
                .filter(|(index, scope)| {
                    scope.body_records.iter().any(|body| {
                        bodies
                            .get(body)
                            .is_none_or(|body| body.scope_record_index != Some(**index))
                    })
                })
                .map(|(index, _)| *index)
                .collect(),
            ..Self::default()
        }
    }

    /// Take the GUID and entry-name records that neither a joined body nor an
    /// earlier geometry state uses. Returns the container names of the earlier
    /// states, in ascending order.
    fn take_states(
        &mut self,
        parts: &MeshBodyParts<'_>,
        current_guids: &HashSet<u32>,
        operation_guids: &HashSet<u32>,
    ) -> Vec<String> {
        let entry_of = |index: u32| {
            let named = parts.guids.get(&index)?.entry_name_record_index;
            let entry = parts.entry_names.get(&named)?;
            (entry.guid_record_index == index).then_some((named, entry.entry.name()))
        };
        let (mut used_entries, joined_names): (HashSet<_>, HashSet<_>) = current_guids
            .union(operation_guids)
            .filter_map(|index| entry_of(*index))
            .unzip();
        let mut earlier = Vec::new();
        for index in parts.guids.keys().copied() {
            if current_guids.contains(&index) {
                continue;
            }
            match entry_of(index) {
                Some((entry, name))
                    if operation_guids.contains(&index) || !joined_names.contains(name) =>
                {
                    used_entries.insert(entry);
                    earlier.push(name.to_owned());
                }
                _ => self.guids.push(index),
            }
        }
        self.entry_names.extend(
            parts
                .entry_names
                .keys()
                .filter(|index| !used_entries.contains(index)),
        );
        earlier.sort_unstable();
        earlier
    }

    /// One loss for each body and one for each other kind that has leftovers,
    /// with the records in ascending order.
    fn losses(mut self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        for records in [
            &mut self.entry_names,
            &mut self.guids,
            &mut self.bodies,
            &mut self.texture_tables,
            &mut self.wrappers,
            &mut self.scopes,
        ] {
            records.sort_unstable();
        }
        let code = crate::loss::F3dLossCode::MeshRecordUnjoined;
        let mut losses = self
            .bodies
            .iter()
            .map(|index| {
                code.note(format!(
                    "mesh body {index} is in no joined mesh collection, so the design states no mesh for it"
                ))
            })
            .collect::<Vec<_>>();
        for (kind, records, reason) in [
            (
                "entry-name records",
                &self.entry_names,
                "belong to no joined mesh body and to no mesh state of their own",
            ),
            (
                "GUID records",
                &self.guids,
                "belong to no joined mesh body and to no mesh state of their own",
            ),
            (
                "texture tables",
                &self.texture_tables,
                "belong to no joined mesh collection",
            ),
            (
                "wrappers",
                &self.wrappers,
                "name no mesh body that names them back",
            ),
            (
                "feature scopes",
                &self.scopes,
                "list a mesh body that does not name them back",
            ),
        ] {
            if !records.is_empty() {
                losses.push(code.note(format!("mesh {kind} {records:?} {reason}")));
            }
        }
        losses
    }
}

fn mesh_collection_indices(collections: &[MeshCollectionRecord]) -> HashSet<u32> {
    let mut indices = HashSet::new();
    for collection in collections {
        indices.insert(collection.collection.record().record_index());
    }
    indices
}

fn mesh_filename_entries(
    filenames: &[MeshTextureFilenameEntry],
) -> HashMap<String, &MeshTextureFilenameEntry> {
    let mut entries = HashMap::new();
    for entry in filenames {
        entries.insert(entry.resource_guid.as_str().to_ascii_uppercase(), entry);
    }
    entries
}

#[cfg(test)]
fn parse_mesh_design_records<F>(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    source_entry_name: &str,
    entry_for_filename: &mut F,
) -> Result<Vec<DesignMeshFeature>, CodecError>
where
    F: FnMut(&str) -> Result<Option<String>, CodecError>,
{
    let records = IndexedRecordOffsets::build(bytes);
    let primary_frames = design_primary_frames(bytes, meta)?;
    parse_mesh_design_records_with_frames(
        ctx,
        bytes,
        meta,
        source_entry_name,
        &records,
        &primary_frames,
        entry_for_filename,
    )
    .map(|graph| graph.features)
}

fn parse_mesh_design_records_with_frames<F>(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    source_entry_name: &str,
    records: &IndexedRecordOffsets,
    primary_frames: &[DesignPrimaryFrame<'_>],
    entry_for_filename: &mut F,
) -> Result<MeshGraph, CodecError>
where
    F: FnMut(&str) -> Result<Option<String>, CodecError>,
{
    let stream = crate::ids::native_scope(source_entry_name);
    let collection_frames = typed_primary_frames_from(
        primary_frames,
        meta,
        MESH_COLLECTION_TYPE_GUID,
        "mesh-collection",
    )?;
    let mut unread = UnreadMeshRecords::default();
    let mut collections = Vec::new();
    let mut empty_texture_tables = Vec::new();
    for form in unread.parse(collection_frames, "mesh collection", |frame| {
        parse_mesh_collection_record(bytes, meta, frame)
    })? {
        match form {
            MeshCollectionForm::Listed(collection) => collections.push(collection),
            MeshCollectionForm::Empty {
                texture_table_record_index,
            } => empty_texture_tables.push(texture_table_record_index),
        }
    }
    if collections.is_empty() {
        return match unread.0.into_iter().next() {
            Some((_, error)) => Err(error),
            None => Ok(MeshGraph {
                features: Vec::new(),
                unnamed_entries: Vec::new(),
                losses: Vec::new(),
                collections_joined: true,
            }),
        };
    }
    let unread_collection = !unread.0.is_empty();
    let frames = |type_guid, record_kind| {
        typed_primary_frames_from(primary_frames, meta, type_guid, record_kind)
    };
    let entry_names = unique_record_map(
        unread.parse(
            frames(MESH_ENTRY_NAME_TYPE_GUID, "mesh-entry-name")?,
            "mesh entry name",
            |frame| parse_mesh_entry_name_record(bytes, frame),
        )?,
        |record| record.entry.record().record_index(),
        "mesh-entry-name",
    )?;
    let guids = unique_record_map(
        unread.parse(
            frames(MESH_GUID_TYPE_GUID, "mesh-GUID")?,
            "mesh GUID",
            |frame| parse_mesh_guid_record(bytes, frame),
        )?,
        |record| record.guid.record().record_index(),
        "mesh-GUID",
    )?;
    let mut bodies = unique_record_map(
        unread.parse(
            frames(MESH_BODY_TYPE_GUID, "mesh-body")?,
            "mesh body",
            |frame| parse_mesh_body_record(ctx, bytes, frame),
        )?,
        |record| record.placement.record().record_index(),
        "mesh-body",
    )?;
    let collection_record_indices = mesh_collection_indices(&collections);
    let mut texture_tables = unique_record_map(
        unread.parse(
            frames(MESH_TEXTURE_TABLE_TYPE_GUID, "mesh-texture-table")?,
            "mesh texture table",
            |frame| parse_mesh_texture_table_record(bytes, frame),
        )?,
        |record| record.identity.record_index(),
        "mesh-texture-table",
    )?;
    for index in empty_texture_tables {
        texture_tables.remove(&index);
    }
    let wrappers = unique_record_map(
        unread.parse(
            frames(MESH_WRAPPER_TYPE_GUID, "mesh-wrapper")?,
            "mesh wrapper",
            |frame| parse_mesh_wrapper_record(bytes, frame),
        )?,
        |record| record.identity.record_index(),
        "mesh-wrapper",
    )?;
    let import_scope_frames = frames(MESH_FEATURE_SCOPE_TYPE_GUID, "mesh-feature-scope")?;
    let import_scopes = import_scope_frames
        .iter()
        .map(|frame| frame.entity_id)
        .collect::<HashSet<_>>();
    let mut scopes = unique_record_map(
        unread.parse(import_scope_frames, "mesh feature scope", |frame| {
            parse_mesh_scope_record(bytes, meta, records, frame)
        })?,
        |record| record.scope.record().record_index(),
        "mesh-feature-scope",
    )?;
    let states = unique_record_map(
        unread.parse(
            frames(MESH_SCENE_STATE_TYPE_GUID, "mesh-scene-state")?,
            "mesh Scene state",
            |frame| parse_mesh_scene_state_record(bytes, frame),
        )?,
        |record| record.record().record_index(),
        "mesh-scene-state",
    )?;
    let body_states = unique_record_map(
        unread.parse(
            frames(MESH_BODY_SCENE_STATE_TYPE_GUID, "mesh-body-scene-state")?,
            "mesh body Scene state",
            |frame| parse_mesh_scene_state_record(bytes, frame),
        )?,
        |record| record.record().record_index(),
        "mesh-body-scene-state",
    )?;
    let scene_nodes = unique_record_map(
        unread.parse(
            frames(SCENE_NODE_TYPE_GUID, "mesh-scene-node")?,
            "mesh Scene node",
            |frame| parse_scene_node_record(bytes, frame),
        )?,
        |record| record.node.record_index(),
        "mesh-scene-node",
    )?;
    let scene_auxiliary_frames = typed_frame_map(
        frames(SCENE_AUXILIARY_TYPE_GUID, "mesh-scene-auxiliary")?,
        "mesh-scene-auxiliary",
    )?;
    let filename_frames = typed_frame_map(
        typed_primary_frames_from(
            primary_frames,
            meta,
            MESH_TEXTURE_FILENAME_TYPE_GUID,
            "mesh-texture-filename",
        )?,
        "mesh-texture-filename",
    )?;
    let owner_records = unread
        .parse(
            frames(MESH_COLLECTION_OWNER_TYPE_GUID, "mesh-collection-owner")?,
            "mesh collection owner",
            |frame| parse_mesh_collection_owner_record(ctx, bytes, frame),
        )?
        .into_iter()
        .flatten()
        .filter(|owner| collection_record_indices.contains(&owner.collection_record_index))
        .collect::<Vec<_>>();
    let mut collection_owners = unique_record_map(
        owner_records,
        |record| record.owner.record().record_index(),
        "mesh-collection-owner",
    )?;
    let mut body_owner_candidates = typed_primary_frames_from(
        primary_frames,
        meta,
        MESH_BODY_OWNER_TYPE_GUID,
        "mesh-body-owner",
    )?;
    body_owner_candidates.extend(typed_primary_frames_from(
        primary_frames,
        meta,
        MESH_BODY_OWNER_ALTERNATE_TYPE_GUID,
        "mesh-body-owner",
    )?);
    let body_owner_frames = typed_frame_map(body_owner_candidates, "mesh-body-owner")?;

    let operation_context = MeshOperationContext {
        bytes,
        records,
        scopes: typed_frame_map(
            typed_primary_frames_from(
                primary_frames,
                meta,
                MESH_CUT_SCOPE_TYPE_GUID,
                "mesh-cut-scope",
            )?,
            "mesh-cut-scope",
        )?,
        groups: typed_frame_map(
            typed_primary_frames_from(
                primary_frames,
                meta,
                MESH_OPERATION_GROUP_TYPE_GUID,
                "mesh-operation-group",
            )?,
            "mesh-operation-group",
        )?,
        members: typed_frame_map(
            typed_primary_frames_from(
                primary_frames,
                meta,
                MESH_OPERATION_MEMBER_TYPE_GUID,
                "mesh-operation-member",
            )?,
            "mesh-operation-member",
        )?,
    };
    let state_scopes = mesh_state_scopes(bytes, primary_frames, &guids);
    let mut leftovers = MeshLeftovers::unowned(&bodies, &wrappers, &scopes);
    let mut current_guids = HashSet::new();
    let mut operation_guids = HashSet::new();
    let mut parts = MeshBodyParts {
        bytes,
        guids,
        entry_names,
        wrappers,
        scene_nodes,
        states,
        body_states,
        scene_auxiliary_frames,
        body_owner_frames,
        state_scopes,
    };
    let mut features = Vec::new();
    let mut failures = Vec::new();
    let mut losses = Vec::new();
    let mut unresolved_textures = BTreeSet::new();
    for collection in collections {
        let collection_index = collection.collection.record().record_index();
        let joined = (|| {
            let stream_error = |invariant| malformed_mesh_graph(&stream, invariant);
            let mut scope_indices = Vec::new();
            let mut collection_bodies = HashSet::new();
            for body_index in &collection.body_records {
                if !collection_bodies.insert(*body_index) {
                    return Err(stream_error("collection body references are unique"));
                }
                let Some(body) = bodies.get(body_index) else {
                    continue;
                };
                if body.collection_record_index != collection_index {
                    return Err(stream_error(
                        "each collection body references its collection",
                    ));
                }
                if let Some(scope_index) = body.scope_record_index.filter(|index| {
                    import_scopes.contains(&u64::from(*index)) && !scope_indices.contains(index)
                }) {
                    scope_indices.push(scope_index);
                }
            }
            let mut scope_ordinals = HashMap::new();
            let mut selected_scopes = Vec::new();
            for scope_index in scope_indices {
                let scope = scopes.remove(&scope_index).ok_or_else(|| {
                    stream_error("each collection body references an unused mesh scope")
                })?;
                for (ordinal, body_index) in scope.body_records.iter().enumerate() {
                    if bodies.get(body_index).is_some_and(|body| {
                        body.scope_record_index != Some(scope_index)
                            || body.collection_record_index != collection_index
                    }) {
                        return Err(stream_error(
                            "each scope body points back to its scope and collection",
                        ));
                    }
                    if collection_bodies.contains(body_index)
                        && scope_ordinals
                            .insert(
                                *body_index,
                                u32::try_from(ordinal)
                                    .map_err(|_| stream_error("scope body ordinal fits u32"))?,
                            )
                            .is_some()
                    {
                        return Err(stream_error("scope body references are unique"));
                    }
                }
                selected_scopes.push(scope);
            }
            if collection.body_records.iter().any(|index| {
                !scope_ordinals.contains_key(index)
                    && bodies
                        .get(index)
                        .and_then(|body| body.scope_record_index)
                        .is_some_and(|scope| import_scopes.contains(&u64::from(scope)))
            }) {
                return Err(stream_error(
                    "each mesh scope lists the bodies that name it",
                ));
            }
            let scope_offset = selected_scopes.first().map_or_else(
                || collection.collection.record().byte_offset(),
                |scope| scope.scope.record().byte_offset(),
            );
            let texture_table = texture_tables
                .remove(&collection.texture_table_record_index)
                .ok_or_else(|| {
                    stream_error("a mesh texture table belongs to exactly one mesh collection")
                })?;
            let collection_owner = collection_owners
                .remove(&collection.owner_record_index)
                .filter(|owner| {
                    owner.collection_record_index == collection.collection.record().record_index()
                })
                .ok_or_else(|| {
                    stream_error(
                        "each mesh collection has one unused owner with a reciprocal backlink",
                    )
                })?;

            let mut filename_entries = mesh_filename_entries(&texture_table.filenames);
            let mut textures = Vec::new();
            let mut external_files = Vec::new();
            for flag in &texture_table.flags {
                let filename_entry = filename_entries
                    .remove(&flag.resource_guid.as_str().to_ascii_uppercase())
                    .ok_or_else(|| {
                        stream_error("texture flag and filename maps have identical GUID keys")
                    })?;
                let filename_frame = filename_frames
                    .get(&filename_entry.filename_record_index)
                    .copied()
                    .ok_or_else(|| {
                        stream_error("each texture filename reference targets a filename record")
                    })?;
                let (filename_record, stored_name) =
                    parse_mesh_texture_filename_record(bytes, filename_frame)?;
                let archive_entry_name = entry_for_filename(&stored_name)?;
                let (filename, asset) = if let Some(entry) = &archive_entry_name {
                    (stored_name, crate::ids::neutral_asset_id(entry))
                } else {
                    let external = external_texture(source_entry_name, &stored_name);
                    external_files.push(stored_name);
                    external
                };
                textures.push(DesignMeshTextureResource {
                    ordinal: flag.ordinal,
                    resource_guid: flag.resource_guid.clone(),
                    flags: flag.value,
                    filename_ordinal: filename_entry.ordinal,
                    file: crate::records::mesh::DesignMeshTextureFile::new(
                        filename_record,
                        filename,
                        archive_entry_name,
                    )
                    .map_err(|message| malformed_mesh_graph(&stream, &message))?,
                    asset,
                });
            }
            if !filename_entries.is_empty() {
                return Err(stream_error(
                    "texture flag and filename maps have identical GUID keys",
                ));
            }

            settle_received_bodies(&collection, &mut bodies);
            let mut feature_bodies = Vec::new();
            let mut unjoined_bodies = Vec::new();
            let mut body_failures = Vec::new();
            for (ordinal, body_index) in collection.body_records.iter().enumerate() {
                let body = bodies
                    .remove(body_index)
                    .ok_or_else(|| {
                        stream_error("each collection body reference targets one unused mesh body")
                    })
                    .and_then(|body| {
                        parts.join(&stream, body, scope_ordinals.get(body_index).copied())
                    });
                match body {
                    Ok(body) => {
                        current_guids.insert(body.guid.record().record_index());
                        feature_bodies.push(body);
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        unjoined_bodies.push(DesignMeshUnjoinedBody {
                            collection_ordinal: u32::try_from(ordinal)
                                .map_err(|_| stream_error("collection body ordinal fits u32"))?,
                            record_index: *body_index,
                        });
                        body_failures.push((*body_index, error));
                    }
                }
            }
            if feature_bodies.is_empty() {
                if let Some((_, error)) = body_failures.into_iter().next() {
                    return Err(error);
                }
                return Err(stream_error("a mesh collection lists a body"));
            }
            for (body_index, error) in body_failures {
                losses.push(crate::loss::F3dLossCode::MeshBodyUnjoined.note(format!(
                    "mesh body {body_index}, which mesh collection {collection_index} lists, transfers no mesh: {error}"
                )));
            }
            let joined_bodies = feature_bodies
                .iter()
                .map(|body| body.placement.record().record_index())
                .collect::<HashSet<_>>();
            let selected_scopes = selected_scopes
                .into_iter()
                .map(|listed| {
                    let mut scope = listed.scope;
                    scope.absent_body_records = listed.body_records;
                    scope
                        .absent_body_records
                        .retain(|index| !joined_bodies.contains(index));
                    scope
                })
                .collect();
            let mut operation_bodies = Vec::new();
            let mut candidates = bodies
                .iter()
                .filter_map(|(index, body)| {
                    (body.collection_record_index == collection_index).then_some(*index)
                })
                .collect::<Vec<_>>();
            candidates.sort_unstable();
            for body_index in candidates {
                let relation = mesh_operation_relation(
                    &operation_context,
                    &bodies[&body_index],
                    &parts.guids,
                    &parts.entry_names,
                );
                let relation = match relation {
                    Ok(Some(relation)) => relation,
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Ok(None) | Err(_) => continue,
                };
                let body = bodies
                    .remove(&body_index)
                    .ok_or_else(|| stream_error("operation body is unique"))?;
                let body = match parts.join(&stream, body, None) {
                    Ok(body) => body,
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        losses.push(crate::loss::F3dLossCode::MeshRecordUnjoined.note(format!(
                            "mesh body {body_index}, which a mesh operation made and no mesh collection lists, does not join its records: {error}"
                        )));
                        continue;
                    }
                };
                operation_guids.insert(body.guid.record().record_index());
                operation_bodies.push(DesignMeshOperationBody {
                    scope: relation.scope,
                    group: relation.group,
                    member: relation.member,
                    scope_group_reference_offset: relation.scope_group_reference_offset,
                    group_member_reference_offset: relation.group_member_reference_offset,
                    member_body_reference_offset: relation.member_body_reference_offset,
                    inputs: relation.inputs,
                    body,
                });
            }
            let scope_offset = usize::try_from(scope_offset).map_err(|_| {
                stream_error("mesh feature scope byte offsets fit the platform address domain")
            })?;
            let mut feature = DesignMeshFeature::new(
                mesh_feature_id(&stream, scope_offset),
                selected_scopes,
                collection.collection,
                DesignMeshTextureTable::new(texture_table.identity, textures).map_err(|error| {
                    match error {
                        CodecError::Malformed(message) => malformed_mesh_graph(&stream, &message),
                        other => other,
                    }
                })?,
                collection_owner.owner,
                feature_bodies,
                unjoined_bodies,
            )
            .map_err(|message| malformed_mesh_graph(&stream, &message))?;
            feature.operation_bodies = operation_bodies;
            Ok((feature, external_files))
        })();
        match joined {
            Ok((feature, external_files)) => {
                features.push(feature);
                unresolved_textures.extend(external_files);
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => failures.push((collection_index, error)),
        }
    }
    if features.is_empty() {
        let unread = unread.0.into_iter().map(|(_, error)| error);
        return Err(unread
            .chain(failures.into_iter().map(|(_, error)| error))
            .next()
            .unwrap_or_else(|| {
                malformed_mesh_graph(&stream, "a mesh collection joins its bodies")
            }));
    }
    if !unresolved_textures.is_empty() {
        let known = || unresolved_textures.iter().map(String::as_str);
        let names = known()
            .map(|path| crate::xref::message_name(path, known()))
            .collect::<Vec<_>>();
        losses.push(crate::loss::F3dLossCode::MeshTextureUnresolved.note(format!(
            "the archive has no single readable image for the mesh texture file(s) {}; the meshes keep the names as external images",
            names.join(", ")
        )));
    }
    let collections_joined = !unread_collection && failures.is_empty();
    for (collection_index, error) in failures {
        losses.push(crate::loss::F3dLossCode::MeshBodyUnjoined.note(format!(
            "mesh collection {collection_index} transfers no mesh: {error}"
        )));
    }
    for (kind, error) in unread.0 {
        losses.push(crate::loss::F3dLossCode::MeshRecordUnjoined.note(format!(
            "a {kind} record does not parse and stays in the native stream: {error}"
        )));
    }
    leftovers.bodies = bodies.into_keys().collect();
    leftovers.texture_tables = texture_tables.into_keys().collect();
    let unnamed_entries = leftovers.take_states(&parts, &current_guids, &operation_guids);
    losses.extend(leftovers.losses());
    Ok(MeshGraph {
        features,
        unnamed_entries,
        losses,
        collections_joined,
    })
}

fn decode_mesh_design_records(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<(Vec<MeshGraph>, bool), CodecError> {
    let mut out = Vec::new();
    let mut complete = true;
    let mut saw_stream = false;
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        saw_stream = true;
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            complete = false;
            continue;
        };
        let mut entry_for_filename = |filename: &str| {
            Ok(crate::design::decode::image::image_entry(scan, filename)?
                .map(|(entry, _)| entry.to_owned()))
        };
        let records = scan.design_record_offsets(&entry.name)?;
        let primary_frames = scan_design_primary_frames(scan, &entry.name, &meta)?;
        let graph = parse_mesh_design_records_with_frames(
            ctx,
            scan.entry_bytes(&entry.name)?,
            &meta,
            &entry.name,
            &records,
            &primary_frames,
            &mut entry_for_filename,
        )?;
        out.push(graph);
    }
    Ok((out, complete && saw_stream))
}

pub(crate) fn mesh_wrapper_tail_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features
        .iter()
        .flat_map(DesignMeshFeature::all_bodies)
        .filter_map(|body| {
            body.wrapper_opaque_tail.as_ref()?;
            Some(
                crate::loss::F3dLossCode::MeshWrapperBytesUninterpreted.note(format!(
                    "mesh-wrapper record {} retains its uninterpreted tail",
                    body.wrapper_record.record_index(),
                )),
            )
        })
}

pub(crate) fn mesh_owner_frame_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features.iter().filter_map(|feature| {
        let frame = feature.collection_owner.native_frame()?;
        if frames::is_component_aggregate(frame.as_ref()) {
            return None;
        }
        Some(
            crate::loss::F3dLossCode::MeshOwnerBytesUninterpreted.note(format!(
                "mesh collection owner {} retains its frame with uninterpreted bytes",
                feature.collection_owner.record().record_index(),
            )),
        )
    })
}

pub(crate) fn mesh_body_frame_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features
        .iter()
        .flat_map(DesignMeshFeature::all_bodies)
        .filter_map(|body| {
            body.placement.native_frame()?;
            if matches!(body.words, DesignMeshBodyWords::Received { .. }) {
                return None;
            }
            Some(
                crate::loss::F3dLossCode::MeshBodyBytesUninterpreted.note(format!(
                    "mesh-body record {} retains its frame with uninterpreted bytes",
                    body.placement.record().record_index(),
                )),
            )
        })
}

pub(crate) fn mesh_scope_prefix_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features
        .iter()
        .flat_map(DesignMeshFeature::scopes)
        .filter_map(|scope| {
            let word = scope.flagged_word()?;
            Some(
                crate::loss::F3dLossCode::MeshScopePrefixUninterpreted.note(format!(
                    "mesh feature scope {} stores prefix word {word}; the native record retains it",
                    scope.record().record_index(),
                )),
            )
        })
}

pub(crate) fn mesh_guid_byte_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features
        .iter()
        .flat_map(DesignMeshFeature::all_bodies)
        .filter_map(|body| {
            let bytes = body.guid.opaque_run()?;
            Some(
                crate::loss::F3dLossCode::MeshGuidBytesUninterpreted.note(format!(
                    "mesh-GUID record {} stores bytes 21 through 31 `{}` with no settled meaning; \
                 the native mesh-GUID record keeps them",
                    body.guid.record().record_index(),
                    cadmpeg_ir::native::bytes::NativeBytes::from(&bytes[..]),
                )),
            )
        })
}

pub(crate) fn mesh_component_flag_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features.iter().flat_map(DesignMeshFeature::all_bodies).flat_map(|body| {
        body.split_streams
            .iter()
            .filter(|stream| stream.component_flag)
            .map(|stream| {
                crate::loss::F3dLossCode::MeshComponentFlagUninterpreted.note(format!(
                    "mesh body {} stream {} reads a payload flagged Z: true as unflagged f32 components; the native record retains the flag",
                    body.placement.record().record_index(), stream.name
                ))
            })
    })
}

pub(crate) fn mesh_operation_record_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features.iter().flat_map(|feature| &feature.operation_bodies).map(|operation| {
        crate::loss::F3dLossCode::MeshOperationRecordsNative.note(format!(
            "mesh operation scope {} retains its source records and input GUID links in the native record",
            operation.scope.record.record_index()
        ))
    })
}

pub(crate) fn mesh_face_group_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    features.iter().flat_map(DesignMeshFeature::all_bodies).filter_map(|body| {
        let groups = body.face_group_metadata.as_ref()?;
        let unused = groups.entries.iter().filter(|entry| entry.unused).count();
        (groups.declared_count != 1 || unused != 0).then(|| {
            crate::loss::F3dLossCode::MeshFaceGroupsAssumed.note(format!(
                "mesh body {} stores {} in registry field 9 and {unused} face group(s) that no triangle selects; its {} face-group entries and triangle selectors give the partition, and the native record retains all of them",
                body.placement.record().record_index(), groups.declared_count, groups.entries.len()
            ))
        })
    })
}

pub(crate) fn mesh_word_losses(
    features: &[DesignMeshFeature],
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
    let bodies = features
        .iter()
        .flat_map(DesignMeshFeature::all_bodies)
        .filter(|body| !matches!(body.words, DesignMeshBodyWords::Received { .. }))
        .map(|body| {
            crate::loss::F3dLossCode::MeshBodyWordsNative.note(format!(
                "mesh body {} retains its uninterpreted prefix words in the native record",
                body.placement.record().record_index()
            ))
        });
    let collections = features.iter().filter(|feature| feature.collection().flagged_data.is_some()).map(|feature| {
        crate::loss::F3dLossCode::MeshCollectionWordsNative.note(format!(
            "mesh collection {} retains its uninterpreted flagged word and entries in the native record",
            feature.collection().record().record_index()
        ))
    });
    bodies.chain(collections)
}

fn flatten_mesh_features(design_records: Vec<Vec<DesignMeshFeature>>) -> Vec<DesignMeshFeature> {
    design_records.into_iter().flatten().collect()
}

fn mesh_feature_id(stream: &str, offset: usize) -> String {
    format!("{stream}:design-mesh-feature#{offset}")
}

fn resolve_mesh_bodies(
    records: &[Vec<DesignMeshFeature>],
    entry_name: &str,
    fusion_uuid: &str,
) -> Option<Vec<(usize, usize, usize)>> {
    let mut joined = Vec::new();
    let mut body_ids = HashSet::new();
    let mut guid_record = None;
    for (design_ordinal, design) in records.iter().enumerate() {
        for (feature_ordinal, feature) in design.iter().enumerate() {
            for (body_ordinal, body) in feature.bodies().iter().enumerate() {
                if body.tessellation_id.is_none()
                    && body.entry.name() == entry_name
                    && body.guid.value().eq_ignore_ascii_case(fusion_uuid)
                {
                    let stream = crate::ids::native_stream(&feature.id)
                        .unwrap_or(crate::ids::DEFAULT_STREAM);
                    let guid = (stream, body.guid.record().record_index());
                    if *guid_record.get_or_insert(guid) != guid
                        || !body_ids.insert((stream, body.placement.record().record_index()))
                    {
                        return None;
                    }
                    joined.push((design_ordinal, feature_ordinal, body_ordinal));
                }
            }
        }
    }
    Some(joined)
}

fn mesh_body_count(features: &[DesignMeshFeature]) -> usize {
    features
        .iter()
        .map(|feature| feature.bodies().len() + feature.unjoined_bodies().len())
        .sum()
}

/// Decode mesh containers and join each to its Design body records.
pub(crate) fn decode_mesh_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<MeshDecode, CodecError> {
    let (graphs, inventory_complete) = decode_mesh_design_records(ctx, scan)?;
    let mut design_records = Vec::new();
    let mut unnamed_entries = Vec::new();
    let mut losses = Vec::new();
    let mut collections_joined = true;
    for graph in graphs {
        design_records.push(graph.features);
        unnamed_entries.extend(graph.unnamed_entries);
        losses.extend(graph.losses);
        collections_joined &= graph.collections_joined;
    }
    let mut outcomes = Vec::new();
    for entry in crate::container::paramesh_entries(scan) {
        let container = match scan
            .entry_bytes(&entry.name)
            .and_then(|bytes| decode_mesh_container(ctx, bytes))
        {
            Ok(container) => container,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                outcomes.push(MeshContainerOutcome::Failed {
                    entry_name: entry.name.clone(),
                    error,
                });
                continue;
            }
        };
        let name = &entry.name;
        let base = name.rsplit('/').next().unwrap_or(name);
        let Some(joined) = resolve_mesh_bodies(&design_records, base, &container.fusion_uuid)
            .filter(|joined| !joined.is_empty())
        else {
            outcomes.push(MeshContainerOutcome::Unjoined {
                entry_name: entry.name.clone(),
            });
            continue;
        };
        let mut first = Some(container);
        for (design_ordinal, feature_ordinal, body_ordinal) in joined {
            let body_byte_offset = design_records[design_ordinal][feature_ordinal]
                .body_at(body_ordinal)
                .ok_or_else(|| CodecError::malformed("F3D joined mesh body index is invalid"))?
                .placement
                .record()
                .byte_offset();
            let container = match first.take() {
                Some(container) => container,
                None => match scan
                    .entry_bytes(&entry.name)
                    .and_then(|bytes| decode_mesh_container(ctx, bytes))
                {
                    Ok(container) => container,
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        outcomes.push(MeshContainerOutcome::Unplaced {
                            entry_name: entry.name.clone(),
                            body_id: mesh_body_id(&entry.name, body_byte_offset),
                            error,
                        });
                        continue;
                    }
                },
            };
            let body = design_records[design_ordinal][feature_ordinal]
                .body_at_mut(body_ordinal)
                .ok_or_else(|| CodecError::malformed("F3D joined mesh body index is invalid"))?;
            body.container_mesh_uuid = Some(container.mesh_uuid.clone());
            body.split_streams.clone_from(&container.split_streams);
            body.face_group_metadata
                .clone_from(&container.face_group_metadata);
            let body = design_records[design_ordinal][feature_ordinal]
                .body_at(body_ordinal)
                .ok_or_else(|| CodecError::malformed("F3D joined mesh body index is invalid"))?;
            let projected = match MeshBody::from_container(
                &entry.name,
                body_byte_offset,
                body.placement.transform(),
                container,
            ) {
                Ok(projected) => projected,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    outcomes.push(MeshContainerOutcome::Unplaced {
                        entry_name: entry.name.clone(),
                        body_id: mesh_body_id(&entry.name, body_byte_offset),
                        error,
                    });
                    continue;
                }
            };
            design_records[design_ordinal][feature_ordinal]
                .body_at_mut(body_ordinal)
                .ok_or_else(|| CodecError::malformed("F3D joined mesh body index is invalid"))?
                .tessellation_id = Some(projected.tessellation.id.as_str().to_owned());
            outcomes.push(MeshContainerOutcome::Joined(Box::new(projected)));
        }
    }
    for body in design_records
        .iter()
        .flatten()
        .flat_map(crate::records::mesh::DesignMeshFeature::bodies)
        .filter(|body| body.tessellation_id.is_none())
    {
        outcomes.push(MeshContainerOutcome::Missing {
            entry_name: body.entry.name().to_owned(),
        });
    }
    let stored = crate::container::paramesh_entries(scan)
        .map(|entry| entry.name.rsplit('/').next().unwrap_or(&entry.name))
        .collect::<HashSet<_>>();
    for entry_name in unnamed_entries {
        if !stored.contains(entry_name.as_str()) {
            outcomes.push(MeshContainerOutcome::Missing { entry_name });
        }
    }
    let features = flatten_mesh_features(design_records);
    let body_count = (inventory_complete && collections_joined).then(|| mesh_body_count(&features));
    let joined = collections_joined
        && features
            .iter()
            .all(|feature| feature.unjoined_bodies().is_empty());
    Ok(MeshDecode {
        body_count,
        joined,
        losses,
        outcomes,
        features,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_core::serde_erase::json;

    mod body_forms;
    mod channels;
    mod collection;
    mod frames;
    mod losses;
    mod owner;
    mod placement;
    mod validation;
    use super::{
        parse_mesh_scene_state_record, parse_mesh_texture_table_record, parse_mesh_wrapper_record,
        parse_scene_node_record, resolve_mesh_bodies, MeshBody, COMMON_DATA_MODULE,
        DATA_MODEL_MODULE, FUSION_MODULE, MATRIX_BYTES, MESH_BODY_BASE_TYPE_GUID,
        MESH_BODY_OWNER_BASE_TYPE_GUID, MESH_BODY_OWNER_TYPE_GUID, MESH_BODY_OWNER_TYPE_VERSION,
        MESH_BODY_TYPE_GUID, MESH_BODY_TYPE_VERSION, MESH_COLLECTION_BASE_BASE_TYPE_GUID,
        MESH_COLLECTION_BASE_TYPE_GUID, MESH_COLLECTION_BASE_TYPE_VERSION,
        MESH_COLLECTION_OWNER_BASE_TYPE_GUID, MESH_COLLECTION_OWNER_TYPE_GUID,
        MESH_COLLECTION_OWNER_TYPE_VERSIONS, MESH_COLLECTION_TYPE_GUID,
        MESH_COLLECTION_TYPE_VERSION, MESH_ENTRY_NAME_BASE_TYPE_GUID, MESH_ENTRY_NAME_TYPE_GUID,
        MESH_ENTRY_NAME_TYPE_VERSION, MESH_FEATURE_SCOPE_BASE_TYPE_GUID,
        MESH_FEATURE_SCOPE_TYPE_GUID, MESH_FEATURE_SCOPE_TYPE_VERSION, MESH_GUID_BASE_TYPE_GUID,
        MESH_GUID_TYPE_GUID, MESH_GUID_TYPE_VERSION, MESH_SCENE_STATE_BASE_TYPE_GUID,
        MESH_SCENE_STATE_TYPE_GUID, MESH_SCENE_STATE_TYPE_VERSION,
        MESH_SCOPE_BASE_RECORD_BASE_TYPE_GUID, MESH_SCOPE_BASE_RECORD_TYPE_GUID,
        MESH_SCOPE_BASE_RECORD_TYPE_VERSION, MESH_TEXTURE_FILENAME_BASE_TYPE_GUID,
        MESH_TEXTURE_FILENAME_TYPE_GUID, MESH_TEXTURE_FILENAME_TYPE_VERSION,
        MESH_TEXTURE_TABLE_BASE_TYPE_GUID, MESH_TEXTURE_TABLE_TYPE_GUID,
        MESH_TEXTURE_TABLE_TYPE_VERSION, MESH_WRAPPER_BASE_TYPE_GUID, MESH_WRAPPER_TYPE_GUID,
        MESH_WRAPPER_TYPE_VERSION, PARAMESH_MODULE, SAME_SEGMENT_REFERENCE_BYTES,
        SCENE_AUXILIARY_BASE_TYPE_GUID, SCENE_AUXILIARY_TYPE_GUID, SCENE_AUXILIARY_TYPE_VERSION,
        SCENE_MODULE, SCENE_NODE_BASE_TYPE_GUID, SCENE_NODE_TYPE_GUID, SCENE_NODE_TYPE_VERSION,
    };
    use crate::design::decode::meta::{typed_primary_frames, TypedPrimaryFrame};
    use crate::design::test_support::{design_type, primary_record};
    use crate::layout::{
        paramesh_collection_owner_backlink_prefix as collection_owner,
        paramesh_collection_owner_v17 as collection_owner_v17,
        paramesh_collection_owner_v21 as collection_owner_v21,
        paramesh_mesh_body_join_prefix as mesh_body,
        paramesh_mesh_collection_base_prefix as mesh_collection_base,
        paramesh_mesh_collection_prefix as mesh_collection, paramesh_scene_node as scene_node,
        paramesh_scene_node_placed as placed_scene_node,
        paramesh_texture_table_prefix as texture_table,
    };
    use crate::metastream::MetaStream;
    use crate::paramesh::MeshContainer;
    use crate::records::entity_header::SegmentTypeData;
    use crate::test_support::{lp_ascii, lp_utf16};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::units::UnitVector3;

    /// The first segment type that `meta` registers under `type_guid`.
    #[track_caller]
    fn registered_type<'a>(meta: &'a MetaStream, type_guid: &str) -> &'a SegmentTypeData {
        meta.types
            .iter()
            .find(|ty| ty.type_guid.as_str().eq_ignore_ascii_case(type_guid))
            .expect(type_guid)
    }

    #[track_caller]
    fn registered_type_mut<'a>(
        meta: &'a mut MetaStream,
        type_guid: &str,
    ) -> &'a mut SegmentTypeData {
        meta.types
            .iter_mut()
            .find(|ty| ty.type_guid.as_str().eq_ignore_ascii_case(type_guid))
            .expect(type_guid)
    }

    fn parse_mesh_design_records<F>(
        bytes: &[u8],
        meta: &crate::metastream::MetaStream,
        source_entry_name: &str,
        entry_for_filename: &mut F,
    ) -> Result<Vec<crate::records::mesh::DesignMeshFeature>, CodecError>
    where
        F: FnMut(&str) -> Result<Option<String>, CodecError>,
    {
        crate::test_support::with_decode_context(|ctx| {
            super::parse_mesh_design_records(
                ctx,
                bytes,
                meta,
                source_entry_name,
                entry_for_filename,
            )
        })
    }

    fn parse_mesh_collection_owner_record(
        bytes: &[u8],
        frame: TypedPrimaryFrame<'_>,
    ) -> Result<Option<super::MeshCollectionOwnerRecord>, CodecError> {
        crate::test_support::with_decode_context(|ctx| {
            super::parse_mesh_collection_owner_record(ctx, bytes, frame)
        })
    }

    fn matrix(cells: [f64; 16]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(MATRIX_BYTES);
        for value in cells {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn push_indexed_header(bytes: &mut Vec<u8>, class_tag: u32, record_index: u32) {
        let class_tag = class_tag.to_string();
        assert_eq!(class_tag.len(), 3);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(class_tag.as_bytes());
        bytes.extend_from_slice(&record_index.to_le_bytes());
    }

    fn put_reference(bytes: &mut [u8], at: usize, target: u32) {
        bytes[at] = 1;
        bytes[at + 1..at + 9].copy_from_slice(&u64::from(target).to_le_bytes());
        bytes[at + 9..at + 11].copy_from_slice(&[0, 0]);
    }

    fn push_reference(bytes: &mut Vec<u8>, target: u32) {
        let at = bytes.len();
        bytes.resize(at + SAME_SEGMENT_REFERENCE_BYTES, 0);
        put_reference(bytes, at, target);
    }

    fn mesh_entry_record(
        class_tag: u32,
        record_index: u32,
        guid_record_index: u32,
        entry_name: &str,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 10]);
        push_reference(&mut bytes, guid_record_index);
        lp_utf16(&mut bytes, entry_name);
        bytes
    }

    fn mesh_guid_record(
        class_tag: u32,
        record_index: u32,
        entry_name_record_index: u32,
        fusion_uuid: &str,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 21]);
        lp_ascii(&mut bytes, fusion_uuid);
        push_reference(&mut bytes, entry_name_record_index);
        bytes.extend_from_slice(&[0; 4]);
        bytes
    }

    #[allow(clippy::too_many_arguments)] // One argument per serialized body-graph reference.
    fn mesh_body_record(
        class_tag: u32,
        record_index: u32,
        guid_record_index: u32,
        scope_record_index: u32,
        wrapper_record_index: u32,
        owner_record_index: u32,
        scene_node_record_index: u32,
        collection_record_index: u32,
    ) -> Vec<u8> {
        let identity = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.resize(600, 0);
        bytes[mesh_body::FIRST_TRANSFORM..mesh_body::FIRST_TRANSFORM + MATRIX_BYTES]
            .copy_from_slice(&matrix(identity));
        bytes[mesh_body::SECOND_TRANSFORM..mesh_body::SECOND_TRANSFORM + MATRIX_BYTES]
            .copy_from_slice(&matrix(identity));
        put_reference(
            &mut bytes,
            mesh_body::FEATURE_SCOPE_REFERENCE,
            scope_record_index,
        );
        put_reference(
            &mut bytes,
            mesh_body::WRAPPER_REFERENCE,
            wrapper_record_index,
        );
        put_reference(
            &mut bytes,
            mesh_body::BODY_OWNER_REFERENCE,
            owner_record_index,
        );
        put_reference(
            &mut bytes,
            mesh_body::CONTAINER_GUID_REFERENCE,
            guid_record_index,
        );
        put_reference(
            &mut bytes,
            mesh_body::SCENE_NODE_REFERENCE,
            scene_node_record_index,
        );
        let tail_at = bytes.len() - SAME_SEGMENT_REFERENCE_BYTES;
        put_reference(&mut bytes, tail_at, collection_record_index);
        bytes
    }

    fn push_scene_footer(bytes: &mut Vec<u8>) {
        bytes.push(1);
        for index in 0..49 {
            bytes.push(match index {
                6 | 14 | 22 | 30 | 38 | 46 => 0xef,
                31 | 39 | 47 => 0x7f,
                48 => 0x01,
                _ => 0xff,
            });
        }
    }

    /// Prefix and owner forms of a mesh collection.
    #[derive(Clone, Copy)]
    enum CollectionForm {
        Plain,
        /// A zero u32 before the owner reference.
        OwnerGap,
        /// Flag byte `01` at offset 20 and this u32 at offset 25.
        Flagged(u32),
    }

    fn mesh_collection_record(
        class_tag: u32,
        base_class_tag: u32,
        record_index: u32,
        texture_table_record_index: u32,
        body_record_indices: &[u32],
        owner_record_index: u32,
        form: CollectionForm,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(u8::from(matches!(form, CollectionForm::Flagged(_))));
        bytes.extend_from_slice(
            &match form {
                CollectionForm::Flagged(_) => 0u32,
                CollectionForm::Plain | CollectionForm::OwnerGap => {
                    u32::try_from(body_record_indices.len()).expect("fixture value fits u32")
                }
            }
            .to_le_bytes(),
        );
        if let CollectionForm::Flagged(word) = form {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&[1, 1]);
        push_reference(&mut bytes, texture_table_record_index);
        push_indexed_header(&mut bytes, base_class_tag, record_index);
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(
            &(u32::try_from(body_record_indices.len()).expect("fixture value fits u32"))
                .to_le_bytes(),
        );
        for body in body_record_indices {
            push_reference(&mut bytes, *body);
        }
        if matches!(form, CollectionForm::OwnerGap) {
            bytes.extend_from_slice(&[0; 4]);
        }
        push_reference(&mut bytes, owner_record_index);
        bytes
    }

    fn mesh_texture_table_record(
        class_tag: u32,
        record_index: u32,
        flags: &[(&str, u32)],
        filenames: &[(&str, u32)],
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(
            &(u32::try_from(flags.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        for (guid, value) in flags {
            lp_ascii(&mut bytes, guid);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(
            &(u32::try_from(filenames.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        for (guid, target) in filenames {
            lp_ascii(&mut bytes, guid);
            push_reference(&mut bytes, *target);
        }
        bytes
    }

    fn mesh_wrapper_record(class_tag: u32, record_index: u32, body_record_index: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 10]);
        push_reference(&mut bytes, body_record_index);
        bytes.extend_from_slice(&[0; 8]);
        bytes
    }

    fn mesh_scene_state_record(class_tag: u32, record_index: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 34]);
        push_scene_footer(&mut bytes);
        bytes
    }

    /// A scene-node record up to the end of its auxiliary reference.
    fn mesh_scene_node_head(
        class_tag: u32,
        record_index: u32,
        state_record_index: u32,
        auxiliary_record_index: u32,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 14]);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        push_reference(&mut bytes, state_record_index);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        push_reference(&mut bytes, auxiliary_record_index);
        bytes
    }

    fn mesh_scene_node_record(
        class_tag: u32,
        record_index: u32,
        state_record_index: u32,
        auxiliary_record_index: u32,
    ) -> Vec<u8> {
        let mut bytes = mesh_scene_node_head(
            class_tag,
            record_index,
            state_record_index,
            auxiliary_record_index,
        );
        bytes.extend_from_slice(&[0; 24]);
        push_scene_footer(&mut bytes);
        bytes
    }

    fn placed_mesh_scene_node_record(
        class_tag: u32,
        record_index: u32,
        state_record_index: u32,
        auxiliary_record_index: u32,
        transform: [f64; 16],
        bounds: [f64; 6],
    ) -> Vec<u8> {
        let mut bytes = mesh_scene_node_head(
            class_tag,
            record_index,
            state_record_index,
            auxiliary_record_index,
        );
        bytes.extend_from_slice(&[0; 25]);
        for value in transform {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in bounds {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(1);
        bytes
    }

    fn mesh_scope_record(
        class_tag: u32,
        base_class_tag: u32,
        record_index: u32,
        body_record_indices: &[u32],
        member_record_index: u32,
        owner_record_index: u32,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(
            &(u32::try_from(body_record_indices.len()).expect("fixture value fits u32"))
                .to_le_bytes(),
        );
        for body in body_record_indices {
            push_reference(&mut bytes, *body);
        }
        bytes.extend_from_slice(&[0; 24]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        push_reference(&mut bytes, member_record_index);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        lp_utf16(&mut bytes, "Base Mesh Feature");
        let mut tail = [0; 78];
        tail[..4].copy_from_slice(&1u32.to_le_bytes());
        tail[31..35].copy_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&tail);
        push_indexed_header(&mut bytes, base_class_tag, record_index);
        bytes.extend_from_slice(&[0; 8]);
        push_reference(&mut bytes, owner_record_index);
        bytes
    }

    fn collection_owner_record(
        class_tag: u32,
        record_index: u32,
        collection_record_index: u32,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes.resize(collection_owner::COLLECTION_BACKLINK, 0);
        push_reference(&mut bytes, collection_record_index);
        bytes
    }

    fn identity_record(class_tag: u32, record_index: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, class_tag, record_index);
        bytes
    }

    fn texture_filename_record(class_tag: u32, record_index: u32, filename: &str) -> Vec<u8> {
        let mut bytes = identity_record(class_tag, record_index);
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, filename);
        bytes
    }

    fn push_primary_frame(
        bytes: &mut Vec<u8>,
        records: &mut Vec<crate::metastream::RecordIndexEntry>,
        entity_id: u32,
        frame: Vec<u8>,
    ) {
        records.push(primary_record(u64::from(entity_id), bytes.len()));
        bytes.extend(frame);
    }

    struct SyntheticMeshGraph {
        bytes: Vec<u8>,
        meta: crate::metastream::MetaStream,
    }

    impl SyntheticMeshGraph {
        /// Replace `range` with a `replacement` that is not shorter, and move
        /// the records that start at or after the end of `range`.
        fn splice(
            &mut self,
            range: std::ops::Range<usize>,
            replacement: impl IntoIterator<Item = u8>,
        ) {
            let end = u64_from_index(range.end);
            let before = self.bytes.len();
            self.bytes.splice(range, replacement);
            let added = u64_from_index(self.bytes.len() - before);
            for record in &mut self.meta.records {
                if record.bulk_offset >= end {
                    record.bulk_offset += added;
                }
            }
        }
    }

    fn no_texture_asset(_filename: &str) -> Result<Option<String>, CodecError> {
        panic!("empty texture table must not resolve an asset")
    }

    fn synthetic_mesh_graph_with_body_count(
        with_textures: bool,
        body_count: usize,
    ) -> SyntheticMeshGraph {
        synthetic_mesh_graph_with_collection(with_textures, body_count, CollectionForm::Plain)
    }

    fn synthetic_mesh_graph_with_collection(
        with_textures: bool,
        body_count: usize,
        form: CollectionForm,
    ) -> SyntheticMeshGraph {
        const ENTRY: u32 = 102;
        const GUID: u32 = 103;
        const BODY: u32 = 104;
        const STATE: u32 = 105;
        const AUXILIARY: u32 = 106;
        const NODE: u32 = 107;
        const WRAPPER: u32 = 108;
        const SCOPE: u32 = 109;
        const COLLECTION_OWNER: u32 = 110;
        const BODY_OWNER: u32 = 111;
        const SCOPE_OWNER: u32 = 112;
        const FILENAME_A: u32 = 113;
        const FILENAME_B: u32 = 114;
        const SECOND_ENTRY: u32 = 115;
        const SECOND_GUID: u32 = 116;
        const SECOND_BODY: u32 = 117;
        const SECOND_STATE: u32 = 118;
        const SECOND_AUXILIARY: u32 = 119;
        const SECOND_NODE: u32 = 120;
        const SECOND_WRAPPER: u32 = 121;
        const COLLECTION: u32 = 100;
        const TEXTURES: u32 = 101;
        const ENTRIES: [u32; 2] = [ENTRY, SECOND_ENTRY];
        const GUIDS: [u32; 2] = [GUID, SECOND_GUID];
        const BODIES: [u32; 2] = [BODY, SECOND_BODY];
        const STATES: [u32; 2] = [STATE, SECOND_STATE];
        const AUXILIARIES: [u32; 2] = [AUXILIARY, SECOND_AUXILIARY];
        const NODES: [u32; 2] = [NODE, SECOND_NODE];
        const WRAPPERS: [u32; 2] = [WRAPPER, SECOND_WRAPPER];
        const ENTRY_NAMES: [&str; 2] = [
            "ParaMeshGeometry.11111111-2222-4333-8444-555555555555.paramesh",
            "ParaMeshGeometry.66666666-7777-4888-8999-AAAAAAAAAAAA.paramesh",
        ];
        const FUSION_UUIDS: [&str; 2] = [
            "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE",
            "BBBBBBBB-CCCC-4DDD-8EEE-FFFFFFFFFFFF",
        ];
        const RESOURCE_A: &str = "10000000-0000-4000-8000-000000000001";
        const RESOURCE_B: &str = "20000000-0000-4000-8000-000000000002";

        const TAG_ENTRY: u32 = 256;
        const TAG_GUID: u32 = 257;
        const TAG_BODY: u32 = 258;
        const TAG_COLLECTION: u32 = 259;
        const TAG_COLLECTION_BASE: u32 = 260;
        const TAG_TEXTURES: u32 = 261;
        const TAG_WRAPPER: u32 = 262;
        const TAG_SCOPE: u32 = 263;
        const TAG_SCOPE_BASE: u32 = 264;
        const TAG_STATE: u32 = 265;
        const TAG_NODE: u32 = 266;
        const TAG_AUXILIARY: u32 = 267;
        const TAG_COLLECTION_OWNER: u32 = 268;
        const TAG_BODY_OWNER: u32 = 269;
        const TAG_FILENAME: u32 = 270;

        assert!(body_count <= 2);
        let entity_ids = |indices: &[u32]| {
            indices[..body_count]
                .iter()
                .copied()
                .map(u64::from)
                .collect()
        };

        let filename_ids = if with_textures {
            vec![u64::from(FILENAME_A), u64::from(FILENAME_B)]
        } else {
            Vec::new()
        };
        let types = vec![
            design_type(
                MESH_ENTRY_NAME_TYPE_GUID,
                Some(MESH_ENTRY_NAME_BASE_TYPE_GUID),
                MESH_ENTRY_NAME_TYPE_VERSION,
                PARAMESH_MODULE,
                entity_ids(&ENTRIES),
            ),
            design_type(
                MESH_GUID_TYPE_GUID,
                Some(MESH_GUID_BASE_TYPE_GUID),
                MESH_GUID_TYPE_VERSION,
                PARAMESH_MODULE,
                entity_ids(&GUIDS),
            ),
            design_type(
                MESH_BODY_TYPE_GUID,
                Some(MESH_BODY_BASE_TYPE_GUID),
                MESH_BODY_TYPE_VERSION,
                PARAMESH_MODULE,
                entity_ids(&BODIES),
            ),
            design_type(
                MESH_COLLECTION_TYPE_GUID,
                Some(MESH_COLLECTION_BASE_TYPE_GUID),
                MESH_COLLECTION_TYPE_VERSION,
                PARAMESH_MODULE,
                vec![u64::from(COLLECTION)],
            ),
            design_type(
                MESH_COLLECTION_BASE_TYPE_GUID,
                Some(MESH_COLLECTION_BASE_BASE_TYPE_GUID),
                MESH_COLLECTION_BASE_TYPE_VERSION,
                COMMON_DATA_MODULE,
                Vec::new(),
            ),
            design_type(
                MESH_TEXTURE_TABLE_TYPE_GUID,
                Some(MESH_TEXTURE_TABLE_BASE_TYPE_GUID),
                MESH_TEXTURE_TABLE_TYPE_VERSION,
                PARAMESH_MODULE,
                vec![u64::from(TEXTURES)],
            ),
            design_type(
                MESH_WRAPPER_TYPE_GUID,
                Some(MESH_WRAPPER_BASE_TYPE_GUID),
                MESH_WRAPPER_TYPE_VERSION,
                PARAMESH_MODULE,
                entity_ids(&WRAPPERS),
            ),
            design_type(
                MESH_FEATURE_SCOPE_TYPE_GUID,
                Some(MESH_FEATURE_SCOPE_BASE_TYPE_GUID),
                MESH_FEATURE_SCOPE_TYPE_VERSION,
                FUSION_MODULE,
                vec![u64::from(SCOPE)],
            ),
            design_type(
                MESH_SCOPE_BASE_RECORD_TYPE_GUID,
                Some(MESH_SCOPE_BASE_RECORD_BASE_TYPE_GUID),
                MESH_SCOPE_BASE_RECORD_TYPE_VERSION,
                DATA_MODEL_MODULE,
                Vec::new(),
            ),
            design_type(
                MESH_SCENE_STATE_TYPE_GUID,
                Some(MESH_SCENE_STATE_BASE_TYPE_GUID),
                MESH_SCENE_STATE_TYPE_VERSION,
                SCENE_MODULE,
                entity_ids(&STATES),
            ),
            design_type(
                SCENE_NODE_TYPE_GUID,
                Some(SCENE_NODE_BASE_TYPE_GUID),
                SCENE_NODE_TYPE_VERSION,
                SCENE_MODULE,
                entity_ids(&NODES),
            ),
            design_type(
                SCENE_AUXILIARY_TYPE_GUID,
                Some(SCENE_AUXILIARY_BASE_TYPE_GUID),
                SCENE_AUXILIARY_TYPE_VERSION,
                SCENE_MODULE,
                entity_ids(&AUXILIARIES),
            ),
            design_type(
                MESH_COLLECTION_OWNER_TYPE_GUID,
                Some(MESH_COLLECTION_OWNER_BASE_TYPE_GUID),
                MESH_COLLECTION_OWNER_TYPE_VERSIONS[2],
                FUSION_MODULE,
                vec![u64::from(COLLECTION_OWNER)],
            ),
            design_type(
                MESH_BODY_OWNER_TYPE_GUID,
                Some(MESH_BODY_OWNER_BASE_TYPE_GUID),
                MESH_BODY_OWNER_TYPE_VERSION,
                "Body",
                vec![u64::from(BODY_OWNER)],
            ),
            design_type(
                MESH_TEXTURE_FILENAME_TYPE_GUID,
                Some(MESH_TEXTURE_FILENAME_BASE_TYPE_GUID),
                MESH_TEXTURE_FILENAME_TYPE_VERSION,
                "",
                filename_ids,
            ),
        ];
        assert_eq!(types.len(), 15);

        let mut bytes = Vec::new();
        let mut records = Vec::new();
        push_primary_frame(
            &mut bytes,
            &mut records,
            COLLECTION,
            mesh_collection_record(
                TAG_COLLECTION,
                TAG_COLLECTION_BASE,
                COLLECTION,
                TEXTURES,
                &BODIES[..body_count],
                COLLECTION_OWNER,
                form,
            ),
        );
        let flags = if with_textures {
            vec![(RESOURCE_A, 2), (RESOURCE_B, 258)]
        } else {
            Vec::new()
        };
        let filenames = if with_textures {
            vec![(RESOURCE_B, FILENAME_B), (RESOURCE_A, FILENAME_A)]
        } else {
            Vec::new()
        };
        push_primary_frame(
            &mut bytes,
            &mut records,
            TEXTURES,
            mesh_texture_table_record(TAG_TEXTURES, TEXTURES, &flags, &filenames),
        );
        if with_textures {
            push_primary_frame(
                &mut bytes,
                &mut records,
                FILENAME_A,
                texture_filename_record(TAG_FILENAME, FILENAME_A, "mesh-a.png"),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                FILENAME_B,
                texture_filename_record(TAG_FILENAME, FILENAME_B, "mesh-b.jpg"),
            );
        }
        for ordinal in 0..body_count {
            push_primary_frame(
                &mut bytes,
                &mut records,
                ENTRIES[ordinal],
                mesh_entry_record(
                    TAG_ENTRY,
                    ENTRIES[ordinal],
                    GUIDS[ordinal],
                    ENTRY_NAMES[ordinal],
                ),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                GUIDS[ordinal],
                mesh_guid_record(
                    TAG_GUID,
                    GUIDS[ordinal],
                    ENTRIES[ordinal],
                    FUSION_UUIDS[ordinal],
                ),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                STATES[ordinal],
                mesh_scene_state_record(TAG_STATE, STATES[ordinal]),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                AUXILIARIES[ordinal],
                identity_record(TAG_AUXILIARY, AUXILIARIES[ordinal]),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                NODES[ordinal],
                mesh_scene_node_record(
                    TAG_NODE,
                    NODES[ordinal],
                    STATES[ordinal],
                    AUXILIARIES[ordinal],
                ),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                WRAPPERS[ordinal],
                mesh_wrapper_record(TAG_WRAPPER, WRAPPERS[ordinal], BODIES[ordinal]),
            );
            push_primary_frame(
                &mut bytes,
                &mut records,
                BODIES[ordinal],
                mesh_body_record(
                    TAG_BODY,
                    BODIES[ordinal],
                    GUIDS[ordinal],
                    SCOPE,
                    WRAPPERS[ordinal],
                    BODY_OWNER,
                    NODES[ordinal],
                    COLLECTION,
                ),
            );
        }
        push_primary_frame(
            &mut bytes,
            &mut records,
            SCOPE,
            mesh_scope_record(
                TAG_SCOPE,
                TAG_SCOPE_BASE,
                SCOPE,
                &BODIES[..body_count],
                140,
                SCOPE_OWNER,
            ),
        );
        push_primary_frame(
            &mut bytes,
            &mut records,
            COLLECTION_OWNER,
            collection_owner_record(TAG_COLLECTION_OWNER, COLLECTION_OWNER, COLLECTION),
        );
        push_primary_frame(
            &mut bytes,
            &mut records,
            BODY_OWNER,
            identity_record(TAG_BODY_OWNER, BODY_OWNER),
        );
        SyntheticMeshGraph {
            bytes,
            meta: crate::metastream::MetaStream {
                types,
                records,
                secondary_records: Vec::new(),
            },
        }
    }

    fn synthetic_mesh_graph(with_textures: bool) -> SyntheticMeshGraph {
        synthetic_mesh_graph_with_body_count(with_textures, 1)
    }

    fn sole_typed_frame<'a>(
        graph: &'a SyntheticMeshGraph,
        type_guid: &str,
    ) -> TypedPrimaryFrame<'a> {
        let frames = typed_primary_frames(&graph.bytes, &graph.meta, type_guid, "test record")
            .expect("typed test frame");
        let [frame] = frames.as_slice() else {
            panic!("one typed test frame");
        };
        *frame
    }

    #[test]
    fn typed_mesh_feature_graph_closes_every_body_join() {
        const ENTRY_NAME: &str = "ParaMeshGeometry.11111111-2222-4333-8444-555555555555.paramesh";
        const FUSION_UUID: &str = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE";
        let graph = synthetic_mesh_graph(false);
        let mut no_asset = no_texture_asset;
        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("complete typed mesh graph");
        let [feature] = design.as_slice() else {
            panic!("one mesh feature");
        };
        assert_eq!(
            feature.scopes().next().unwrap().record().record_index(),
            109
        );
        assert_eq!(feature.collection().record().record_index(), 100);
        assert_eq!(feature.texture_table.record().record_index(), 101);
        assert_eq!(
            feature
                .bodies()
                .iter()
                .map(|body| body.placement.record().record_index())
                .collect::<Vec<_>>(),
            [104]
        );
        assert!(feature.texture_table.resources().is_empty());
        let [body] = feature.bodies() else {
            panic!("one mesh body");
        };
        assert_eq!(body.entry.name(), ENTRY_NAME);
        assert_eq!(body.guid.value(), FUSION_UUID);
        assert_eq!(body.wrapper_record.record_index(), 108);
        assert_eq!(body.scene_state.record().record_index(), 105);
        let link = body.scene_link.as_ref().expect("Scene node");
        assert_eq!(link.node.record_index(), 107);
        assert_eq!(link.auxiliary_record.record_index(), 106);
        assert_eq!(body.owner_record.record_index(), 111);
        assert_eq!(
            resolve_mesh_bodies(&[design], ENTRY_NAME, FUSION_UUID),
            Some(vec![(0, 0, 0)])
        );
    }

    #[test]
    fn nonempty_mesh_collection_with_a_zero_word_before_its_owner_lists_its_bodies() {
        let parse = |graph: &SyntheticMeshGraph| {
            let mut no_asset = no_texture_asset;
            parse_mesh_design_records(
                &graph.bytes,
                &graph.meta,
                "Synthetic/BulkStream.dat",
                &mut no_asset,
            )
        };
        let mut graph = synthetic_mesh_graph_with_collection(false, 1, CollectionForm::OwnerGap);
        let design = parse(&graph).expect("mesh graph whose collection stores the zero word");
        let [feature] = design.as_slice() else {
            panic!("one mesh feature");
        };
        assert_eq!(feature.collection().record().record_index(), 100);
        assert_eq!(
            feature
                .bodies()
                .iter()
                .map(|body| body.placement.record().record_index())
                .collect::<Vec<_>>(),
            [104]
        );

        let frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
        assert_eq!(frame.end - frame.start, 77 + 11);
        let wire = json::to_value(feature).unwrap();
        assert_eq!(wire["collection_record"]["frame_length"], 88);
        assert_eq!(
            wire["collection_owner_reference_offset"],
            cadmpeg_core::json!(frame.start + 77)
        );
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(decoded, *feature);
        let owner_gap = frame.start + 38 + 11 + 9 + 4 + 11;
        graph.bytes[owner_gap] = 1;
        assert!(parse(&graph).is_err());
    }

    /// An empty collection can store a zero u32 before its owner reference; it is
    /// still an empty registry. A nonzero value there is not a collection.
    #[test]
    fn empty_mesh_collection_with_a_zero_word_before_its_owner_is_an_empty_registry() {
        let graph = synthetic_mesh_graph_with_collection(false, 0, CollectionForm::OwnerGap);
        let mut no_asset = no_texture_asset;
        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("empty mesh registry");
        assert!(design.is_empty());

        let mut graph = synthetic_mesh_graph_with_collection(false, 0, CollectionForm::OwnerGap);
        let owner_gap = 38 + 11 + 9 + 4;
        graph.bytes[owner_gap] = 1;
        let mut no_asset = no_texture_asset;
        assert!(parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .is_err());
    }

    #[test]
    fn flagged_empty_mesh_collection_is_an_empty_registry() {
        let graph = synthetic_mesh_graph_with_collection(false, 0, CollectionForm::Flagged(1));
        let mut no_asset = no_texture_asset;
        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("flagged empty mesh registry");
        assert!(design.is_empty());

        let mut graph = synthetic_mesh_graph_with_collection(false, 1, CollectionForm::Flagged(1));
        graph.bytes[mesh_collection::BODY_COUNT..mesh_collection::BODY_COUNT + 4]
            .copy_from_slice(&1_u32.to_le_bytes());
        let mut no_asset = no_texture_asset;
        assert!(parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .is_err());
    }

    fn flagged_collection_with_entries(entries: &[u32]) -> (SyntheticMeshGraph, Vec<u8>) {
        let graph = synthetic_mesh_graph_with_collection(false, 2, CollectionForm::Flagged(4));
        let frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
        let mut record = graph.bytes[frame.start..frame.end].to_vec();
        record[21..25].copy_from_slice(&0_u32.to_le_bytes());
        put_reference(&mut record, 66, 189);
        put_reference(&mut record, 77, 325);
        let mut table = Vec::new();
        table.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        for entry in entries {
            push_reference(&mut table, *entry);
            table.extend_from_slice(&1_u32.to_le_bytes());
        }
        record.splice(88..88, table);
        (graph, record)
    }

    #[test]
    fn flagged_collection_body_entries_preserve_body_order() {
        for entries in [&[325, 189][..], &[][..]] {
            let (graph, record) = flagged_collection_with_entries(entries);
            let mut frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
            frame.end = record.len();
            let collection = super::parse_mesh_collection_record(&record, &graph.meta, frame)
                .expect("valid collection");
            let super::MeshCollectionForm::Listed(collection) = collection else {
                panic!("nonempty collection");
            };
            assert_eq!(collection.body_records, [189, 325]);
            let flagged = collection.collection.flagged_data.as_ref().unwrap();
            assert_eq!(flagged.word, 4);
            assert_eq!(
                flagged
                    .entries
                    .iter()
                    .map(|entry| entry.body_record_index)
                    .collect::<Vec<_>>(),
                entries
            );
            assert!(flagged.entries.iter().all(|entry| entry.value == 1));
        }
    }

    #[test]
    fn flagged_collection_rejects_invalid_entries_and_first_count() {
        for entries in [&[325, 400][..], &[325][..], &[325, 325][..]] {
            let (graph, record) = flagged_collection_with_entries(entries);
            let mut frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
            frame.end = record.len();
            assert!(super::parse_mesh_collection_record(&record, &graph.meta, frame).is_err());
        }
        let (graph, mut record) = flagged_collection_with_entries(&[325, 189]);
        let mut frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
        frame.end = record.len();
        record[21..25].copy_from_slice(&1_u32.to_le_bytes());
        assert!(super::parse_mesh_collection_record(&record, &graph.meta, frame).is_err());
        record[21..25].copy_from_slice(&0_u32.to_le_bytes());
        record[103..107].copy_from_slice(&2_u32.to_le_bytes());
        assert!(super::parse_mesh_collection_record(&record, &graph.meta, frame).is_err());
    }

    #[test]
    fn flagged_collection_joins_and_serializes_its_mesh_graph() {
        let mut graph = synthetic_mesh_graph_with_collection(false, 1, CollectionForm::Flagged(4));
        graph.bytes[21..25].copy_from_slice(&0_u32.to_le_bytes());
        graph.bytes.splice(77..77, [0; 4]);
        for record in graph.meta.records.iter_mut().skip(1) {
            record.bulk_offset += 4;
        }
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("flagged mesh graph");
        let [feature] = features.as_slice() else {
            panic!("one mesh feature");
        };
        assert_eq!(feature.bodies()[0].placement.record().record_index(), 104);
        let wire = json::to_value(feature).unwrap();
        assert_eq!(
            wire["collection_body_reference_offsets"],
            cadmpeg_core::json!([66])
        );
        assert_eq!(wire["texture_table_reference_offset"], 31);
        assert_eq!(wire["collection_base_record"]["byte_offset"], 42);
        assert_eq!(wire["collection_flagged_data"]["word"], 4);
        assert_eq!(wire["collection_flagged_data"]["word_offset"], 25);
        assert_eq!(wire["bodies"][0]["body_words"]["body_word"], 0);
        assert_eq!(wire["body_count_offsets"][0], 21);
        assert_eq!(wire["body_count_offsets"][1], 62);
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(decoded, *feature);
    }

    fn flagged_mesh_graph_with_flagged_body() -> (SyntheticMeshGraph, usize) {
        let mut graph = synthetic_mesh_graph_with_collection(false, 1, CollectionForm::Flagged(4));
        graph.bytes[21..25].copy_from_slice(&0_u32.to_le_bytes());
        graph.bytes.splice(77..77, [0; 4]);
        for record in graph.meta.records.iter_mut().skip(1) {
            record.bulk_offset += 4;
        }
        let start = sole_typed_frame(&graph, MESH_BODY_TYPE_GUID).start;
        graph.bytes[start + 20] = 1;
        graph.splice(start + 21..start + 21, [0; 4]);
        graph.bytes[start + 21..start + 25].copy_from_slice(&0x1122_3344_u32.to_le_bytes());
        graph.bytes[start + 25..start + 29].copy_from_slice(&0x5566_7788_u32.to_le_bytes());
        let guid_start = sole_typed_frame(&graph, MESH_GUID_TYPE_GUID).start;
        graph.bytes[guid_start + 21..guid_start + 32].copy_from_slice(&MESH_GUID_BYTES_21_TO_31);
        (graph, start)
    }

    #[test]
    fn version_six_mesh_body_keeps_name_and_frame() {
        let mut graph = synthetic_mesh_graph(false);
        registered_type_mut(&mut graph.meta, MESH_BODY_TYPE_GUID).version = 6;
        let frame = sole_typed_frame(&graph, MESH_BODY_TYPE_GUID);
        let start = frame.start;
        let old_end = frame.end;
        let old = &graph.bytes[start..old_end];
        let mut body = old[..mesh_body::SECOND_TRANSFORM + MATRIX_BYTES].to_vec();
        body[20] = 1;
        body.extend_from_slice(&1.0_f32.to_le_bytes());
        body.extend_from_slice(&[1, 1]);
        body.extend_from_slice(&[0; 9]);
        lp_utf16(&mut body, "11111111-2222-4333-8444-555555555555");
        lp_utf16(&mut body, "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C");
        body.extend_from_slice(&[0; 4]);
        lp_utf16(&mut body, "PrismMaterial-018");
        assert_eq!(body.len(), mesh_body::FEATURE_SCOPE_REFERENCE);
        body.extend_from_slice(&old[mesh_body::FEATURE_SCOPE_REFERENCE..mesh_body::LEN]);
        lp_utf16(&mut body, "Axle");
        body.extend_from_slice(&[0; 4]);
        body.extend_from_slice(&1.0_f32.to_le_bytes());
        body.extend_from_slice(&[1, 1]);
        body.extend_from_slice(&[0; 9]);
        lp_utf16(&mut body, "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE");
        lp_utf16(&mut body, "C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C");
        body.extend_from_slice(&[0; 4]);
        lp_utf16(&mut body, "PrismMaterial-018_physmat_aspects:Prism-256");
        body.extend_from_slice(&old[old.len() - SAME_SEGMENT_REFERENCE_BYTES..]);
        let end = start + body.len();
        graph.splice(start..old_end, body);
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("version-six body");
        let [feature] = features.as_slice() else {
            panic!("one feature")
        };
        let wire = json::to_value(feature).unwrap();
        assert_eq!(wire["bodies"][0]["body_name"], "Axle");
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(
            decoded.bodies()[0]
                .placement
                .native_frame()
                .unwrap()
                .as_ref(),
            &graph.bytes[start..end]
        );
        assert_eq!(decoded, *feature);
        let losses: Vec<_> = super::mesh_body_frame_losses(&features).collect();
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "mesh.body-bytes-uninterpreted");
    }

    #[test]
    fn flagged_scope_reads_prefix_and_shifted_body_references() {
        let mut graph = synthetic_mesh_graph(false);
        let start = sole_typed_frame(&graph, MESH_FEATURE_SCOPE_TYPE_GUID).start;
        graph.bytes[start + 20] = 1;
        graph.splice(start + 21..start + 21, 37_u32.to_le_bytes());
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("flagged scope");
        let [feature] = features.as_slice() else {
            panic!("one feature")
        };
        let wire = json::to_value(feature).unwrap();
        assert_eq!(wire["scopes"][0]["scope_flagged_word"], 37);
        assert_eq!(wire["scopes"][0]["scope_body_count_offset"], start + 25);
        assert_eq!(
            wire["scope_body_reference_offsets"],
            cadmpeg_core::json!([start + 29])
        );
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(decoded, *feature);
        let losses: Vec<_> = super::mesh_scope_prefix_losses(&features).collect();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "mesh.scope-prefix-uninterpreted"
        );
    }

    #[test]
    fn flagged_mesh_body_moves_its_join_fields_by_four_bytes() {
        let (graph, start) = flagged_mesh_graph_with_flagged_body();
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("flagged mesh graph");
        let [feature] = features.as_slice() else {
            panic!("one mesh feature");
        };
        let [body] = feature.bodies() else {
            panic!("one mesh body");
        };
        assert_eq!(body.placement.record().record_index(), 104);
        assert_eq!(body.placement.record().byte_offset(), u64_from_index(start));
        assert_eq!(
            body.placement.transform(),
            crate::records::mesh::MeshAffineTransform::identity()
        );
        assert_eq!(body.guid.opaque_run(), Some(&MESH_GUID_BYTES_21_TO_31));
        let start = u64_from_index(start);
        let wire = json::to_value(feature).unwrap();
        let body_wire = &wire["bodies"][0];
        assert_eq!(body_wire["body_words"]["flagged_word"], 0x1122_3344_u32);
        assert_eq!(body_wire["body_words"]["body_word"], 0x5566_7788_u32);
        assert_eq!(body_wire["body_words_offset"], start + 21);
        let collection = feature.collection().record().record_index();
        let losses = super::mesh_word_losses(&features).collect::<Vec<_>>();
        let [body_loss, collection_loss] = losses.as_slice() else {
            panic!("one loss per record: {losses:?}")
        };
        for (loss, code, record) in [
            (
                body_loss,
                crate::loss::F3dLossCode::MeshBodyWordsNative,
                104,
            ),
            (
                collection_loss,
                crate::loss::F3dLossCode::MeshCollectionWordsNative,
                collection,
            ),
        ] {
            assert_eq!(loss.code, code.kind());
            assert!(
                loss.message.contains(&format!(" {record} ")),
                "{}",
                loss.message
            );
        }
        assert_eq!(
            body_wire["transform_offsets"],
            cadmpeg_core::json!([start + 46, start + 175])
        );
        assert_eq!(body_wire["scope_reference_offset"], start + 512);
        assert_eq!(body_wire["wrapper_reference_offset"], start + 523);
        assert_eq!(body_wire["owner_reference_offset"], start + 534);
        assert_eq!(body_wire["guid_reference_offset"], start + 545);
        assert_eq!(body_wire["scene_node_reference_offset"], start + 557);
        let decoded: crate::records::mesh::DesignMeshFeature =
            json::from_value(wire.clone()).unwrap();
        assert_eq!(decoded, *feature);
        let mut plain_offsets = wire;
        plain_offsets["bodies"][0]["transform_offsets"] =
            cadmpeg_core::json!([start + 42, start + 171]);
        assert!(
            json::from_value::<crate::records::mesh::DesignMeshFeature>(plain_offsets).is_err()
        );
        assert_eq!(super::mesh_guid_byte_losses(&features).count(), 1);
    }

    #[test]
    fn flagged_mesh_body_requires_zero_bytes_11_through_19() {
        let (mut graph, start) = flagged_mesh_graph_with_flagged_body();
        graph.bytes[start + 19] = 1;
        assert!(parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .is_err());
    }

    #[test]
    fn empty_flagged_mesh_collection_with_a_zero_word_before_its_owner_is_an_empty_registry() {
        let graph = synthetic_mesh_graph_with_collection(false, 0, CollectionForm::Flagged(1));
        let mut frame = sole_typed_frame(&graph, MESH_COLLECTION_TYPE_GUID);
        let stored = &graph.bytes[frame.start..frame.end];
        assert_eq!((frame.start, stored.len()), (0, 77));
        let mut record = stored[..11].to_vec();
        record.extend_from_slice(&[0; 9]);
        record.push(1);
        record.extend_from_slice(&0_u32.to_le_bytes());
        record.extend_from_slice(&1_u32.to_le_bytes());
        record.extend_from_slice(&[1, 1]);
        record.extend_from_slice(&stored[31..42]);
        record.extend_from_slice(&stored[42..53]);
        record.extend_from_slice(&[0; 9]);
        record.extend_from_slice(&0_u32.to_le_bytes());
        record.extend_from_slice(&0_u32.to_le_bytes());
        record.extend_from_slice(&stored[66..77]);
        assert_eq!(record.len(), 81);
        frame.end = record.len();
        assert!(matches!(
            super::parse_mesh_collection_record(&record, &graph.meta, frame)
                .expect("empty flagged registry"),
            super::MeshCollectionForm::Empty { .. }
        ));
        record[66] = 1;
        assert!(super::parse_mesh_collection_record(&record, &graph.meta, frame).is_err());
    }

    const MESH_GUID_BYTES_21_TO_31: [u8; 11] = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb,
    ];

    fn mesh_graph_with_guid_bytes(bytes: [u8; 11]) -> SyntheticMeshGraph {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 1);
        let start = sole_typed_frame(&graph, MESH_GUID_TYPE_GUID).start;
        graph.bytes[start + 21..start + 32].copy_from_slice(&bytes);
        graph
    }

    #[test]
    fn mesh_guid_record_keeps_nonzero_bytes_21_through_31_and_reports_them() {
        let graph = mesh_graph_with_guid_bytes(MESH_GUID_BYTES_21_TO_31);
        let frame = sole_typed_frame(&graph, MESH_GUID_TYPE_GUID);
        let record = super::parse_mesh_guid_record(&graph.bytes, frame).expect("mesh-GUID record");
        assert_eq!(record.guid.opaque_run(), Some(&MESH_GUID_BYTES_21_TO_31));
        assert_eq!(record.guid.value(), "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE");
        assert_eq!(record.entry_name_record_index, 102);

        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("mesh graph");
        let [feature] = features.as_slice() else {
            panic!("one mesh feature");
        };
        assert_eq!(
            feature.bodies()[0].guid.opaque_run(),
            Some(&MESH_GUID_BYTES_21_TO_31)
        );
        let wire = json::to_value(feature).unwrap();
        assert_eq!(
            wire["bodies"][0]["guid_opaque_bytes"],
            "112233445566778899aabb"
        );
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(decoded, *feature);

        let losses: Vec<_> = super::mesh_guid_byte_losses(&features).collect();
        let [loss] = losses.as_slice() else {
            panic!("one mesh-GUID loss");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::MeshGuidBytesUninterpreted.kind()
        );
        assert_eq!(loss.code.local_code(), "mesh.guid-bytes-uninterpreted");
        assert_eq!(
            loss.message,
            "mesh-GUID record 103 stores bytes 21 through 31 `112233445566778899aabb` with no \
             settled meaning; the native mesh-GUID record keeps them"
        );
    }

    #[test]
    fn mesh_guid_record_with_zero_bytes_21_through_31_keeps_no_bytes_and_reports_nothing() {
        let graph = mesh_graph_with_guid_bytes([0; 11]);
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("mesh graph");
        assert_eq!(features[0].bodies()[0].guid.opaque_run(), None);
        let wire = json::to_value(&features[0]).unwrap();
        assert!(wire["bodies"][0].get("guid_opaque_bytes").is_none());
        assert_eq!(super::mesh_guid_byte_losses(&features).count(), 0);
    }

    #[test]
    fn mesh_guid_record_requires_zero_bytes_11_through_20() {
        let mut graph = mesh_graph_with_guid_bytes(MESH_GUID_BYTES_21_TO_31);
        let frame = sole_typed_frame(&graph, MESH_GUID_TYPE_GUID);
        let start = frame.start;
        graph.bytes[start + 20] = 1;
        let frame = sole_typed_frame(&graph, MESH_GUID_TYPE_GUID);
        assert!(super::parse_mesh_guid_record(&graph.bytes, frame).is_err());
    }

    #[test]
    fn empty_mesh_collection_does_not_enter_feature_graph() {
        let graph = synthetic_mesh_graph_with_body_count(false, 0);
        let mut no_asset = no_texture_asset;

        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("empty mesh registry");
        assert!(design.is_empty());
    }

    #[test]
    fn mesh_registrations_without_a_collection_do_not_form_a_graph() {
        let mut graph = synthetic_mesh_graph(false);
        let collection_type = registered_type_mut(&mut graph.meta, MESH_COLLECTION_TYPE_GUID);
        let entities = collection_type
            .entities
            .values()
            .copied()
            .collect::<Vec<_>>();
        let [collection_entity] = entities.as_slice() else {
            panic!("one mesh-collection entity");
        };
        let collection_entity = *collection_entity;
        collection_type.entities = crate::records::identity::ReferenceRun::unlocated(Vec::new());
        graph
            .meta
            .records
            .retain(|record| record.entity_id != collection_entity);
        let mut no_asset = no_texture_asset;

        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("no mesh collection");
        assert!(design.is_empty());
    }

    #[test]
    fn typed_mesh_feature_allows_bodies_to_share_one_body_owner() {
        let graph = synthetic_mesh_graph_with_body_count(false, 2);
        let mut no_asset = no_texture_asset;
        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("two-body mesh feature graph");
        let [feature] = design.as_slice() else {
            panic!("one mesh feature");
        };
        let [first, second] = feature.bodies() else {
            panic!("two mesh bodies");
        };

        assert_eq!(
            feature
                .bodies()
                .iter()
                .map(|body| body.placement.record().record_index())
                .collect::<Vec<_>>(),
            [104, 117]
        );
        assert_eq!(first.owner_record, second.owner_record);
        assert_ne!(first.placement.record(), second.placement.record());
    }

    #[test]
    fn mesh_texture_maps_join_by_guid_independently_of_map_order() {
        let graph = synthetic_mesh_graph(true);
        let mut asset = |filename: &str| Ok(Some(format!("Synthetic/Textures/{filename}")));
        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut asset,
        )
        .expect("textured mesh graph");
        let textures = design[0].texture_table.resources();
        assert_eq!(textures.len(), 2);
        assert_eq!(textures[0].flags, 2);
        assert_eq!(textures[0].file.filename(), "mesh-a.png");
        assert_eq!(textures[0].filename_ordinal, 1);
        assert_eq!(textures[1].flags, 258);
        assert_eq!(textures[1].file.filename(), "mesh-b.jpg");
        assert_eq!(textures[1].filename_ordinal, 0);
    }

    #[test]
    fn mesh_texture_resources_can_share_one_filename_record() {
        let mut graph = synthetic_mesh_graph(true);
        let frames = typed_primary_frames(
            &graph.bytes,
            &graph.meta,
            MESH_TEXTURE_TABLE_TYPE_GUID,
            "mesh-texture-table",
        )
        .expect("texture-table frame");
        let [frame] = frames.as_slice() else {
            panic!("one texture-table frame");
        };
        let table =
            parse_mesh_texture_table_record(&graph.bytes, *frame).expect("original texture table");
        let [first, second] = table.filenames.as_slice() else {
            panic!("two texture resources");
        };
        let second_reference = usize::try_from(
            table.identity.byte_offset()
                + u64_from_index(texture_table::LEN)
                + u64_from_index(table.flags.len()) * 44
                + 4
                + u64::from(second.ordinal) * 51
                + 40,
        )
        .expect("test reference offset");
        put_reference(
            &mut graph.bytes,
            second_reference,
            first.filename_record_index,
        );
        let mut asset = |filename: &str| Ok(Some(format!("Synthetic/Textures/{filename}")));

        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut asset,
        )
        .expect("shared texture filename record");
        let textures = design[0].texture_table.resources();
        assert_eq!(textures.len(), 2);
        assert_eq!(textures[0].file.record(), textures[1].file.record());
        assert_eq!(textures[0].asset, textures[1].asset);
    }

    #[test]
    fn mesh_graph_rejects_body_count_disagreement() {
        let mut graph = synthetic_mesh_graph(false);
        graph.bytes[mesh_collection::LEN + mesh_collection_base::BODY_COUNT
            ..mesh_collection::LEN + mesh_collection_base::BODY_COUNT + 4]
            .copy_from_slice(&2u32.to_le_bytes());
        let mut no_asset = no_texture_asset;
        assert!(matches!(
            parse_mesh_design_records(
                &graph.bytes,
                &graph.meta,
                "Synthetic/BulkStream.dat",
                &mut no_asset,
            ),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_texture_table_rejects_duplicate_resource_keys() {
        const RESOURCE: &str = "10000000-0000-4000-8000-000000000001";
        let graph = synthetic_mesh_graph(false);
        let bytes = mesh_texture_table_record(
            261,
            101,
            &[(RESOURCE, 2), (RESOURCE, 258)],
            &[(RESOURCE, 113)],
        );
        let frame = TypedPrimaryFrame {
            entity_id: 101,
            start: 0,
            end: bytes.len(),
            design_type: &graph.meta.types[5],
        };
        assert!(matches!(
            { parse_mesh_texture_table_record(&bytes, frame) },
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_texture_table_decodes_one_flag_and_filename() {
        const RESOURCE: &str = "10000000-0000-4000-8000-000000000001";
        let graph = synthetic_mesh_graph(false);
        let bytes = mesh_texture_table_record(261, 101, &[(RESOURCE, 2)], &[(RESOURCE, 113)]);
        let frame = TypedPrimaryFrame {
            entity_id: 101,
            start: 0,
            end: bytes.len(),
            design_type: &graph.meta.types[5],
        };
        {
            let table = parse_mesh_texture_table_record(&bytes, frame).unwrap();
            assert_eq!(table.flags.len(), 1);
            assert_eq!(table.filenames.len(), 1);
        };
    }

    #[test]
    fn mesh_feature_identifier_matches_native_key() {
        let stream = crate::ids::native_scope("Synthetic/BulkStream.dat");
        {
            let id = super::mesh_feature_id(&stream, 100);
            assert_eq!(
                id,
                crate::ids::native_design_mesh_feature_id("Synthetic/BulkStream.dat", 100)
            );
        };
    }

    #[test]
    fn mesh_wrapper_keeps_its_extended_tail() {
        let mut graph = synthetic_mesh_graph(false);
        let frame = sole_typed_frame(&graph, MESH_WRAPPER_TYPE_GUID);
        let end = frame.end;
        graph.splice(end..end, [9, 8, 7]);
        let features = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_texture_asset,
        )
        .expect("extended wrapper");
        let [feature] = features.as_slice() else {
            panic!("one feature")
        };
        let wire = json::to_value(feature).unwrap();
        assert_eq!(wire["bodies"][0]["wrapper_opaque_tail"], "090807");
        let decoded: crate::records::mesh::DesignMeshFeature = json::from_value(wire).unwrap();
        assert_eq!(decoded, *feature);
        let losses: Vec<_> = super::mesh_wrapper_tail_losses(&features).collect();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "mesh.wrapper-bytes-uninterpreted"
        );
    }

    #[test]
    fn mesh_wrapper_rejects_a_truncated_exact_frame() {
        let graph = synthetic_mesh_graph(false);
        let bytes = mesh_wrapper_record(262, 108, 104);
        let frame = TypedPrimaryFrame {
            entity_id: 108,
            start: 0,
            end: bytes.len() - 1,
            design_type: &graph.meta.types[6],
        };
        assert!(matches!(
            parse_mesh_wrapper_record(&bytes, frame),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_scene_state_rejects_a_mutated_footer_mask() {
        let mut graph = synthetic_mesh_graph(false);
        let start = sole_typed_frame(&graph, MESH_SCENE_STATE_TYPE_GUID).start;
        graph.bytes[start + 52] ^= 1;
        let frame = sole_typed_frame(&graph, MESH_SCENE_STATE_TYPE_GUID);

        assert!(matches!(
            { parse_mesh_scene_state_record(&graph.bytes, frame) },
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_scene_node_rejects_a_mutated_fixed_lane() {
        let mut graph = synthetic_mesh_graph(false);
        let start = sole_typed_frame(&graph, SCENE_NODE_TYPE_GUID).start;
        graph.bytes[start + 44..start + 48].copy_from_slice(&4u32.to_le_bytes());
        let frame = sole_typed_frame(&graph, SCENE_NODE_TYPE_GUID);

        assert!(matches!(
            parse_scene_node_record(&graph.bytes, frame),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_scene_node_transfers_finite_footer_bounds() {
        let mut graph = synthetic_mesh_graph(false);
        let start = sole_typed_frame(&graph, SCENE_NODE_TYPE_GUID).start;
        let payload_at = start + scene_node::FOOTER_MARKER + 1;
        let values: [f64; 6] = [1.0, 2.0, 3.0, -4.0, -5.0, -6.0];
        for (ordinal, value) in values.iter().enumerate() {
            let at = payload_at + ordinal * 8;
            graph.bytes[at..at + 8].copy_from_slice(&(*value).to_le_bytes());
        }
        graph.bytes[payload_at + 48] = 1;
        let frame = sole_typed_frame(&graph, SCENE_NODE_TYPE_GUID);

        let parsed = parse_scene_node_record(&graph.bytes, frame).expect("finite Scene bounds");
        let bounds = parsed.node.bounds().expect("present bounds");
        assert_eq!(bounds.maximum(), [1.0, 2.0, 3.0]);
        assert_eq!(bounds.minimum(), [-4.0, -5.0, -6.0]);
        assert_eq!(
            parsed.node.bounds_offsets(),
            [
                u64::try_from(payload_at).unwrap(),
                u64::try_from(payload_at + 24).unwrap()
            ]
        );
    }

    #[test]
    fn mesh_scene_node_transfers_placed_transform_and_bounds() {
        let graph = synthetic_mesh_graph(false);
        let transform = [
            -1.0, 0.0, 0.0, 4.0, 0.0, -1.0, 0.0, 5.0, 0.0, 0.0, 1.0, 6.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let bytes = placed_mesh_scene_node_record(
            267,
            107,
            105,
            106,
            transform,
            [4.0, 5.0, 6.0, 1.0, 2.0, 3.0],
        );
        let frame = TypedPrimaryFrame {
            entity_id: 107,
            start: 0,
            end: bytes.len(),
            design_type: registered_type(&graph.meta, SCENE_NODE_TYPE_GUID),
        };

        let parsed = parse_scene_node_record(&bytes, frame).expect("placed Scene node");
        assert_eq!(
            parsed.node.transform().expect("placed transform").value,
            crate::records::mesh::MeshAffineTransform::new(transform).expect("affine map")
        );
        assert_eq!(
            parsed.node.transform().map(|located| located.offset),
            Some(u64_from_index(placed_scene_node::TRANSFORM))
        );
        let bounds = parsed.node.bounds().expect("placed bounds");
        assert_eq!(bounds.maximum(), [4.0, 5.0, 6.0]);
        assert_eq!(bounds.minimum(), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn mesh_graph_rejects_a_nonreciprocal_collection_owner() {
        let mut graph = synthetic_mesh_graph(false);
        let start = sole_typed_frame(&graph, MESH_COLLECTION_OWNER_TYPE_GUID).start;
        put_reference(
            &mut graph.bytes,
            start + collection_owner::COLLECTION_BACKLINK,
            101,
        );
        let mut no_asset = no_texture_asset;

        assert!(matches!(
            parse_mesh_design_records(
                &graph.bytes,
                &graph.meta,
                "Synthetic/BulkStream.dat",
                &mut no_asset,
            ),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_scope_base_accepts_the_common_data_add_in() {
        for (module, joins) in [
            (COMMON_DATA_MODULE, true),
            (DATA_MODEL_MODULE, true),
            (PARAMESH_MODULE, false),
        ] {
            let mut graph = synthetic_mesh_graph(false);
            registered_type_mut(&mut graph.meta, MESH_SCOPE_BASE_RECORD_TYPE_GUID).module =
                module.to_owned();
            let result = parse_mesh_design_records(
                &graph.bytes,
                &graph.meta,
                "Synthetic/BulkStream.dat",
                &mut no_texture_asset,
            );
            assert_eq!(
                result.map(|features| features.len()).ok(),
                joins.then_some(1)
            );
        }
    }

    #[test]
    fn mesh_collection_owner_ignores_non_owner_class_members() {
        let mut graph = synthetic_mesh_graph(false);
        let design_type = registered_type_mut(&mut graph.meta, MESH_COLLECTION_OWNER_TYPE_GUID);
        design_type.version = MESH_COLLECTION_OWNER_TYPE_VERSIONS[1];
        let mut bytes = Vec::new();
        push_indexed_header(&mut bytes, 270, 110);
        bytes.resize(collection_owner_v17::LEN, 0);
        let frame = TypedPrimaryFrame {
            entity_id: 110,
            start: 0,
            end: bytes.len(),
            design_type,
        };

        assert!(parse_mesh_collection_owner_record(&bytes, frame)
            .expect("valid generic owner frame")
            .is_none());
    }

    #[test]
    fn mesh_collection_owner_of_type_version_sixteen_stores_the_named_entry() {
        let mut graph = synthetic_mesh_graph(false);
        let design_type = registered_type_mut(&mut graph.meta, MESH_COLLECTION_OWNER_TYPE_GUID);
        let mut named = Vec::new();
        push_indexed_header(&mut named, 270, 110);
        named.extend_from_slice(&[0; 40]);
        let name_at = named.len();
        named.extend_from_slice(&17_u32.to_le_bytes());
        for unit in crate::records::mesh::MESH_COLLECTION_ENTRY_NAME.encode_utf16() {
            named.extend_from_slice(&unit.to_le_bytes());
        }
        let reference_at = named.len();
        push_reference(&mut named, 100);
        named.extend_from_slice(&[0; 12]);
        let mut unnamed = named.clone();
        unnamed[name_at + 4] = b'x';

        for (version, admitted) in [(16, true), (18, false)] {
            design_type.version = version;
            let frame = TypedPrimaryFrame {
                entity_id: 110,
                start: 0,
                end: named.len(),
                design_type,
            };
            let owner = parse_mesh_collection_owner_record(&named, frame);
            if admitted {
                let owner = owner
                    .expect("version-16 owner frame")
                    .expect("named collection entry");
                assert_eq!(owner.collection_record_index, 100);
                assert_eq!(
                    owner.owner.backlink_offset(),
                    u64::try_from(reference_at).unwrap()
                );
                assert!(parse_mesh_collection_owner_record(&unnamed, frame)
                    .expect("version-16 owner frame without the entry")
                    .is_none());
            } else {
                assert!(matches!(owner, Err(CodecError::NotImplemented(_))));
            }
        }
    }

    #[test]
    fn mesh_graph_rejects_disagreeing_ordered_body_lists() {
        let mut graph = synthetic_mesh_graph_with_body_count(false, 2);
        let start = sole_typed_frame(&graph, MESH_FEATURE_SCOPE_TYPE_GUID).start;
        put_reference(&mut graph.bytes, start + 36, 104);
        let mut no_asset = no_texture_asset;

        assert!(matches!(
            parse_mesh_design_records(
                &graph.bytes,
                &graph.meta,
                "Synthetic/BulkStream.dat",
                &mut no_asset,
            ),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn mesh_join_rejects_multiple_typed_body_candidates() {
        let graph = synthetic_mesh_graph(false);
        let mut no_asset = no_texture_asset;
        let design = parse_mesh_design_records(
            &graph.bytes,
            &graph.meta,
            "Synthetic/BulkStream.dat",
            &mut no_asset,
        )
        .expect("mesh graph");
        assert!(resolve_mesh_bodies(
            &[design.clone(), design],
            "ParaMeshGeometry.11111111-2222-4333-8444-555555555555.paramesh",
            "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE"
        )
        .is_none());
    }

    #[test]
    fn mesh_body_projection_places_identifier_and_attributes() {
        let transform = crate::records::mesh::MeshAffineTransform::new([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ])
        .unwrap();
        let container = || MeshContainer {
            split_streams: Vec::new(),
            face_group_metadata: None,
            fusion_uuid: "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE".into(),
            mesh_uuid: crate::records::mesh::DesignMeshUuid::try_from(
                "11111111-2222-4333-8444-555555555555".to_owned(),
            )
            .unwrap(),
            vertices: vec![FinitePoint3::ZERO],
            triangles: vec![[0; 3]],
            feature_edges: Vec::new(),
            corner_normals: Some(vec![UnitVector3::Z_AXIS; 3]),
            triangle_groups: Vec::new(),
            texture_ids: None,
            attributes: Vec::new(),
        };
        {
            let body =
                MeshBody::from_container("mesh.paramesh", 100, transform, container()).unwrap();
            assert_eq!(
                body.tessellation.id.as_str(),
                crate::ids::native_mesh_body_id("mesh.paramesh", 100)
            );
            assert_eq!(body.tessellation.vertex_count(), 1);
            assert_eq!(body.tessellation.per_corner_normals().len(), 3);
        };
    }
}
