// SPDX-License-Identifier: Apache-2.0
//! The sketch each sketch-based feature takes its profile from
//! (`catia.md` §7.3.2).

use std::collections::{BTreeSet, HashMap};

use super::classes;
use super::tree::{Item, Set, SetKind, Tree};
use crate::native::{design_object_id, CatiaObjectGraph, CatiaObjectRecord};
use crate::object_graph::PayloadField;
use crate::operation::{Operation, Record as OperationRecord};
use crate::sketch::record::SketchRecord;

/// The field key of an operation and the class of the record it selects.
const PROFILE: &str = "Profile";

/// The field key of a `Profile` record for its profile sources.
const PROFILE_LIST: &str = "ProfileList";

/// The profile sketch of each operation entity that has a proven one.
pub(super) type Profiles<'a> = HashMap<u32, &'a SketchRecord>;

/// What the profiles of a graph select.
struct Selected {
    /// The sketch entity each operation entity selects.
    sketches: HashMap<u32, u32>,
    /// The number of operations that select each sketch entity.
    uses: HashMap<u32, usize>,
}

/// Read the profile sketches of the features that the bodies of `tree` list.
pub(super) fn read<'a>(
    graph: &CatiaObjectGraph,
    tree: &Tree<'_>,
    operations: &'a [OperationRecord],
) -> Profiles<'a> {
    let sketches = operations
        .iter()
        .filter_map(|record| match &record.operation {
            Operation::Sketch(sketch) => Some((sketch.native_ref.as_str(), &**sketch)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let selected = selected(graph);
    let mut profiles = Profiles::new();
    let mut pending = tree.sets.iter().collect::<Vec<&Set<'_>>>();
    while let Some(set) = pending.pop() {
        pending.extend(set.members.iter().filter_map(|item| match item {
            Item::Set(set) => Some(set),
            _ => None,
        }));
        if set.kind != SetKind::Body {
            continue;
        }
        let listed = set
            .members
            .iter()
            .map(Item::entity_id)
            .collect::<BTreeSet<_>>();
        // An earlier sketch that no profile selects can be the one a later
        // feature used before its definition changed. An unread member can be
        // such a sketch.
        let mut earlier_source = false;
        for item in &set.members {
            let operation = item.entity_id();
            if let Some(&entity) = selected.sketches.get(&operation) {
                let proven = !earlier_source
                    && listed.contains(&entity)
                    && selected.uses.get(&entity) == Some(&1);
                let id = design_object_id(graph.byte_offset, entity);
                if let (true, Some(&sketch)) = (proven, sketches.get(id.as_str())) {
                    profiles.insert(operation, sketch);
                }
            }
            earlier_source |= match item {
                Item::Feature { class, .. } => {
                    matches!(classes::operation(class), Operation::UnreadSketch)
                        && !selected.uses.contains_key(&operation)
                }
                Item::Unread { .. } => true,
                Item::Set(_) => false,
            };
        }
    }
    profiles
}

/// Read the profile selection of every operation record of `graph`.
fn selected(graph: &CatiaObjectGraph) -> Selected {
    let entities = graph
        .records
        .iter()
        .filter_map(|record| Some((record.entity_id()?, record)))
        .collect::<HashMap<_, _>>();
    let mut selected = Selected {
        sketches: HashMap::new(),
        uses: HashMap::new(),
    };
    for (&operation, record) in &entities {
        let mut keys = record
            .field_keys
            .iter()
            .filter(|key| key.selection.name.as_deref() == Some(PROFILE));
        let (Some(key), None) = (keys.next(), keys.next()) else {
            continue;
        };
        let Some(profile) = entities.get(&key.target_entity_id) else {
            continue;
        };
        if profile.class_name() != Some(PROFILE)
            || profile.owner_entity_id() != Some(operation)
            || owns(&entities, key.target_entity_id, operation)
        {
            continue;
        }
        if let Some(sketch) = only_source(profile) {
            selected.sketches.insert(operation, sketch);
            *selected.uses.entry(sketch).or_default() += 1;
        }
    }
    selected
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

/// The source a `Profile` record states, where its whole payload is the
/// `ProfileList` key and a reference list of one member with its identity.
fn only_source(profile: &CatiaObjectRecord) -> Option<u32> {
    let [key] = profile.field_keys.as_slice() else {
        return None;
    };
    if key.selection.name.as_deref() != Some(PROFILE_LIST) {
        return None;
    }
    let [PayloadField::Scalar {
        tag: 0x32,
        offset: 0,
        ..
    }, PayloadField::Atom { value: 2, .. }, PayloadField::Reference { value, .. }, rest @ ..] =
        profile.payload.fields.as_slice()
    else {
        return None;
    };
    // The member can store its persistent identity.
    let end = match rest {
        [PayloadField::Atom { .. }, end @ ..] if !end.is_empty() => end,
        end => end,
    };
    end.iter()
        .all(|field| matches!(field, PayloadField::Terminator))
        .then_some(*value)
}
