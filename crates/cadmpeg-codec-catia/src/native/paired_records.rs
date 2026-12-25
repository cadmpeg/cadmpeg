// SPDX-License-Identifier: Apache-2.0
//! Unique paired entity and object selection.

use std::collections::HashMap;

use cadmpeg_core::decode::{index_from_u64, unique_index};

use super::entity_record::CatiaEntityRecord;
use super::{CatiaObjectGraph, CatiaObjectRecord};

/// The one record of identity `id` in `entities`, the entity records of `graph`
/// in identity order, with the object record that names it.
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
    (object.id == entity.object_record
        && object.parent == graph.id
        && object.ordinal == entity.ordinal
        && object.entity_id() == Some(id)
        && object.entity_record() == Some(entity.id.as_str()))
    .then_some((entity, object))
}

/// Each table maps a key that two or more records carry to `None`.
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
        (object.id == selected.id
            && object.parent == graph
            && object.entity_id() == Some(identity)
            && object.entity_record() == Some(entity.id.as_str()))
        .then_some((entity, object))
    }
}
