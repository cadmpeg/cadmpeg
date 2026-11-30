// SPDX-License-Identifier: Apache-2.0
//! The entities of the current model that the selections of the read
//! operations name.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::FeatureDefinition;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId};

use super::feature::ReadFeature;
use super::operand::{ReadEdges, Resolvable};
use super::PropertyRecord;
use crate::topology_transfer::TopologyOccurrence;

/// Resolves the face, edge, and path selections of `read` into the
/// current model, and states each changed operation in the feature arena. A
/// selection resolves only into the current model: the records of an
/// intermediate payload belong to a state of its Body or to the object's
/// native record, not to the geometry (§5.4, §5.5).
pub(crate) fn resolve_operation_selections(
    ir: &mut CadIr,
    read: &mut [ReadFeature],
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    cycle_affected: &BTreeSet<String>,
    intermediate: &HashSet<&str>,
) {
    if read
        .iter_mut()
        .all(|feature| feature.operation.selections().is_empty())
    {
        return;
    }
    let features_by_native = read
        .iter()
        .map(|feature| {
            (
                feature.object.clone(),
                (
                    feature.id.clone(),
                    feature.ordinal,
                    feature.outputs.clone(),
                    feature.dependencies.clone(),
                ),
            )
        })
        .collect::<HashMap<_, _>>();
    let precedes = |owner: &str, target: &str| {
        if cycle_affected.contains(owner) || cycle_affected.contains(target) {
            return false;
        }
        let Some(owner_feature) = features_by_native.get(owner) else {
            return false;
        };
        let Some(target_feature) = features_by_native.get(target) else {
            return false;
        };
        target_feature.1 < owner_feature.1
            && owner_feature
                .3
                .iter()
                .any(|dependency| dependency == &target_feature.0)
    };
    let current =
        |id: &str| crate::native::payload_of(id, |key| intermediate.contains(key)).is_none();
    let faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| &face.id)
        .filter(|id| current(id.as_str()))
        .map(|id| (id.as_str(), id))
        .collect::<HashMap<_, _>>();
    let edges = ir
        .geometry
        .edges
        .iter()
        .map(|edge| &edge.id)
        .filter(|id| current(id.as_str()))
        .map(|id| (id.as_str(), id))
        .collect::<HashMap<_, _>>();
    let body_ids = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| current(id))
        .collect::<HashSet<_>>();
    let outputs = |object: &str| {
        let (_, _, outputs, _) = features_by_native.get(object)?;
        outputs
            .iter()
            .all(|body| body_ids.contains(body.as_str()))
            .then(|| outputs.clone())
    };
    let resolver = Resolver {
        properties,
        occurrences: index_occurrences(occurrences),
        precedes: &precedes,
        faces,
        edges,
        outputs: &outputs,
    };
    let mut changed = BTreeMap::new();
    for feature in read {
        let mut resolved = false;
        for selection in feature.operation.selections() {
            resolved |= resolver.resolve(selection);
        }
        if resolved && feature.arena_copy.is_none() {
            changed.insert(&feature.id, feature.operation.arena(&feature.kind));
        }
    }
    for feature in &mut ir.model.features {
        let Some(resolved) = changed.remove(&feature.id).flatten() else {
            continue;
        };
        feature.evaluation.edit(|definition, _| {
            *match definition {
                FeatureDefinition::PostProcess { operation, .. }
                | FeatureDefinition::Operation(operation) => operation,
            } = resolved;
        });
    }
}

struct Resolver<'a> {
    properties: &'a [PropertyRecord],
    occurrences: HashMap<(&'a str, &'a str, usize), Option<&'a str>>,
    /// Whether the second object is a dependency of the first and comes
    /// before it.
    precedes: &'a dyn Fn(&str, &str) -> bool,
    faces: HashMap<&'a str, &'a FaceId>,
    edges: HashMap<&'a str, &'a EdgeId>,
    /// The bodies of an object's shape, where each is in the current model.
    outputs: &'a dyn Fn(&str) -> Option<Vec<BodyId>>,
}

impl Resolver<'_> {
    /// Resolves one selection. Returns whether it names current entities.
    fn resolve(&self, selection: Resolvable<'_>) -> bool {
        match selection {
            Resolvable::Faces(read) => {
                let Some(faces) = self.named(&read.selection.property, "Face", &self.faces) else {
                    return false;
                };
                read.resolved = faces;
            }
            Resolvable::Path(read) => {
                let Some(edges) = self.named(&read.selection.property, "Edge", &self.edges) else {
                    return false;
                };
                read.resolved = edges;
            }
            Resolvable::Edges(ReadEdges::All(_)) => return false,
            Resolvable::Edges(ReadEdges::Named {
                base,
                numbers,
                resolved,
            }) => {
                let numbered = || self.numbered(&base.property, &numbers.as_ref()?.1);
                let Some(edges) = self
                    .named(&base.property, "Edge", &self.edges)
                    .or_else(numbered)
                else {
                    return false;
                };
                *resolved = edges;
            }
            Resolvable::Mirror(read) => {
                let Some(bodies) = self.bodies(&read.source.property) else {
                    return false;
                };
                read.resolved = bodies;
            }
        }
        true
    }

    /// The bodies of the objects selection property `property` links, where
    /// they are distinct.
    fn bodies(&self, property: &str) -> Option<Vec<BodyId>> {
        let selection = self
            .properties
            .iter()
            .find(|candidate| candidate.id == property)?;
        let mut bodies = Vec::new();
        for link in selection.links() {
            let link = link.as_ref()?;
            let object = link.object()?;
            if link.document().is_some()
                || !link.subelements().is_empty()
                || !(self.precedes)(selection.owner.as_str(), object)
            {
                return None;
            }
            let outputs = (self.outputs)(object)?;
            if outputs.is_empty() {
                return None;
            }
            bodies.extend(outputs);
        }
        let distinct = bodies.iter().collect::<HashSet<_>>().len() == bodies.len();
        (distinct && !bodies.is_empty()).then_some(bodies)
    }

    /// The entities the sub-elements of selection property `property` name,
    /// where each names one of `entities`.
    fn named<T: Clone>(
        &self,
        property: &str,
        indexed_name: &'static str,
        entities: &HashMap<&str, &T>,
    ) -> Option<Vec<T>> {
        let selection = self
            .properties
            .iter()
            .find(|candidate| candidate.id == property)?;
        let mut ids = Vec::new();
        for link in selection.links() {
            let link = link.as_ref()?;
            let object = link.object()?;
            if link.document().is_some()
                || link.subelements().is_empty()
                || !(self.precedes)(selection.owner.as_str(), object)
            {
                return None;
            }
            let shape = self
                .properties
                .iter()
                .find(|property| property.owner == object && property.name == "Shape")?;
            for subelement in link.subelements() {
                // A mapped name ends with its indexed name after the last `.`.
                let indexed = subelement.rsplit('.').next()?;
                let index = indexed.strip_prefix(indexed_name)?.parse::<usize>().ok()?;
                ids.push(self.entity(shape, indexed_name, index, entities)?);
            }
        }
        (!ids.is_empty()).then_some(ids)
    }

    /// The edges a Part treatment numbers on the object its `Base` links.
    fn numbered(&self, base: &str, numbers: &[i32]) -> Option<Vec<EdgeId>> {
        let distinct = numbers.iter().collect::<BTreeSet<_>>();
        if numbers.is_empty()
            || distinct.len() != numbers.len()
            || numbers.iter().any(|number| *number <= 0)
        {
            return None;
        }
        let base = self
            .properties
            .iter()
            .find(|property| property.id == base)?;
        if base.name != "Base" || base.type_name != "App::PropertyLink" {
            return None;
        }
        let edges = crate::native::unique_property(self.properties.iter(), |property| {
            property.owner == base.owner
                && property.name == "Edges"
                && property.type_name == "Part::PropertyFilletEdges"
        });
        edges.ok().flatten()?;
        let [Some(link)] = base.links() else {
            return None;
        };
        let target = link.object()?;
        if link.document().is_some()
            || !link.subelements().is_empty()
            || !(self.precedes)(base.owner.as_str(), target)
        {
            return None;
        }
        let shape = crate::native::unique_property(self.properties.iter(), |property| {
            Some(property.owner.as_str()) == Some(target) && property.name == "Shape"
        })
        .ok()
        .flatten()?;
        numbers
            .iter()
            .map(|number| self.entity(shape, "Edge", usize::try_from(*number).ok()?, &self.edges))
            .collect()
    }

    fn entity<T: Clone>(
        &self,
        shape: &PropertyRecord,
        indexed_name: &'static str,
        index: usize,
        entities: &HashMap<&str, &T>,
    ) -> Option<T> {
        let id = (*self
            .occurrences
            .get(&(shape.id.as_str(), indexed_name, index))?)?;
        entities.get(id).copied().cloned()
    }
}

pub(super) fn index_occurrences(
    occurrences: &[crate::topology_transfer::TopologyOccurrence],
) -> HashMap<(&str, &str, usize), Option<&str>> {
    let mut index = HashMap::new();
    for occurrence in occurrences {
        let key = (
            occurrence.property.as_str(),
            occurrence.indexed_name,
            occurrence.source_index,
        );
        let id = occurrence.topology_id.as_str();
        match index.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Some(id));
            }
            std::collections::hash_map::Entry::Occupied(mut entry) if *entry.get() != Some(id) => {
                entry.insert(None);
            }
            std::collections::hash_map::Entry::Occupied(_) => {}
        }
    }
    index
}
