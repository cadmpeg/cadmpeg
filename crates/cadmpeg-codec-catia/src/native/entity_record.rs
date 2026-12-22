// SPDX-License-Identifier: Apache-2.0
//! Entity-table bodies and their resolved native productions.

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::u64_from_index;

use super::feature_tree::CatiaCompactClass;
use super::{
    entity_suffix_framing, entity_suffix_value, CatiaConstraintRange, CatiaDefinitionChainValue,
    CatiaDefinitionSchemaSelection, CatiaDefinitionValue, CatiaEntityReference,
    CatiaEntitySuffixFraming, CatiaEntitySuffixSchemaSelection, CatiaEntitySuffixValue,
    CatiaEntityValueSchemaSelection, CatiaFormulaRelation, CatiaParameterValue, CatiaRangeInterval,
    CatiaReferenceSignature, CatiaReferenceSignatureWire, CatiaRelationExpression,
    CatiaRelationExpressionWire, CatiaRelationProgramInstance, CatiaRelationProgramInstanceWire,
    CatiaRelationTypeSignature, CatiaSchemaConfigurationRecord, CatiaSchemaConfigurationRowLink,
};
use crate::{entity_table, value_block};
use serde::{Deserialize, Serialize};

/// Complete production selected by the entity value and suffix frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CatiaEntityValueProduction {
    RelationExpression(CatiaRelationExpression),
    ParameterValue(CatiaParameterValue),
    ConstraintRange(CatiaConstraintRange),
    DefinitionValue(CatiaDefinitionValue),
    DefinitionChainValue(CatiaDefinitionChainValue),
}

/// Complete production of the paired object payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CatiaEntityObjectProduction {
    RelationProgramInstance(CatiaRelationProgramInstance),
    SchemaConfigurationRecord(CatiaSchemaConfigurationRecord),
    SchemaConfigurationRowLink(CatiaSchemaConfigurationRowLink),
    FormulaRelation(CatiaFormulaRelation),
}

/// Inline or nested body of one `7C05` entity-table record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CatiaEntityRecordBody {
    /// Complete alternate inline body, including its lead byte.
    Inline(Vec<u8>),
    /// Nested `7C06` definition and `7C07` value frames.
    Nested {
        /// Exact definition prefix before the `0xEA` identity delimiter.
        definition_prefix: Vec<u8>,
        /// Exact definition bytes after the identity.
        definition_suffix: Vec<u8>,
        /// Exact nested `7C07` payload.
        value_payload: Vec<u8>,
        /// Exact bytes after the nested `7C07` frame.
        record_suffix: Vec<u8>,
    },
}

/// Exclusive occupant of an entity-record suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CatiaEntityRecordSuffix {
    /// Complete typed value production.
    Value(CatiaEntitySuffixValue),
    /// Complete non-value framing.
    Framing(CatiaEntitySuffixFraming),
}

/// Cached tokenized value fields and packets populated once during native
/// projection so reporting and wire serialization do not re-parse the payload.
#[derive(Debug, Clone, Default)]
pub(crate) struct CachedValueViews(
    Option<(
        Vec<value_block::ValueField>,
        Vec<entity_table::EntityValuePacket>,
    )>,
);

impl PartialEq for CachedValueViews {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for CachedValueViews {}

/// One `7C05` entity-table record paired with a `7C09` object record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CatiaEntityRecordWire", into = "CatiaEntityRecordWire")]
pub(crate) struct CatiaEntityRecord {
    /// Globally unique entity-record identity.
    pub(crate) id: String,
    /// Object graph whose record occupies the same table position.
    pub(crate) object_graph: String,
    /// Positionally paired `7C09` object record.
    pub(crate) object_record: String,
    /// Stable serialized order within the table run.
    pub(crate) ordinal: u64,
    /// Byte offset of the `7C05` marker.
    pub(crate) byte_offset: u64,
    /// Byte between the `7C05` length and nested `7C06` marker.
    pub(crate) lead: u8,
    /// Inline body or nested definition/value frames.
    pub(crate) body: CatiaEntityRecordBody,
    /// Definition selectors resolved against the containing graph's source schema.
    pub(crate) definition_schema_selections: Vec<CatiaDefinitionSchemaSelection>,
    /// Class named by the tag of a compact definition prefix.
    pub(crate) compact_class: Option<CatiaCompactClass>,
    /// Stored identity used by object-record owner and payload references.
    pub(crate) entity_id: u32,
    /// Value selectors resolved against the containing graph's source schema.
    pub(crate) value_schema_selections: Vec<CatiaEntityValueSchemaSelection>,
    /// Mutually exclusive production of the paired object payload.
    pub(crate) object_production: Option<CatiaEntityObjectProduction>,
    /// Exclusive value/suffix production; the independent Range interval remains separate.
    pub(crate) value_production: Option<CatiaEntityValueProduction>,
    /// Complete source-schema `Range` interval production.
    pub(crate) range_interval: Option<CatiaRangeInterval>,
    /// Complete reference signature when the entire `7C07` payload has that production.
    pub(crate) reference_signature: Option<CatiaReferenceSignature>,
    /// Exclusive suffix occupant.
    pub(crate) suffix: Option<CatiaEntityRecordSuffix>,
    /// Fixed-width suffix selector resolved through the containing graph's catalog.
    pub(crate) suffix_schema_selection: Option<CatiaEntitySuffixSchemaSelection>,
    /// Cached value fields and packets populated after native value projection.
    pub(crate) cached_value_views: CachedValueViews,
}

impl CatiaEntityRecordBody {
    #[cfg(test)]
    pub(crate) fn empty_nested() -> Self {
        Self::Nested {
            definition_prefix: Vec::new(),
            definition_suffix: Vec::new(),
            value_payload: Vec::new(),
            record_suffix: Vec::new(),
        }
    }
}

impl CatiaEntityRecord {
    /// Total framed byte length.
    pub(crate) fn byte_len(&self) -> u64 {
        match &self.body {
            CatiaEntityRecordBody::Inline(bytes) => 6 + u64_from_index(bytes.len()),
            CatiaEntityRecordBody::Nested {
                definition_prefix,
                definition_suffix,
                value_payload,
                record_suffix,
            } => {
                24 + u64_from_index(definition_prefix.len())
                    + u64_from_index(definition_suffix.len())
                    + u64_from_index(value_payload.len())
                    + u64_from_index(record_suffix.len())
            }
        }
    }

    pub(crate) fn value_packets(
        &self,
        fields: &[value_block::ValueField],
    ) -> Vec<entity_table::EntityValuePacket> {
        entity_table::value_packets(self.value_payload(), fields)
    }

    pub(crate) fn numeric_pair(&self) -> Option<entity_table::NumericPair> {
        entity_table::parse_numeric_pair(self.value_payload())
    }

    pub(crate) fn relation_expression(&self) -> Option<&CatiaRelationExpression> {
        match &self.value_production {
            Some(CatiaEntityValueProduction::RelationExpression(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn relation_expression_mut(&mut self) -> Option<&mut CatiaRelationExpression> {
        match &mut self.value_production {
            Some(CatiaEntityValueProduction::RelationExpression(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn parameter_value(&self) -> Option<&CatiaParameterValue> {
        match &self.value_production {
            Some(CatiaEntityValueProduction::ParameterValue(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn parameter_value_mut(&mut self) -> Option<&mut CatiaParameterValue> {
        match &mut self.value_production {
            Some(CatiaEntityValueProduction::ParameterValue(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn constraint_range(&self) -> Option<&CatiaConstraintRange> {
        match &self.value_production {
            Some(CatiaEntityValueProduction::ConstraintRange(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn constraint_range_mut(&mut self) -> Option<&mut CatiaConstraintRange> {
        match &mut self.value_production {
            Some(CatiaEntityValueProduction::ConstraintRange(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn definition_value(&self) -> Option<&CatiaDefinitionValue> {
        match &self.value_production {
            Some(CatiaEntityValueProduction::DefinitionValue(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn definition_value_mut(&mut self) -> Option<&mut CatiaDefinitionValue> {
        match &mut self.value_production {
            Some(CatiaEntityValueProduction::DefinitionValue(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn definition_chain_value(&self) -> Option<&CatiaDefinitionChainValue> {
        match &self.value_production {
            Some(CatiaEntityValueProduction::DefinitionChainValue(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn definition_chain_value_mut(&mut self) -> Option<&mut CatiaDefinitionChainValue> {
        match &mut self.value_production {
            Some(CatiaEntityValueProduction::DefinitionChainValue(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn relation_program_instance(&self) -> Option<&CatiaRelationProgramInstance> {
        match &self.object_production {
            Some(CatiaEntityObjectProduction::RelationProgramInstance(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn relation_program_instance_mut(
        &mut self,
    ) -> Option<&mut CatiaRelationProgramInstance> {
        match &mut self.object_production {
            Some(CatiaEntityObjectProduction::RelationProgramInstance(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn schema_configuration_record(&self) -> Option<&CatiaSchemaConfigurationRecord> {
        match &self.object_production {
            Some(CatiaEntityObjectProduction::SchemaConfigurationRecord(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn schema_configuration_record_mut(
        &mut self,
    ) -> Option<&mut CatiaSchemaConfigurationRecord> {
        match &mut self.object_production {
            Some(CatiaEntityObjectProduction::SchemaConfigurationRecord(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn schema_configuration_row_link(&self) -> Option<&CatiaSchemaConfigurationRowLink> {
        match &self.object_production {
            Some(CatiaEntityObjectProduction::SchemaConfigurationRowLink(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn schema_configuration_row_link_mut(
        &mut self,
    ) -> Option<&mut CatiaSchemaConfigurationRowLink> {
        match &mut self.object_production {
            Some(CatiaEntityObjectProduction::SchemaConfigurationRowLink(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn formula_relation(&self) -> Option<&CatiaFormulaRelation> {
        match &self.object_production {
            Some(CatiaEntityObjectProduction::FormulaRelation(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn formula_relation_mut(&mut self) -> Option<&mut CatiaFormulaRelation> {
        match &mut self.object_production {
            Some(CatiaEntityObjectProduction::FormulaRelation(value)) => Some(value),
            _ => None,
        }
    }

    pub(super) fn inline_body(&self) -> Option<&[u8]> {
        match &self.body {
            CatiaEntityRecordBody::Inline(bytes) => Some(bytes),
            CatiaEntityRecordBody::Nested { .. } => None,
        }
    }

    pub(super) fn definition_prefix(&self) -> &[u8] {
        match &self.body {
            CatiaEntityRecordBody::Inline(_) => &[],
            CatiaEntityRecordBody::Nested {
                definition_prefix, ..
            } => definition_prefix,
        }
    }

    #[cfg(test)]
    pub(super) fn definition_suffix(&self) -> &[u8] {
        match &self.body {
            CatiaEntityRecordBody::Inline(_) => &[],
            CatiaEntityRecordBody::Nested {
                definition_suffix, ..
            } => definition_suffix,
        }
    }

    pub(super) fn value_payload(&self) -> &[u8] {
        match &self.body {
            CatiaEntityRecordBody::Inline(_) => &[],
            CatiaEntityRecordBody::Nested { value_payload, .. } => value_payload,
        }
    }

    pub(crate) fn value_fields(&self) -> Vec<value_block::ValueField> {
        value_block::tokenize(self.value_payload())
    }

    pub(crate) fn cache_value_views(
        &mut self,
        fields: Vec<value_block::ValueField>,
        packets: Vec<entity_table::EntityValuePacket>,
    ) {
        self.cached_value_views = CachedValueViews(Some((fields, packets)));
    }

    pub(crate) fn cached_value_views(
        &self,
    ) -> Option<(
        &[value_block::ValueField],
        &[entity_table::EntityValuePacket],
    )> {
        self.cached_value_views
            .0
            .as_ref()
            .map(|(fields, packets)| (fields.as_slice(), packets.as_slice()))
    }

    pub(super) fn record_suffix(&self) -> &[u8] {
        match &self.body {
            CatiaEntityRecordBody::Inline(_) => &[],
            CatiaEntityRecordBody::Nested { record_suffix, .. } => record_suffix,
        }
    }

    pub(crate) fn suffix_value(&self) -> Option<&CatiaEntitySuffixValue> {
        match &self.suffix {
            Some(CatiaEntityRecordSuffix::Value(value)) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn suffix_value_mut(&mut self) -> Option<&mut CatiaEntitySuffixValue> {
        match &mut self.suffix {
            Some(CatiaEntityRecordSuffix::Value(value)) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn suffix_framing(&self) -> Option<&CatiaEntitySuffixFraming> {
        match &self.suffix {
            Some(CatiaEntityRecordSuffix::Framing(framing)) => Some(framing),
            _ => None,
        }
    }

    pub(super) fn parse_suffix(&mut self) {
        let suffix = self.record_suffix();
        let value = entity_suffix_value(suffix);
        let framing = entity_suffix_framing(suffix);
        self.suffix = match (value, framing) {
            (Some(value), _) => Some(CatiaEntityRecordSuffix::Value(value)),
            (None, Some(framing)) => Some(CatiaEntityRecordSuffix::Framing(framing)),
            (None, None) => None,
        };
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct CatiaEntityRecordWire {
    pub(super) id: String,
    object_graph: String,
    object_record: String,
    ordinal: u64,
    byte_offset: u64,
    byte_len: u64,
    lead: u8,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_inline_body"
    )]
    inline_body: Option<NativeBytes<Vec<u8>>>,
    definition_len: u64,
    definition_prefix: NativeBytes<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    definition_schema_selections: Vec<CatiaDefinitionSchemaSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_compact_class"
    )]
    compact_class: Option<CatiaCompactClass>,
    entity_id: u32,
    definition_suffix: NativeBytes<Vec<u8>>,
    value_len: u64,
    value_payload: NativeBytes<Vec<u8>>,
    #[serde(default)]
    value_fields: Vec<value_block::ValueField>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    value_schema_selections: Vec<CatiaEntityValueSchemaSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_relation_expression"
    )]
    relation_expression: Option<CatiaRelationExpressionWire>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parameter_value"
    )]
    parameter_value: Option<CatiaParameterValue>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_range_interval"
    )]
    range_interval: Option<CatiaRangeInterval>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_constraint_range"
    )]
    constraint_range: Option<CatiaConstraintRange>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_definition_value"
    )]
    definition_value: Option<CatiaDefinitionValue>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_definition_chain_value"
    )]
    definition_chain_value: Option<CatiaDefinitionChainValue>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_relation_program_instance"
    )]
    relation_program_instance: Option<CatiaRelationProgramInstanceWire>,
    #[serde(
        default,
        alias = "configuration_record",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_schema_configuration_record"
    )]
    schema_configuration_record: Option<CatiaSchemaConfigurationRecord>,
    #[serde(
        default,
        alias = "configuration_row_link",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_schema_configuration_row_link"
    )]
    schema_configuration_row_link: Option<CatiaSchemaConfigurationRowLink>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_formula_relation"
    )]
    formula_relation: Option<CatiaFormulaRelation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    value_packets: Vec<entity_table::EntityValuePacket>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_numeric_pair"
    )]
    numeric_pair: Option<entity_table::NumericPair>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reference_signature"
    )]
    reference_signature: Option<CatiaReferenceSignatureWire>,
    record_suffix: NativeBytes<Vec<u8>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suffix_value"
    )]
    suffix_value: Option<CatiaEntitySuffixValue>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suffix_framing"
    )]
    suffix_framing: Option<CatiaEntitySuffixFraming>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suffix_schema_selection"
    )]
    suffix_schema_selection: Option<CatiaEntitySuffixSchemaSelection>,
}

impl From<CatiaEntityRecord> for CatiaEntityRecordWire {
    fn from(mut value: CatiaEntityRecord) -> Self {
        let (value_fields, value_packets) = if let Some(cached) = value.cached_value_views.0.take()
        {
            cached
        } else {
            let payload = match &value.body {
                CatiaEntityRecordBody::Inline(_) => &[][..],
                CatiaEntityRecordBody::Nested { value_payload, .. } => value_payload.as_slice(),
            };
            let fields = value_block::tokenize(payload);
            let packets = entity_table::value_packets(payload, &fields);
            (fields, packets)
        };
        let signature = match value.value_production.as_ref() {
            Some(CatiaEntityValueProduction::RelationExpression(expression)) => {
                expression.signature()
            }
            _ => None,
        };
        let output_entity = match value.object_production.as_ref() {
            Some(CatiaEntityObjectProduction::RelationProgramInstance(instance)) => {
                instance.output_entity().cloned()
            }
            _ => None,
        };
        let reference_signature = value.reference_signature.take().map(Into::into);
        Self::from_with_views(
            value,
            value_fields,
            value_packets,
            signature,
            output_entity,
            reference_signature,
        )
    }
}

impl CatiaEntityRecordWire {
    fn from_with_views(
        value: CatiaEntityRecord,
        value_fields: Vec<value_block::ValueField>,
        value_packets: Vec<entity_table::EntityValuePacket>,
        signature: Option<CatiaRelationTypeSignature>,
        output_entity: Option<CatiaEntityReference>,
        reference_signature: Option<CatiaReferenceSignatureWire>,
    ) -> Self {
        let byte_len = value.byte_len();
        let (
            inline_body,
            definition_len,
            definition_prefix,
            definition_suffix,
            value_len,
            value_payload,
            record_suffix,
        ) = match value.body {
            CatiaEntityRecordBody::Inline(bytes) => (
                Some(bytes),
                0,
                Vec::new(),
                Vec::new(),
                0,
                Vec::new(),
                Vec::new(),
            ),
            CatiaEntityRecordBody::Nested {
                definition_prefix,
                definition_suffix,
                value_payload,
                record_suffix,
            } => (
                None,
                11 + u64_from_index(definition_prefix.len())
                    + u64_from_index(definition_suffix.len()),
                definition_prefix,
                definition_suffix,
                6 + u64_from_index(value_payload.len()),
                value_payload,
                record_suffix,
            ),
        };
        let numeric_pair = entity_table::parse_numeric_pair(&value_payload);
        let (suffix_value, suffix_framing) = match value.suffix {
            Some(CatiaEntityRecordSuffix::Value(suffix)) => (Some(suffix), None),
            Some(CatiaEntityRecordSuffix::Framing(framing)) => (None, Some(framing)),
            None => (None, None),
        };
        let (
            relation_program_instance,
            schema_configuration_record,
            schema_configuration_row_link,
            formula_relation,
        ) = match value.object_production {
            Some(CatiaEntityObjectProduction::RelationProgramInstance(value)) => {
                (Some(value), None, None, None)
            }
            Some(CatiaEntityObjectProduction::SchemaConfigurationRecord(value)) => {
                (None, Some(value), None, None)
            }
            Some(CatiaEntityObjectProduction::SchemaConfigurationRowLink(value)) => {
                (None, None, Some(value), None)
            }
            Some(CatiaEntityObjectProduction::FormulaRelation(value)) => {
                (None, None, None, Some(value))
            }
            None => (None, None, None, None),
        };
        let (
            relation_expression,
            parameter_value,
            constraint_range,
            definition_value,
            definition_chain_value,
        ) = match value.value_production {
            Some(CatiaEntityValueProduction::RelationExpression(value)) => {
                (Some(value), None, None, None, None)
            }
            Some(CatiaEntityValueProduction::ParameterValue(value)) => {
                (None, Some(value), None, None, None)
            }
            Some(CatiaEntityValueProduction::ConstraintRange(value)) => {
                (None, None, Some(value), None, None)
            }
            Some(CatiaEntityValueProduction::DefinitionValue(value)) => {
                (None, None, None, Some(value), None)
            }
            Some(CatiaEntityValueProduction::DefinitionChainValue(value)) => {
                (None, None, None, None, Some(value))
            }
            None => (None, None, None, None, None),
        };
        Self {
            id: value.id,
            object_graph: value.object_graph,
            object_record: value.object_record,
            ordinal: value.ordinal,
            byte_offset: value.byte_offset,
            byte_len,
            lead: value.lead,
            inline_body: (inline_body).map(Into::into),
            definition_len,
            definition_prefix: (definition_prefix).into(),
            definition_schema_selections: value.definition_schema_selections,
            compact_class: value.compact_class,
            entity_id: value.entity_id,
            definition_suffix: (definition_suffix).into(),
            value_len,
            value_payload: (value_payload).into(),
            value_fields,
            value_schema_selections: value.value_schema_selections,
            relation_expression: relation_expression.map(|expression| {
                CatiaRelationExpressionWire::from_with_signature(expression, signature)
            }),
            parameter_value,
            range_interval: value.range_interval,
            constraint_range,
            definition_value,
            definition_chain_value,
            relation_program_instance: relation_program_instance.map(|instance| {
                CatiaRelationProgramInstanceWire::from_with_output(instance, output_entity)
            }),
            schema_configuration_record,
            schema_configuration_row_link,
            formula_relation,
            value_packets,
            numeric_pair,
            reference_signature,
            record_suffix: (record_suffix).into(),
            suffix_value,
            suffix_framing,
            suffix_schema_selection: value.suffix_schema_selection,
        }
    }
}

impl TryFrom<CatiaEntityRecordWire> for CatiaEntityRecord {
    type Error = String;

    fn try_from(wire: CatiaEntityRecordWire) -> Result<Self, Self::Error> {
        if wire.inline_body.is_none() {
            if wire.definition_len
                != 11
                    + u64_from_index(wire.definition_prefix.len())
                    + u64_from_index(wire.definition_suffix.len())
            {
                return Err("definition_len disagrees with definition bytes".to_owned());
            }
            if wire.value_len != 6 + u64_from_index(wire.value_payload.len()) {
                return Err("value_len disagrees with value_payload".to_owned());
            }
        }
        let byte_len = match &wire.inline_body {
            Some(bytes) => 6 + u64_from_index(bytes.len()),
            None => {
                7 + wire.definition_len + wire.value_len + u64_from_index(wire.record_suffix.len())
            }
        };
        if wire.byte_len != byte_len {
            return Err("byte_len disagrees with body".to_owned());
        }
        let nested_occupied = wire.definition_len != 0
            || !wire.definition_prefix.is_empty()
            || !wire.definition_suffix.is_empty()
            || wire.value_len != 0
            || !wire.value_payload.is_empty()
            || !wire.record_suffix.is_empty();
        let body = match (wire.inline_body, nested_occupied) {
            (Some(_), true) => {
                return Err(
                    "entity record cannot carry both an inline body and nested frames".to_owned(),
                );
            }
            (Some(bytes), false) => CatiaEntityRecordBody::Inline(bytes.into_inner()),
            (None, _) => CatiaEntityRecordBody::Nested {
                definition_prefix: wire.definition_prefix.into_inner(),
                definition_suffix: wire.definition_suffix.into_inner(),
                value_payload: wire.value_payload.into_inner(),
                record_suffix: wire.record_suffix.into_inner(),
            },
        };
        let payload = match &body {
            CatiaEntityRecordBody::Inline(_) => &[][..],
            CatiaEntityRecordBody::Nested { value_payload, .. } => value_payload.as_slice(),
        };
        let value_fields = value_block::tokenize(payload);
        if wire.value_fields != value_fields
            || wire.value_packets != entity_table::value_packets(payload, &value_fields)
            || wire.numeric_pair != entity_table::parse_numeric_pair(payload)
        {
            return Err("entity record value views disagree with payload".to_owned());
        }
        let suffix = match (wire.suffix_value, wire.suffix_framing) {
            (Some(_), Some(_)) => {
                return Err("entity record suffix cannot be both a value and a framing".to_owned());
            }
            (Some(value), None) => Some(CatiaEntityRecordSuffix::Value(value)),
            (None, Some(framing)) => Some(CatiaEntityRecordSuffix::Framing(framing)),
            (None, None) => None,
        };
        let object_production = match (
            wire.relation_program_instance,
            wire.schema_configuration_record,
            wire.schema_configuration_row_link,
            wire.formula_relation,
        ) {
            (Some(value), None, None, None) => Some(
                CatiaEntityObjectProduction::RelationProgramInstance(value.try_into()?),
            ),
            (None, Some(value), None, None) => Some(
                CatiaEntityObjectProduction::SchemaConfigurationRecord(value),
            ),
            (None, None, Some(value), None) => Some(
                CatiaEntityObjectProduction::SchemaConfigurationRowLink(value),
            ),
            (None, None, None, Some(value)) => {
                Some(CatiaEntityObjectProduction::FormulaRelation(value))
            }
            (None, None, None, None) => None,
            _ => return Err("entity record has incompatible object payload productions".to_owned()),
        };
        let value_production = match (
            wire.relation_expression,
            wire.parameter_value,
            wire.constraint_range,
            wire.definition_value,
            wire.definition_chain_value,
        ) {
            (Some(value), None, None, None, None) => {
                Some(CatiaEntityValueProduction::RelationExpression(value.into()))
            }
            (None, Some(value), None, None, None) => {
                Some(CatiaEntityValueProduction::ParameterValue(value))
            }
            (None, None, Some(value), None, None) => {
                Some(CatiaEntityValueProduction::ConstraintRange(value))
            }
            (None, None, None, Some(value), None) => {
                Some(CatiaEntityValueProduction::DefinitionValue(value))
            }
            (None, None, None, None, Some(value)) => {
                Some(CatiaEntityValueProduction::DefinitionChainValue(value))
            }
            (None, None, None, None, None) => None,
            _ => return Err("entity record has incompatible value/suffix productions".to_owned()),
        };
        Ok(Self {
            id: wire.id,
            object_graph: wire.object_graph,
            object_record: wire.object_record,
            ordinal: wire.ordinal,
            byte_offset: wire.byte_offset,
            lead: wire.lead,
            body,
            definition_schema_selections: wire.definition_schema_selections,
            compact_class: wire.compact_class,
            entity_id: wire.entity_id,
            value_schema_selections: wire.value_schema_selections,
            object_production,
            value_production,
            range_interval: wire.range_interval,
            reference_signature: wire
                .reference_signature
                .map(TryInto::try_into)
                .transpose()?,
            suffix,
            suffix_schema_selection: wire.suffix_schema_selection,
            cached_value_views: CachedValueViews::default(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::{CatiaDefinitionValue, CatiaEntityRecord, CatiaSchemaConfigurationRowLink};
    use crate::native::{CatiaEntityReference, CatiaNative};
    use crate::test_support::test_formula::standard_catpart_with_formula_relation;
    use crate::test_support::test_object_graph::{
        sequential_entity_backed_object_graph, SeparatorField,
    };
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn wire_rejects_noncanonical_entity_frame_lengths() {
        let records = [SeparatorField::new(0x04, 0xa1, 1, 1, None).with_payload(&[0xfe])];
        let native = CatiaNative::decode(&sequential_entity_backed_object_graph(&records));
        let entity = &native.entity_records[0];
        let wire = json::to_value(entity).expect("entity record serializes");
        assert_eq!(
            json::from_value::<CatiaEntityRecord>(wire.clone())
                .expect("derived frame lengths match the entity body"),
            *entity,
        );
        for field in ["definition_len", "value_len", "byte_len"] {
            let mut invalid_wire = wire.clone();
            let length = invalid_wire[field]
                .as_u64()
                .expect("frame length is unsigned");
            invalid_wire[field] = cadmpeg_core::json!(length + 1);
            let error = json::from_value::<CatiaEntityRecord>(invalid_wire)
                .expect_err("frame length must match the body bytes");
            assert!(error.to_string().contains(field), "{error}");
        }
    }

    #[test]
    fn wire_rejects_competing_object_productions() {
        let native = CatiaNative::decode(&standard_catpart_with_formula_relation(0x63, false));
        let entity = &native.entity_records[0];
        assert!(entity.formula_relation().is_some());
        let mut wire = json::to_value(entity).expect("serialize formula entity");
        wire["schema_configuration_row_link"] = json::to_value(CatiaSchemaConfigurationRowLink {
            class_reference: CatiaEntityReference::Unresolved { entity_id: 1 },
            successor_payload_offset: 0,
            successor: CatiaEntityReference::Unresolved { entity_id: 2 },
        })
        .expect("serialize row-link production");
        let error = json::from_value::<CatiaEntityRecord>(wire)
            .expect_err("formula and row-link productions require distinct object payloads");
        assert!(error
            .to_string()
            .contains("incompatible object payload productions"));
    }

    #[test]
    fn wire_rejects_competing_value_productions() {
        use crate::native::{CatiaEntitySchemaValue, CatiaEntitySuffixPayload};

        let native = CatiaNative::decode(&standard_catpart_with_formula_relation(0x63, false));
        let entity = &native.entity_records[2];
        assert!(entity.parameter_value().is_some());
        let mut wire = json::to_value(entity).expect("serialize parameter entity");
        wire["definition_value"] = json::to_value(CatiaDefinitionValue {
            definition: CatiaEntitySchemaValue {
                offset: 0,
                ordinal: 1,
                entry: "definition-entry".to_owned(),
                value: "definition".to_owned(),
            },
            payload: CatiaEntitySuffixPayload::Atom { value: 1 },
            schema_selection: None,
        })
        .expect("serialize definition production");
        let error = json::from_value::<CatiaEntityRecord>(wire)
            .expect_err("a named parameter and a definition value require distinct value frames");
        assert!(error
            .to_string()
            .contains("incompatible value/suffix productions"));
    }
}

// Each optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(
    deserialize_inline_body,
    cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>,
    "inline_body"
);
cadmpeg_core::named_optional_field!(
    deserialize_compact_class,
    CatiaCompactClass,
    "compact_class"
);
cadmpeg_core::named_optional_field!(
    deserialize_relation_expression,
    CatiaRelationExpressionWire,
    "relation_expression"
);
cadmpeg_core::named_optional_field!(
    deserialize_parameter_value,
    CatiaParameterValue,
    "parameter_value"
);
cadmpeg_core::named_optional_field!(
    deserialize_range_interval,
    CatiaRangeInterval,
    "range_interval"
);
cadmpeg_core::named_optional_field!(
    deserialize_constraint_range,
    CatiaConstraintRange,
    "constraint_range"
);
cadmpeg_core::named_optional_field!(
    deserialize_definition_value,
    CatiaDefinitionValue,
    "definition_value"
);
cadmpeg_core::named_optional_field!(
    deserialize_definition_chain_value,
    CatiaDefinitionChainValue,
    "definition_chain_value"
);
cadmpeg_core::named_optional_field!(
    deserialize_relation_program_instance,
    CatiaRelationProgramInstanceWire,
    "relation_program_instance"
);
cadmpeg_core::named_optional_field!(
    deserialize_schema_configuration_record,
    CatiaSchemaConfigurationRecord,
    "schema_configuration_record"
);
cadmpeg_core::named_optional_field!(
    deserialize_schema_configuration_row_link,
    CatiaSchemaConfigurationRowLink,
    "schema_configuration_row_link"
);
cadmpeg_core::named_optional_field!(
    deserialize_formula_relation,
    CatiaFormulaRelation,
    "formula_relation"
);
cadmpeg_core::named_optional_field!(
    deserialize_numeric_pair,
    entity_table::NumericPair,
    "numeric_pair"
);
cadmpeg_core::named_optional_field!(
    deserialize_reference_signature,
    CatiaReferenceSignatureWire,
    "reference_signature"
);
cadmpeg_core::named_optional_field!(
    deserialize_suffix_value,
    CatiaEntitySuffixValue,
    "suffix_value"
);
cadmpeg_core::named_optional_field!(
    deserialize_suffix_framing,
    CatiaEntitySuffixFraming,
    "suffix_framing"
);
cadmpeg_core::named_optional_field!(
    deserialize_suffix_schema_selection,
    CatiaEntitySuffixSchemaSelection,
    "suffix_schema_selection"
);
