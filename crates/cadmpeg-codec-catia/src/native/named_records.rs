// SPDX-License-Identifier: Apache-2.0
//! Records of the object graphs, read by the names of their fields and
//! properties (`catia.md` §7.3.2, §7.3.3).

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use super::display::{alias, display_name, stated_text};
use super::entity_record::CatiaEntityRecord;
use super::feature_tree::{compact_second_name, NamedFields, FEATURE_LIST_FIELD};
use super::named_value::ValueSuffix;
use super::paired_records::PairedRecords;
use super::properties::Properties;
use super::{CatiaCatalog, CatiaNative, CatiaObjectGraph, CatiaObjectRecord};

pub(crate) struct NamedRecords<'a> {
    records: Vec<NamedRecord<'a>>,
    graphs: Vec<NamedGraph<'a>>,
    entities: HashMap<(&'a str, u32), usize>,
    objects: HashMap<&'a str, usize>,
}

pub(crate) struct NamedGraph<'a> {
    pub(crate) id: &'a str,
    pub(crate) byte_offset: u64,
    pub(crate) catalog: &'a CatiaCatalog,
    pub(crate) legacy: bool,
    records: Range<usize>,
}

impl NamedGraph<'_> {
    pub(crate) fn names(&self, name: &str) -> bool {
        self.catalog.entries.iter().any(|entry| entry.value == name)
    }
}

pub(crate) struct NamedRecord<'a> {
    pub(crate) entity: &'a CatiaEntityRecord,
    pub(crate) object: &'a CatiaObjectRecord,
    pub(crate) catalog: &'a CatiaCatalog,
    source: &'a [u8],
    fields: OnceCell<NamedFields<'a>>,
    properties: OnceCell<Properties<'a>>,
}

impl<'a> NamedRecords<'a> {
    pub(crate) fn new(source: &'a [u8], native: &'a CatiaNative) -> Self {
        Self::of(
            source,
            &native.catalogs,
            &native.object_graphs,
            &native.entity_records,
        )
    }

    pub(crate) fn of(
        source: &'a [u8],
        catalogs: &'a [CatiaCatalog],
        object_graphs: &'a [CatiaObjectGraph],
        entity_records: &'a [CatiaEntityRecord],
    ) -> Self {
        let objects = object_graphs
            .iter()
            .flat_map(|graph| &graph.records)
            .collect::<Vec<_>>();
        let pairs = PairedRecords::new(entity_records, &objects);
        let catalogs = graph_catalogs(catalogs, object_graphs);
        let mut records = Vec::new();
        let mut graphs = Vec::new();
        for graph in object_graphs {
            let Some(catalog) = catalogs.get(graph.id.as_str()).copied() else {
                continue;
            };
            let start = records.len();
            for object in &graph.records {
                let pair = object
                    .entity_id()
                    .and_then(|entity_id| pairs.pair(&graph.id, entity_id));
                let Some((entity, object)) = pair else {
                    continue;
                };
                records.push(NamedRecord {
                    entity,
                    object,
                    catalog,
                    source,
                    fields: OnceCell::new(),
                    properties: OnceCell::new(),
                });
            }
            graphs.push(NamedGraph {
                id: &graph.id,
                byte_offset: graph.byte_offset,
                catalog,
                legacy: graph.legacy_run.is_some(),
                records: start..records.len(),
            });
        }
        let positions = || records.iter().enumerate();
        Self {
            entities: positions()
                .map(|(at, record)| {
                    let entity = record.entity;
                    ((entity.object_graph.as_str(), entity.entity_id), at)
                })
                .collect(),
            objects: positions()
                .map(|(at, record)| (record.object.id.as_str(), at))
                .collect(),
            records,
            graphs,
        }
    }

    pub(crate) fn graphs(&self) -> &[NamedGraph<'a>] {
        &self.graphs
    }

    pub(crate) fn records(&self, graph: &NamedGraph<'a>) -> &[NamedRecord<'a>] {
        &self.records[graph.records.clone()]
    }

    pub(crate) fn record(&self, graph: &str, entity_id: u32) -> Option<&NamedRecord<'a>> {
        self.entities
            .get(&(graph, entity_id))
            .map(|at| &self.records[*at])
    }

    pub(crate) fn of_object(&self, id: &str) -> Option<&NamedRecord<'a>> {
        self.objects.get(id).map(|at| &self.records[*at])
    }

    pub(crate) fn target(&self, record: &NamedRecord<'_>, name: &str) -> Option<&NamedRecord<'a>> {
        self.record(&record.entity.object_graph, record.fields().entity(name)?)
    }

    pub(crate) fn resolve_member_ids(
        &self,
        ctx: &DecodeContext<'_>,
        graph: &str,
        ids: impl ExactSizeIterator<Item = Option<u32>>,
        operation: &'static str,
    ) -> Result<Vec<Option<&NamedRecord<'a>>>, CodecError> {
        ctx.charge_entities(u64_from_index(ids.len()), operation)?;
        Ok(ids.map(|id| self.record(graph, id?)).collect())
    }

    pub(crate) fn members(
        &self,
        ctx: &DecodeContext<'_>,
        record: &NamedRecord<'_>,
    ) -> Result<Vec<Option<&NamedRecord<'a>>>, CodecError> {
        let members = record.fields().list(FEATURE_LIST_FIELD).unwrap_or_default();
        self.resolve_member_ids(
            ctx,
            &record.entity.object_graph,
            members.iter().copied().map(Some),
            "resolve CATIA feature member list",
        )
    }
}

impl<'a> NamedRecord<'a> {
    pub(crate) fn class(&self) -> &'a str {
        self.entity
            .compact_class
            .as_ref()
            .map_or("", |class| class.name.as_str())
    }

    pub(crate) fn fields(&self) -> &NamedFields<'a> {
        self.fields
            .get_or_init(|| NamedFields::read(self.source, self.object, self.catalog))
    }

    pub(crate) fn value(&self) -> Option<ValueSuffix<'a>> {
        ValueSuffix::read(self.entity, self.catalog)
    }

    pub(crate) fn second_name(&self) -> Option<String> {
        compact_second_name(self.entity.definition_prefix(), self.catalog)
    }

    pub(crate) fn alias(&self) -> Option<&'a str> {
        alias(self.entity, self.catalog)
    }

    pub(crate) fn relation_alias(&self) -> Option<&'a str> {
        stated_text(self.properties(), "CkeAliasName")
    }

    pub(crate) fn repeats_parameter(&self) -> bool {
        self.fields().contains("RefRefLink")
    }

    pub(crate) fn display_name(&self) -> Option<&'a str> {
        display_name(self.entity, self.catalog)
    }

    pub(crate) fn properties(&self) -> &Properties<'a> {
        self.properties
            .get_or_init(|| Properties::read(self.entity, self.catalog))
    }
}

pub(crate) fn graph_catalogs<'a>(
    catalogs: &'a [CatiaCatalog],
    object_graphs: &'a [CatiaObjectGraph],
) -> HashMap<&'a str, &'a CatiaCatalog> {
    let catalogs = catalogs
        .iter()
        .map(|catalog| (catalog.id.as_str(), catalog))
        .collect::<HashMap<_, _>>();
    object_graphs
        .iter()
        .filter_map(|graph| {
            let catalog = catalogs.get(graph.catalog.as_deref()?).copied()?;
            Some((graph.id.as_str(), catalog))
        })
        .collect()
}
