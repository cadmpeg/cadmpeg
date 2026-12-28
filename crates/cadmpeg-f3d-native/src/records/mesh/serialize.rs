// SPDX-License-Identifier: Apache-2.0
//! Borrowed native wire for the complete Design mesh feature graph.

use cadmpeg_core::decode::u64_from_index;

use super::{
    DesignMeshBody, DesignMeshCollection, DesignMeshFeature, DesignMeshFixedRecord,
    DesignMeshRecordIdentity, DesignMeshSceneBoundsWire, DesignMeshSceneNodeForm, DesignMeshScope,
    DesignMeshTextureResource, DesignMeshTextureTable, DesignMeshUuid, MeshAffineTransform,
    MESH_TEXTURE_FILENAME_ENTRY_BYTES, MESH_TEXTURE_FLAGS_ENTRY_BYTES,
};
use crate::records::serde_column::SliceColumn;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::Serialize;

#[derive(Serialize)]
struct RecordRef<'a> {
    class_tag: &'a str,
    record_index: u32,
    byte_offset: u64,
    frame_length: u64,
}

impl<'a> RecordRef<'a> {
    fn from_identity(record: &'a DesignMeshRecordIdentity) -> Self {
        Self {
            class_tag: record.class_tag.as_str(),
            record_index: record.record_index.get(),
            byte_offset: record.byte_offset,
            frame_length: record.frame_length,
        }
    }

    fn from_fixed<const LENGTH: u64>(record: &'a DesignMeshFixedRecord<LENGTH>) -> Self {
        Self {
            class_tag: record.class_tag.as_str(),
            record_index: record.record_index.get(),
            byte_offset: record.byte_offset,
            frame_length: LENGTH,
        }
    }

    fn tail_of(
        record: &'a DesignMeshRecordIdentity,
        class_tag: &'a crate::records::references::DesignClassTag,
        prefix: u64,
    ) -> Self {
        Self {
            class_tag: class_tag.as_str(),
            record_index: record.record_index.get(),
            byte_offset: record.byte_offset + prefix,
            frame_length: record.frame_length - prefix,
        }
    }

    fn scope_base(scope: &'a DesignMeshScope) -> Self {
        let frame_length = u64_from_index(crate::layout::paramesh_feature_scope_base::LEN);
        Self::tail_of(
            &scope.record,
            &scope.base_class_tag,
            scope.record.frame_length - frame_length,
        )
    }

    fn collection_base(collection: &'a DesignMeshCollection) -> Self {
        Self::tail_of(
            &collection.record,
            &collection.base_class_tag,
            collection.prefix_len(),
        )
    }
}

struct BodyRef<'a>(&'a DesignMeshBody);

impl Serialize for BodyRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            scope_record_index: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scope_body_ordinal: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            geometry_scope_record_index: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            unsettled_scope_record_index: Option<u32>,
            body_words: &'a super::DesignMeshBodyWords,
            body_words_offset: u64,
            #[serde(skip_serializing_if = "<[super::DesignMeshSplitStream]>::is_empty")]
            split_streams: &'a [super::DesignMeshSplitStream],
            #[serde(skip_serializing_if = "Option::is_none")]
            face_group_metadata: Option<&'a super::DesignMeshFaceGroups>,
            body_record: RecordRef<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            body_name: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            body_native_frame: Option<NativeBytes<&'a [u8]>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            body_variable_layout: Option<&'a super::VariableMeshBodyLayout>,
            entry_name_record: RecordRef<'a>,
            guid_record: RecordRef<'a>,
            wrapper_record: RecordRef<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            wrapper_opaque_tail: Option<NativeBytes<&'a [u8]>>,
            scene_state_record: RecordRef<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_state_bounds: Option<DesignMeshSceneBoundsWire>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_node_record: Option<RecordRef<'a>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_node_bounds: Option<DesignMeshSceneBoundsWire>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_node_transform: Option<MeshAffineTransform>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_node_transform_offset: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_auxiliary_record: Option<RecordRef<'a>>,
            owner_record: RecordRef<'a>,
            entry_name: &'a str,
            entry_name_offset: u64,
            fusion_uuid: &'a super::DesignGuidText,
            #[serde(skip_serializing_if = "Option::is_none")]
            guid_opaque_bytes: Option<NativeBytes<&'a [u8]>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            container_mesh_uuid: Option<&'a DesignMeshUuid>,
            fusion_uuid_offset: u64,
            transform: MeshAffineTransform,
            #[serde(skip_serializing_if = "Option::is_none")]
            transform_offsets: Option<[u64; 2]>,
            scope_reference_offset: u64,
            wrapper_reference_offset: u64,
            owner_reference_offset: u64,
            guid_reference_offset: u64,
            scene_node_reference_offset: u64,
            collection_reference_offset: u64,
            wrapper_body_reference_offset: u64,
            entry_guid_reference_offset: u64,
            guid_entry_reference_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_state_reference_offset: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            scene_auxiliary_reference_offset: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            tessellation_id: Option<&'a String>,
        }
        let body = self.0;
        let link = body.scene_link.as_ref();
        let node = link.map(|link| &link.node);
        let node_record = node.map(|node| match &node.form {
            DesignMeshSceneNodeForm::Compact(record) => RecordRef::from_fixed(record),
            DesignMeshSceneNodeForm::Placed { record, .. } => RecordRef::from_fixed(record),
        });
        let node_transform = node.and_then(super::DesignMeshSceneNode::transform);
        Wire {
            scope_record_index: body.scope_record_index,
            scope_body_ordinal: body.scope_body_ordinal,
            geometry_scope_record_index: body.geometry_scope_record_index,
            unsettled_scope_record_index: body.unsettled_scope_record_index,
            body_words: &body.words,
            body_words_offset: body.placement.record().byte_offset()
                + u64_from_index(crate::layout::paramesh_mesh_body_join_prefix::BODY_WORD),
            split_streams: &body.split_streams,
            face_group_metadata: body.face_group_metadata.as_ref(),
            body_record: RecordRef::from_identity(&body.placement.record),
            body_name: body.placement.body_name.as_deref(),
            body_native_frame: body.placement.native_frame.as_ref().map(NativeBytes::from),
            body_variable_layout: body.placement.variable_layout.as_ref(),
            entry_name_record: RecordRef::from_identity(&body.entry.record),
            guid_record: RecordRef::from_identity(&body.guid.record),
            wrapper_record: RecordRef::from_identity(&body.wrapper_record),
            wrapper_opaque_tail: body.wrapper_opaque_tail.as_ref().map(NativeBytes::from),
            scene_state_record: RecordRef::from_fixed(&body.scene_state.record),
            scene_state_bounds: body
                .scene_state
                .bounds
                .map(|bounds| bounds.into_wire(body.scene_state.bounds_offsets())),
            scene_node_record: node_record,
            scene_node_bounds: node.and_then(|node| {
                node.bounds
                    .map(|bounds| bounds.into_wire(node.bounds_offsets()))
            }),
            scene_node_transform: node_transform.map(|located| located.value),
            scene_node_transform_offset: node_transform.map(|located| located.offset),
            scene_auxiliary_record: link
                .map(|link| RecordRef::from_identity(&link.auxiliary_record)),
            owner_record: RecordRef::from_identity(&body.owner_record),
            entry_name: &body.entry.name,
            entry_name_offset: body.entry.name_offset(),
            fusion_uuid: &body.guid.value,
            guid_opaque_bytes: body.guid.opaque_run().map(NativeBytes::from),
            container_mesh_uuid: body.container_mesh_uuid.as_ref(),
            fusion_uuid_offset: body.guid.value_offset(),
            transform: body.placement.transform,
            transform_offsets: body.placement.transform_offsets(),
            scope_reference_offset: body.placement.scope_reference_offset(),
            wrapper_reference_offset: body.placement.wrapper_reference_offset(),
            owner_reference_offset: body.placement.owner_reference_offset(),
            guid_reference_offset: body.placement.guid_reference_offset(),
            scene_node_reference_offset: body.placement.scene_node_reference_offset(),
            collection_reference_offset: body.placement.collection_reference_offset(),
            wrapper_body_reference_offset: body.wrapper_body_reference_offset(),
            entry_guid_reference_offset: body.entry.guid_reference_offset(),
            guid_entry_reference_offset: body.guid.entry_reference_offset(),
            scene_state_reference_offset: node
                .map(super::DesignMeshSceneNode::state_reference_offset),
            scene_auxiliary_reference_offset: node
                .map(super::DesignMeshSceneNode::auxiliary_reference_offset),
            tessellation_id: body.tessellation_id.as_ref(),
        }
        .serialize(serializer)
    }
}

impl Serialize for DesignMeshBody {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        BodyRef(self).serialize(serializer)
    }
}

struct TextureRef<'a> {
    table: &'a DesignMeshTextureTable,
    resource: &'a DesignMeshTextureResource,
}

impl Serialize for TextureRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            ordinal: u32,
            resource_guid: &'a super::DesignGuidText,
            flags_guid_offset: u64,
            flags: u32,
            flags_offset: u64,
            filename_ordinal: u32,
            filename_guid_offset: u64,
            filename_record: RecordRef<'a>,
            filename_record_reference_offset: u64,
            filename: &'a str,
            filename_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            archive_entry_name: Option<&'a str>,
            asset: &'a super::AssetId,
        }
        let resource = self.resource;
        let flags_start = self.table.record.byte_offset()
            + u64_from_index(crate::layout::paramesh_texture_table_prefix::LEN);
        let filenames_start = self.table.filename_count_offset() + 4;
        let flags_guid_offset =
            flags_start + MESH_TEXTURE_FLAGS_ENTRY_BYTES * u64::from(resource.ordinal) + 4;
        let filename_guid_offset = filenames_start
            + MESH_TEXTURE_FILENAME_ENTRY_BYTES * u64::from(resource.filename_ordinal)
            + 4;
        Wire {
            ordinal: resource.ordinal,
            resource_guid: &resource.resource_guid,
            flags_guid_offset,
            flags: resource.flags,
            flags_offset: flags_guid_offset + 36,
            filename_ordinal: resource.filename_ordinal,
            filename_guid_offset,
            filename_record: RecordRef::from_identity(resource.file.record()),
            filename_record_reference_offset: filename_guid_offset + 36,
            filename: resource.file.filename(),
            filename_offset: resource.file.filename_offset(),
            archive_entry_name: resource.file.archive_entry_name(),
            asset: &resource.asset,
        }
        .serialize(serializer)
    }
}

struct TextureRows<'a>(Option<&'a DesignMeshTextureTable>);

impl Serialize for TextureRows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.into_iter().flat_map(|table| {
            let rows = table.resources.iter();
            rows.map(move |resource| TextureRef { table, resource })
        }))
    }
}

struct BodyReferenceOffsets {
    start: u64,
    count: u32,
}

impl Serialize for BodyReferenceOffsets {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq((0..self.count).map(|index| self.start + 11 * u64::from(index)))
    }
}

struct ScopeRows<'a>(&'a [DesignMeshScope]);

impl Serialize for ScopeRows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(rename = "scope_record")]
            record: RecordRef<'a>,
            #[serde(rename = "scope_base_record")]
            base_record: RecordRef<'a>,
            #[serde(rename = "scope_owner_record_index")]
            owner_record_index: u32,
            #[serde(rename = "scope_owner_reference_offset")]
            owner_reference_offset: u64,
            #[serde(rename = "scope_body_count_offset")]
            body_count_offset: u64,
            #[serde(rename = "scope_flagged_word", skip_serializing_if = "Option::is_none")]
            flagged_word: Option<u32>,
            #[serde(
                rename = "scope_absent_body_records",
                skip_serializing_if = "<[u32]>::is_empty"
            )]
            absent_body_records: &'a [u32],
        }
        serializer.collect_seq(self.0.iter().map(|scope| Wire {
            record: RecordRef::from_identity(scope.record()),
            base_record: RecordRef::scope_base(scope),
            owner_record_index: scope.owner_record_index(),
            owner_reference_offset: scope.owner_reference_offset(),
            body_count_offset: scope.body_count_offset(),
            flagged_word: scope.flagged_word(),
            absent_body_records: &scope.absent_body_records,
        }))
    }
}

struct ScopeOffsets<'a>(&'a DesignMeshFeature);

impl Serialize for ScopeOffsets<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.scope_body_reference_offsets())
    }
}

impl Serialize for DesignMeshFeature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            scopes: ScopeRows<'a>,
            collection_record: RecordRef<'a>,
            collection_base_record: RecordRef<'a>,
            #[serde(skip_serializing_if = "Option::is_none")]
            collection_flagged_data: Option<&'a super::DesignMeshFlaggedCollection>,
            #[serde(skip_serializing_if = "Option::is_none")]
            collection_received_count: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            texture_table_record: Option<RecordRef<'a>>,
            body_count_offsets: [u64; 2],
            body_record_indices: SliceColumn<'a, DesignMeshBody, u32>,
            scope_body_reference_offsets: ScopeOffsets<'a>,
            collection_body_reference_offsets: BodyReferenceOffsets,
            texture_table_reference_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            collection_owner_record: Option<RecordRef<'a>>,
            collection_owner_reference_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            collection_owner_backlink_offset: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            collection_owner_name_count: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            collection_owner_native_frame: Option<NativeBytes<&'a [u8]>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            texture_flags_count_offset: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            texture_filename_count_offset: Option<u64>,
            bodies: SliceColumn<'a, DesignMeshBody, BodyRef<'a>>,
            #[serde(skip_serializing_if = "<[super::DesignMeshUnjoinedBody]>::is_empty")]
            unjoined_bodies: &'a [super::DesignMeshUnjoinedBody],
            textures: TextureRows<'a>,
            #[serde(skip_serializing_if = "<[super::DesignMeshOperationBody]>::is_empty")]
            operation_bodies: &'a [super::DesignMeshOperationBody],
        }
        let collection_start = self.collection.record().byte_offset()
            + self.collection.prefix_len()
            + u64_from_index(crate::layout::paramesh_mesh_collection_base_prefix::LEN);
        let body_count = u32::try_from(self.bodies.len() + self.unjoined_bodies.len())
            .map_err(|_| serde::ser::Error::custom("mesh body count exceeds u32"))?;
        let (table, owner) = (self.texture_table.as_ref(), self.collection_owner.as_ref());
        Wire {
            id: &self.id,
            scopes: ScopeRows(&self.scopes),
            collection_record: RecordRef::from_identity(self.collection.record()),
            collection_base_record: RecordRef::collection_base(&self.collection),
            collection_flagged_data: self.collection.flagged_data.as_ref(),
            collection_received_count: self.collection.received_count(),
            texture_table_record: table.map(|table| RecordRef::from_identity(table.record())),
            body_count_offsets: self.body_count_offsets(),
            body_record_indices: SliceColumn::new(&self.bodies, |body| {
                body.placement.record.record_index()
            }),
            scope_body_reference_offsets: ScopeOffsets(self),
            collection_body_reference_offsets: BodyReferenceOffsets {
                start: collection_start,
                count: body_count,
            },
            texture_table_reference_offset: self.collection.texture_table_reference_offset(),
            collection_owner_record: owner.map(|owner| RecordRef::from_identity(&owner.record)),
            collection_owner_reference_offset: self.collection.owner_reference_offset(),
            collection_owner_backlink_offset: owner
                .map(super::DesignMeshCollectionOwner::backlink_offset),
            collection_owner_name_count: owner
                .and_then(super::DesignMeshCollectionOwner::name_count),
            collection_owner_native_frame: owner
                .and_then(super::DesignMeshCollectionOwner::native_frame)
                .map(NativeBytes::from),
            texture_flags_count_offset: table
                .map(super::DesignMeshTextureTable::flags_count_offset),
            texture_filename_count_offset: table
                .map(super::DesignMeshTextureTable::filename_count_offset),
            bodies: SliceColumn::new(&self.bodies, BodyRef),
            unjoined_bodies: &self.unjoined_bodies,
            textures: TextureRows(table),
            operation_bodies: &self.operation_bodies,
        }
        .serialize(serializer)
    }
}
