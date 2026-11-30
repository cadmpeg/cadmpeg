// SPDX-License-Identifier: Apache-2.0
//! The entities of the current model that the selections of the read
//! operations name.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::selections::{BodySelection, DistinctMembers};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId, FeatureOperation};
use cadmpeg_ir::ids::{EdgeId, FaceId};

use super::operand::{ReadEdges, Resolvable};
use super::operation::ReadOperation;
use super::PropertyRecord;
use crate::topology_transfer::TopologyOccurrence;

/// Resolves the face, edge, and path selections of `operations` into the
/// current model, and states each changed operation in the feature arena. A
/// selection resolves only into the current model: the records of an
/// intermediate payload belong to a state of its Body or to the object's
/// native record, not to the geometry (§5.4, §5.5).
pub(crate) fn resolve_operation_selections(
    ir: &mut CadIr,
    operations: &mut BTreeMap<FeatureId, ReadOperation>,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    cycle_affected: &BTreeSet<String>,
    intermediate: &HashSet<&str>,
) {
    let selects = operations
        .values_mut()
        .any(|operation| !operation.selections().is_empty());
    let mirrors = ir.model.features.iter().any(|feature| {
        matches!(
            feature.evaluation.definition().operation(),
            FeatureOperation::MirrorShape { .. }
        )
    });
    if !selects && !mirrors {
        return;
    }
    let features_by_native = ir
        .model
        .features
        .iter()
        .filter_map(|feature| {
            feature.native_ref.as_deref().map(|native| {
                (
                    native.to_owned(),
                    (
                        feature.id.clone(),
                        feature.ordinal,
                        feature.evaluation.outputs().clone(),
                        feature.dependencies.iter().cloned().collect::<Vec<_>>(),
                    ),
                )
            })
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
    let resolver = Resolver {
        properties,
        occurrences: index_occurrences(occurrences),
        precedes: &precedes,
        faces,
        edges,
    };
    let mut changed = BTreeMap::new();
    for (id, operation) in operations {
        let mut resolved = false;
        for selection in operation.selections() {
            resolved |= resolver.resolve(selection);
        }
        if resolved {
            changed.insert(id, operation.arena());
        }
    }
    let body_ids = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| current(id))
        .collect::<HashSet<_>>();
    let bodies = |selection: &mut BodySelection, owner: &str| {
        let BodySelection::Native(native) = selection else {
            return;
        };
        let Some(property) = properties
            .iter()
            .find(|property| property.id == *native && property.owner.as_str() == owner)
        else {
            return;
        };
        let mut resolved = Vec::new();
        for link in property.links() {
            let Some(link) = link.as_ref() else {
                return;
            };
            let Some(target) = link.object() else {
                return;
            };
            if link.document().is_some()
                || !link.subelements().is_empty()
                || !precedes(owner, target)
            {
                return;
            }
            let Some((_, _, outputs, _)) = features_by_native.get(target) else {
                return;
            };
            if outputs.is_empty() || outputs.iter().any(|body| !body_ids.contains(body.as_str())) {
                return;
            }
            resolved.extend(outputs.iter().cloned());
        }
        let Ok(bodies) = DistinctMembers::try_from(resolved) else {
            return;
        };
        *selection = BodySelection::Resolved {
            bodies,
            native: native.clone(),
        };
    };
    for feature in &mut ir.model.features {
        let owner = feature.native_ref.clone();
        let mut replacement = changed.remove(&feature.id).flatten();
        feature.evaluation.edit(|definition, _| {
            let operation = match definition {
                FeatureDefinition::PostProcess { operation, .. }
                | FeatureDefinition::Operation(operation) => operation,
            };
            if let Some(resolved) = replacement.take() {
                *operation = resolved;
            }
            if let (FeatureOperation::MirrorShape { source, .. }, Some(owner)) =
                (operation, owner.as_deref())
            {
                bodies(source, owner);
            }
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
                let Some(edges) = self.named(&read.property, "Edge", &self.edges) else {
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
        }
        true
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
