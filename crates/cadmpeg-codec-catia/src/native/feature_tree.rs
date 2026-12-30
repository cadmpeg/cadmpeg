// SPDX-License-Identifier: Apache-2.0
//! Compact record classes and the feature-tree membership of the part root,
//! bodies, and geometrical sets.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::entity_record::CatiaEntityRecord;
use super::paired_records::PairedRecords;
use super::{CatiaCatalog, CatiaCatalogEntry, CatiaDesignClass, CatiaObjectGraph};
use crate::object_graph::fields::{EntityToken, Fields, Member, Value};
use crate::wire::tokens::{catalog_entry, compact_prefix, ordinal_entry, tag_entry};
use crate::wire::tokens::{field_token, CatiaFieldToken};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

const RETAIN_TREE: &str = "retain CATIA feature-tree membership";

pub(super) const FEATURE_LIST_FIELD: &str = "_FtrList";
pub(crate) const UDF_SET_CLASS: &str = "UdfFeatureSet";
const UDF_LIST_FIELD: &str = "UdfElts";

pub(crate) fn member_list_field(class: &str) -> &'static str {
    if class == UDF_SET_CLASS {
        UDF_LIST_FIELD
    } else {
        FEATURE_LIST_FIELD
    }
}

const SEGMENTED_CLASSES: [&str; 6] = [
    "MechanicalPart",
    "MechanicalTool",
    "HybridBody",
    "GSMTool",
    UDF_SET_CLASS,
    crate::classes::RESULT_LIST,
];

impl CatiaFieldToken {
    pub(crate) fn ordinal(self) -> Option<usize> {
        match self {
            Self::Tag(tag) => tag_entry(tag),
            Self::Wide(ordinal) => ordinal_entry(ordinal),
        }
    }
}

/// Class named by a definition prefix. The compact form's class field starts
/// at prefix offset 2. A prefix that is not that form names the class by its
/// first token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaCompactClass {
    /// Stored class token.
    pub(crate) token: CatiaFieldToken,
    /// Zero-based catalog ordinal selected by the token.
    pub(crate) ordinal: u32,
    /// Selected catalog entry.
    pub(crate) entry: String,
    /// UTF-8 class name stored by the entry.
    pub(crate) name: String,
}

/// One tagged segment of a compact `7C0A` payload, in payload order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaCompactSegment {
    /// Byte offset of the tag within the payload.
    pub(crate) payload_offset: u64,
    /// Stored field tag.
    pub(crate) tag: CatiaFieldToken,
    /// Catalog entry selected by the tag.
    pub(crate) entry: String,
    /// UTF-8 field name stored by the entry.
    pub(crate) name: String,
    /// Decoded segment value.
    pub(crate) value: CatiaSegmentValue,
}

/// Value of one compact payload segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaSegmentValue {
    /// One entity token.
    Token(CatiaFeatureReference),
    /// Counted list of entity and persistent-identity token pairs, in stored order.
    List(Vec<CatiaFeatureMember>),
    /// One field of the record an entity token selects: `FD <entity> <field>`.
    FieldOf {
        /// The record.
        record: CatiaFeatureReference,
        /// Stored field token.
        tag: CatiaFieldToken,
        /// Catalog entry selected by the field token.
        entry: String,
        /// UTF-8 field name stored by the entry.
        name: String,
    },
}

/// Same-graph record selected by a stored entity identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaFeatureTarget {
    /// Paired `7C05` entity record.
    pub(crate) entity_record: String,
    /// Paired `7C09` object record.
    pub(crate) object_record: String,
    /// Compact class of the selected record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_class"
    )]
    pub(crate) class: Option<CatiaDesignClass>,
}

/// One single-token segment value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaFeatureReference {
    /// Byte offset of the reference token within the payload.
    pub(crate) payload_offset: u64,
    /// Stored entity identity. Zero where the token names an entity of another
    /// document.
    pub(crate) entity_id: u32,
    /// Selected same-graph record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reference_target"
    )]
    pub(crate) target: Option<CatiaFeatureTarget>,
}

/// One list item, in stored order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaFeatureMember {
    /// Byte offset of the member's entity token within the payload.
    pub(crate) payload_offset: u64,
    /// Stored entity identity. Zero where the token names an entity of another
    /// document.
    pub(crate) entity_id: u32,
    /// Stored persistent-identity token value.
    pub(crate) persistent_id: u32,
    /// Selected same-graph record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_member_target"
    )]
    pub(crate) target: Option<CatiaFeatureTarget>,
}

/// Part root, body, geometrical set, or Boolean feature and its stored
/// feature-tree fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CatiaFeatureContainer {
    /// Globally unique container identity.
    pub(crate) id: String,
    /// Containing object graph.
    pub(crate) object_graph: String,
    /// Container `7C09` object record.
    pub(crate) object_record: String,
    /// Container `7C05` entity record.
    pub(crate) entity_record: String,
    /// Container entity identity.
    pub(crate) entity_id: u32,
    /// Compact class of the container record.
    pub(crate) class: CatiaDesignClass,
    /// Payload segments in payload order.
    pub(crate) segments: Vec<CatiaCompactSegment>,
    /// Payload offset of the first byte no segment production covers.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unsegmented_payload_offset"
    )]
    pub(crate) unsegmented_payload_offset: Option<u64>,
}

pub(crate) const BODY_CLASSES: [&str; 4] = ["MechanicalTool", "HybridBody", "GSMTool", "Open_body"];

/// Globally unique id of the feature-container record for `entity_id` in the
/// graph at `graph_offset`.
pub(crate) fn feature_container_id(graph_offset: u64, entity_id: u32) -> String {
    format!("catia:outer:feature-container#{graph_offset:010}-{entity_id:010}")
}

impl CatiaFeatureContainer {
    pub(crate) fn is_body_or_set(&self) -> bool {
        BODY_CLASSES.contains(&self.class.name.as_str())
    }

    pub(crate) fn members(&self) -> Option<&[CatiaFeatureMember]> {
        let field = member_list_field(&self.class.name);
        let mut lists = self.segments.iter().filter(|segment| segment.name == field);
        match (lists.next(), lists.next()) {
            (Some(segment), None) => match &segment.value {
                CatiaSegmentValue::List(members) => Some(members),
                _ => None,
            },
            (None, _) if self.unsegmented_payload_offset.is_none() => Some(&[]),
            _ => None,
        }
    }

    pub(crate) fn entity_field(&self, name: &str) -> Option<u32> {
        let mut fields = self.segments.iter().filter(|segment| segment.name == name);
        match (&fields.next()?.value, fields.next()) {
            (CatiaSegmentValue::Token(reference), None) => Some(reference.entity_id),
            _ => None,
        }
    }

    fn has_root_fields(&self) -> bool {
        if self.unsegmented_payload_offset.is_some() {
            return false;
        }
        let mut lists = 0_usize;
        let mut tools = 0_usize;
        let mut planes = 0_usize;
        for segment in &self.segments {
            match (segment.name.as_str(), &segment.value) {
                (FEATURE_LIST_FIELD, CatiaSegmentValue::List(_)) => {
                    let Some(next) = lists.checked_add(1) else {
                        return false;
                    };
                    lists = next;
                }
                ("MainTool", CatiaSegmentValue::Token(_)) => {
                    let Some(next) = tools.checked_add(1) else {
                        return false;
                    };
                    tools = next;
                }
                ("_ReferencePlanes", CatiaSegmentValue::List(_)) => {
                    let Some(next) = planes.checked_add(1) else {
                        return false;
                    };
                    planes = next;
                }
                _ => {}
            }
        }
        lists == 1 && tools == 1 && planes == 1
    }
}

pub(crate) fn part_root<'a>(
    containers: impl Iterator<Item = &'a CatiaFeatureContainer>,
) -> Option<&'a CatiaFeatureContainer> {
    let containers = containers.collect::<Vec<_>>();
    let mut roots = containers.clone();
    roots.retain(|container| container.class.name == "MechanicalPart");
    if roots.is_empty() {
        roots = containers;
        roots.retain(|container| container.has_root_fields());
    }
    match roots.as_slice() {
        [root] => Some(root),
        _ => None,
    }
}

pub(crate) fn compact_class(
    ctx: &DecodeContext<'_>,
    definition_prefix: &[u8],
    catalog: Option<&CatiaCatalog>,
) -> Result<Option<CatiaCompactClass>, CodecError> {
    if let Some(fields) = compact_fields(definition_prefix, catalog) {
        return class_from_entry(ctx, fields.token, fields.class).map(Some);
    }
    let Some((token, _)) = field_token(definition_prefix) else {
        return Ok(None);
    };
    let Some(entry) = catalog.and_then(|catalog| token_entry(catalog, token)) else {
        return Ok(None);
    };
    class_from_entry(ctx, token, entry).map(Some)
}

struct CompactFields<'c> {
    token: CatiaFieldToken,
    class: &'c CatiaCatalogEntry,
    second: Option<&'c CatiaCatalogEntry>,
}

fn compact_fields<'c>(
    definition_prefix: &[u8],
    catalog: Option<&'c CatiaCatalog>,
) -> Option<CompactFields<'c>> {
    let (class, second, end) = compact_prefix(definition_prefix, 0)?;
    let catalog = (end == definition_prefix.len()).then_some(catalog)??;
    let (token, _) = field_token(&definition_prefix[class..])?;
    let (second, _) = field_token(&definition_prefix[second..])?;
    Some(CompactFields {
        token,
        class: token_entry(catalog, token)?,
        second: token_entry(catalog, second),
    })
}

pub(crate) fn compact_entries<'c>(
    definition_prefix: &[u8],
    catalog: &'c CatiaCatalog,
) -> Option<(&'c CatiaCatalogEntry, &'c CatiaCatalogEntry)> {
    let fields = compact_fields(definition_prefix, Some(catalog))?;
    Some((fields.class, fields.second?))
}

fn class_from_entry(
    ctx: &DecodeContext<'_>,
    token: CatiaFieldToken,
    entry: &CatiaCatalogEntry,
) -> Result<CatiaCompactClass, CodecError> {
    Ok(CatiaCompactClass {
        token,
        ordinal: entry.ordinal,
        entry: ctx.retain_text(&entry.id, RETAIN_TREE)?,
        name: ctx.retain_text(&entry.value, RETAIN_TREE)?,
    })
}

pub(crate) fn compact_second_name(
    definition_prefix: &[u8],
    catalog: &CatiaCatalog,
) -> Option<String> {
    let (_, second) = compact_entries(definition_prefix, catalog)?;
    Some(second.value.clone())
}

pub(super) fn token_entry(
    catalog: &CatiaCatalog,
    token: CatiaFieldToken,
) -> Option<&CatiaCatalogEntry> {
    catalog.entries.get(token.ordinal()?)
}

pub(crate) fn field_at<'c>(
    bytes: &[u8],
    at: usize,
    catalog: &'c CatiaCatalog,
) -> Option<(&'c CatiaCatalogEntry, usize)> {
    let (entry, end) = catalog_entry(bytes, at)?;
    Some((catalog.entries.get(entry)?, end))
}

fn payload_fields<'b>(payload: &'b [u8], catalog: &CatiaCatalog) -> Fields<'b> {
    Fields::new(payload, Some(catalog.entries.len()))
}

fn field_name(catalog: &CatiaCatalog, token: CatiaFieldToken) -> Option<&str> {
    Some(token_entry(catalog, token)?.value.as_str())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FieldValue<'b> {
    List(Vec<u32>),
    Partial(Vec<Option<u32>>),
    /// The descriptor bytes of an entity token `E5 <length:u32le> <bytes> <identity>`.
    Identity(&'b [u8]),
    Entity(u32),
    FieldOf {
        entity: u32,
        name: &'b str,
    },
    Other,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NamedFields<'a> {
    fields: Vec<(&'a str, FieldValue<'a>)>,
    links: BTreeMap<&'a str, Option<usize>>,
    identities: BTreeMap<&'a str, u32>,
    complete: bool,
}

impl<'a> NamedFields<'a> {
    pub(crate) fn read(
        source: &'a [u8],
        object: &super::CatiaObjectRecord,
        catalog: &'a CatiaCatalog,
    ) -> Self {
        object_payload(source, object)
            .map(|payload| Self::of(payload, catalog))
            .unwrap_or_default()
    }

    pub(crate) fn of(payload: &'a [u8], catalog: &'a CatiaCatalog) -> Self {
        let mut stored = payload_fields(payload, catalog);
        let mut links = BTreeMap::<&'a str, Option<usize>>::new();
        let mut identities = BTreeMap::new();
        let fields = stored
            .by_ref()
            .filter_map(|field| {
                let name = field_name(catalog, field.token)?;
                let linked = linked_tokens(&field.value);
                if linked != 0 {
                    let total = links.entry(name).or_insert(Some(0_usize));
                    *total = total.and_then(|count| count.checked_add(linked));
                }
                if let Value::List(list) = &field.value {
                    let only = list.members().next().filter(|_| list.len == 1);
                    if let Some(member) = only.filter(|member| member.persistent_id != 0) {
                        identities.insert(name, member.persistent_id);
                    }
                }
                Some((name, field_value(field.value, catalog)))
            })
            .collect();
        Self {
            fields,
            links,
            identities,
            complete: stored.uncovered().is_none(),
        }
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.complete
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.fields.iter().any(|(field, _)| *field == name)
    }

    fn one(&self, name: &str) -> Option<&FieldValue<'a>> {
        let mut values = self.fields.iter().filter(|(field, _)| *field == name);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value)
    }

    pub(crate) fn entity(&self, name: &str) -> Option<u32> {
        match self.one(name)? {
            FieldValue::Entity(id) if *id != 0 => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn selects_none(&self, name: &str) -> bool {
        match self.one(name) {
            Some(FieldValue::List(ids)) => ids.is_empty(),
            Some(FieldValue::Entity(id)) => *id == 0,
            _ => false,
        }
    }

    pub(crate) fn list(&self, name: &str) -> Option<&[u32]> {
        match self.one(name)? {
            FieldValue::List(ids) => Some(ids),
            _ => None,
        }
    }

    pub(crate) fn persistent_identity(&self, name: &str) -> Option<u32> {
        self.one(name)?;
        self.identities.get(name).copied()
    }

    pub(crate) fn field_of(&self, name: &str, of: &str) -> Option<u32> {
        self.selected_field(name)
            .and_then(|(entity, field)| (field == of).then_some(entity))
    }

    pub(crate) fn selected_field(&self, name: &str) -> Option<(u32, &'a str)> {
        match self.one(name)? {
            FieldValue::FieldOf { entity, name } if *entity != 0 => Some((*entity, name)),
            _ => None,
        }
    }

    pub(crate) fn identity(&self, name: &str) -> Option<&'a [u8]> {
        match self.one(name)? {
            FieldValue::Identity(identity) => Some(identity),
            _ => None,
        }
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.fields.iter().map(|(name, _)| *name)
    }

    pub(crate) fn entities(&self, name: &str) -> &[u32] {
        match self.one(name) {
            Some(FieldValue::List(ids)) => ids,
            Some(FieldValue::Entity(id)) if *id != 0 => std::slice::from_ref(id),
            _ => &[],
        }
    }

    pub(crate) fn links(&self, name: &str) -> Option<usize> {
        self.one(name).map_or(Some(0), |_| {
            self.links.get(name).copied().unwrap_or(Some(0))
        })
    }

    pub(crate) fn members(&self, name: &str) -> Vec<Option<u32>> {
        let stated = |id: &u32| Some(*id).filter(|id| *id != 0);
        match self.one(name) {
            Some(FieldValue::List(ids)) => ids.iter().map(stated).collect(),
            Some(FieldValue::Partial(members)) => members
                .iter()
                .map(|id| id.as_ref().and_then(stated))
                .collect(),
            Some(FieldValue::Entity(id)) => vec![stated(id)],
            Some(FieldValue::Identity(_) | FieldValue::FieldOf { .. } | FieldValue::Other) => {
                vec![None]
            }
            None => Vec::new(),
        }
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = u32> + '_ {
        self.fields
            .iter()
            .flat_map(|(_, value)| match value {
                FieldValue::List(ids) => ids.as_slice(),
                FieldValue::Entity(id) => std::slice::from_ref(id),
                FieldValue::Partial(_)
                | FieldValue::Identity(_)
                | FieldValue::FieldOf { .. }
                | FieldValue::Other => &[],
            })
            .copied()
            .filter(|id| *id != 0)
    }
}

fn linked_tokens(value: &Value<'_>) -> usize {
    match value {
        Value::List(list) => {
            let linked = |member: &Member<'_>| member.entity.descriptor.is_some();
            list.members().filter(linked).count()
        }
        Value::Entity(entity) | Value::FieldOf { entity, .. } => {
            usize::from(entity.descriptor.is_some())
        }
    }
}

fn field_value<'a>(value: Value<'a>, catalog: &'a CatiaCatalog) -> FieldValue<'a> {
    match value {
        Value::List(list) => {
            let members = || list.members().map(|member| member.entity.entity());
            members().collect::<Option<Vec<_>>>().map_or_else(
                || FieldValue::Partial(members().collect()),
                FieldValue::List,
            )
        }
        Value::Entity(EntityToken {
            descriptor: Some(bytes),
            ..
        }) => FieldValue::Identity(bytes),
        Value::Entity(token) => token.entity().map_or(FieldValue::Other, FieldValue::Entity),
        Value::FieldOf { entity, field } => entity.entity().zip(field_name(catalog, field)).map_or(
            FieldValue::Other,
            |(entity, name)| FieldValue::FieldOf { entity, name },
        ),
    }
}

pub(crate) fn derive(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    graphs: &[CatiaObjectGraph],
    entities: &[CatiaEntityRecord],
    catalogs: &[CatiaCatalog],
) -> Result<Vec<CatiaFeatureContainer>, CodecError> {
    let catalogs = catalogs
        .iter()
        .map(|catalog| (catalog.id.as_str(), catalog))
        .collect::<HashMap<_, _>>();
    let objects = graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .collect::<Vec<_>>();
    let pairs = PairedRecords::new(entities, &objects);
    let mut containers = Vec::new();
    for graph in graphs {
        let Some(catalog) = graph
            .catalog
            .as_deref()
            .and_then(|id| catalogs.get(id).copied())
        else {
            continue;
        };
        for record in &graph.records {
            let Some(entity_id) = record.entity_id() else {
                continue;
            };
            let Some((entity, object)) = pairs.pair(&graph.id, entity_id) else {
                continue;
            };
            let Some(class) = entity.compact_class.as_ref() else {
                continue;
            };
            let named = SEGMENTED_CLASSES.contains(&class.name.as_str())
                || crate::classes::boolean(&class.name).is_some();
            let Some(payload) = object_payload(bytes, object) else {
                continue;
            };
            let unnamed_root = catalog
                .entries
                .first()
                .is_some_and(|entry| entry.value == "catalogManager");
            if !named && !unnamed_root {
                continue;
            }
            if !named && !part_root_shape(payload, catalog) {
                continue;
            }
            ctx.charge_entities(1, "admit CATIA feature-tree container")?;
            let target =
                |token: &EntityToken<'_>| -> Result<Option<CatiaFeatureTarget>, CodecError> {
                    let Some((entity, object)) = token
                        .entity()
                        .and_then(|entity_id| pairs.pair(&graph.id, entity_id))
                    else {
                        return Ok(None);
                    };
                    retain::<CatiaFeatureTarget>(ctx)?;
                    Ok(Some(CatiaFeatureTarget {
                        entity_record: ctx.retain_text(&entity.id, RETAIN_TREE)?,
                        object_record: ctx.retain_text(&object.id, RETAIN_TREE)?,
                        class: match entity.compact_class.as_ref() {
                            Some(class) => Some(design_class(class)),
                            None => inline_class(ctx, entity, catalog)?,
                        },
                    }))
                };
            let reference = |token: &EntityToken<'_>| {
                Ok::<_, CodecError>(CatiaFeatureReference {
                    payload_offset: u64_from_index(token.offset),
                    entity_id: graph_identity(token),
                    target: target(token)?,
                })
            };
            let mut fields = payload_fields(payload, catalog);
            let mut segments = Vec::new();
            for field in fields.by_ref() {
                let Some(entry) = token_entry(catalog, field.token) else {
                    continue;
                };
                let value = match field.value {
                    Value::Entity(token) => CatiaSegmentValue::Token(reference(&token)?),
                    Value::List(list) => {
                        ctx.charge_entities(
                            u64_from_index(list.len),
                            "admit CATIA feature-tree list item",
                        )?;
                        let members = list
                            .members()
                            .map(|member| {
                                Ok::<_, CodecError>(CatiaFeatureMember {
                                    payload_offset: u64_from_index(member.entity.offset),
                                    entity_id: graph_identity(&member.entity),
                                    persistent_id: member.persistent_id,
                                    target: target(&member.entity)?,
                                })
                            })
                            .collect::<Result<_, _>>()?;
                        CatiaSegmentValue::List(members)
                    }
                    Value::FieldOf {
                        entity,
                        field: selected,
                    } => {
                        let Some(selected_entry) = token_entry(catalog, selected) else {
                            continue;
                        };
                        CatiaSegmentValue::FieldOf {
                            record: reference(&entity)?,
                            tag: selected,
                            entry: ctx.retain_text(&selected_entry.id, RETAIN_TREE)?,
                            name: ctx.retain_text(&selected_entry.value, RETAIN_TREE)?,
                        }
                    }
                };
                segments.push(CatiaCompactSegment {
                    payload_offset: u64_from_index(field.offset),
                    tag: field.token,
                    entry: ctx.retain_text(&entry.id, RETAIN_TREE)?,
                    name: ctx.retain_text(&entry.value, RETAIN_TREE)?,
                    value,
                });
            }
            containers.push(CatiaFeatureContainer {
                id: feature_container_id(graph.byte_offset, entity_id),
                object_graph: graph.id.clone(),
                object_record: object.id.clone(),
                entity_record: entity.id.clone(),
                entity_id,
                class: design_class(class),
                segments,
                unsegmented_payload_offset: fields.uncovered().map(u64_from_index),
            });
        }
    }
    Ok(containers)
}

fn part_root_shape(payload: &[u8], catalog: &CatiaCatalog) -> bool {
    let mut fields = payload_fields(payload, catalog);
    let mut lists = 0_usize;
    let mut tools = 0_usize;
    let mut planes = 0_usize;
    for field in fields.by_ref() {
        match (field_name(catalog, field.token), field.value) {
            (Some(FEATURE_LIST_FIELD), Value::List(_)) => {
                let Some(next) = lists.checked_add(1) else {
                    return false;
                };
                lists = next;
            }
            (Some("MainTool"), Value::Entity(_)) => {
                let Some(next) = tools.checked_add(1) else {
                    return false;
                };
                tools = next;
            }
            (Some("_ReferencePlanes"), Value::List(_)) => {
                let Some(next) = planes.checked_add(1) else {
                    return false;
                };
                planes = next;
            }
            _ => {}
        }
    }
    fields.uncovered().is_none() && lists == 1 && tools == 1 && planes == 1
}

pub(super) struct RelationFields {
    pub(super) expression: (usize, u32),
    pub(super) inputs: Vec<(usize, u32)>,
    pub(super) output: (usize, u32),
    pub(super) active: Option<(usize, u32)>,
}

pub(super) fn relation_fields(
    bytes: &[u8],
    object: &super::CatiaObjectRecord,
    catalog: &CatiaCatalog,
) -> Option<RelationFields> {
    let mut fields = payload_fields(object_payload(bytes, object)?, catalog);
    let mut expression = None;
    let mut inputs = None;
    let mut output = None;
    let mut active = None;
    for field in fields.by_ref() {
        let repeated = match (field_name(catalog, field.token)?, field.value) {
            ("expression", Value::Entity(token)) => expression.replace(located(&token)?).is_some(),
            ("paramin", Value::List(list)) => inputs
                .replace(
                    list.members()
                        .map(|member| located(&member.entity))
                        .collect::<Option<Vec<_>>>()?,
                )
                .is_some(),
            ("paramout", Value::List(list)) if list.len == 1 => output
                .replace(located(&list.members().next()?.entity)?)
                .is_some(),
            ("paramout", Value::List(_)) => return None,
            ("active", Value::Entity(token)) => active.replace(located(&token)?).is_some(),
            _ => false,
        };
        if repeated {
            return None;
        }
    }
    if fields.uncovered().is_some() {
        return None;
    }
    Some(RelationFields {
        expression: expression?,
        inputs: inputs.unwrap_or_default(),
        output: output?,
        active,
    })
}

fn graph_identity(token: &EntityToken<'_>) -> u32 {
    token.entity().unwrap_or(token.identity)
}

fn located(token: &EntityToken<'_>) -> Option<(usize, u32)> {
    Some((token.offset, token.entity()?))
}

/// Class of an entity record with an inline body.
///
/// `03 <field> <class> EA <identity:u32le>` opens the body. The identity is the
/// one of the record.
fn inline_class(
    ctx: &DecodeContext<'_>,
    entity: &CatiaEntityRecord,
    catalog: &CatiaCatalog,
) -> Result<Option<CatiaDesignClass>, CodecError> {
    let Some(entry) = entity
        .inline_body()
        .and_then(|body| inline_class_entry(body, entity.entity_id, catalog))
    else {
        return Ok(None);
    };
    Ok(Some(CatiaDesignClass {
        entry: ctx.retain_text(&entry.id, RETAIN_TREE)?,
        name: ctx.retain_text(&entry.value, RETAIN_TREE)?,
    }))
}

fn inline_class_entry<'c>(
    body: &[u8],
    entity_id: u32,
    catalog: &'c CatiaCatalog,
) -> Option<&'c CatiaCatalogEntry> {
    let (_, class) = (body.first() == Some(&0x03)).then(|| field_at(body, 1, catalog))??;
    let (entry, end) = field_at(body, class, catalog)?;
    if body.get(end) != Some(&0xea) {
        return None;
    }
    let identity = View::u32_le_at(body, end.checked_add(1)?)?;
    (identity == entity_id).then_some(entry)
}

fn design_class(class: &CatiaCompactClass) -> CatiaDesignClass {
    CatiaDesignClass {
        entry: class.entry.clone(),
        name: class.name.clone(),
    }
}

pub(crate) fn object_payload<'b>(
    bytes: &'b [u8],
    object: &super::CatiaObjectRecord,
) -> Option<&'b [u8]> {
    if object.inline_body.is_some() || object.payload.size == 0 {
        return None;
    }
    let start = usize::try_from(object.byte_offset).ok()?;
    let end = start.checked_add(usize::try_from(object.byte_len).ok()?)?;
    bytes.get(end.checked_sub(object.payload.size)?..end)
}

fn retain<T>(ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
    ctx.retain_bytes(u64_from_index(std::mem::size_of::<T>()), RETAIN_TREE)
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(deserialize_target_class, CatiaDesignClass, "class");
cadmpeg_core::named_optional_field!(deserialize_reference_target, CatiaFeatureTarget, "target");
cadmpeg_core::named_optional_field!(deserialize_member_target, CatiaFeatureTarget, "target");
cadmpeg_core::named_optional_field!(
    deserialize_unsegmented_payload_offset,
    u64,
    "unsegmented_payload_offset"
);
