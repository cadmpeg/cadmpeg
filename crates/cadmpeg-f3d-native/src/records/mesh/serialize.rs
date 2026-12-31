// SPDX-License-Identifier: Apache-2.0
//! Borrowed native wire for the complete Design mesh feature graph.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

use super::{
    DesignMeshBody, DesignMeshBodyWireRef, DesignMeshCollection, DesignMeshFeature,
    DesignMeshFeatureWireRef, DesignMeshFixedRecord, DesignMeshRecordIdentity,
    DesignMeshRecordIdentityWireRef, DesignMeshSceneNodeForm, DesignMeshScope,
    DesignMeshTextureResource, DesignMeshTextureResourceWireRef, DesignMeshTextureTable,
    MeshScopeWireRef, MESH_TEXTURE_FILENAME_ENTRY_BYTES, MESH_TEXTURE_FLAGS_ENTRY_BYTES,
};
use crate::records::serde_column::SliceColumn;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::Serialize;

impl<'a> DesignMeshRecordIdentityWireRef<'a> {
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
    ) -> Result<Self, &'static str> {
        Ok(Self {
            class_tag: class_tag.as_str(),
            record_index: record.record_index.get(),
            byte_offset: record
                .byte_offset
                .checked_add(prefix)
                .ok_or("mesh tail byte_offset overflows")?,
            frame_length: record
                .frame_length
                .checked_sub(prefix)
                .ok_or("mesh tail frame_length underflows")?,
        })
    }

    fn scope_base(scope: &'a DesignMeshScope) -> Result<Self, &'static str> {
        let frame_length = u64_from_index(crate::layout::paramesh_feature_scope_base::LEN);
        let prefix = scope
            .record
            .frame_length
            .checked_sub(frame_length)
            .ok_or("scope base length exceeds scope frame")?;
        Self::tail_of(&scope.record, &scope.base_class_tag, prefix)
    }

    fn collection_base(collection: &'a DesignMeshCollection) -> Result<Self, &'static str> {
        Self::tail_of(
            &collection.record,
            &collection.base_class_tag,
            collection.prefix_len(),
        )
    }
}

pub(super) struct BodyRef<'a>(&'a DesignMeshBody);

impl Serialize for BodyRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let body = self.0;
        let link = body.scene_link.as_ref();
        let node = link.map(|link| &link.node);
        let node_record = node.map(|node| match &node.form {
            DesignMeshSceneNodeForm::Compact(record) => {
                DesignMeshRecordIdentityWireRef::from_fixed(record)
            }
            DesignMeshSceneNodeForm::Placed { record, .. } => {
                DesignMeshRecordIdentityWireRef::from_fixed(record)
            }
        });
        let node_transform = node.and_then(super::DesignMeshSceneNode::transform);
        DesignMeshBodyWireRef {
            scope_record_index: body.scope_record_index,
            scope_body_ordinal: body.scope_body_ordinal,
            geometry_scope_record_index: body.geometry_scope_record_index,
            unsettled_scope_record_index: body.unsettled_scope_record_index,
            body_words: &body.words,
            body_words_offset: body
                .placement
                .record()
                .byte_offset()
                .checked_add(u64_from_index(
                    crate::layout::paramesh_mesh_body_join_prefix::BODY_WORD,
                ))
                .ok_or_else(|| serde::ser::Error::custom("body_words_offset overflows"))?,
            split_streams: &body.split_streams,
            face_group_metadata: body.face_group_metadata.as_ref(),
            body_record: DesignMeshRecordIdentityWireRef::from_identity(&body.placement.record),
            body_name: body.placement.body_name.as_deref(),
            body_native_frame: body.placement.native_frame.as_ref().map(NativeBytes::from),
            body_variable_layout: body.placement.variable_layout.as_ref(),
            entry_name_record: DesignMeshRecordIdentityWireRef::from_identity(&body.entry.record),
            guid_record: DesignMeshRecordIdentityWireRef::from_identity(&body.guid.record),
            wrapper_record: DesignMeshRecordIdentityWireRef::from_identity(&body.wrapper_record),
            wrapper_opaque_tail: body.wrapper_opaque_tail.as_ref().map(NativeBytes::from),
            scene_state_record: DesignMeshRecordIdentityWireRef::from_fixed(
                &body.scene_state.record,
            ),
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
                .map(|link| DesignMeshRecordIdentityWireRef::from_identity(&link.auxiliary_record)),
            owner_record: DesignMeshRecordIdentityWireRef::from_identity(&body.owner_record),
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
        let resource = self.resource;
        let flags_start = self
            .table
            .record
            .byte_offset()
            .checked_add(u64_from_index(
                crate::layout::paramesh_texture_table_prefix::LEN,
            ))
            .ok_or_else(|| serde::ser::Error::custom("texture flags_start overflows"))?;
        let filenames_start = self
            .table
            .filename_count_offset()
            .checked_add(4)
            .ok_or_else(|| serde::ser::Error::custom("texture filenames_start overflows"))?;
        let flags_guid_offset = u64::from(resource.ordinal)
            .checked_mul(MESH_TEXTURE_FLAGS_ENTRY_BYTES)
            .and_then(|offset| offset.checked_add(4))
            .and_then(|delta| flags_start.checked_add(delta))
            .ok_or_else(|| serde::ser::Error::custom("texture flags_guid_offset overflows"))?;
        let filename_guid_offset = u64::from(resource.filename_ordinal)
            .checked_mul(MESH_TEXTURE_FILENAME_ENTRY_BYTES)
            .and_then(|offset| offset.checked_add(4))
            .and_then(|delta| filenames_start.checked_add(delta))
            .ok_or_else(|| serde::ser::Error::custom("texture filename_guid_offset overflows"))?;
        let flags_offset = flags_guid_offset
            .checked_add(36)
            .ok_or_else(|| serde::ser::Error::custom("texture flags_offset overflows"))?;
        let filename_record_reference_offset =
            filename_guid_offset.checked_add(36).ok_or_else(|| {
                serde::ser::Error::custom("texture filename_record_reference_offset overflows")
            })?;
        DesignMeshTextureResourceWireRef {
            ordinal: resource.ordinal,
            resource_guid: &resource.resource_guid,
            flags_guid_offset,
            flags: resource.flags,
            flags_offset,
            filename_ordinal: resource.filename_ordinal,
            filename_guid_offset,
            filename_record: DesignMeshRecordIdentityWireRef::from_identity(resource.file.record()),
            filename_record_reference_offset,
            filename: resource.file.filename(),
            filename_offset: resource.file.filename_offset(),
            archive_entry_name: resource.file.archive_entry_name(),
            asset: &resource.asset,
        }
        .serialize(serializer)
    }
}

pub(super) struct TextureRows<'a>(pub(super) Option<&'a DesignMeshTextureTable>);

impl Serialize for TextureRows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.into_iter().flat_map(|table| {
            let rows = table.resources.iter();
            rows.map(move |resource| TextureRef { table, resource })
        }))
    }
}

pub(super) struct BodyReferenceOffsets {
    start: u64,
    count: u32,
}

impl Serialize for BodyReferenceOffsets {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let offsets = (0..self.count)
            .map(|index| {
                u64::from(index)
                    .checked_mul(11)
                    .and_then(|step| self.start.checked_add(step))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| serde::ser::Error::custom("body reference offset overflows"))?;
        serializer.collect_seq(offsets)
    }
}

pub(super) struct ScopeRows<'a>(&'a [DesignMeshScope]);

impl Serialize for ScopeRows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let rows = self
            .0
            .iter()
            .map(|scope| {
                Ok(MeshScopeWireRef {
                    record: DesignMeshRecordIdentityWireRef::from_identity(scope.record()),
                    base_record: DesignMeshRecordIdentityWireRef::scope_base(scope)
                        .map_err(serde::ser::Error::custom)?,
                    owner_record_index: scope.owner_record_index(),
                    owner_reference_offset: scope.owner_reference_offset(),
                    body_count_offset: scope.body_count_offset(),
                    flagged_word: scope.flagged_word(),
                    absent_body_records: &scope.absent_body_records,
                })
            })
            .collect::<Result<Vec<_>, S::Error>>()?;
        serializer.collect_seq(rows)
    }
}

pub(super) struct ScopeOffsets<'a>(&'a DesignMeshFeature);

impl Serialize for ScopeOffsets<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.scope_body_reference_offsets())
    }
}

impl Serialize for DesignMeshFeature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let collection_start = self
            .collection
            .record()
            .byte_offset()
            .checked_add(self.collection.prefix_len())
            .and_then(|offset| {
                offset.checked_add(u64_from_index(
                    crate::layout::paramesh_mesh_collection_base_prefix::LEN,
                ))
            })
            .ok_or_else(|| serde::ser::Error::custom("collection_start overflows"))?;
        let body_count = self
            .bodies
            .len()
            .checked_add(self.unjoined_bodies.len())
            .and_then(|count| u32::try_from(count).ok())
            .ok_or_else(|| serde::ser::Error::custom("mesh body count exceeds u32"))?;
        let collection_base_record =
            DesignMeshRecordIdentityWireRef::collection_base(&self.collection)
                .map_err(serde::ser::Error::custom)?;
        let (table, owner) = (self.texture_table.as_ref(), self.collection_owner.as_ref());
        DesignMeshFeatureWireRef {
            id: &self.id,
            scopes: ScopeRows(&self.scopes),
            collection_record: DesignMeshRecordIdentityWireRef::from_identity(
                self.collection.record(),
            ),
            collection_base_record,
            collection_flagged_data: self.collection.flagged_data.as_ref(),
            collection_received_count: self.collection.received_count(),
            texture_table_record: table
                .map(|table| DesignMeshRecordIdentityWireRef::from_identity(table.record())),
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
            collection_owner_record: owner
                .map(|owner| DesignMeshRecordIdentityWireRef::from_identity(&owner.record)),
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
