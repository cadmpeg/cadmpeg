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

/// Asset, context and occurrence columns that open an external selector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignExternalSelectorHead {
    /// Asset GUID of the enclosing selector.
    pub selector_asset_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_asset_id`.
    pub selector_asset_id_offset: u64,
    /// Context GUID of the enclosing selector.
    pub selector_context_id: DesignRelaxedGuidText,
    /// Byte offset of `selector_context_id`.
    pub selector_context_id_offset: u64,
    /// Same-segment occurrence reference preceding the external reference.
    pub occurrence_reference: u64,
    /// Byte offset of `occurrence_reference`.
    pub occurrence_reference_offset: u64,
}

/// Document columns that follow the object of a cross-document reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignExternalDocument {
    /// Segment carried by the cross-document reference.
    pub external_segment: u32,
    /// Byte offset of `external_segment`.
    pub external_segment_offset: u64,
    /// Asset GUID carried by the cross-document reference.
    pub external_asset_id: DesignRelaxedGuidText,
    /// Byte offset of `external_asset_id`.
    pub external_asset_id_offset: u64,
    /// Link name carried by the cross-document reference.
    pub external_link_name: String,
    /// Byte offset of `external_link_name`.
    pub external_link_name_offset: u64,
    /// Located property key and referenced-document version identity.
    #[serde(flatten, with = "external_version_columns")]
    pub external_version: Option<DesignExternalVersion>,
}

mod external_version_columns {
    use super::{DesignExternalVersion, DesignRelaxedGuidText, Located};
    use serde::{Deserialize, Serialize};

    cadmpeg_core::named_optional_field!(
        deserialize_property_key,
        DesignRelaxedGuidText,
        "external_property_key"
    );
    cadmpeg_core::named_optional_field!(
        deserialize_property_key_offset,
        u64,
        "external_property_key_offset"
    );
    cadmpeg_core::named_optional_field!(deserialize_version_urn, String, "external_version_urn");
    cadmpeg_core::named_optional_field!(
        deserialize_version_urn_offset,
        u64,
        "external_version_urn_offset"
    );

    #[derive(Deserialize)]
    struct Wire {
        #[serde(
            rename = "external_property_key",
            default,
            deserialize_with = "deserialize_property_key"
        )]
        property_key: Option<DesignRelaxedGuidText>,
        #[serde(
            rename = "external_property_key_offset",
            default,
            deserialize_with = "deserialize_property_key_offset"
        )]
        property_key_offset: Option<u64>,
        #[serde(
            rename = "external_version_urn",
            default,
            deserialize_with = "deserialize_version_urn"
        )]
        version_urn: Option<String>,
        #[serde(
            rename = "external_version_urn_offset",
            default,
            deserialize_with = "deserialize_version_urn_offset"
        )]
        version_urn_offset: Option<u64>,
    }

    #[derive(Serialize)]
    struct WireRef<'a> {
        #[serde(rename = "external_property_key")]
        property_key: &'a DesignRelaxedGuidText,
        #[serde(rename = "external_property_key_offset")]
        property_key_offset: u64,
        #[serde(rename = "external_version_urn")]
        version_urn: &'a str,
        #[serde(rename = "external_version_urn_offset")]
        version_urn_offset: u64,
    }

    pub(super) fn serialize<V, S: serde::Serializer>(
        version: &V,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        for<'a> &'a V: IntoIterator<Item = &'a DesignExternalVersion>,
    {
        version
            .into_iter()
            .next()
            .map(|version| WireRef {
                property_key: &version.property_key.value,
                property_key_offset: version.property_key.offset,
                version_urn: &version.version_urn.value,
                version_urn_offset: version.version_urn.offset,
            })
            .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DesignExternalVersion>, D::Error> {
        let wire = Wire::deserialize(deserializer)?;
        match (
            wire.property_key,
            wire.property_key_offset,
            wire.version_urn,
            wire.version_urn_offset,
        ) {
            (None, None, None, None) => Ok(None),
            (Some(key), Some(key_offset), Some(urn), Some(urn_offset)) => {
                Ok(Some(DesignExternalVersion {
                    property_key: Located {
                        value: key,
                        offset: key_offset,
                    },
                    version_urn: Located {
                        value: urn,
                        offset: urn_offset,
                    },
                }))
            }
            _ => Err(serde::de::Error::custom(
                "external_property_key, external_property_key_offset, external_version_urn and external_version_urn_offset must occur together",
            )),
        }
    }
}

impl DesignExternalSelectorHead {
    /// The offset after the reference to `object` in `document` that follows
    /// this head, when every column follows the one before it.
    pub fn reference_end(
        &self,
        object: Located<u64>,
        document: &DesignExternalDocument,
    ) -> Result<u64, String> {
        let text_end = |offset: u64, text: &str| -> Option<u64> {
            offset.checked_add(
                u64::try_from(text.encode_utf16().count())
                    .ok()?
                    .checked_mul(2)?,
            )
        };
        let after_text = |offset: u64, text: &str, delta: u64| {
            text_end(offset, text).and_then(|end| end.checked_add(delta))
        };
        let name_length = |field: &str, text: &str| {
            (1..=256)
                .contains(&text.encode_utf16().count())
                .then_some(())
                .ok_or_else(|| format!("{field} must hold 1 to 256 UTF-16 code units"))
        };
        if !document
            .external_asset_id
            .as_str()
            .eq_ignore_ascii_case(self.selector_asset_id.as_str())
        {
            return Err("external_asset_id must match selector_asset_id".into());
        }
        if self.occurrence_reference == 0 || object.value == 0 {
            return Err("occurrence and external references must be nonzero".into());
        }
        name_length("external_link_name", &document.external_link_name)?;
        let link_name_end = text_end(
            document.external_link_name_offset,
            &document.external_link_name,
        );
        let chain = [
            (
                "selector_context_id_offset",
                self.selector_context_id_offset,
                after_text(
                    self.selector_asset_id_offset,
                    self.selector_asset_id.as_str(),
                    4,
                ),
            ),
            (
                "occurrence_reference_offset",
                self.occurrence_reference_offset,
                after_text(
                    self.selector_context_id_offset,
                    self.selector_context_id.as_str(),
                    13,
                ),
            ),
            (
                "external reference offset",
                object.offset,
                self.occurrence_reference_offset.checked_add(15),
            ),
            (
                "external_segment_offset",
                document.external_segment_offset,
                object.offset.checked_add(9),
            ),
            (
                "external_asset_id_offset",
                document.external_asset_id_offset,
                document.external_segment_offset.checked_add(8),
            ),
            (
                "external_link_name_offset",
                document.external_link_name_offset,
                after_text(
                    document.external_asset_id_offset,
                    document.external_asset_id.as_str(),
                    5,
                ),
            ),
        ];
        let (version_chain, end) = match &document.external_version {
            None => (None, link_name_end.and_then(|end| end.checked_add(1))),
            Some(version) => {
                name_length("external_version_urn", &version.version_urn.value)?;
                let version_chain = [
                    (
                        "external_property_key_offset",
                        version.property_key.offset,
                        link_name_end.and_then(|end| end.checked_add(5)),
                    ),
                    (
                        "external_version_urn_offset",
                        version.version_urn.offset,
                        after_text(
                            version.property_key.offset,
                            version.property_key.value.as_str(),
                            4,
                        ),
                    ),
                ];
                (
                    Some(version_chain),
                    text_end(version.version_urn.offset, &version.version_urn.value),
                )
            }
        };
        if let Some((field, ..)) = chain
            .into_iter()
            .chain(version_chain.into_iter().flatten())
            .find(|(_, actual, expected)| *expected != Some(*actual))
        {
            return Err(format!(
                "{field} disagrees with the external identity offset chain"
            ));
        }
        end.ok_or_else(|| "external reference end overflows".into())
    }
}

/// Cross-document persistent body identity carried by a `Combine` tool selector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DesignCombineExternalBodyIdentityWire")]
pub struct DesignCombineExternalBodyIdentity(DesignCombineExternalBodyIdentityWire);

/// Fields of an external Combine body identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignCombineExternalBodyIdentityWire {
    #[serde(flatten)]
    pub selector: DesignExternalSelectorHead,
    /// Entity reference of the body in the referenced document.
    pub external_body_reference: u64,
    /// Byte offset of `external_body_reference`.
    pub external_body_reference_offset: u64,
    #[serde(flatten)]
    pub document: DesignExternalDocument,
    /// Raw selection stamp and binary64 evaluation-scalar bits, separated by the epoch.
    #[serde(default)]
    pub tail_values: [u64; 2],
    /// Byte offsets of `tail_values` in source order.
    #[serde(default)]
    pub tail_value_offsets: [u64; 2],
}

impl DesignCombineExternalBodyIdentity {
    pub fn selector(&self) -> &DesignExternalSelectorHead {
        &self.0.selector
    }
    pub fn external_body_reference(&self) -> u64 {
        self.0.external_body_reference
    }
    pub fn document(&self) -> &DesignExternalDocument {
        &self.0.document
    }
}

impl TryFrom<DesignCombineExternalBodyIdentityWire> for DesignCombineExternalBodyIdentity {
    type Error = String;
    fn try_from(wire: DesignCombineExternalBodyIdentityWire) -> Result<Self, Self::Error> {
        let prefix = u64_from_index(crate::layout::combine_external_selector_prefix::LEN + 4);
        if wire.selector.selector_asset_id_offset < prefix {
            return Err("selector_asset_id_offset must follow the selector header".into());
        }
        let end = wire.selector.reference_end(
            Located {
                value: wire.external_body_reference,
                offset: wire.external_body_reference_offset,
            },
            &wire.document,
        )?;
        let tail_offset = end.checked_add(6);
        if tail_offset != Some(wire.tail_value_offsets[0])
            || tail_offset.and_then(|offset| offset.checked_add(12))
                != Some(wire.tail_value_offsets[1])
        {
            return Err(
                "tail_value_offsets disagrees with the external identity offset chain".into(),
            );
        }
        Ok(Self(wire))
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
