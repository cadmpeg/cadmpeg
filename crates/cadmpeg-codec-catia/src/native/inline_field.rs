// SPDX-License-Identifier: Apache-2.0
//! Exact inline field incidences and source-closed wide schema paths.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::named_records::graph_catalogs;
use super::{
    CatiaCatalog, CatiaEntityRecord, CatiaEntityReference, CatiaObjectGraph, CatiaObjectRecord,
};
use crate::object_graph::inline::{self, FieldReference, SchemaTuple};
use crate::wire::tokens::ordinal_entry;

/// An entity incidence at its exact inline-body position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InlineIncidence {
    /// Byte offset relative to the complete inline body.
    body_offset: u64,
    /// Same-graph entity identity and its independent resolution.
    reference: CatiaEntityReference,
}

/// Complete catalog-entry path established by the paired entity production.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InlineSchemaPath {
    /// Selected outer object-schema entry.
    outer: String,
    /// Selected field/storage-schema entry.
    field: String,
    /// Independently selected data-member entry.
    member: String,
}

/// Schema dialect with no inferred mapping for the compact tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum InlineSchema {
    Compact,
    /// Two complete wide selectors with an optional source-closed path.
    Words {
        /// Raw outer selector word.
        outer: u32,
        /// Raw field selector word.
        field: u32,
        /// Catalog path only when every paired byte and selection closes.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_path"
        )]
        path: Option<InlineSchemaPath>,
    },
}

/// One strict inline record; ordinary owner, class, and storage roles stay separate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatiaInlineField {
    /// Source-offset native identity.
    pub(crate) id: String,
    /// Absolute `7C09` marker offset.
    byte_offset: u64,
    /// Exact source object record.
    source_record: String,
    /// Incidence selecting the owner entity.
    owner_field: InlineIncidence,
    /// Incidence selecting the anchor field.
    anchor_field: InlineIncidence,
    /// Optional value-bearing field incidence, distinct from the short count atom.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value_field"
    )]
    value_field: Option<InlineIncidence>,
    /// Complete schema tuple and independently verified catalog path.
    schema: InlineSchema,
}

cadmpeg_core::named_optional_field!(deserialize_path, InlineSchemaPath, "path");
cadmpeg_core::named_optional_field!(deserialize_value_field, InlineIncidence, "value_field");

fn word(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let bytes = bytes.strip_prefix(&[0x32])?;
    Some((
        View::u32_le_at(bytes, 0)?,
        bytes.get(std::mem::size_of::<u32>()..)?,
    ))
}

fn schema_path(
    entity: &CatiaEntityRecord,
    catalog: Option<&CatiaCatalog>,
    outer: u32,
    field: u32,
) -> Option<InlineSchemaPath> {
    let body = entity.inline_body().and_then(|b| b.strip_prefix(&[3]))?;
    let (prefix_field, body) = word(body)?;
    let (member, body) = word(body)?;
    let body = body.strip_prefix(&[0xea])?;
    if View::u32_le_at(body, 0) != Some(entity.entity_id) {
        return None;
    }
    let body = body
        .get(std::mem::size_of::<u32>()..)
        .and_then(|b| b.strip_prefix(&[0x82, 0x81, 0, 0x82]))?;
    let (suffix_outer, body) = word(body)?;
    let (suffix_field, _) = word(body)?;
    if prefix_field != field || suffix_outer != outer || suffix_field != field {
        return None;
    }
    let catalog = catalog?;
    let selected = [outer, field, member]
        .map(|ordinal| ordinal_entry(ordinal).and_then(|entry| catalog.entries.get(entry)));
    let [Some(outer), Some(field), Some(member)] = selected else {
        return None;
    };
    if outer.value != "BrpLocation"
        || field.value != "CATEarlySpecBrpLocation"
        || member.value != "data"
    {
        return None;
    }
    Some(InlineSchemaPath {
        outer: outer.id.clone(),
        field: field.id.clone(),
        member: member.id.clone(),
    })
}

fn incidence(
    source: FieldReference,
    records: &HashMap<u32, Option<&CatiaObjectRecord>>,
) -> InlineIncidence {
    let target = records.get(&source.identity).copied().flatten();
    let reference = CatiaEntityReference::numbered(
        source.identity,
        target
            .and_then(|r| r.entity_record())
            .map(std::borrow::ToOwned::to_owned),
        target
            .and_then(|r| r.class.as_ref())
            .and_then(|c| c.name.as_deref())
            .map(std::borrow::ToOwned::to_owned),
    );
    InlineIncidence {
        body_offset: u64_from_index(source.offset),
        reference,
    }
}

pub(crate) fn derive(
    ctx: &DecodeContext<'_>,
    graphs: &[CatiaObjectGraph],
    entities: &[CatiaEntityRecord],
    catalogs: &[CatiaCatalog],
) -> Result<Vec<CatiaInlineField>, CodecError> {
    let mut fields = Vec::new();
    let catalogs_by_graph = graph_catalogs(catalogs, graphs);
    for graph in graphs {
        let mut candidates = graph
            .records
            .iter()
            .filter_map(|record| Some((record, inline::parse(record.inline_body.as_deref()?)?)))
            .peekable();
        if candidates.peek().is_none() {
            continue;
        }
        // A record names its own entity record. Two records can state one
        // entity id, so the id names no entity here.
        let entity_records = entities
            .iter()
            .filter(|entity| entity.object_graph == graph.id)
            .map(|entity| (entity.id.as_str(), entity))
            .collect::<HashMap<_, _>>();
        let entity_of = |record: &CatiaObjectRecord| {
            record
                .entity_record()
                .and_then(|id| entity_records.get(id).copied())
        };
        let records = cadmpeg_core::decode::unique_index(
            graph
                .records
                .iter()
                .filter_map(|r| Some((r.entity_id()?, r))),
        );
        let catalog = catalogs_by_graph.get(graph.id.as_str()).copied();
        for (record, parsed) in candidates {
            let Some(entity) = entity_of(record) else {
                continue;
            };
            if entity.inline_body().is_none() {
                continue;
            }
            if let Some(anchor) = records
                .get(&parsed.anchor_field.identity)
                .copied()
                .flatten()
            {
                if !matches!(anchor.lead, 0x12 | 0x52) || anchor.design_object.is_none() {
                    continue;
                }
                if anchor.lead == 0x52 && (anchor.class.is_none() || anchor.storage.is_none()) {
                    continue;
                }
            }
            if let Some(value) = parsed
                .value_field
                .and_then(|v| records.get(&v.identity).copied().flatten())
            {
                let Some(value_entity) = entity_of(value) else {
                    continue;
                };
                if value
                    .payload
                    .fields
                    .iter()
                    .all(|field| matches!(field, crate::object_graph::PayloadField::Terminator))
                    || value_entity
                        .value_payload()
                        .iter()
                        .all(|byte| *byte == 0xfe)
                {
                    continue;
                }
            }
            let schema = match parsed.schema {
                SchemaTuple::Compact => InlineSchema::Compact,
                SchemaTuple::Words { outer, field } => InlineSchema::Words {
                    outer,
                    field,
                    path: schema_path(entity, catalog, outer, field),
                },
            };
            ctx.charge_entities(1, "admit CATIA native record")?;
            fields.push(CatiaInlineField {
                id: format!("catia:outer:inline-field#{:010}", record.byte_offset),
                byte_offset: record.byte_offset,
                source_record: record.id.clone(),
                owner_field: incidence(parsed.owner_field, &records),
                anchor_field: incidence(parsed.anchor_field, &records),
                value_field: parsed.value_field.map(|value| incidence(value, &records)),
                schema,
            });
        }
    }
    Ok(fields)
}

#[cfg(test)]
mod tests;
