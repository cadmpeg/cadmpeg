// SPDX-License-Identifier: Apache-2.0
//! Compact record classes and the feature-tree membership of the part root,
//! bodies, and geometrical sets.

use super::entity_record::CatiaEntityRecord;
use super::paired_records::PairedRecords;
use super::{CatiaCatalog, CatiaCatalogEntry, CatiaDesignClass, CatiaObjectGraph};
use crate::object_graph::fields::{EntityToken, Fields, Member, Value};
use crate::wire::tokens::{catalog_entry, compact_prefix, ordinal_entry, tag_entry};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

const RETAIN_TREE: &str = "retain CATIA feature-tree membership";

/// The field that lists the members of a container, a sketch, or a spline.
pub(super) const FEATURE_LIST_FIELD: &str = "_FtrList";
pub(crate) const UDF_SET_CLASS: &str = "UdfFeatureSet";
const UDF_LIST_FIELD: &str = "UdfElts";

/// The member-list field name for a container of `class`.
pub(crate) fn member_list_field(class: &str) -> &'static str {
    if class == UDF_SET_CLASS {
        UDF_LIST_FIELD
    } else {
        FEATURE_LIST_FIELD
    }
}

/// Classes whose payload is read as a run of tagged segments: the part root,
/// bodies, geometrical sets, user-feature sets, lists of results, and Boolean
/// features.
const SEGMENTED_CLASSES: [&str; 6] = [
    "MechanicalPart",
    "MechanicalTool",
    "HybridBody",
    "GSMTool",
    UDF_SET_CLASS,
    crate::design_v11::classes::RESULT_LIST,
];

/// Stored token of one compact field: a class, a second prefix field, or a
/// payload field tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CatiaFieldToken {
    /// One-byte tag: the entry's one-based ordinal plus `33`.
    Tag(u8),
    /// Wide `32 <ordinal:u32le>` field: the entry's one-based ordinal.
    Wide(u32),
}

impl CatiaFieldToken {
    /// Zero-based ordinal of the catalog entry the token selects: `tag − 34`
    /// for a tag, `ordinal − 1` for a wide field.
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

/// Classes of the containers that a body or a geometrical set stores.
pub(crate) const BODY_CLASSES: [&str; 4] = ["MechanicalTool", "HybridBody", "GSMTool", "Open_body"];

/// Globally unique id of the feature-container record for `entity_id` in the
/// graph at `graph_offset`.
pub(crate) fn feature_container_id(graph_offset: u64, entity_id: u32) -> String {
    format!("catia:outer:feature-container#{graph_offset:010}-{entity_id:010}")
}

impl CatiaFeatureContainer {
    /// Whether the record is a body or a geometrical set.
    pub(crate) fn is_body_or_set(&self) -> bool {
        BODY_CLASSES.contains(&self.class.name.as_str())
    }

    /// The one member list. Empty where a complete walk holds no list, and
    /// `None` where the list is unread.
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

    /// The entity that the one field `name` selects.
    pub(crate) fn entity_field(&self, name: &str) -> Option<u32> {
        let mut fields = self.segments.iter().filter(|segment| segment.name == name);
        match (&fields.next()?.value, fields.next()) {
            (CatiaSegmentValue::Token(reference), None) => Some(reference.entity_id),
            _ => None,
        }
    }

    /// Whether a complete walk holds one member list, one main body, and one
    /// plane list. The root of a catalog that stores the part name in place of
    /// `MechanicalPart` has these fields.
    fn has_root_fields(&self) -> bool {
        if self.unsegmented_payload_offset.is_some() {
            return false;
        }
        let mut lists = 0usize;
        let mut tools = 0usize;
        let mut planes = 0usize;
        for segment in &self.segments {
            match (segment.name.as_str(), &segment.value) {
                (FEATURE_LIST_FIELD, CatiaSegmentValue::List(_)) => lists += 1,
                ("MainTool", CatiaSegmentValue::Token(_)) => tools += 1,
                ("_ReferencePlanes", CatiaSegmentValue::List(_)) => planes += 1,
                _ => {}
            }
        }
        lists == 1 && tools == 1 && planes == 1
    }
}

/// The one part root among `containers`.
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

/// Class of a definition prefix.
///
/// The second field ends the compact form
/// ([`compact_prefix`]). [`compact_second_name`] reads the second field.
///
/// A prefix that is not that form names its class by its first token alone.
/// The bytes after the token are not a second field.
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

/// The two fields of a compact definition prefix.
struct CompactFields<'c> {
    token: CatiaFieldToken,
    class: &'c CatiaCatalogEntry,
    second: Option<&'c CatiaCatalogEntry>,
}

/// The fields of a prefix that is exactly the compact form.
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

/// The class entry and the second entry of a compact definition prefix.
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
    retain_text(ctx, &entry.id)?;
    retain_text(ctx, &entry.value)?;
    Ok(CatiaCompactClass {
        token,
        ordinal: entry.ordinal,
        entry: entry.id.clone(),
        name: entry.value.clone(),
    })
}

/// Catalog entry selected by the second field of a compact definition prefix.
///
/// The second field uses the same tag and wide-ordinal rules as the class
/// field. `None` where the prefix is not the compact form or the second
/// field selects no entry.
pub(crate) fn compact_second_name(
    definition_prefix: &[u8],
    catalog: &CatiaCatalog,
) -> Option<String> {
    let (_, second) = compact_entries(definition_prefix, catalog)?;
    Some(second.value.clone())
}

/// One field token at the start of `bytes` and the bytes after it: the wide
/// field `32 <ordinal:u32le>` or one tag byte.
pub(crate) fn field_token(bytes: &[u8]) -> Option<(CatiaFieldToken, &[u8])> {
    let (_, end) = catalog_entry(bytes, 0)?;
    let token = match *bytes.first()? {
        0x32 => CatiaFieldToken::Wide(View::u32_le_at(bytes, 1)?),
        tag => CatiaFieldToken::Tag(tag),
    };
    Some((token, bytes.get(end..)?))
}

/// The catalog entry a field token selects.
pub(super) fn token_entry(
    catalog: &CatiaCatalog,
    token: CatiaFieldToken,
) -> Option<&CatiaCatalogEntry> {
    catalog.entries.get(token.ordinal()?)
}

/// The catalog entry that the field token at `at` of `bytes` selects, and the
/// offset after the token.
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

/// Value of one named field of a compact payload.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FieldValue<'b> {
    /// The entity identities of a counted list, in stored order. Zero holds
    /// the place of a null member and of an entity of another document.
    List(Vec<u32>),
    /// The members of a counted list that holds a field of an entity, in
    /// stored order. That member is `None`.
    Partial(Vec<Option<u32>>),
    /// The descriptor bytes of an entity token `E5 <length:u32le> <bytes> <identity>`.
    Identity(&'b [u8]),
    /// The entity identity of one entity token.
    Entity(u32),
    /// A field of an entity.
    FieldOf { entity: u32, name: &'b str },
    /// Any other value.
    Other,
}

/// The fields of one compact payload in stored order, by catalog name.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NamedFields<'a> {
    fields: Vec<(&'a str, FieldValue<'a>)>,
    /// The number of entities of another document that each field names, for
    /// the fields that name one.
    links: BTreeMap<&'a str, usize>,
    /// The nonzero persistent identity of the member of each one-member list.
    identities: BTreeMap<&'a str, u32>,
    /// No byte before the final `FE` run is outside the fields.
    complete: bool,
}

impl<'a> NamedFields<'a> {
    /// The fields of `object`. An inline record has none.
    pub(crate) fn read(
        source: &'a [u8],
        object: &super::CatiaObjectRecord,
        catalog: &'a CatiaCatalog,
    ) -> Self {
        object_payload(source, object)
            .map(|payload| Self::of(payload, catalog))
            .unwrap_or_default()
    }

    /// The fields of `payload` before the first byte that belongs to none.
    pub(crate) fn of(payload: &'a [u8], catalog: &'a CatiaCatalog) -> Self {
        let mut stored = payload_fields(payload, catalog);
        let mut links = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let fields = stored
            .by_ref()
            .filter_map(|field| {
                let name = field_name(catalog, field.token)?;
                let linked = linked_tokens(&field.value);
                if linked != 0 {
                    *links.entry(name).or_default() += linked;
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

    /// The value of the one field `name`.
    fn one(&self, name: &str) -> Option<&FieldValue<'a>> {
        let mut values = self.fields.iter().filter(|(field, _)| *field == name);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value)
    }

    /// The entity that field `name` selects. Identity zero selects none.
    pub(crate) fn entity(&self, name: &str) -> Option<u32> {
        match self.one(name)? {
            FieldValue::Entity(id) if *id != 0 => Some(*id),
            _ => None,
        }
    }

    /// Whether the one field `name` is read and selects no entity.
    pub(crate) fn selects_none(&self, name: &str) -> bool {
        match self.one(name) {
            Some(FieldValue::List(ids)) => ids.is_empty(),
            Some(FieldValue::Entity(id)) => *id == 0,
            _ => false,
        }
    }

    /// The members of the list that field `name` holds.
    pub(crate) fn list(&self, name: &str) -> Option<&[u32]> {
        match self.one(name)? {
            FieldValue::List(ids) => Some(ids),
            _ => None,
        }
    }

    /// The persistent identity of the member of the one-member list that field
    /// `name` holds, where it states one.
    pub(crate) fn persistent_identity(&self, name: &str) -> Option<u32> {
        self.one(name)?;
        self.identities.get(name).copied()
    }

    /// The entity whose field `of` the field `name` selects.
    pub(crate) fn field_of(&self, name: &str, of: &str) -> Option<u32> {
        match self.one(name)? {
            FieldValue::FieldOf { entity, name } if *name == of && *entity != 0 => Some(*entity),
            _ => None,
        }
    }

    /// The entity and the name of its field that the field `name` selects.
    pub(crate) fn selected_field(&self, name: &str) -> Option<(u32, &'a str)> {
        match self.one(name)? {
            FieldValue::FieldOf { entity, name } if *entity != 0 => Some((*entity, name)),
            _ => None,
        }
    }

    /// The stored identity that field `name` holds.
    pub(crate) fn identity(&self, name: &str) -> Option<&'a [u8]> {
        match self.one(name)? {
            FieldValue::Identity(identity) => Some(identity),
            _ => None,
        }
    }

    /// The names of the fields, in payload order.
    pub(crate) fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.fields.iter().map(|(name, _)| *name)
    }

    /// The entities that field `name` selects: the members of its list, or
    /// its one entity.
    pub(crate) fn entities(&self, name: &str) -> &[u32] {
        match self.one(name) {
            Some(FieldValue::List(ids)) => ids,
            Some(FieldValue::Entity(id)) if *id != 0 => std::slice::from_ref(id),
            _ => &[],
        }
    }

    /// The number of entities of another document that the one field `name`
    /// names.
    pub(crate) fn links(&self, name: &str) -> usize {
        let links = self.one(name).and_then(|_| self.links.get(name));
        links.copied().unwrap_or_default()
    }

    /// The members of the list that field `name` holds, or its one value, in
    /// stored order. A member that selects no entity of the graph is `None`.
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

    /// Every entity the fields select, in payload order.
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

/// The number of entity tokens of `value` that have a descriptor.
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

/// Derive every part root, body, geometrical set, and Boolean feature of the
/// graphs.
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
                || crate::design_v11::classes::boolean(&class.name).is_some();
            let Some(payload) = object_payload(bytes, object) else {
                continue;
            };
            // A catalog that opens with `catalogManager` stores the part name
            // where a longer catalog stores `MechanicalPart`. The payload
            // shape is the part root.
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
                        entity_record: retain_text(ctx, &entity.id)?,
                        object_record: retain_text(ctx, &object.id)?,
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
                            entry: retain_text(ctx, &selected_entry.id)?,
                            name: retain_text(ctx, &selected_entry.value)?,
                        }
                    }
                };
                segments.push(CatiaCompactSegment {
                    payload_offset: u64_from_index(field.offset),
                    tag: field.token,
                    entry: retain_text(ctx, &entry.id)?,
                    name: retain_text(ctx, &entry.value)?,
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

/// One `_FtrList` list, one `MainTool` entity, and one `_ReferencePlanes`
/// list, and no byte left outside the walk.
fn part_root_shape(payload: &[u8], catalog: &CatiaCatalog) -> bool {
    let mut fields = payload_fields(payload, catalog);
    let mut lists = 0usize;
    let mut tools = 0usize;
    let mut planes = 0usize;
    for field in fields.by_ref() {
        match (field_name(catalog, field.token), field.value) {
            (Some(FEATURE_LIST_FIELD), Value::List(_)) => lists += 1,
            (Some("MainTool"), Value::Entity(_)) => tools += 1,
            (Some("_ReferencePlanes"), Value::List(_)) => planes += 1,
            _ => {}
        }
    }
    fields.uncovered().is_none() && lists == 1 && tools == 1 && planes == 1
}

/// Entity tokens of a formula relation payload, each with its payload offset.
pub(super) struct RelationFields {
    /// Entity of the `expression` field.
    pub(super) expression: (usize, u32),
    /// Entities of the `paramin` list, in stored order.
    pub(super) inputs: Vec<(usize, u32)>,
    /// Sole entity of the `paramout` list.
    pub(super) output: (usize, u32),
    /// Entity of the `active` field.
    pub(super) active: Option<(usize, u32)>,
}

/// The relation fields of a payload that the field grammar covers and that
/// holds one `expression` entity, one `paramout` entity, and at most one
/// `paramin` list and `active` entity. `None` where a parameter is a field of a same-graph record.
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

/// The identity of the entity of the graph that `token` selects, or whose
/// field it selects. Zero is no entity.
fn graph_identity(token: &EntityToken<'_>) -> u32 {
    token.entity().unwrap_or(token.identity)
}

/// The payload offset of `token` and the entity that it selects.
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
        entry: retain_text(ctx, &entry.id)?,
        name: retain_text(ctx, &entry.value)?,
    }))
}

fn inline_class_entry<'c>(
    body: &[u8],
    entity_id: u32,
    catalog: &'c CatiaCatalog,
) -> Option<&'c CatiaCatalogEntry> {
    let (_, class) = (body.first() == Some(&0x03)).then(|| field_at(body, 1, catalog))??;
    let (entry, end) = field_at(body, class, catalog)?;
    let identity = (body.get(end) == Some(&0xea)).then(|| View::u32_le_at(body, end + 1))??;
    (identity == entity_id).then_some(entry)
}

fn design_class(class: &CatiaCompactClass) -> CatiaDesignClass {
    CatiaDesignClass {
        entry: class.entry.clone(),
        name: class.name.clone(),
    }
}

/// The `7C0A` payload bytes of a nested object record: the record's last
/// `payload.size` bytes.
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

fn retain_text(ctx: &DecodeContext<'_>, value: &str) -> Result<String, CodecError> {
    ctx.retain_bytes(u64_from_index(value.len()), RETAIN_TREE)?;
    Ok(value.to_owned())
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
