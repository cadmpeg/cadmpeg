// SPDX-License-Identifier: Apache-2.0
//! Entity-table bodies and their resolved native productions.

use cadmpeg_ir::native::bytes::NativeBytes;

use cadmpeg_core::decode::{u64_from_index, View};

use super::feature_tree::CatiaCompactClass;
use super::{
    CatiaDefinitionSchemaSelection, CatiaEntitySuffixFraming, CatiaEntityValueSchemaSelection,
    CatiaFormulaRelation, CatiaRelationExpression,
};
use crate::wire::source_frame::compact;
use crate::{entity_table, value_block};
use serde::{Deserialize, Serialize};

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
    /// Formula relation of the paired object payload.
    pub(crate) formula_relation: Option<CatiaFormulaRelation>,
    /// Expression text of a `Formula` entity.
    pub(crate) relation_expression: Option<CatiaRelationExpression>,
    /// Complete reference signature when the entire `7C07` payload has that production.
    pub(crate) reference_signature: Option<entity_table::ReferenceSignature>,
    /// Complete framing of a suffix without a value.
    pub(crate) suffix_framing: Option<CatiaEntitySuffixFraming>,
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

    pub(crate) fn formula_relation(&self) -> Option<&CatiaFormulaRelation> {
        self.formula_relation.as_ref()
    }

    #[cfg(test)]
    pub(super) fn formula_relation_mut(&mut self) -> Option<&mut CatiaFormulaRelation> {
        self.formula_relation.as_mut()
    }

    pub(crate) fn inline_body(&self) -> Option<&[u8]> {
        match &self.body {
            CatiaEntityRecordBody::Inline(bytes) => Some(bytes),
            CatiaEntityRecordBody::Nested { .. } => None,
        }
    }

    pub(crate) fn definition_prefix(&self) -> &[u8] {
        match &self.body {
            CatiaEntityRecordBody::Inline(_) => &[],
            CatiaEntityRecordBody::Nested {
                definition_prefix, ..
            } => definition_prefix,
        }
    }

    /// The class at the end of the definition and the keys that can stand
    /// before it. Both forms of the key read where the last word of the longer
    /// form ends as the shorter form does.
    pub(crate) fn definition_class_and_keys(&self) -> Option<(u32, [Option<u32>; 2])> {
        let CatiaEntityRecordBody::Nested {
            definition_suffix, ..
        } = &self.body
        else {
            return None;
        };
        let suffix = View::over_retained(definition_suffix);
        let (at, class) = [2, 3].into_iter().find_map(|length| {
            let at = suffix.end().checked_sub(length)?;
            let mut tail = suffix.child(at, suffix.end())?;
            let class = (tail.u8()? == 3).then(|| compact(&mut tail))??;
            tail.is_empty().then_some((at, class))
        })?;
        let key = |length: usize| {
            let mut words = suffix.child(at.checked_sub(length)?, at)?;
            let mut word = || (words.u8()? == 0x80).then(|| words.u32_le())?;
            let key = word()?;
            word()?;
            match length {
                15 => word().map(|_| key),
                _ => (words.u8()? == 0x81).then_some(key),
            }
        };
        Some((class, [key(15), key(11)]))
    }

    /// Whether the compact `7C06` definition prefix sets bit `0x04` (waiting
    /// for an update).
    pub(crate) fn is_stale(&self) -> bool {
        let prefix = self.definition_prefix();
        crate::wire::tokens::compact_prefix(prefix, 0).is_some()
            && prefix.get(1).is_some_and(|flags| flags & 0x04 != 0)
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
    relation_expression: Option<CatiaRelationExpression>,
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
    reference_signature: Option<entity_table::ReferenceSignature>,
    record_suffix: NativeBytes<Vec<u8>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suffix_framing"
    )]
    suffix_framing: Option<CatiaEntitySuffixFraming>,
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
        Self::from_with_views(value, value_fields, value_packets)
    }
}

impl CatiaEntityRecordWire {
    fn from_with_views(
        value: CatiaEntityRecord,
        value_fields: Vec<value_block::ValueField>,
        value_packets: Vec<entity_table::EntityValuePacket>,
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
            relation_expression: value.relation_expression,
            formula_relation: value.formula_relation,
            value_packets,
            numeric_pair,
            reference_signature: value.reference_signature,
            record_suffix: (record_suffix).into(),
            suffix_framing: value.suffix_framing,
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
            formula_relation: wire.formula_relation,
            relation_expression: wire.relation_expression,
            reference_signature: wire.reference_signature,
            suffix_framing: wire.suffix_framing,
            cached_value_views: CachedValueViews::default(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::CatiaEntityRecord;
    use crate::native::CatiaNative;
    use crate::test_support::test_object_graph::{
        object_graph_record, sequential_entity_backed_object_graph,
    };
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn wire_rejects_noncanonical_entity_frame_lengths() {
        let records = [object_graph_record(&[0x14, 0x01, 0x82, 0x82], &[0xfe])];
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
    fn is_stale_reads_bit_04_only_in_a_compact_prefix() {
        let mut entity = CatiaEntityRecord {
            id: "e".to_owned(),
            object_graph: "g".to_owned(),
            object_record: "o".to_owned(),
            ordinal: 0,
            byte_offset: 0,
            lead: 0,
            body: super::CatiaEntityRecordBody::Nested {
                definition_prefix: vec![0x00, 0x0c, 0x35, 0x36],
                definition_suffix: Vec::new(),
                value_payload: Vec::new(),
                record_suffix: Vec::new(),
            },
            definition_schema_selections: Vec::new(),
            compact_class: None,
            entity_id: 1,
            value_schema_selections: Vec::new(),
            formula_relation: None,
            relation_expression: None,
            reference_signature: None,
            suffix_framing: None,
            cached_value_views: super::CachedValueViews::default(),
        };
        assert!(entity.is_stale());

        for (prefix, expected) in [
            (vec![0x00, 0x08, 0x35, 0x36], false),
            (vec![0x00, 0x04, 0x35, 0x36], true),
            (vec![0x00, 0x00, 0x35, 0x36], false),
            (vec![0x35, 0x04, 0x35, 0x36], false),
            (vec![0x00, 0x04, 0x35], false),
        ] {
            entity.body = super::CatiaEntityRecordBody::Nested {
                definition_prefix: prefix,
                definition_suffix: Vec::new(),
                value_payload: Vec::new(),
                record_suffix: Vec::new(),
            };
            assert_eq!(entity.is_stale(), expected);
        }

        entity.body = super::CatiaEntityRecordBody::Inline(vec![0x00, 0x04, 0x35, 0x36]);
        assert!(!entity.is_stale());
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
    CatiaRelationExpression,
    "relation_expression"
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
    entity_table::ReferenceSignature,
    "reference_signature"
);
cadmpeg_core::named_optional_field!(
    deserialize_suffix_framing,
    CatiaEntitySuffixFraming,
    "suffix_framing"
);
