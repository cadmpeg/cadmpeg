// SPDX-License-Identifier: Apache-2.0
//! The sketch each sketch-based feature takes its profile from
//! (`catia.md` §7.3.2).

use std::collections::{BTreeSet, HashMap};

use crate::native::{design_object_id, CatiaObjectGraph, CatiaObjectRecord};
use crate::object_graph::{complete_list_members, PayloadField};
use crate::operation::{Operation, Record as OperationRecord};
use crate::sketch::record::SketchRecord;

/// The class of the record an operation owns for its profile.
const PROFILE: &str = "Profile";

/// The class of the field a `Profile` owns for its profile sources.
const PROFILE_LIST: &str = "ProfileList";

/// The decoded sketch of each operation entity that stores exactly one.
pub(super) type Profiles<'a> = HashMap<u32, &'a SketchRecord>;

/// Read the profile sketches of the operations of `graph`.
pub(super) fn read<'a>(
    graph: &CatiaObjectGraph,
    operations: &'a [OperationRecord],
) -> Profiles<'a> {
    let sketches = operations
        .iter()
        .filter_map(|record| match &record.operation {
            Operation::Sketch(sketch) => Some((sketch.native_ref.as_str(), &**sketch)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let mut entities = HashMap::new();
    let mut owned = HashMap::<u32, Vec<&CatiaObjectRecord>>::new();
    for record in &graph.records {
        if let Some(entity) = record.entity_id() {
            entities.insert(entity, record);
        }
        if let Some(owner) = record.owner_entity_id() {
            owned.entry(owner).or_default().push(record);
        }
    }
    owned
        .keys()
        .filter_map(|&operation| {
            let profile = only(&owned, operation, PROFILE)?.entity_id()?;
            if owns(&entities, profile, operation) {
                return None;
            }
            let member = only_member(only(&owned, profile, PROFILE_LIST)?)?;
            let sketch = sketches.get(design_object_id(graph.byte_offset, member).as_str())?;
            Some((operation, *sketch))
        })
        .collect()
}

/// The one record of `class` that `owner` owns.
fn only<'a>(
    owned: &HashMap<u32, Vec<&'a CatiaObjectRecord>>,
    owner: u32,
    class: &str,
) -> Option<&'a CatiaObjectRecord> {
    let mut records = owned
        .get(&owner)?
        .iter()
        .filter(|record| record.class_name() == Some(class));
    match (records.next(), records.next()) {
        (Some(record), None) => Some(record),
        _ => None,
    }
}

/// Whether the owner chain of `entity` reaches `owner`, `entity` itself
/// included. `owner` owns `entity` in turn, so this is an ownership cycle.
fn owns(entities: &HashMap<u32, &CatiaObjectRecord>, owner: u32, entity: u32) -> bool {
    let mut seen = BTreeSet::new();
    let mut at = entity;
    while seen.insert(at) {
        if at == owner {
            return true;
        }
        let Some(next) = entities
            .get(&at)
            .and_then(|record| record.owner_entity_id())
        else {
            return false;
        };
        at = next;
    }
    false
}

/// The member of the object list at the start of `record`'s payload, where
/// the list has one member.
fn only_member(record: &CatiaObjectRecord) -> Option<u32> {
    let Some(PayloadField::List {
        declared_count,
        items,
        offset: 0,
        ..
    }) = record.payload.fields.first()
    else {
        return None;
    };
    let mut members = complete_list_members(*declared_count, items)?;
    match (members.next(), members.next()) {
        (Some((member, _)), None) => Some(member),
        _ => None,
    }
}
