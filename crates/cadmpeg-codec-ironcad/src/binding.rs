// SPDX-License-Identifier: Apache-2.0
//! Binding of `Public Access` records to `Shape Contents` objects and to the
//! `Brep Data` tree (`ironcad.md` §§5, 6).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;

use crate::placement::{Role, SceneRecord};
use crate::shape_contents::{ObjectKind, SceneObject};
use crate::tree::Assembly;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ResultSpan {
    pub(crate) child_start: usize,
    pub(crate) end: usize,
    pub(crate) assembly: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Part(usize),
    Assembly(usize),
}

#[derive(Debug, Default)]
pub(crate) struct Binding {
    pub(crate) places: Vec<Option<Place>>,
    pub(crate) repeats: Vec<bool>,
    pub(crate) unmatched_paths: Vec<bool>,
    /// Every record bound unambiguously by its `0xffe1` tree identifier path
    /// to its `Shape Contents` object and `Brep Data` node without fallback.
    pub(crate) structural: bool,
}

pub(crate) fn bind(
    records: &[SceneRecord],
    objects: &[SceneObject],
    results: &[ResultSpan],
    assemblies: &[Assembly],
) -> Binding {
    let feature = |object: &SceneObject| {
        let next = results.partition_point(|span| u64_from_index(span.end) <= object.end);
        object.kind == ObjectKind::Body
            && results
                .get(next)
                .is_some_and(|span| object.end > u64_from_index(span.child_start))
    };
    let scene: Vec<&SceneObject> = objects
        .iter()
        .filter(|object| object.kind != ObjectKind::Other && !feature(object))
        .collect();
    let mut index = Index::default();
    for (at, object) in scene.iter().enumerate() {
        index
            .by_name
            .entry(object.name.as_str())
            .or_default()
            .push(at);
        index.by_id.entry(object.id).or_default().push(at);
    }
    let mut used: Vec<bool> = scene.iter().map(|_| false).collect();
    let mut cursor = None;
    let mut binding = Binding {
        places: records.iter().map(|_| None).collect(),
        repeats: records.iter().map(|_| false).collect(),
        unmatched_paths: records.iter().map(|_| false).collect(),
        structural: false,
    };
    let mut ending = HashMap::<_, Vec<usize>>::new();
    let mut objects_by_end = HashMap::<_, Vec<u32>>::new();
    for object in &scene {
        if object.kind == ObjectKind::Assembly {
            objects_by_end
                .entry(object.end)
                .or_default()
                .push(object.id);
        }
    }
    let mut ids = Vec::new();
    for (at, tree) in assemblies.iter().enumerate() {
        let end = u64_from_index(tree.end);
        let bucket = ending.entry(end).or_default();
        ids.push(
            objects_by_end
                .get(&end)
                .and_then(|objects| objects.get(bucket.len()))
                .copied(),
        );
        bucket.push(at);
    }
    if let Some(structural) =
        bind_structural(records, &scene, &index, results, assemblies, &ending, &ids)
    {
        return structural;
    }
    let mut taken = HashMap::new();
    let mut bound = HashMap::new();
    for (position, record) in records.iter().enumerate() {
        let order = if record.role == Role::Assembly && !record.copy {
            [ObjectKind::Assembly, ObjectKind::Body]
        } else {
            [ObjectKind::Body, ObjectKind::Assembly]
        };
        let mut chosen = None;
        for kind in order {
            match candidate(record, &scene, &index, &used, cursor, kind) {
                Match::Found(at) => {
                    chosen = Some(at);
                    break;
                }
                Match::Repeat => {
                    binding.repeats[position] = true;
                    break;
                }
                Match::None => {}
            }
        }
        let Some(at) = chosen else {
            continue;
        };
        used[at] = true;
        cursor = Some(at);
        let object = scene[at];
        binding.places[position] = match object.kind {
            ObjectKind::Body => {
                let (place, unmatched) =
                    part(record, object, &scene, results, assemblies, &index, &ids);
                binding.unmatched_paths[position] = unmatched;
                place
            }
            ObjectKind::Assembly => {
                let trees = ending.get(&object.end).map_or(&[][..], Vec::as_slice);
                let key = (object.name.as_str(), object.end);
                if record.copy {
                    bound
                        .get(&key)
                        .or_else(|| trees.first())
                        .copied()
                        .map(Place::Assembly)
                } else {
                    let rank = taken.entry(object.end).or_insert(0usize);
                    trees.get(*rank).and_then(|&tree| {
                        *rank = rank.checked_add(1)?;
                        bound.entry(key).or_insert(tree);
                        Some(Place::Assembly(tree))
                    })
                }
            }
            ObjectKind::Other => None,
        };
    }
    binding
}

fn bind_structural(
    records: &[SceneRecord],
    scene: &[&SceneObject],
    index: &Index<'_>,
    results: &[ResultSpan],
    assemblies: &[Assembly],
    ending: &HashMap<u64, Vec<usize>>,
    tree_ids: &[Option<u32>],
) -> Option<Binding> {
    if records.is_empty()
        || records
            .iter()
            .any(|record| record.copy || record.tree_path.is_none())
    {
        return None;
    }
    let mut used_scene: Vec<bool> = scene.iter().map(|_| false).collect();
    let mut used_assembly: Vec<bool> = assemblies.iter().map(|_| false).collect();
    let mut places = Vec::new();
    for record in records {
        let path = record.tree_path.as_deref()?;
        let (&id, ancestors) = path.split_last()?;
        let expected_kind = match record.role {
            Role::Part => ObjectKind::Body,
            Role::Assembly => ObjectKind::Assembly,
        };
        let mut matched: Option<(usize, Place)> = None;
        for &at in index.by_id.get(&id).map_or(&[][..], Vec::as_slice) {
            let object = scene[at];
            if used_scene[at] || object.kind != expected_kind || object.name != record.name {
                continue;
            }
            let place = match expected_kind {
                ObjectKind::Body => {
                    let result = result_at(results, object.end)?;
                    if ancestry(results[result].assembly, tree_ids, assemblies) != ancestors {
                        continue;
                    }
                    Place::Part(result)
                }
                ObjectKind::Assembly => {
                    let trees = ending.get(&object.end).map_or(&[][..], Vec::as_slice);
                    let mut found_tree = None;
                    for &tree in trees {
                        if used_assembly[tree] {
                            continue;
                        }
                        if ancestry(assemblies[tree].parent, tree_ids, assemblies) == ancestors {
                            if found_tree.is_some() {
                                return None;
                            }
                            found_tree = Some(tree);
                        }
                    }
                    Place::Assembly(found_tree?)
                }
                ObjectKind::Other => continue,
            };
            if matched.is_some() {
                return None;
            }
            matched = Some((at, place));
        }
        let (at, place) = matched?;
        used_scene[at] = true;
        if let Place::Assembly(tree) = place {
            used_assembly[tree] = true;
        }
        places.push(Some(place));
    }
    Some(Binding {
        places,
        repeats: records.iter().map(|_| false).collect(),
        unmatched_paths: records.iter().map(|_| false).collect(),
        structural: true,
    })
}

#[derive(Default)]
struct Index<'a> {
    by_name: HashMap<&'a str, Vec<usize>>,
    by_id: HashMap<u32, Vec<usize>>,
}

enum Match {
    Found(usize),
    Repeat,
    None,
}

fn candidate(
    record: &SceneRecord,
    scene: &[&SceneObject],
    index: &Index<'_>,
    used: &[bool],
    cursor: Option<usize>,
    kind: ObjectKind,
) -> Match {
    let of_kind = |object: &SceneObject| object.kind == kind;
    let after = |at: &usize| cursor.is_none_or(|last| *at > last);
    if record.name.is_empty() {
        let by_id = record
            .id
            .and_then(|id| index.by_id.get(&id))
            .map_or(&[][..], Vec::as_slice);
        if let Some(at) = by_id
            .iter()
            .find(|at| after(at) && !used[**at] && of_kind(scene[**at]))
        {
            return Match::Found(*at);
        }
        let opens_assembly = by_id
            .iter()
            .any(|at| !used[*at] && scene[*at].kind == ObjectKind::Assembly);
        if record.copy || (!by_id.is_empty() && !opens_assembly) {
            return Match::Repeat;
        }
        return (0..scene.len())
            .find(|at| after(at) && !used[*at] && of_kind(scene[*at]))
            .map_or(Match::None, Match::Found);
    }
    let pool = index
        .by_name
        .get(record.name.as_str())
        .map_or(&[][..], Vec::as_slice);
    let pick = |matches: &dyn Fn(&SceneObject) -> bool| {
        let open = |at: &&usize| !used[**at] && matches(scene[**at]);
        let first = pool.iter().find(|at| after(at) && open(at));
        first.or_else(|| pool.iter().find(open)).copied()
    };
    if let Some(id) = record.id {
        let same = |object: &SceneObject| of_kind(object) && object.id == id;
        if pool.iter().any(|at| same(scene[*at])) {
            return pick(&same).map_or(Match::Repeat, Match::Found);
        }
    }
    pick(&of_kind).map_or(Match::None, Match::Found)
}

fn result_at(results: &[ResultSpan], end: u64) -> Option<usize> {
    let at = results.partition_point(|span| u64_from_index(span.end) < end);
    results
        .get(at)
        .filter(|span| u64_from_index(span.end) == end)
        .map(|_| at)
}

fn ancestry(tree: Option<usize>, tree_ids: &[Option<u32>], assemblies: &[Assembly]) -> Vec<u32> {
    let mut ids = Vec::new();
    let mut at = tree;
    while let Some(index) = at {
        ids.extend(tree_ids[index]);
        at = assemblies[index].parent;
    }
    ids.reverse();
    ids
}

fn part(
    record: &SceneRecord,
    object: &SceneObject,
    scene: &[&SceneObject],
    results: &[ResultSpan],
    assemblies: &[Assembly],
    index: &Index<'_>,
    tree_ids: &[Option<u32>],
) -> (Option<Place>, bool) {
    if let Some(result) = result_at(results, object.end) {
        return (Some(Place::Part(result)), false);
    }
    let resolved = record.paths.iter().find_map(|path| {
        let (&source, prefix) = path.split_last()?;
        let sources = || {
            index
                .by_id
                .get(&source)
                .into_iter()
                .flatten()
                .map(|&at| scene[at])
                .filter(|item| item.kind == ObjectKind::Body)
                .filter_map(|item| result_at(results, item.end).map(|result| (item, result)))
        };
        let placed = |result: usize| ancestry(results[result].assembly, tree_ids, assemblies);
        let matched = sources().find(|(_, result)| placed(*result) == prefix);
        let unmatched = matched.is_none();
        matched
            .or_else(|| sources().find(|(item, _)| item.name == object.name))
            .or_else(|| sources().next())
            .map(|(_, result)| (Place::Part(result), unmatched))
    });
    resolved.map_or((None, false), |(place, unmatched)| (Some(place), unmatched))
}

#[cfg(test)]
mod tests;
