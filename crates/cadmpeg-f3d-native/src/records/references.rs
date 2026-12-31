// SPDX-License-Identifier: Apache-2.0
//! Persistent references, class tags, lost-edge references, visual tokens and material assignments.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::identity::{DesignEntityId, RecordedValue};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_physical_token, String, "physical_token");
cadmpeg_core::named_optional_field!(
    deserialize_physical_token_offset,
    u64,
    "physical_token_offset"
);
cadmpeg_core::named_optional_field!(deserialize_visual_preset, String, "visual_preset");
cadmpeg_core::named_optional_field!(
    deserialize_visual_preset_offset,
    u64,
    "visual_preset_offset"
);
/// Persistent-reference channel in the Design construction stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistentReferenceKind {
    /// Reference identifies a persistent point.
    Point,
    /// Reference identifies the primary id of a persistent curve.
    CurvePrimary,
    /// Reference identifies the secondary id of a persistent curve.
    CurveSecondary,
}

/// One byte-stored persistent point or curve identifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistentReference {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Byte offset of the persistent-reference field name in its Design `BulkStream`.
    pub byte_offset: u64,
    /// Byte offset of the u64 value relative to `byte_offset`.
    pub value_offset: u32,
    /// Whether this reference identifies a persistent point or one end of a curve.
    pub kind: PersistentReferenceKind,
    /// Raw persistent point/curve identifier as stored in the `Design` construction stream.
    pub value: u64,
}

const FIRST_ROW_TAG: usize = 256;

pub fn tagged_row(tag: &str) -> Option<usize> {
    tag.parse::<usize>().ok()?.checked_sub(FIRST_ROW_TAG)
}

pub fn row_tag(row: usize) -> Option<DesignClassTag> {
    DesignClassTag::try_from(row.checked_add(FIRST_ROW_TAG)?.to_string()).ok()
}

/// A per-file dynamic class tag encoded as three ASCII digits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct DesignClassTag(String);

impl TryFrom<String> for DesignClassTag {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 3 && value.bytes().all(|byte| byte.is_ascii_digit()) {
            Ok(Self(value))
        } else {
            Err("class_tag must contain three ASCII digits".into())
        }
    }
}

impl From<DesignClassTag> for String {
    fn from(tag: DesignClassTag) -> Self {
        tag.0
    }
}

impl DesignClassTag {
    pub fn code(&self) -> u32 {
        self.0
            .bytes()
            .try_fold(0_u32, |value, digit| {
                value
                    .checked_mul(10)?
                    .checked_add(u32::from(digit.checked_sub(b'0')?))
            })
            .unwrap_or(0)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn dynamic_ordinal(&self) -> Option<usize> {
        tagged_row(&self.0)
    }
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// A construction-history edge selection that Fusion could not re-resolve.
#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "LostEdgeReferenceWire")]
pub struct LostEdgeReference {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Byte offset of the unresolved record's indexed header.
    record_byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII class tag of the unresolved record.
    pub class_tag: DesignClassTag,
    /// Source `BulkStream` record index of the unresolved edge selection.
    pub record_index: u32,
    /// Per-file dynamic class tag of the following indexed record.
    pub next_class_tag: DesignClassTag,
    /// Record index of the following indexed record.
    pub next_record_index: u32,
}

impl Serialize for LostEdgeReference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LostEdgeReferenceWireRef {
            id: &self.id,
            record_byte_offset: self.record_byte_offset(),
            class_tag_offset: self.class_tag_offset(),
            class_tag: self.class_tag.as_str(),
            record_index: self.record_index,
            record_index_offset: self.record_index_offset(),
            byte_offset: self.byte_offset(),
            next_byte_offset: self.next_byte_offset(),
            next_class_tag: self.next_class_tag.as_str(),
            next_record_index: self.next_record_index,
        }
        .serialize(serializer)
    }
}

impl LostEdgeReference {
    pub fn new(
        id: String,
        record_byte_offset: u64,
        class_tag: String,
        record_index: u32,
        next_class_tag: String,
        next_record_index: u32,
    ) -> Result<Self, String> {
        record_byte_offset
            .checked_add(48)
            .ok_or("lost_edge_reference.record_byte_offset overflows the record extent")?;
        Ok(Self {
            id,
            record_byte_offset,
            class_tag: DesignClassTag::try_from(class_tag)?,
            record_index,
            next_class_tag: DesignClassTag::try_from(next_class_tag)
                .map_err(|error| format!("lost_edge_reference.next_class_tag: {error}"))?,
            next_record_index,
        })
    }
    pub fn record_byte_offset(&self) -> u64 {
        self.record_byte_offset
    }
    pub fn class_tag_offset(&self) -> u64 {
        self.record_byte_offset
            .checked_add(4)
            .unwrap_or(self.record_byte_offset)
    }
    pub fn record_index_offset(&self) -> u64 {
        self.record_byte_offset
            .checked_add(7)
            .unwrap_or(self.record_byte_offset)
    }
    pub fn byte_offset(&self) -> u64 {
        self.record_byte_offset
            .checked_add(29)
            .unwrap_or(self.record_byte_offset)
    }
    pub fn next_byte_offset(&self) -> u64 {
        self.record_byte_offset
            .checked_add(48)
            .unwrap_or(self.record_byte_offset)
    }
}

crate::wire_forms::wire_forms! {
    /// A construction-history edge selection that Fusion could not re-resolve.
    #[derive(Debug, Clone, PartialEq, Deserialize)]
    struct LostEdgeReferenceWire;
    #[derive(Serialize)]
    struct LostEdgeReferenceWireRef<'a>;
    {
        /// Globally unique deterministic identifier for this native record.
        id: String => &'a str,
        /// Byte offset of the unresolved record's indexed header.
        record_byte_offset: u64,
        /// Byte offset of the unresolved record's three-byte class tag.
        class_tag_offset: u64,
        /// Source per-file dynamic three-digit ASCII class tag of the unresolved record.
        class_tag: String => &'a str,
        /// Source `BulkStream` record index of the unresolved edge selection.
        record_index: u32,
        /// Byte offset of `record_index`.
        record_index_offset: u64,
        /// Byte offset of the `EDGE_REFERENCE_LOST` marker in its Design `BulkStream`.
        byte_offset: u64,
        /// Byte offset of the indexed header immediately following this record.
        next_byte_offset: u64,
        /// Per-file dynamic class tag of the following indexed record.
        next_class_tag: String => &'a str,
        /// Record index of the following indexed record.
        next_record_index: u32,
    }
}

impl TryFrom<LostEdgeReferenceWire> for LostEdgeReference {
    type Error = String;
    fn try_from(wire: LostEdgeReferenceWire) -> Result<Self, Self::Error> {
        let record = Self::new(
            wire.id,
            wire.record_byte_offset,
            wire.class_tag,
            wire.record_index,
            wire.next_class_tag,
            wire.next_record_index,
        )?;
        if wire.class_tag_offset != record.class_tag_offset() {
            return Err(
                "lost_edge_reference.class_tag_offset disagrees with record_byte_offset".into(),
            );
        }
        if wire.record_index_offset != record.record_index_offset() {
            return Err(
                "lost_edge_reference.record_index_offset disagrees with record_byte_offset".into(),
            );
        }
        if wire.byte_offset != record.byte_offset() {
            return Err("lost_edge_reference.byte_offset disagrees with record_byte_offset".into());
        }
        if wire.next_byte_offset != record.next_byte_offset() {
            return Err(
                "lost_edge_reference.next_byte_offset disagrees with record_byte_offset".into(),
            );
        }
        Ok(record)
    }
}

/// A complete serialized visual-appearance identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct DesignVisualToken(cadmpeg_ir::ids::IdentityKey);

impl Serialize for DesignVisualToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.as_str())
    }
}

impl TryFrom<String> for DesignVisualToken {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        crate::records::presentation::visual_token(&value)
            .ok_or("visual_guid must be a complete visual token")?;
        cadmpeg_ir::ids::IdentityKey::try_new(value)
            .map(Self)
            .map_err(|_| "visual_guid must be a complete visual token")
    }
}

impl From<DesignVisualToken> for String {
    fn from(value: DesignVisualToken) -> Self {
        value.0.into_string()
    }
}

impl std::ops::Deref for DesignVisualToken {
    type Target = str;
    fn deref(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Display for DesignVisualToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl DesignVisualToken {
    pub fn matches(&self, other: &Self) -> bool {
        self.0.as_str().eq_ignore_ascii_case(other.0.as_str())
    }

    pub fn identity_key(&self) -> cadmpeg_ir::ids::IdentityKey {
        self.0.clone()
    }
}

/// One Design `BulkStream` material assignment joining a design entity to visual assets.
#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "DesignMaterialAssignmentWire")]
pub struct DesignMaterialAssignment {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// ASM body key resolved through the Design body map.
    pub asm_body_key: u64,
    /// Byte offset of the body-map ASM key.
    pub asm_body_key_offset: u64,
    /// Byte offset of the body-map entity suffix.
    pub entity_suffix_offset: u64,
    /// UTF-16 design-entity id.
    pub entity_id: DesignEntityId,
    /// Byte offset of the UTF-16 entity-id code units.
    pub entity_id_offset: u64,
    /// Complete serialized visual token.
    pub visual_guid: DesignVisualToken,
    /// Byte offset of the UTF-16 visual-token code units.
    pub visual_guid_offset: u64,
    /// Physical-material token, when present.
    pub physical_token: Option<RecordedValue<String>>,
    /// Visual preset name, when present.
    pub visual_preset: Option<RecordedValue<String>>,
}

impl Serialize for DesignMaterialAssignment {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignMaterialAssignmentWireRef {
            id: &self.id,
            asm_body_key: self.asm_body_key,
            asm_body_key_offset: self.asm_body_key_offset,
            entity_suffix_offset: self.entity_suffix_offset,
            entity_id: self.entity_id.as_str(),
            entity_id_offset: self.entity_id_offset,
            visual_guid: &self.visual_guid,
            visual_guid_offset: self.visual_guid_offset,
            physical_token: self
                .physical_token
                .as_ref()
                .map(|field| field.value.as_str()),
            physical_token_offset: self.physical_token.as_ref().map(|field| field.offset),
            visual_preset: self
                .visual_preset
                .as_ref()
                .map(|field| field.value.as_str()),
            visual_preset_offset: self.visual_preset.as_ref().map(|field| field.offset),
        }
        .serialize(serializer)
    }
}

crate::wire_forms::wire_forms! {
    /// One Design `BulkStream` material assignment joining a design entity to visual assets.
    #[derive(Debug, Clone, PartialEq, Deserialize)]
    struct DesignMaterialAssignmentWire;
    #[derive(Serialize)]
    struct DesignMaterialAssignmentWireRef<'a>;
    {
        /// Globally unique deterministic identifier for this native record.
        id: String => &'a str,
        /// ASM body key resolved through the Design body map.
        asm_body_key: u64,
        /// Byte offset of the body-map ASM key.
        asm_body_key_offset: u64,
        /// Byte offset of the body-map entity suffix.
        entity_suffix_offset: u64,
        /// UTF-16 design-entity id.
        entity_id: String => &'a str,
        /// Byte offset of the UTF-16 entity-id code units.
        entity_id_offset: u64,
        /// Complete serialized visual token.
        visual_guid: DesignVisualToken => &'a DesignVisualToken,
        /// Byte offset of the UTF-16 visual-token code units.
        visual_guid_offset: u64,
        /// Physical-material token, when present.
        #[serde(default, deserialize_with = "deserialize_physical_token", skip_serializing_if = "Option::is_none")]
        physical_token: Option<String> => Option<&'a str>,
        /// Byte offset of the UTF-16 physical token, when present.
        #[serde(default, deserialize_with = "deserialize_physical_token_offset", skip_serializing_if = "Option::is_none")]
        physical_token_offset: Option<u64>,
        /// Visual preset name, when present.
        #[serde(default, deserialize_with = "deserialize_visual_preset", skip_serializing_if = "Option::is_none")]
        visual_preset: Option<String> => Option<&'a str>,
        /// Byte offset of the UTF-16 preset name, when present.
        #[serde(default, deserialize_with = "deserialize_visual_preset_offset", skip_serializing_if = "Option::is_none")]
        visual_preset_offset: Option<u64>,
    }
}

impl TryFrom<DesignMaterialAssignmentWire> for DesignMaterialAssignment {
    type Error = String;
    fn try_from(wire: DesignMaterialAssignmentWire) -> Result<Self, Self::Error> {
        let entity_id = DesignEntityId::try_from(wire.entity_id)?;
        Ok(Self {
            id: wire.id,
            asm_body_key: wire.asm_body_key,
            asm_body_key_offset: wire.asm_body_key_offset,
            entity_suffix_offset: wire.entity_suffix_offset,
            entity_id,
            entity_id_offset: wire.entity_id_offset,
            visual_guid: wire.visual_guid,
            visual_guid_offset: wire.visual_guid_offset,
            physical_token: RecordedValue::from_wire(
                wire.physical_token,
                wire.physical_token_offset,
                "physical_token",
            )?,
            visual_preset: RecordedValue::from_wire(
                wire.visual_preset,
                wire.visual_preset_offset,
                "visual_preset",
            )?,
        })
    }
}
