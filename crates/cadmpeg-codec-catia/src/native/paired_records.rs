// SPDX-License-Identifier: Apache-2.0
//! Unique paired entity and object selection.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{index_from_u64, unique_btree_index, unique_index};

use super::entity_record::CatiaEntityRecord;
use super::{CatiaCatalog, CatiaNative, CatiaObjectGraph, CatiaObjectRecord};

/// The entity records of each object graph, in the order of their numbers as
/// [`pair_in_graph`] reads them.
pub(crate) fn entities_by_graph(
    entities: &[CatiaEntityRecord],
) -> BTreeMap<&str, Vec<&CatiaEntityRecord>> {
    let mut graphs = BTreeMap::<_, Vec<_>>::new();
    for entity in entities {
        graphs
            .entry(entity.object_graph.as_str())
            .or_default()
            .push(entity);
    }
    for graph in graphs.values_mut() {
        graph.sort_by_key(|entity| entity.entity_id);
    }
    graphs
}

/// The entity records of each object graph and the catalog that a graph names.
pub(crate) struct GraphIndex<'a> {
    entities: BTreeMap<&'a str, Vec<&'a CatiaEntityRecord>>,
    catalogs: BTreeMap<&'a str, Option<&'a CatiaCatalog>>,
}

impl<'a> GraphIndex<'a> {
    pub(crate) fn new(native: &'a CatiaNative) -> Self {
        Self {
            entities: entities_by_graph(&native.entity_records),
            catalogs: unique_btree_index(
                native
                    .catalogs
                    .iter()
                    .map(|catalog| (catalog.id.as_str(), catalog)),
            ),
        }
    }

    pub(crate) fn entities(&self, graph: &str) -> &[&'a CatiaEntityRecord] {
        self.entities.get(graph).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn catalog(&self, graph: &CatiaObjectGraph) -> Option<&'a CatiaCatalog> {
        self.catalogs
            .get(graph.catalog.as_deref()?)
            .copied()
            .flatten()
    }
}

/// Whether the entity record and the object record of the graph name each other
/// under the number `id`.
fn name_each_other(
    graph: &str,
    id: u32,
    entity: &CatiaEntityRecord,
    object: &CatiaObjectRecord,
) -> bool {
    object.id == entity.object_record
        && object.parent == graph
        && object.entity_id() == Some(id)
        && object.entity_record() == Some(entity.id.as_str())
}

pub(crate) fn pair_in_graph<'a>(
    graph: &'a CatiaObjectGraph,
    entities: &[&'a CatiaEntityRecord],
    id: u32,
) -> Option<(&'a CatiaEntityRecord, &'a CatiaObjectRecord)> {
    let first = entities.partition_point(|entity| entity.entity_id < id);
    let mut same = entities[first..]
        .iter()
        .take_while(|entity| entity.entity_id == id);
    let (Some(entity), None) = (same.next(), same.next()) else {
        return None;
    };
    let object = graph.records.get(index_from_u64(entity.ordinal)?)?;
    (object.ordinal == entity.ordinal && name_each_other(&graph.id, id, entity, object))
        .then_some((entity, object))
}

pub(crate) struct PairedRecords<'e, 'o> {
    entities: HashMap<(&'e str, u32), Option<&'e CatiaEntityRecord>>,
    entity_ids: HashMap<&'e str, Option<&'e CatiaEntityRecord>>,
    objects: HashMap<&'o str, Option<&'o CatiaObjectRecord>>,
    object_entities: HashMap<(&'o str, u32), Option<&'o CatiaObjectRecord>>,
}

impl<'e, 'o> PairedRecords<'e, 'o> {
    pub(crate) fn new(
        entities: &'e [CatiaEntityRecord],
        objects: &[&'o CatiaObjectRecord],
    ) -> Self {
        Self {
            entities: unique_index(
                entities
                    .iter()
                    .map(|e| ((e.object_graph.as_str(), e.entity_id), e)),
            ),
            entity_ids: unique_index(entities.iter().map(|e| (e.id.as_str(), e))),
            objects: unique_index(objects.iter().map(|o| (o.id.as_str(), *o))),
            object_entities: unique_index(objects.iter().filter_map(|o| {
                o.entity_id()
                    .map(|identity| ((o.parent.as_str(), identity), *o))
            })),
        }
    }

    pub(crate) fn pair(
        &self,
        graph: &str,
        identity: u32,
    ) -> Option<(&'e CatiaEntityRecord, &'o CatiaObjectRecord)> {
        let entity = self.entities.get(&(graph, identity)).copied().flatten()?;
        self.entity_ids.get(entity.id.as_str()).copied().flatten()?;
        let object = self
            .objects
            .get(entity.object_record.as_str())
            .copied()
            .flatten()?;
        let selected = self
            .object_entities
            .get(&(graph, identity))
            .copied()
            .flatten()?;
        (object.id == selected.id && name_each_other(graph, identity, entity, object))
            .then_some((entity, object))
    }
}
