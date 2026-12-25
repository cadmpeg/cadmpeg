// SPDX-License-Identifier: Apache-2.0
//! Outer `7C08` feature and object-ownership graph decoder.

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::{View, WorkBudget};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::Range;

use crate::checked::Extents;
use crate::layout::outer_alias_row as alias_row;
use crate::native::feature_tree::CatiaFieldToken;
use crate::wire::source_frame::blocks;
use crate::wire::tokens::{catalog_entry, entity_identity};
use crate::{catalog, entity_table, value_block};

pub(crate) mod fields;
pub(crate) mod inline;

/// One decoded outer object graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ObjectGraph {
    /// Offset of the selected `7C08` root.
    pub(crate) pos: usize,
    /// Root total length, including its six-byte header.
    pub(crate) total_len: usize,
    /// Byte offset of the immediately associated `7C02` schema catalog.
    pub(crate) catalog_pos: Option<usize>,
    /// Consecutive `7C09` records.
    pub(crate) records: Vec<ObjectRecord>,
}

/// One `7C09` object record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ObjectRecordWire", into = "ObjectRecordWire")]
pub(crate) struct ObjectRecord {
    /// Record byte offset.
    pub(crate) pos: usize,
    /// Record total length, including its six-byte header.
    pub(crate) total_len: usize,
    /// First head byte.
    pub(crate) lead: u8,
    /// Inline body or nested head and payload.
    body: ObjectRecordBody,
}

// Serialized role fields are retained for wire compatibility and checked once on input.
#[derive(Serialize, Deserialize)]
struct ObjectRecordWire {
    pos: usize,
    total_len: usize,
    lead: u8,
    body: ObjectRecordBody,
    owner_ref: Option<u32>,
    class_ref: Option<u32>,
    storage_ref: Option<u32>,
}

impl From<ObjectRecord> for ObjectRecordWire {
    fn from(record: ObjectRecord) -> Self {
        let roles = record.roles();
        Self {
            pos: record.pos,
            total_len: record.total_len,
            lead: record.lead,
            body: record.body,
            owner_ref: roles.owner,
            class_ref: roles.class_ref,
            storage_ref: roles.storage_ref,
        }
    }
}

impl TryFrom<ObjectRecordWire> for ObjectRecord {
    type Error = &'static str;

    fn try_from(wire: ObjectRecordWire) -> Result<Self, Self::Error> {
        let supplied = HeadRoles {
            owner: wire.owner_ref,
            class_ref: wire.class_ref,
            storage_ref: wire.storage_ref,
        };
        let record = Self {
            pos: wire.pos,
            total_len: wire.total_len,
            lead: wire.lead,
            body: wire.body,
        };
        if supplied != record.roles() {
            return Err("object record roles disagree with head tokens");
        }
        Ok(record)
    }
}

/// Inline or nested body of one `7C09` object record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ObjectRecordBodyWire", into = "ObjectRecordBodyWire")]
enum ObjectRecordBody {
    /// Complete alternate inline body when the record has no nested `7C0A`.
    Inline(Vec<u8>),
    /// Nested head tokens and `7C0A` payload.
    Nested {
        /// Decoded head tokens.
        head: Vec<HeadToken>,
        /// Decoded nested payload.
        payload: ObjectPayload,
    },
}

#[derive(Serialize, Deserialize)]
enum ObjectRecordBodyWire {
    /// Complete alternate inline body when the record has no nested `7C0A`.
    Inline(cadmpeg_ir::native::bytes::NativeBytes),
    /// Nested head tokens and `7C0A` payload.
    Nested {
        /// Decoded head tokens.
        head: Vec<HeadToken>,
        /// Decoded nested payload.
        payload: ObjectPayload,
        /// Structural payload classification.
        subtype: PayloadSubtype,
    },
}

impl From<ObjectRecordBody> for ObjectRecordBodyWire {
    fn from(body: ObjectRecordBody) -> Self {
        match body {
            ObjectRecordBody::Inline(bytes) => Self::Inline(bytes.into()),
            ObjectRecordBody::Nested { head, payload } => Self::Nested {
                subtype: classify(&payload.fields),
                head,
                payload,
            },
        }
    }
}
impl TryFrom<ObjectRecordBodyWire> for ObjectRecordBody {
    type Error = &'static str;
    fn try_from(wire: ObjectRecordBodyWire) -> Result<Self, Self::Error> {
        match wire {
            ObjectRecordBodyWire::Inline(bytes) => Ok(Self::Inline(bytes.into_inner())),
            ObjectRecordBodyWire::Nested {
                head,
                payload,
                subtype,
            } => {
                if subtype != classify(&payload.fields) {
                    return Err("subtype disagrees with payload");
                }
                Ok(Self::Nested { head, payload })
            }
        }
    }
}

impl ObjectRecord {
    pub(crate) fn roles(&self) -> HeadRoles {
        head_roles(self.head())
    }

    pub(crate) fn inline_body(&self) -> Option<&[u8]> {
        match &self.body {
            ObjectRecordBody::Inline(bytes) => Some(bytes),
            ObjectRecordBody::Nested { .. } => None,
        }
    }

    pub(crate) fn head(&self) -> &[HeadToken] {
        match &self.body {
            ObjectRecordBody::Inline(_) => &[],
            ObjectRecordBody::Nested { head, .. } => head,
        }
    }

    pub(crate) fn payload(&self) -> &ObjectPayload {
        match &self.body {
            ObjectRecordBody::Inline(_) => {
                static EMPTY: ObjectPayload = ObjectPayload {
                    size: 0,
                    fields: Vec::new(),
                    nonzero_list_openers: 0,
                };
                &EMPTY
            }
            ObjectRecordBody::Nested { payload, .. } => payload,
        }
    }

    #[cfg(test)]
    fn subtype(&self) -> PayloadSubtype {
        classify(&self.payload().fields)
    }
}

/// Token in a `7C09` record head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum HeadToken {
    /// Initial head lead.
    Lead(u8),
    /// `0x00` marker before the persistent identity.
    IdentityMarker,
    /// `0x01` marker before the class.
    Separator,
    /// `0xfd` marker before the class of a class-lead head.
    DefinitionMarker,
    /// Runtime class number in the high four bits of the lead.
    LeadClass(u32),
    /// Zero-based catalog entry of the field slot.
    Field(u32),
    /// Runtime class number.
    Class(u32),
    /// Persistent identity.
    PersistentIdentity(u32),
    /// Entity identity.
    Reference(u32),
    /// Bytes `e5 <length:u32le> <bytes>` or `f6 <bytes[16]>` before the token
    /// of a slot.
    Prefix(NativeBytes<Vec<u8>>),
    /// `0xfe` in place of the last slot.
    Absent,
    /// Byte of a head that the head grammar does not cover.
    Literal(u8),
    /// Escaped absent-handle sentinel.
    NullHandle,
}

/// Decoded `7C0A` tagged-atom payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ObjectPayload {
    /// Payload size in bytes.
    pub(crate) size: usize,
    /// Decoded fields in serialization order.
    pub(crate) fields: Vec<PayloadField>,
    /// Number of `3B` lists decoded with a discarded nonzero opener selector.
    #[serde(skip)]
    pub(crate) nonzero_list_openers: usize,
}

/// Item within a count-prefixed `0x3b` list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ListItem {
    /// Entity named after an `0x81` byte.
    Reference {
        /// Entity identity.
        value: u32,
        /// Byte offset of the item within the payload.
        offset: usize,
    },
    /// Field of an entity (`09 [E5 <length> <bytes>] <identity> <field>`).
    FieldOf {
        /// Entity identity, or zero where an `E5` descriptor names another document.
        value: u32,
        /// Field selector token.
        field: CatiaFieldToken,
        /// Byte offset of the item within the payload.
        offset: usize,
    },
    /// Untagged atom value.
    Atom {
        /// Decoded atom value.
        value: u32,
        /// Byte offset of the item within the payload.
        offset: usize,
    },
}

/// One schema-free field in a `7C0A` payload.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PayloadFieldWire")]
pub(crate) enum PayloadField {
    /// Untagged atom.
    Atom {
        /// Decoded atom value.
        value: u32,
        /// Byte offset within the payload.
        offset: usize,
    },
    /// Entity named after an `0x81` byte. The value is zero where that byte
    /// opens no entity.
    Reference {
        /// Entity identity.
        value: u32,
        /// Byte offset of the `0x81` byte within the payload.
        offset: usize,
    },
    /// Wide `0x32` field selector.
    Field {
        /// One-based catalog ordinal.
        ordinal: u32,
        /// Byte offset within the payload.
        offset: usize,
    },
    /// Scalar field tagged `0x3a`, `0x39`, or `0x7a`.
    Scalar {
        /// Scalar field tag.
        tag: u8,
        /// Decoded scalar value.
        value: u32,
        /// Byte offset within the payload.
        offset: usize,
    },
    /// Length-framed `0xe5` binary descriptor.
    Blob {
        /// Complete blob bytes.
        bytes: NativeBytes<Vec<u8>>,
        /// Byte offset within the payload.
        offset: usize,
    },
    /// Count-prefixed `0x3b` list.
    List {
        /// Count atom of the list header: the number of members plus one.
        declared_count: u32,
        /// Available decoded list items.
        items: Vec<ListItem>,
        /// The final member has no persistent-identity token.
        unclosed: bool,
        /// Byte offset within the payload.
        offset: usize,
    },
    /// `0x0d` sentinel.
    Sentinel {
        /// Byte offset within the payload.
        offset: usize,
    },
    /// `0xfe` payload terminator.
    Terminator,
}

#[derive(Serialize, Deserialize)]
enum PayloadFieldWire {
    Atom {
        value: u32,
        offset: usize,
    },
    Reference {
        value: u32,
        offset: usize,
    },
    Field {
        ordinal: u32,
        offset: usize,
    },
    Scalar {
        tag: u8,
        value: u32,
        offset: usize,
    },
    Blob {
        declared_len: usize,
        bytes: NativeBytes<Vec<u8>>,
        offset: usize,
    },
    List {
        declared_count: u32,
        items: Vec<ListItem>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unclosed: bool,
        offset: usize,
    },
    Sentinel {
        offset: usize,
    },
    Terminator,
}

#[derive(Serialize)]
enum PayloadFieldWireRef<'a> {
    Atom {
        value: u32,
        offset: usize,
    },
    Reference {
        value: u32,
        offset: usize,
    },
    Field {
        ordinal: u32,
        offset: usize,
    },
    Scalar {
        tag: u8,
        value: u32,
        offset: usize,
    },
    Blob {
        declared_len: usize,
        bytes: NativeBytes<&'a [u8]>,
        offset: usize,
    },
    List {
        declared_count: u32,
        items: &'a [ListItem],
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        unclosed: bool,
        offset: usize,
    },
    Sentinel {
        offset: usize,
    },
    Terminator,
}

impl Serialize for PayloadField {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let view = match self {
            Self::Atom { value, offset } => PayloadFieldWireRef::Atom {
                value: *value,
                offset: *offset,
            },
            Self::Reference { value, offset } => PayloadFieldWireRef::Reference {
                value: *value,
                offset: *offset,
            },
            Self::Field { ordinal, offset } => PayloadFieldWireRef::Field {
                ordinal: *ordinal,
                offset: *offset,
            },
            Self::Scalar { tag, value, offset } => PayloadFieldWireRef::Scalar {
                tag: *tag,
                value: *value,
                offset: *offset,
            },
            Self::Blob { bytes, offset } => PayloadFieldWireRef::Blob {
                declared_len: bytes.len(),
                bytes: bytes.into(),
                offset: *offset,
            },
            Self::List {
                declared_count,
                items,
                unclosed,
                offset,
            } => PayloadFieldWireRef::List {
                declared_count: *declared_count,
                items,
                unclosed: *unclosed,
                offset: *offset,
            },
            Self::Sentinel { offset } => PayloadFieldWireRef::Sentinel { offset: *offset },
            Self::Terminator => PayloadFieldWireRef::Terminator,
        };
        view.serialize(serializer)
    }
}

#[cfg(test)]
impl From<PayloadField> for PayloadFieldWire {
    fn from(value: PayloadField) -> Self {
        match value {
            PayloadField::Atom { value, offset } => Self::Atom { value, offset },
            PayloadField::Reference { value, offset } => Self::Reference { value, offset },
            PayloadField::Field { ordinal, offset } => Self::Field { ordinal, offset },
            PayloadField::Scalar { tag, value, offset } => Self::Scalar { tag, value, offset },
            PayloadField::Blob { bytes, offset } => Self::Blob {
                declared_len: bytes.len(),
                bytes,
                offset,
            },
            PayloadField::List {
                declared_count,
                items,
                unclosed,
                offset,
            } => Self::List {
                declared_count,
                items,
                unclosed,
                offset,
            },
            PayloadField::Sentinel { offset } => Self::Sentinel { offset },
            PayloadField::Terminator => Self::Terminator,
        }
    }
}
impl TryFrom<PayloadFieldWire> for PayloadField {
    type Error = &'static str;
    fn try_from(wire: PayloadFieldWire) -> Result<Self, Self::Error> {
        match wire {
            PayloadFieldWire::Atom { value, offset } => Ok(Self::Atom { value, offset }),
            PayloadFieldWire::Reference { value, offset } => Ok(Self::Reference { value, offset }),
            PayloadFieldWire::Field { ordinal, offset } => Ok(Self::Field { ordinal, offset }),
            PayloadFieldWire::Scalar { tag, value, offset } => {
                Ok(Self::Scalar { tag, value, offset })
            }
            PayloadFieldWire::Blob {
                declared_len,
                bytes,
                offset,
            } => {
                if declared_len != bytes.len() {
                    return Err("declared_len disagrees with blob bytes");
                }
                Ok(Self::Blob { bytes, offset })
            }
            PayloadFieldWire::List {
                declared_count,
                items,
                unclosed,
                offset,
            } => Ok(Self::List {
                declared_count,
                items,
                unclosed,
                offset,
            }),
            PayloadFieldWire::Sentinel { offset } => Ok(Self::Sentinel { offset }),
            PayloadFieldWire::Terminator => Ok(Self::Terminator),
        }
    }
}

/// Structural role of a decoded payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum PayloadSubtype {
    /// Contains at least two scalar/atom/atom triplets.
    TripletChain,
    /// Contains a list with at least three declared items.
    ListAggregator,
    /// Contains a binary descriptor blob.
    Blob,
    /// Contains at least two atoms without triplets or lists.
    AtomVector,
    /// Empty or terminator-only payload.
    Empty,
    /// Payload combines other field shapes.
    Mixed,
}

/// Classification of the four-byte word preceding a surface-alias marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum AliasLead {
    /// Low byte `0x01`: ordinary surface-support storage.
    SurfaceSupportStorage,
    /// Exact value `0x8e`: E5-linked surface storage.
    E5LinkedSurfaceStorage,
    /// Exact value `0x8f`: ordinal-linked alias storage.
    OrdinalLinkedStorage8f,
    /// Zero word preceding a complete grouped-alias core.
    NonSurfaceAlias,
    /// Other admitted word preceding a complete alias core.
    Unclassified(u32),
}

impl AliasLead {
    /// Classification of a stored alias lead word.
    pub(crate) fn from_raw(raw: u32) -> Self {
        if raw & 0xff == 1 {
            Self::SurfaceSupportStorage
        } else {
            match raw {
                0x8e => Self::E5LinkedSurfaceStorage,
                0x8f => Self::OrdinalLinkedStorage8f,
                0 => Self::NonSurfaceAlias,
                _ => Self::Unclassified(raw),
            }
        }
    }
}

/// Group-allocation header attached to an outer surface-alias row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AliasGroupMembership {
    /// `ObjectModeler` node prototype.
    pub(crate) prototype: u32,
    /// Identity shared by the nodes in one alias group.
    pub(crate) group_id: u32,
    /// Four-byte allocation slot beginning in F1's third byte.
    pub(crate) target_slot: u32,
    /// Complete bounded storage prefix between the group header and alias marker.
    pub(crate) storage_prefix: NativeBytes<Vec<u8>>,
}

/// Fixed 20-byte core of an outer `01 00 04 00` surface-alias row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceAlias {
    /// Marker byte offset.
    pub(crate) pos: usize,
    /// Byte offset of the row frame. The marker sits at
    /// `outer_alias_row::MARKER` inside the row, and a row is admitted only
    /// when that many bytes precede the marker, so this offset is inside the
    /// image and never aliases the file head.
    row_pos: usize,
    /// Complete preceding word.
    pub(crate) lead_raw: u32,
    /// Complete stored tag word.
    pub(crate) tag_raw: u32,
    /// Single-byte row flag.
    pub(crate) flag: u8,
    /// Three-byte F1 field.
    pub(crate) f1: [u8; 3],
    /// First trailing fixed-width field.
    pub(crate) f2: u32,
    /// Second trailing fixed-width field.
    pub(crate) f3: u32,
    /// Group-allocation header immediately preceding this alias core.
    pub(crate) group: Option<AliasGroupMembership>,
}

impl SurfaceAlias {
    /// Classification of the stored alias lead word.
    fn lead(&self) -> AliasLead {
        AliasLead::from_raw(self.lead_raw)
    }
    /// Low 24 bits of the stored tag word.
    fn tag(&self) -> u32 {
        self.tag_raw & 0x00ff_ffff
    }
    /// Entity-table ordinal from the F1 field.
    #[cfg(test)]
    fn entity_record_ordinal(&self) -> u8 {
        self.f1[2]
    }
}

/// Decode fixed surface-alias row cores from an outer body.
pub(crate) fn surface_aliases(
    data: &[u8],
    segments: &[crate::container::FinjplSegment],
) -> Vec<SurfaceAlias> {
    const MARKER: [u8; 4] = [0x01, 0x00, 0x04, 0x00];
    let mut aliases = Vec::new();
    for pos in memchr::memmem::find_iter(data, &MARKER) {
        if crate::storage_property::is_member(data, pos, segments) {
            continue;
        }
        let Some(row) = pos.checked_sub(alias_row::MARKER) else {
            continue;
        };
        let Some(tag_raw) = View::u32_le_at(data, row + alias_row::TAG) else {
            continue;
        };
        if row + alias_row::LEN > data.len() {
            continue;
        }
        let Some(lead_raw) = View::u32_le_at(data, row + alias_row::LEAD) else {
            continue;
        };
        let group = alias_group_membership(data, pos);
        if lead_raw & 0xff != 1 && !matches!(lead_raw, 0x8e | 0x8f) && group.is_none() {
            continue;
        }
        let f1 = [
            data[row + alias_row::F1],
            data[row + alias_row::F1 + 1],
            data[row + alias_row::F1 + 2],
        ];
        let (Some(f2), Some(f3)) = (
            View::u32_le_at(data, row + alias_row::F2),
            View::u32_le_at(data, row + alias_row::F3),
        ) else {
            continue;
        };
        aliases.push(SurfaceAlias {
            pos,
            row_pos: row,
            lead_raw,
            tag_raw,
            flag: data[row + alias_row::FLAG],
            f1,
            f2,
            f3,
            group,
        });
    }
    aliases
}

/// The surface tag that each alias row stands for. `rows` gives the lead, the
/// group and the tag of each row. A surface row stands for its own tag. A
/// non-surface row stands for the one surface row of its group.
pub(crate) fn canonical_surface_tags<'a>(
    rows: impl Iterator<Item = (AliasLead, Option<&'a AliasGroupMembership>, u32)> + Clone,
) -> Vec<Option<u32>> {
    let key = |group: &AliasGroupMembership| (group.prototype, group.group_id);
    let mut stored_by_group = HashMap::<(u32, u32), Option<u32>>::new();
    for (lead, group, tag) in rows.clone() {
        if let (AliasLead::SurfaceSupportStorage, Some(group)) = (lead, group) {
            stored_by_group
                .entry(key(group))
                .and_modify(|stored| *stored = None)
                .or_insert(Some(tag));
        }
    }
    rows.map(|(lead, group, tag)| match lead {
        AliasLead::SurfaceSupportStorage => Some(tag),
        AliasLead::NonSurfaceAlias => {
            group.and_then(|group| stored_by_group.get(&key(group)).copied().flatten())
        }
        _ => None,
    })
    .collect()
}

/// Resolve the outer persistent-surface alias closure for geometry routes.
///
/// The returned map contains only alias cores outside complete object graphs,
/// value blocks, and catalogs. A `None` value means that the raw tag exists but
/// its canonical target is not unique.
pub(crate) fn surface_alias_tag_map(
    data: &[u8],
    segments: &[crate::container::FinjplSegment],
) -> HashMap<u32, Option<u32>> {
    let paired_object_graph_roots = entity_table::paired_object_graph_roots(data);
    let mut object_graphs = scan(data, &paired_object_graph_roots).graphs;
    let mut value_blocks = value_block::parse(data);
    let mut catalogs = catalog::parse(data).catalogs;
    filter_nested_inventory(&mut object_graphs, &mut value_blocks, &mut catalogs);
    let framed = [
        Extents::new(
            object_graphs
                .iter()
                .map(|graph| (graph.pos, graph.total_len)),
        ),
        Extents::new(
            value_blocks
                .iter()
                .map(|block| (block.pos, block.total_len())),
        ),
        Extents::new(
            catalogs
                .iter()
                .map(|catalog| (catalog.pos, catalog.total_len)),
        ),
    ];

    let mut rows = surface_aliases(data, segments);
    rows.retain(|row| {
        !framed
            .iter()
            .any(|extents| extents.overlap(row.row_pos, 24))
    });

    let canonical = canonical_surface_tags(
        rows.iter()
            .map(|row| (row.lead(), row.group.as_ref(), row.tag())),
    );
    let mut tags = HashMap::<u32, Option<u32>>::new();
    for (row, canonical) in rows.iter().zip(canonical) {
        tags.entry(row.tag())
            .and_modify(|stored| *stored = None)
            .or_insert(canonical);
    }
    tags
}

/// Remove inventories nested inside another frame.
pub(crate) fn filter_nested_inventory(
    graphs: &mut Vec<ObjectGraph>,
    blocks: &mut Vec<value_block::ValueBlock>,
    catalogs: &mut Vec<catalog::Catalog>,
) {
    let graph_owners = Extents::new(graphs.iter().map(|graph| (graph.pos, graph.total_len)));
    blocks.retain(|block| !graph_owners.hold(block.pos, block.total_len()));
    let block_owners = Extents::new(blocks.iter().map(|block| (block.pos, block.total_len())));
    graphs.retain(|graph| !block_owners.hold(graph.pos, graph.total_len));
    let graph_owners = Extents::new(graphs.iter().map(|graph| (graph.pos, graph.total_len)));
    catalogs.retain(|catalog| {
        !graph_owners.hold(catalog.pos, catalog.total_len)
            && !block_owners.hold(catalog.pos, catalog.total_len)
    });
}

fn alias_group_membership(data: &[u8], marker: usize) -> Option<AliasGroupMembership> {
    let mut candidate = None;
    for storage_len in [3usize, 4, 7, 8] {
        let Some(start) = marker.checked_sub(20 + storage_len) else {
            continue;
        };
        let Some(storage) = data.get(start + 20..marker) else {
            continue;
        };
        if data.get(start..start + 2) == Some(&[0x02, 0x00])
            && data.get(start + 10..start + 13) == Some(&[0x00, 0x05, 0x00])
            && data.get(start + 13..start + 17) == Some(&[0x01, 0x00, 0x00, 0x00])
            && data.get(start + 17..start + 20) == Some(&[0x30, 0x00, 0x00])
            && is_alias_group_storage_prefix(storage)
        {
            if candidate.is_some() {
                return None;
            }
            candidate = Some((start, storage));
        }
    }
    let (start, storage) = candidate?;
    let (Some(prototype), Some(group_id), Some(target_slot)) = (
        View::u32_le_at(data, start + 2),
        View::u32_le_at(data, start + 6),
        View::u32_le_at(data, marker + 11),
    ) else {
        return None;
    };
    Some(AliasGroupMembership {
        prototype,
        group_id,
        target_slot,
        storage_prefix: (storage.to_vec()).into(),
    })
}

pub(crate) fn is_alias_group_storage_prefix(storage: &[u8]) -> bool {
    matches!(
        storage,
        [0..=1, 0x00, 0x00]
            | [0..=1, 0..=1, 0x00, 0x00]
            | [0..=1, 0x01, 0x00, _, _, _, _]
            | [0..=1, 0..=1, 0x01, 0x00, _, _, _, _]
    )
}

/// Parse the valid `7C08` candidate containing the most `7C09` records.
pub(crate) fn parse(data: &[u8]) -> Option<ObjectGraph> {
    parse_all(data)
        .into_iter()
        .max_by_key(|graph| graph.records.len())
}

/// Parse every length-closed `7C08` object graph in source order.
pub(crate) fn parse_all(data: &[u8]) -> Vec<ObjectGraph> {
    scan(data, &std::collections::HashMap::new()).graphs
}

/// Record bytes an object-graph scan may walk per input byte, across every
/// candidate.
///
/// Graphs in a real image do not overlap, so the scan walks each record once,
/// or twice in a graph with opaque records. A candidate inside a refused
/// candidate walks the same bytes again; the scan reads no candidate past the
/// allowance.
// resource-cap: MAX_GRAPH_WALK_BYTES_PER_INPUT_BYTE = 4
pub(crate) const MAX_GRAPH_WALK_BYTES_PER_INPUT_BYTE: usize = 16;

/// The object graphs of one document.
pub(crate) struct Scan {
    pub(crate) graphs: Vec<ObjectGraph>,
    /// `7C08` candidates skipped at `MAX_GRAPH_WALK_BYTES_PER_INPUT_BYTE`.
    pub(crate) bounded_candidates: usize,
    /// Heads that both head grammars cover, in a document whose other heads
    /// do not settle the form.
    pub(crate) assumed_heads: usize,
}

/// Parse every length-closed object graph, admitting opaque childless records
/// only when a preceding entity-table run selects the exact root and record
/// cardinality.
pub(crate) fn scan(data: &[u8], paired_roots: &std::collections::HashMap<usize, usize>) -> Scan {
    let catalogs = catalog::parse(data).catalogs;
    let value_blocks = value_block::parse(data);
    scan_with_inventory(data, paired_roots, &catalogs, &value_blocks)
}

/// Parse every length-closed object graph, reusing already-scanned catalogs
/// and value blocks.
pub(crate) fn scan_with_inventory(
    data: &[u8],
    paired_roots: &std::collections::HashMap<usize, usize>,
    catalogs: &[catalog::Catalog],
    value_blocks: &[value_block::ValueBlock],
) -> Scan {
    let catalogs = catalogs
        .iter()
        .rev()
        .map(|catalog| (catalog.pos, catalog))
        .collect::<HashMap<_, _>>();
    let block_ends = value_blocks
        .iter()
        .rev()
        .map(|block| (block.pos, block.pos.checked_add(block.total_len())))
        .collect::<HashMap<_, _>>();
    let walk = WorkBudget::new(
        data.len()
            .checked_mul(MAX_GRAPH_WALK_BYTES_PER_INPUT_BYTE)
            .unwrap_or(data.len()),
    );
    let mut bounded_candidates = 0;
    let roots = blocks(data, 0x08, 0, |frame| {
        let entry_count =
            following_catalog(frame.end, &catalogs, &block_ends).map(|schema| schema.entries.len());
        let graph = parse_candidate(data, &frame, false, entry_count, &walk).or_else(|| {
            let expected_count = paired_roots.get(&frame.start)?;
            parse_candidate(data, &frame, true, entry_count, &walk)
                .filter(|graph| graph.records.len() == *expected_count)
        });
        bounded_candidates += usize::from(graph.is_none() && walk.exhausted());
        graph
    });
    let forms = HeadForms::of(roots.iter().flat_map(|graph| &graph.records));
    let mut graphs = roots
        .into_iter()
        .map(|graph| graph.read(forms.form()))
        .collect::<Vec<_>>();
    for graph in &mut graphs {
        graph.catalog_pos = graph
            .pos
            .checked_add(graph.total_len)
            .and_then(|end| following_catalog(end, &catalogs, &block_ends))
            .map(|catalog| catalog.pos);
    }
    Scan {
        graphs,
        bounded_candidates,
        assumed_heads: forms.assumed(),
    }
}

/// An object graph whose heads wait for the head form of the document.
struct FramedGraph<'b> {
    pos: usize,
    total_len: usize,
    records: Vec<FramedRecord<'b>>,
}

struct FramedRecord<'b> {
    pos: usize,
    total_len: usize,
    lead: u8,
    body: FramedBody<'b>,
}

enum FramedBody<'b> {
    Nested {
        head: HeadReading,
        payload: ObjectPayload,
    },
    Inline(&'b [u8]),
}

impl FramedGraph<'_> {
    fn read(self, form: HeadForm) -> ObjectGraph {
        ObjectGraph {
            pos: self.pos,
            total_len: self.total_len,
            catalog_pos: None,
            records: self
                .records
                .into_iter()
                .map(|record| ObjectRecord {
                    pos: record.pos,
                    total_len: record.total_len,
                    lead: record.lead,
                    body: match record.body {
                        FramedBody::Nested { head, payload } => ObjectRecordBody::Nested {
                            head: head.tokens(form),
                            payload,
                        },
                        FramedBody::Inline(body) => ObjectRecordBody::Inline(body.to_vec()),
                    },
                })
                .collect(),
        }
    }
}

/// The catalog at `graph_end`, or at the end of the value block there.
fn following_catalog<'c>(
    graph_end: usize,
    catalogs: &HashMap<usize, &'c catalog::Catalog>,
    block_ends: &HashMap<usize, Option<usize>>,
) -> Option<&'c catalog::Catalog> {
    let at_block_end = || catalogs.get(&(*block_ends.get(&graph_end)?)?);
    catalogs.get(&graph_end).or_else(at_block_end).copied()
}

/// Parse one `7C08` candidate, charging the bytes of each record to `walk`.
fn parse_candidate<'d>(
    data: &'d [u8],
    frame: &Range<usize>,
    allow_opaque_childless_records: bool,
    entry_count: Option<usize>,
    walk: &WorkBudget,
) -> Option<FramedGraph<'d>> {
    let Range { start: pos, end } = *frame;
    let total_len = frame.len();
    if total_len < 15 {
        return None;
    }
    let mut at = pos + 6;
    let mut records = Vec::new();
    while at + 6 <= end && data.get(at..at + 2) == Some(&[0x7c, 0x09]) {
        let record_len = usize::try_from(View::u32_le_at(data, at + 2)?).ok()?;
        let record_end = at.checked_add(record_len)?;
        if record_len < 6 || record_end > end || !walk.charge_by(record_len) {
            return None;
        }
        let head_start = at + 6;
        let mut children = data[head_start..record_end]
            .windows(2)
            .enumerate()
            .filter_map(|(relative, marker)| {
                if marker != [0x7c, 0x0a] {
                    return None;
                }
                let child = head_start + relative;
                let child_len = usize::try_from(View::u32_le_at(data, child + 2)?).ok()?;
                (child_len >= 6 && child.checked_add(child_len) == Some(record_end))
                    .then_some((child, child_len))
            });
        let child = children.next();
        if child.is_some() && children.next().is_some() {
            return None;
        }
        let body = data.get(head_start..record_end)?;
        let (lead, body_form) = match child {
            Some((child, _)) => {
                let head = data.get(head_start..child)?;
                let lead = *head.first()?;
                let body = FramedBody::Nested {
                    head: HeadReading::of(head),
                    payload: decode_payload_with_catalog(
                        &data[child + 6..record_end],
                        entry_count,
                    )?,
                };
                (lead, body)
            }
            None if inline::parse(body).is_some()
                || (allow_opaque_childless_records && !body.is_empty()) =>
            {
                (body[0], FramedBody::Inline(body))
            }
            None => return None,
        };
        records.push(FramedRecord {
            pos: at,
            total_len: record_len,
            lead,
            body: body_form,
        });
        at = record_end;
    }
    (!records.is_empty() && at == end).then_some(FramedGraph {
        pos,
        total_len,
        records,
    })
}

/// Roles of the entity slots in one object head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeadRoles {
    /// Identity of the owner entity.
    pub(crate) owner: Option<u32>,
    /// Runtime class number.
    pub(crate) class_ref: Option<u32>,
    /// Identity of the containing root entity.
    pub(crate) storage_ref: Option<u32>,
}

/// Lead bit of the field slot.
const HEAD_FIELD: u8 = 0x01;
/// Lead bit of the class slot.
const HEAD_CLASS: u8 = 0x02;
/// Lead bit of the persistent-identity slot. A lead with this bit and without
/// the two bits below it has a marker byte in front of its slots.
const HEAD_IDENTITY: u8 = 0x04;
/// Lead bit of the link slot.
const HEAD_LINK: u8 = 0x08;
/// Lead bit of the owner slot.
const HEAD_OWNER: u8 = 0x10;
/// Lead bit of the root slot.
const HEAD_ROOT: u8 = 0x40;
/// Lead bits that no marked head sets.
const HEAD_CLASS_BITS: u8 = 0xa0;

/// Lead bits of a class-lead head: the slots after its class.
const CLASS_LEAD_IDENTITY: u8 = 0x01;
const CLASS_LEAD_LINK: u8 = 0x02;
const CLASS_LEAD_OWNER: u8 = 0x04;
/// Lead bit that no class-lead head sets.
const CLASS_LEAD_UNUSED: u8 = 0x08;

/// Length of the bytes after `f6` in front of a slot token.
const HEAD_FIXED_PREFIX: usize = 16;

/// One slot of an object head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadSlot {
    Field,
    Class,
    PersistentIdentity,
    Link,
    Owner,
    Root,
}

/// The slots of a marked head in stored order. `marker` is the token of the
/// marker byte, when the lead has one.
fn marked_slots(lead: u8, marker: Option<&HeadToken>) -> impl Iterator<Item = HeadSlot> {
    let (class, identity) = match marker {
        Some(marker) => (
            *marker == HeadToken::Separator,
            *marker == HeadToken::IdentityMarker,
        ),
        None => (lead & HEAD_CLASS != 0, lead & HEAD_IDENTITY != 0),
    };
    stored_slots([
        (HeadSlot::Field, lead & HEAD_FIELD != 0),
        (HeadSlot::Class, class),
        (HeadSlot::PersistentIdentity, identity),
        (HeadSlot::Link, lead & HEAD_LINK != 0),
        (HeadSlot::Owner, lead & HEAD_OWNER != 0),
        (HeadSlot::Root, lead & HEAD_ROOT != 0),
    ])
}

/// The slots after the class of a class-lead head, in stored order.
fn class_lead_slots(lead: u8) -> impl Iterator<Item = HeadSlot> {
    stored_slots([
        (
            HeadSlot::PersistentIdentity,
            lead & CLASS_LEAD_IDENTITY != 0,
        ),
        (HeadSlot::Link, lead & CLASS_LEAD_LINK != 0),
        (HeadSlot::Owner, lead & CLASS_LEAD_OWNER != 0),
        (HeadSlot::Root, true),
    ])
}

fn stored_slots<const N: usize>(slots: [(HeadSlot, bool); N]) -> impl Iterator<Item = HeadSlot> {
    slots
        .into_iter()
        .filter_map(|(slot, stored)| stored.then_some(slot))
}

/// The slots of a decoded head, each with its token and the bytes in front of
/// that token. The bytes of a head outside the grammar fill no slot.
fn filled_slots(head: &[HeadToken]) -> Vec<(HeadSlot, Option<&[u8]>, &HeadToken)> {
    let Some((HeadToken::Lead(lead), tokens)) = head.split_first() else {
        return Vec::new();
    };
    let mut slots = Vec::<HeadSlot>::new();
    let marks = match tokens.first() {
        None | Some(HeadToken::Literal(_)) => return Vec::new(),
        Some(HeadToken::LeadClass(_)) => {
            slots.extend(class_lead_slots(*lead));
            1
        }
        Some(HeadToken::DefinitionMarker) => {
            slots.push(HeadSlot::Class);
            slots.extend(class_lead_slots(*lead));
            1
        }
        Some(marker @ (HeadToken::IdentityMarker | HeadToken::Separator)) => {
            slots.extend(marked_slots(*lead, Some(marker)));
            1
        }
        Some(_) => {
            slots.extend(marked_slots(*lead, None));
            0
        }
    };
    let mut tokens = tokens.iter().skip(marks);
    slots
        .into_iter()
        .map_while(|slot| match tokens.next()? {
            HeadToken::Prefix(bytes) => Some((slot, Some(bytes.as_ref()), tokens.next()?)),
            token => Some((slot, None, token)),
        })
        .collect()
}

/// Assign the slots of a head that the head grammar covers completely.
///
/// A slot token with bytes in front of it names an entity outside the graph.
/// It assigns no owner and no root.
pub(crate) fn head_roles(head: &[HeadToken]) -> HeadRoles {
    let mut roles = HeadRoles {
        owner: None,
        class_ref: match head.get(1) {
            Some(HeadToken::LeadClass(class)) => Some(*class),
            _ => None,
        },
        storage_ref: None,
    };
    for (slot, prefix, token) in filled_slots(head) {
        match (slot, token) {
            (HeadSlot::Class, HeadToken::Class(class)) => roles.class_ref = Some(*class),
            (HeadSlot::Owner, HeadToken::Reference(identity))
                if prefix.is_none() && *identity != 0 =>
            {
                roles.owner = Some(*identity);
            }
            (HeadSlot::Root, HeadToken::Reference(identity)) if prefix.is_none() => {
                roles.storage_ref = roles.owner.map(|_| *identity);
            }
            _ => {}
        }
    }
    roles
}

/// The persistent identity of a head and the stored identity in front of it:
/// the bytes of an `E5` prefix, or the whole of an `F6` one. `None` where the
/// head has no such slot or its slot names no entity.
pub(crate) fn persistent_identity(head: &[HeadToken]) -> Option<(Option<&[u8]>, u32)> {
    filled_slots(head)
        .into_iter()
        .find_map(|(slot, prefix, token)| match (slot, token) {
            (HeadSlot::PersistentIdentity, HeadToken::PersistentIdentity(identity))
                if prefix.is_some() || *identity != 0 =>
            {
                let prefix = prefix.map(|bytes| match bytes {
                    [0xe5, _, _, _, _, identity @ ..] => identity,
                    bytes => bytes,
                });
                Some((prefix, *identity))
            }
            _ => None,
        })
}

/// Whether a head has an owner slot.
pub(crate) fn has_owner_slot(head: &[HeadToken]) -> bool {
    filled_slots(head)
        .iter()
        .any(|(slot, _, _)| *slot == HeadSlot::Owner)
}

/// The two forms of a head. All heads of one document have the same form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadForm {
    Marked,
    ClassLead,
}

/// The tokens of one head in each form whose grammar covers it completely.
enum HeadReading {
    One(HeadForm, Vec<HeadToken>),
    Both {
        marked: Vec<HeadToken>,
        class_lead: Vec<HeadToken>,
    },
    /// The bytes of a head outside both grammars stay literal, because no slot
    /// of it is assigned.
    Neither(Vec<HeadToken>),
}

impl HeadReading {
    fn of(bytes: &[u8]) -> Self {
        let Some((&lead, rest)) = bytes.split_first() else {
            return Self::Neither(Vec::new());
        };
        match (marked_head(lead, bytes), class_lead_head(lead, bytes)) {
            (Some(marked), Some(class_lead)) => Self::Both { marked, class_lead },
            (Some(tokens), None) => Self::One(HeadForm::Marked, tokens),
            (None, Some(tokens)) => Self::One(HeadForm::ClassLead, tokens),
            (None, None) => Self::Neither(
                std::iter::once(HeadToken::Lead(lead))
                    .chain(rest.iter().copied().map(HeadToken::Literal))
                    .collect(),
            ),
        }
    }

    /// The tokens of a head of a document with heads of `form`.
    fn tokens(self, form: HeadForm) -> Vec<HeadToken> {
        match self {
            Self::One(_, tokens) | Self::Neither(tokens) => tokens,
            Self::Both { marked, class_lead } => match form {
                HeadForm::Marked => marked,
                HeadForm::ClassLead => class_lead,
            },
        }
    }
}

/// The numbers of heads of one document that one grammar or both cover.
#[derive(Default)]
struct HeadForms {
    marked: usize,
    class_lead: usize,
    both: usize,
}

impl HeadForms {
    fn of<'b>(records: impl Iterator<Item = &'b FramedRecord<'b>>) -> Self {
        let mut forms = Self::default();
        for record in records {
            let FramedBody::Nested { head, .. } = &record.body else {
                continue;
            };
            match head {
                HeadReading::One(HeadForm::Marked, _) => forms.marked += 1,
                HeadReading::One(HeadForm::ClassLead, _) => forms.class_lead += 1,
                HeadReading::Both { .. } => forms.both += 1,
                HeadReading::Neither(_) => {}
            }
        }
        forms
    }

    /// The form of the heads that both grammars cover.
    const fn form(&self) -> HeadForm {
        if self.class_lead > self.marked {
            HeadForm::ClassLead
        } else {
            HeadForm::Marked
        }
    }

    /// The number of heads that have an assumed form.
    const fn assumed(&self) -> usize {
        if (self.marked == 0) == (self.class_lead == 0) {
            self.both
        } else {
            0
        }
    }
}

/// `<lead> [<marker>] <slot>*`, with one lead bit for each slot.
fn marked_head(lead: u8, bytes: &[u8]) -> Option<Vec<HeadToken>> {
    (lead & HEAD_CLASS_BITS == 0).then_some(())?;
    let mut tokens = vec![HeadToken::Lead(lead)];
    let mut at = 1;
    let marker = if lead & (HEAD_FIELD | HEAD_CLASS | HEAD_IDENTITY) == HEAD_IDENTITY {
        let marker = match bytes.get(at)? {
            0x00 => HeadToken::IdentityMarker,
            0x01 => HeadToken::Separator,
            _ => return None,
        };
        tokens.push(marker.clone());
        at += 1;
        Some(marker)
    } else {
        None
    };
    for slot in marked_slots(lead, marker.as_ref()) {
        at = push_slot(&mut tokens, bytes, at, slot)?;
    }
    (at == bytes.len()).then_some(tokens)
}

/// `<class:u4, bits:u4> [FD <class>] <slot>* <root>`: the class is in the high
/// four bits of the lead, or in a token after `FD` when those bits are zero.
/// `FE` stands in place of a root that the object does not have.
fn class_lead_head(lead: u8, bytes: &[u8]) -> Option<Vec<HeadToken>> {
    (lead & CLASS_LEAD_UNUSED == 0).then_some(())?;
    let mut tokens = vec![HeadToken::Lead(lead)];
    let mut at = 1;
    if lead >> 4 != 0 {
        tokens.push(HeadToken::LeadClass(u32::from(lead >> 4)));
    } else {
        (bytes.get(at) == Some(&0xfd)).then_some(())?;
        tokens.push(HeadToken::DefinitionMarker);
        at = push_slot(&mut tokens, bytes, at + 1, HeadSlot::Class)?;
    }
    for slot in class_lead_slots(lead) {
        at = if slot == HeadSlot::Root && bytes.get(at) == Some(&0xfe) {
            tokens.push(HeadToken::Absent);
            at + 1
        } else {
            push_slot(&mut tokens, bytes, at, slot)?
        };
    }
    (at == bytes.len()).then_some(tokens)
}

/// Read the slot at `at` and return its end.
fn push_slot(
    tokens: &mut Vec<HeadToken>,
    bytes: &[u8],
    at: usize,
    slot: HeadSlot,
) -> Option<usize> {
    if slot == HeadSlot::Field {
        let (entry, end) = catalog_entry(bytes, at)?;
        tokens.push(HeadToken::Field(u32::try_from(entry).ok()?));
        return Some(end);
    }
    let token = head_prefix_end(bytes, at)?;
    if token > at {
        tokens.push(HeadToken::Prefix(bytes.get(at..token)?.to_vec().into()));
    }
    let (identity, end) = entity_identity(bytes, token)?;
    tokens.push(match slot {
        _ if identity == u32::MAX => HeadToken::NullHandle,
        HeadSlot::Class => HeadToken::Class(identity),
        HeadSlot::PersistentIdentity => HeadToken::PersistentIdentity(identity),
        _ => HeadToken::Reference(identity),
    });
    Some(end)
}

/// The offset of the slot token at `at`, after the bytes in front of it.
fn head_prefix_end(bytes: &[u8], at: usize) -> Option<usize> {
    match *bytes.get(at)? {
        0xe5 => blob_end(bytes, at),
        0xf6 => at.checked_add(1 + HEAD_FIXED_PREFIX),
        _ => Some(at),
    }
}

fn atom(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let byte = *bytes.get(at)?;
    match byte {
        0x80..=0xd0 => Some((u32::from(byte - 0x80), 1)),
        0x51..=0x7f => Some((u32::from(byte), 1)),
        // A payload atom must leave the framing terminator after its data.
        0xd1..=0xe4 if at + 2 < bytes.len() => Some((
            u32::from(byte - 0xd1) * 256 + u32::from(bytes[at + 1]) + 1,
            2,
        )),
        0xd1..=0xe4 => None,
        _ => Some((u32::from(byte), 1)),
    }
}

/// An atom, or the value of its `80 <u32le>` form when the framing terminator
/// follows it.
fn escaped_atom(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    if bytes.get(at) == Some(&0x80) && at.checked_add(5)? < bytes.len() {
        return Some((View::u32_le_at(bytes, at + 1)?, 5));
    }
    atom(bytes, at)
}

/// Entity identity (or `None` for a `09` field-of-entity member) and payload
/// offset of each member of a list, or `None` for a list that ends before its
/// declared member count.
pub(crate) fn complete_list_members(
    declared_count: u32,
    items: &[ListItem],
) -> Option<impl Iterator<Item = (Option<u32>, usize)> + Clone + '_> {
    let members = items.iter().filter_map(|item| match item {
        ListItem::Reference { value, offset } => Some((Some(*value), *offset)),
        ListItem::FieldOf { offset, .. } => Some((None, *offset)),
        ListItem::Atom { .. } => None,
    });
    let count = usize::try_from(declared_count.checked_sub(1)?).ok()?;
    (members.clone().count() == count).then_some(members)
}

#[cfg(test)]
fn decode_payload(bytes: &[u8]) -> Option<ObjectPayload> {
    decode_payload_with_catalog(bytes, None)
}

fn decode_payload_with_catalog(bytes: &[u8], entry_count: Option<usize>) -> Option<ObjectPayload> {
    let analysis = fields::analyze(bytes, entry_count);
    let final_run = fields::final_run_start(bytes);
    let mut fields = Vec::new();
    let mut nonzero_list_openers = 0;
    let mut at = 0;
    while at < bytes.len() {
        let offset = at;
        if bytes[at] == 0xe5 {
            if let Some(end) = blob_end(bytes, at) {
                fields.push(PayloadField::Blob {
                    bytes: bytes[at + 5..end].to_vec().into(),
                    offset,
                });
                at = end;
                continue;
            }
            if blob_declared_end(bytes, at) == Some(bytes.len()) {
                return None;
            }
        }
        if matches!(bytes[at], 0x80 | 0x32) {
            if let Some(value) = bytes
                .get(at + 5)
                .and_then(|_| View::u32_le_at(bytes, at + 1))
            {
                fields.push(if bytes[at] == 0x80 {
                    PayloadField::Atom { value, offset }
                } else {
                    PayloadField::Field {
                        ordinal: value,
                        offset,
                    }
                });
                at += 5;
                continue;
            }
        }
        match bytes[at] {
            0xfe if at >= final_run => {
                while bytes.get(at) == Some(&0xfe) {
                    fields.push(PayloadField::Terminator);
                    at += 1;
                }
                break;
            }
            0x3b => {
                let allow_nonzero = analysis.nonzero_list_offsets.binary_search(&at).is_ok();
                let Some((list, end, nonzero_opener)) =
                    fields::decode_list(bytes, at, entry_count, allow_nonzero)
                else {
                    fields.push(PayloadField::Atom {
                        value: 0x3b,
                        offset,
                    });
                    at += 1;
                    continue;
                };
                if nonzero_opener {
                    nonzero_list_openers += 1;
                }
                fields.push(list);
                at = end;
            }
            0x81 => {
                let (value, end) = if analysis.null_references.binary_search(&at).is_ok() {
                    (0, at + 1)
                } else {
                    entity_identity(bytes, at + 1)
                        .filter(|(_, end)| *end < bytes.len())
                        .unwrap_or((0, at + 1))
                };
                fields.push(PayloadField::Reference { value, offset });
                at = end;
            }
            tag @ (0x3a | 0x39 | 0x7a) => {
                let scalar = if at + 1 >= final_run {
                    None
                } else {
                    escaped_atom(bytes, at + 1)
                };
                let Some((value, consumed)) = scalar else {
                    fields.push(PayloadField::Atom {
                        value: u32::from(tag),
                        offset,
                    });
                    at += 1;
                    continue;
                };
                fields.push(PayloadField::Scalar { tag, value, offset });
                at += 1 + consumed;
            }
            0x0d => {
                fields.push(PayloadField::Sentinel { offset });
                at += 1;
            }
            _ => {
                let (value, consumed) = atom(bytes, at).unwrap_or((u32::from(bytes[at]), 1));
                fields.push(PayloadField::Atom { value, offset });
                at += consumed;
            }
        }
    }
    (at == bytes.len() && matches!(fields.last(), Some(PayloadField::Terminator))).then_some(
        ObjectPayload {
            size: bytes.len(),
            fields,
            nonzero_list_openers,
        },
    )
}

fn blob_end(bytes: &[u8], at: usize) -> Option<usize> {
    let end = blob_declared_end(bytes, at)?;
    (end < bytes.len()).then_some(end)
}

fn blob_declared_end(bytes: &[u8], at: usize) -> Option<usize> {
    let declared_len = usize::try_from(View::u32_le_at(bytes, at + 1)?).ok()?;
    at.checked_add(5)?.checked_add(declared_len)
}

/// Structural classification of decoded payload fields.
pub(crate) fn classify(fields: &[PayloadField]) -> PayloadSubtype {
    let triplets = fields
        .windows(3)
        .filter(|window| {
            matches!(window[0], PayloadField::Scalar { .. })
                && matches!(window[1], PayloadField::Atom { .. })
                && matches!(window[2], PayloadField::Atom { .. })
        })
        .count();
    if triplets >= 2 {
        return PayloadSubtype::TripletChain;
    }
    if fields.iter().any(
        |field| matches!(field, PayloadField::List { declared_count, .. } if *declared_count > 3),
    ) {
        return PayloadSubtype::ListAggregator;
    }
    if fields
        .iter()
        .any(|field| matches!(field, PayloadField::Blob { .. }))
    {
        return PayloadSubtype::Blob;
    }
    let atom_count = fields
        .iter()
        .filter(|field| matches!(field, PayloadField::Atom { .. }))
        .count();
    let list_count = fields
        .iter()
        .filter(|field| matches!(field, PayloadField::List { .. }))
        .count();
    if atom_count >= 2 && triplets == 0 && list_count == 0 {
        return PayloadSubtype::AtomVector;
    }
    if fields.is_empty()
        || fields
            .iter()
            .all(|field| matches!(field, PayloadField::Terminator))
    {
        PayloadSubtype::Empty
    } else {
        PayloadSubtype::Mixed
    }
}

#[cfg(test)]
mod tests;
