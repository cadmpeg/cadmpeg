// SPDX-License-Identifier: Apache-2.0
//! Combine operations, their tool bodies and the external body identity they may name.

use cadmpeg_core::decode::u64_from_index;

use super::extrude::profile_places::DesignProfilePlaces;
use crate::records::identity::Located;
use crate::records::mesh::DesignRelaxedGuidText;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DesignCombineScope {
    pub operation: Option<DesignCombineOperation>,
    pub named_tail: Option<super::scope::DesignNamedScopeReferences>,
}

cadmpeg_core::named_optional_field!(deserialize_located, DesignCombineToolPlaces, "located");
cadmpeg_core::named_optional_field!(
    deserialize_external_identity,
    DesignCombineExternalBodyIdentity,
    "external_identity"
);
cadmpeg_core::named_optional_field!(
    deserialize_legacy_external_identity,
    DesignCombineLegacyExternalBodyIdentity,
    "legacy_external_identity"
);
cadmpeg_core::named_optional_field!(deserialize_body_node, DesignCombineBodyNode, "body_node");
cadmpeg_core::named_optional_field!(
    deserialize_external_property_key,
    DesignRelaxedGuidText,
    "external_property_key"
);
cadmpeg_core::named_optional_field!(
    deserialize_external_property_key_offset,
    u64,
    "external_property_key_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_external_version_urn,
    String,
    "external_version_urn"
);
cadmpeg_core::named_optional_field!(
    deserialize_external_version_urn_offset,
    u64,
    "external_version_urn_offset"
);
/// Serialized prologue form of a `Combine` scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignCombineForm {
    /// Nine zero bytes followed by the operation at offset 20.
    Standard,
    /// Class-387 form with the operation at offset 21.
    Compact,
    /// Eighteen-zero reference form with the operation at offset 31.
    ExtendedReference,
    /// Counted operand-list form with the zero-based operation at offset 21.
    OperandLists,
}

/// Version identity carried by a cross-document reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignExternalVersion {
    pub property_key: Located<DesignRelaxedGuidText>,
    pub version_urn: Located<String>,
}

/// Cross-document persistent body identity carried by a `Combine` tool selector.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "DesignCombineExternalBodyIdentityWire")]
pub struct DesignCombineExternalBodyIdentity {
    /// Asset GUID of the enclosing body selector.
    selector_asset_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_asset_id`.
    selector_asset_id_offset: u64,
    /// Context GUID of the enclosing body selector.
    selector_context_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_context_id`.
    selector_context_id_offset: u64,
    /// Same-segment occurrence reference preceding the external body reference.
    occurrence_reference: u64,
    /// Byte offset of `occurrence_reference`.
    occurrence_reference_offset: u64,
    /// Entity reference of the body in the referenced document.
    external_body_reference: u64,
    /// Byte offset of `external_body_reference`.
    external_body_reference_offset: u64,
    /// Segment carried by the cross-document body reference.
    external_segment: u32,
    /// Byte offset of `external_segment`.
    external_segment_offset: u64,
    /// Byte offset of `external_asset_id`.
    external_asset_id_offset: u64,
    /// Link name carried by the cross-document body reference.
    external_link_name: String,
    /// Byte offset of `external_link_name`.
    external_link_name_offset: u64,
    /// Located property key and referenced-document version identity.
    external_version: Option<DesignExternalVersion>,
    /// Raw selection stamp and binary64 evaluation-scalar bits, separated by the epoch.
    #[serde(default)]
    tail_values: [u64; 2],
    /// Byte offsets of `tail_values` in source order.
    #[serde(default)]
    tail_value_offsets: [u64; 2],
}

#[derive(Serialize)]
struct DesignCombineExternalBodyIdentityRef<'a> {
    selector_asset_id: &'a str,
    selector_asset_id_offset: u64,
    selector_context_id: &'a str,
    selector_context_id_offset: u64,
    occurrence_reference: u64,
    occurrence_reference_offset: u64,
    external_body_reference: u64,
    external_body_reference_offset: u64,
    external_segment: u32,
    external_segment_offset: u64,
    external_asset_id: &'a str,
    external_asset_id_offset: u64,
    external_link_name: &'a str,
    external_link_name_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_property_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_property_key_offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_version_urn: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_version_urn_offset: Option<u64>,
    tail_values: [u64; 2],
    tail_value_offsets: [u64; 2],
}

impl Serialize for DesignCombineExternalBodyIdentity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignCombineExternalBodyIdentityRef {
            selector_asset_id: self.selector_asset_id.as_str(),
            selector_asset_id_offset: self.selector_asset_id_offset,
            selector_context_id: self.selector_context_id.as_str(),
            selector_context_id_offset: self.selector_context_id_offset,
            occurrence_reference: self.occurrence_reference,
            occurrence_reference_offset: self.occurrence_reference_offset,
            external_body_reference: self.external_body_reference,
            external_body_reference_offset: self.external_body_reference_offset,
            external_segment: self.external_segment,
            external_segment_offset: self.external_segment_offset,
            external_asset_id: self.selector_asset_id.as_str(),
            external_asset_id_offset: self.external_asset_id_offset,
            external_link_name: &self.external_link_name,
            external_link_name_offset: self.external_link_name_offset,
            external_property_key: self
                .external_version
                .as_ref()
                .map(|version| version.property_key.value.as_str()),
            external_property_key_offset: self
                .external_version
                .as_ref()
                .map(|version| version.property_key.offset),
            external_version_urn: self
                .external_version
                .as_ref()
                .map(|version| version.version_urn.value.as_str()),
            external_version_urn_offset: self
                .external_version
                .as_ref()
                .map(|version| version.version_urn.offset),
            tail_values: self.tail_values,
            tail_value_offsets: self.tail_value_offsets,
        }
        .serialize(serializer)
    }
}

/// Wire fields for an external Combine body identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignCombineExternalBodyIdentityWire {
    /// Asset GUID of the enclosing body selector.
    pub selector_asset_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_asset_id`.
    pub selector_asset_id_offset: u64,
    /// Context GUID of the enclosing body selector.
    pub selector_context_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_context_id`.
    pub selector_context_id_offset: u64,
    /// Same-segment occurrence reference preceding the external body reference.
    pub occurrence_reference: u64,
    /// Byte offset of `occurrence_reference`.
    pub occurrence_reference_offset: u64,
    /// Entity reference of the body in the referenced document.
    pub external_body_reference: u64,
    /// Byte offset of `external_body_reference`.
    pub external_body_reference_offset: u64,
    /// Segment carried by the cross-document body reference.
    pub external_segment: u32,
    /// Byte offset of `external_segment`.
    pub external_segment_offset: u64,
    /// Asset GUID carried by the cross-document body reference.
    pub external_asset_id: DesignRelaxedGuidText,
    /// Byte offset of `external_asset_id`.
    pub external_asset_id_offset: u64,
    /// Link name carried by the cross-document body reference.
    pub external_link_name: String,
    /// Byte offset of `external_link_name`.
    pub external_link_name_offset: u64,
    /// Optional property key preceding the version identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_external_property_key"
    )]
    pub external_property_key: Option<DesignRelaxedGuidText>,
    /// Byte offset of `external_property_key` when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_external_property_key_offset"
    )]
    pub external_property_key_offset: Option<u64>,
    /// Optional referenced-document version identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_external_version_urn"
    )]
    pub external_version_urn: Option<String>,
    /// Byte offset of `external_version_urn` when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_external_version_urn_offset"
    )]
    pub external_version_urn_offset: Option<u64>,
    /// Raw selection stamp and binary64 evaluation-scalar bits, separated by the epoch.
    #[serde(default)]
    pub tail_values: [u64; 2],
    /// Byte offsets of `tail_values` in source order.
    #[serde(default)]
    pub tail_value_offsets: [u64; 2],
}

impl DesignCombineExternalBodyIdentity {
    pub fn selector_asset_id(&self) -> &DesignRelaxedGuidText {
        &self.selector_asset_id
    }
    pub fn selector_asset_id_offset(&self) -> u64 {
        self.selector_asset_id_offset
    }
    pub fn selector_context_id(&self) -> &DesignRelaxedGuidText {
        &self.selector_context_id
    }
    pub fn occurrence_reference(&self) -> u64 {
        self.occurrence_reference
    }
    pub fn external_body_reference(&self) -> u64 {
        self.external_body_reference
    }
    pub fn external_segment(&self) -> u32 {
        self.external_segment
    }
    pub fn external_asset_id(&self) -> &DesignRelaxedGuidText {
        &self.selector_asset_id
    }
    pub fn external_link_name(&self) -> &str {
        &self.external_link_name
    }
    pub fn external_version(&self) -> Option<&DesignExternalVersion> {
        self.external_version.as_ref()
    }
}

impl TryFrom<DesignCombineExternalBodyIdentityWire> for DesignCombineExternalBodyIdentity {
    type Error = String;
    fn try_from(wire: DesignCombineExternalBodyIdentityWire) -> Result<Self, Self::Error> {
        let external_version = match (wire.external_property_key, wire.external_property_key_offset, wire.external_version_urn, wire.external_version_urn_offset) {
            (None, None, None, None) => None,
            (Some(key), Some(key_offset), Some(urn), Some(urn_offset)) => Some(DesignExternalVersion { property_key: Located { value: key, offset: key_offset }, version_urn: Located { value: urn, offset: urn_offset } }),
            _ => return Err("external_property_key, external_property_key_offset, external_version_urn and external_version_urn_offset must occur together".into()),
        };
        if wire.external_asset_id != wire.selector_asset_id {
            return Err("external_asset_id must match selector_asset_id".into());
        }
        if wire.occurrence_reference == 0 {
            return Err("occurrence_reference must be nonzero".into());
        }
        if wire.external_body_reference == 0 {
            return Err("external_body_reference must be nonzero".into());
        }
        if wire.external_link_name.is_empty() {
            return Err("external_link_name must not be empty".into());
        }
        let utf16_end = |offset: u64, text: &str| -> Option<u64> {
            offset.checked_add(
                u64::try_from(text.encode_utf16().count())
                    .ok()?
                    .checked_mul(2)?,
            )
        };
        let after_text = |offset: u64, text: &str, delta: u64| {
            utf16_end(offset, text).and_then(|end| end.checked_add(delta))
        };
        let prefix = u64_from_index(crate::layout::combine_external_selector_prefix::LEN + 4);
        if wire.selector_asset_id_offset < prefix {
            return Err("selector_asset_id_offset must follow the selector header".into());
        }
        for (field, actual, expected) in [
            (
                "selector_context_id_offset",
                wire.selector_context_id_offset,
                after_text(
                    wire.selector_asset_id_offset,
                    wire.selector_asset_id.as_str(),
                    4,
                ),
            ),
            (
                "occurrence_reference_offset",
                wire.occurrence_reference_offset,
                after_text(
                    wire.selector_context_id_offset,
                    wire.selector_context_id.as_str(),
                    13,
                ),
            ),
            (
                "external_body_reference_offset",
                wire.external_body_reference_offset,
                wire.occurrence_reference_offset.checked_add(15),
            ),
            (
                "external_segment_offset",
                wire.external_segment_offset,
                wire.external_body_reference_offset.checked_add(9),
            ),
            (
                "external_asset_id_offset",
                wire.external_asset_id_offset,
                wire.external_segment_offset.checked_add(8),
            ),
            (
                "external_link_name_offset",
                wire.external_link_name_offset,
                after_text(
                    wire.external_asset_id_offset,
                    wire.external_asset_id.as_str(),
                    5,
                ),
            ),
            (
                "tail_value_offsets[1]",
                wire.tail_value_offsets[1],
                wire.tail_value_offsets[0].checked_add(12),
            ),
        ] {
            if expected != Some(actual) {
                return Err(format!(
                    "{field} disagrees with the external identity offset chain"
                ));
            }
        }
        let tail_offset = match &external_version {
            None => after_text(wire.external_link_name_offset, &wire.external_link_name, 7),
            Some(version) => {
                if version.version_urn.value.is_empty() {
                    return Err("external_version_urn must not be empty".into());
                }
                if after_text(wire.external_link_name_offset, &wire.external_link_name, 5)
                    != Some(version.property_key.offset)
                {
                    return Err(
                        "external_property_key_offset disagrees with external_link_name".into(),
                    );
                }
                if after_text(
                    version.property_key.offset,
                    version.property_key.value.as_str(),
                    4,
                ) != Some(version.version_urn.offset)
                {
                    return Err(
                        "external_version_urn_offset disagrees with external_property_key".into(),
                    );
                }
                after_text(version.version_urn.offset, &version.version_urn.value, 6)
            }
        };
        if tail_offset != Some(wire.tail_value_offsets[0]) {
            return Err(
                "tail_value_offsets[0] disagrees with the external identity offset chain".into(),
            );
        }
        Ok(Self {
            selector_asset_id: wire.selector_asset_id,
            selector_asset_id_offset: wire.selector_asset_id_offset,
            selector_context_id: wire.selector_context_id,
            selector_context_id_offset: wire.selector_context_id_offset,
            occurrence_reference: wire.occurrence_reference,
            occurrence_reference_offset: wire.occurrence_reference_offset,
            external_body_reference: wire.external_body_reference,
            external_body_reference_offset: wire.external_body_reference_offset,
            external_segment: wire.external_segment,
            external_segment_offset: wire.external_segment_offset,
            external_asset_id_offset: wire.external_asset_id_offset,
            external_link_name: wire.external_link_name,
            external_link_name_offset: wire.external_link_name_offset,
            external_version,
            tail_values: wire.tail_values,
            tail_value_offsets: wire.tail_value_offsets,
        })
    }
}

#[cfg(test)]
impl From<DesignCombineExternalBodyIdentity> for DesignCombineExternalBodyIdentityWire {
    fn from(record: DesignCombineExternalBodyIdentity) -> Self {
        Self {
            selector_asset_id: record.selector_asset_id.clone(),
            selector_asset_id_offset: record.selector_asset_id_offset,
            selector_context_id: record.selector_context_id,
            selector_context_id_offset: record.selector_context_id_offset,
            occurrence_reference: record.occurrence_reference,
            occurrence_reference_offset: record.occurrence_reference_offset,
            external_body_reference: record.external_body_reference,
            external_body_reference_offset: record.external_body_reference_offset,
            external_segment: record.external_segment,
            external_segment_offset: record.external_segment_offset,
            external_asset_id: record.selector_asset_id,
            external_asset_id_offset: record.external_asset_id_offset,
            external_link_name: record.external_link_name,
            external_link_name_offset: record.external_link_name_offset,
            external_property_key: record
                .external_version
                .as_ref()
                .map(|version| version.property_key.value.clone()),
            external_property_key_offset: record
                .external_version
                .as_ref()
                .map(|version| version.property_key.offset),
            external_version_urn: record
                .external_version
                .as_ref()
                .map(|version| version.version_urn.value.clone()),
            external_version_urn_offset: record
                .external_version
                .as_ref()
                .map(|version| version.version_urn.offset),
            tail_values: record.tail_values,
            tail_value_offsets: record.tail_value_offsets,
        }
    }
}

/// Cross-document body identity of a `Combine` tool selector whose body
/// reference is a legacy target reference to a browser node of the
/// referenced design.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCombineLegacyExternalBodyIdentity {
    /// Asset GUID of the enclosing body selector.
    pub selector_asset_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_asset_id`.
    pub selector_asset_id_offset: u64,
    /// Context GUID of the enclosing body selector.
    pub selector_context_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_context_id`.
    pub selector_context_id_offset: u64,
    /// Same-segment occurrence reference preceding the external body reference.
    pub occurrence_reference: u64,
    /// Byte offset of `occurrence_reference`.
    pub occurrence_reference_offset: u64,
    /// Entity ID of the body-visibility browser node in the referenced design.
    pub browser_node_entity: u64,
    /// Byte offset of `browser_node_entity`.
    pub browser_node_entity_offset: u64,
    /// Source occurrence identity of the inserting occurrence placement.
    pub source_occurrence_identity: u64,
    /// Byte offset of `source_occurrence_identity`.
    pub source_occurrence_identity_offset: u64,
    /// Raw selection stamp and binary64 evaluation-scalar bits, separated by the epoch.
    pub tail_values: [u64; 2],
    /// Byte offsets of `tail_values` in source order.
    pub tail_value_offsets: [u64; 2],
}

/// One target or tool body selector owned by a `Combine` operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignCombineBodySelection {
    /// Body-selection record index.
    pub record_index: u32,
    /// Complete external body identity when the selector crosses a document boundary.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_external_identity"
    )]
    pub external_identity: Option<DesignCombineExternalBodyIdentity>,
    /// Complete external body identity of a legacy cross-document selector.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_legacy_external_identity"
    )]
    pub legacy_external_identity: Option<DesignCombineLegacyExternalBodyIdentity>,
    /// Browser node that the selector names in the operand-list form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body_node"
    )]
    pub body_node: Option<DesignCombineBodyNode>,
}

/// A `Combine` tool whose selection stores the Design entity of its body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCombineToolEntity {
    /// Body-selection record index of the tool.
    pub record_index: u32,
    /// Design entity suffix of the body.
    pub body_entity_suffix: u32,
    /// Body context of the component that holds the body.
    pub context_id: DesignRelaxedGuidText,
    /// What the locators of the operation record of the tool name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_located"
    )]
    pub located: Option<DesignCombineToolPlaces>,
}

impl DesignCombineToolEntity {
    /// Whether the locator of the tool names another component than its body
    /// selection.
    pub fn is_located_elsewhere(&self) -> bool {
        self.located.as_ref().is_some_and(|located| {
            !located
                .context_id
                .as_str()
                .eq_ignore_ascii_case(self.context_id.as_str())
        })
    }
}

/// The component of a `Combine` and that of one of its tools, at the pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignCombineToolPlaces {
    /// Body context of the component that the locator of the tool names.
    pub context_id: DesignRelaxedGuidText,
    /// The two components.
    pub places: DesignProfilePlaces,
}

/// Browser node of one body selected by an operand-list `Combine` or a join
/// `Extrude`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignCombineBodyNode {
    /// Browser-node record index.
    pub record_index: u32,
    /// Design entity suffix of the body.
    pub body_entity_suffix: u32,
    /// Record index of the feature scope that creates the body.
    pub creating_scope_record_index: u32,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesignCombineDestination {
    #[default]
    TargetComponent,
    NewComponent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        browser_node_record_index: Option<u32>,
    },
}

const DESTINATION_IS_TARGET_COMPONENT: fn(&DesignCombineDestination) -> bool =
    |destination| matches!(destination, DesignCombineDestination::TargetComponent);

/// Exact Boolean construction carried by a `Combine` scope.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignCombineOperationWire")]
pub struct DesignCombineOperation {
    /// Serialized scope-prologue form.
    pub form: DesignCombineForm,
    /// Join, cut, or intersect operation.
    pub operation: BooleanKind,
    /// Byte offset of the operation u32.
    pub operation_offset: u64,
    /// Whether the source operation retains its tool bodies.
    pub keep_tools: bool,
    /// Byte offset of the keep-tools Boolean.
    pub keep_tools_offset: u64,
    pub destination: DesignCombineDestination,
    /// Boolean target body selector.
    pub target_record_index: u32,
    /// Browser node that the target selector names in the operand-list form.
    pub target_body_node: Option<DesignCombineBodyNode>,
    /// Boolean tool body selectors in source order.
    pub tools: DesignCombineTools,
    /// Browser-node records of the bodies that the operation creates.
    pub created_body_nodes: Vec<u32>,
    /// Browser-node records of the tool bodies that the operation consumes
    /// in its own component.
    pub consumed_body_nodes: Vec<u32>,
}

struct DesignCombineToolsRef<'a>(&'a DesignCombineTools);

impl Serialize for DesignCombineToolsRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter())
    }
}

#[derive(Serialize)]
struct DesignCombineOperationRef<'a> {
    form: DesignCombineForm,
    operation: BooleanKind,
    operation_offset: u64,
    keep_tools: bool,
    keep_tools_offset: u64,
    #[serde(skip_serializing_if = "DESTINATION_IS_TARGET_COMPONENT")]
    destination: DesignCombineDestination,
    target: DesignCombineBodySelection,
    tools: DesignCombineToolsRef<'a>,
    #[serde(skip_serializing_if = "<[u32]>::is_empty")]
    created_body_nodes: &'a [u32],
    #[serde(skip_serializing_if = "<[u32]>::is_empty")]
    consumed_body_nodes: &'a [u32],
}

impl Serialize for DesignCombineOperation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignCombineOperationRef {
            form: self.form,
            operation: self.operation,
            operation_offset: self.operation_offset,
            keep_tools: self.keep_tools,
            keep_tools_offset: self.keep_tools_offset,
            destination: self.destination,
            target: DesignCombineBodySelection {
                record_index: self.target_record_index,
                external_identity: None,
                legacy_external_identity: None,
                body_node: self.target_body_node,
            },
            tools: DesignCombineToolsRef(&self.tools),
            created_body_nodes: &self.created_body_nodes,
            consumed_body_nodes: &self.consumed_body_nodes,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignCombineTools {
    pub first: DesignCombineBodySelection,
    pub additional: Vec<DesignCombineBodySelection>,
}

impl DesignCombineTools {
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &DesignCombineBodySelection> {
        std::iter::once(&self.first).chain(&self.additional)
    }
}

/// Exact Boolean construction carried by a `Combine` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignCombineOperationWire {
    /// Serialized scope-prologue form.
    form: DesignCombineForm,
    /// Join, cut, or intersect operation.
    #[serde(deserialize_with = "deserialize_combine_operation_kind")]
    operation: BooleanKind,
    /// Byte offset of the operation u32.
    operation_offset: u64,
    /// Whether the source operation retains its tool bodies.
    keep_tools: bool,
    /// Byte offset of the keep-tools Boolean.
    keep_tools_offset: u64,
    #[serde(default, skip_serializing_if = "DESTINATION_IS_TARGET_COMPONENT")]
    destination: DesignCombineDestination,
    /// Boolean target body selector.
    target: DesignCombineBodySelection,
    /// Boolean tool body selectors in source order.
    tools: Vec<DesignCombineBodySelection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    created_body_nodes: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    consumed_body_nodes: Vec<u32>,
}

fn deserialize_combine_operation_kind<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BooleanKind, D::Error> {
    BooleanKind::deserialize(deserializer)
        .map_err(|error| serde::de::Error::custom(format!("operation: {error}")))
}

impl TryFrom<DesignCombineOperationWire> for DesignCombineOperation {
    type Error = String;
    fn try_from(wire: DesignCombineOperationWire) -> Result<Self, Self::Error> {
        if wire.target.external_identity.is_some() {
            return Err("target.external_identity must be absent".into());
        }
        if wire.target.legacy_external_identity.is_some() {
            return Err("target.legacy_external_identity must be absent".into());
        }
        let mut tools = wire.tools.into_iter();
        let first = tools
            .next()
            .ok_or("tools must contain at least one body selection")?;
        Ok(Self {
            form: wire.form,
            operation: wire.operation,
            operation_offset: wire.operation_offset,
            keep_tools: wire.keep_tools,
            keep_tools_offset: wire.keep_tools_offset,
            destination: wire.destination,
            target_record_index: wire.target.record_index,
            target_body_node: wire.target.body_node,
            tools: DesignCombineTools {
                first,
                additional: tools.collect(),
            },
            created_body_nodes: wire.created_body_nodes,
            consumed_body_nodes: wire.consumed_body_nodes,
        })
    }
}

#[cfg(test)]
impl From<DesignCombineOperation> for DesignCombineOperationWire {
    fn from(operation: DesignCombineOperation) -> Self {
        Self {
            form: operation.form,
            operation: operation.operation,
            operation_offset: operation.operation_offset,
            keep_tools: operation.keep_tools,
            keep_tools_offset: operation.keep_tools_offset,
            destination: operation.destination,
            target: DesignCombineBodySelection {
                record_index: operation.target_record_index,
                external_identity: None,
                legacy_external_identity: None,
                body_node: operation.target_body_node,
            },
            tools: std::iter::once(operation.tools.first)
                .chain(operation.tools.additional)
                .collect(),
            created_body_nodes: operation.created_body_nodes,
            consumed_body_nodes: operation.consumed_body_nodes,
        }
    }
}

/// Boolean operation that consumes at least one existing target body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum BooleanKind {
    Join,
    Cut,
    Intersect,
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_body_node_is_present_or_its_key_is_absent() {
        use super::{DesignCombineBodyNode, DesignCombineBodySelection};
        let node = DesignCombineBodyNode {
            record_index: 358,
            body_entity_suffix: 354,
            creating_scope_record_index: 322,
        };
        let selection = DesignCombineBodySelection {
            record_index: 363,
            external_identity: None,
            legacy_external_identity: None,
            body_node: Some(node),
        };
        let wire = json::to_value(&selection).unwrap();
        assert_eq!(
            json::from_value::<DesignCombineBodySelection>(wire).unwrap(),
            selection
        );

        let without = DesignCombineBodySelection {
            body_node: None,
            ..selection
        };
        let wire = json::to_value(&without).unwrap();
        assert_eq!(wire, cadmpeg_core::json!({ "record_index": 363 }));
        assert_eq!(
            json::from_value::<DesignCombineBodySelection>(wire).unwrap(),
            without
        );

        let error = json::from_value::<DesignCombineBodySelection>(cadmpeg_core::json!({
            "record_index": 363,
            "body_node": null,
        }))
        .unwrap_err()
        .to_string();
        assert!(error.contains("body_node"), "{error}");
    }
}
