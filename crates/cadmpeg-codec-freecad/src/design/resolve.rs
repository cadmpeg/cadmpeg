// SPDX-License-Identifier: Apache-2.0
//! The entities of the current model that the selections of the read
//! operations name.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::{MemberOrder, Picked, Picks, Selection, Witness};
use cadmpeg_ir::design::walk::{Visit, VisitMut, Walk, WalkMut};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId};
use cadmpeg_ir::queries::body_reach::{BodyIndex, UsedRecord};

use super::chamfer_side::EdgeUses;
use super::feature::ReadFeature;
use super::operand::{ReadEdges, Resolvable};
use super::PropertyRecord;
use cadmpeg_brep::topology_transfer::TopologyOccurrence;

/// Resolves the face, edge, and path selections of `read` into the current
/// model. A selection resolves only into the current model: the records of an
/// intermediate payload belong to a state of its Body or to the object's
/// native record, not to the geometry (§5.4, §5.5).
pub(crate) fn resolve_operation_selections(
    ir: &CadIr,
    read: &mut [ReadFeature],
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    in_cycle: &BTreeSet<String>,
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
        if in_cycle.contains(owner) || in_cycle.contains(target) {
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
        .collect::<FastMap<_, _>>();
    let edges = ir
        .geometry
        .edges
        .iter()
        .map(|edge| &edge.id)
        .filter(|id| current(id.as_str()))
        .map(|id| (id.as_str(), id))
        .collect::<FastMap<_, _>>();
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
    let mut unique = FastMap::default();
    for p in properties {
        if p.name == "Shape" || (p.name == "Edges" && p.type_name == "Part::PropertyFilletEdges") {
            cadmpeg_core::decode::insert_unique(
                &mut unique,
                (p.owner.as_str(), p.name.as_str()),
                p,
            );
        }
    }
    let resolver = Resolver {
        by_id: properties
            .iter()
            .rev()
            .map(|p| (p.id.as_str(), p))
            .collect(),
        shapes: shapes_by_owner(properties),
        unique,
        occurrences: occurrences_by_key::<FastBuildHasher>(occurrences),
        precedes: &precedes,
        faces,
        edges,
        outputs: &outputs,
    };
    for feature in read.iter_mut() {
        for selection in feature.operation.selections() {
            resolver.resolve(selection);
        }
    }
    let mut uneven = read
        .iter_mut()
        .flat_map(|feature| feature.operation.uneven_edges())
        .peekable();
    if uneven.peek().is_none() {
        return;
    }
    let uses = EdgeUses::new(&ir.geometry, occurrences);
    for (edges, against) in uneven {
        *against = resolver.against(edges, &uses);
    }
}

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

fn shapes_by_owner(properties: &[PropertyRecord]) -> FastMap<&str, &PropertyRecord> {
    properties
        .iter()
        .rev()
        .filter(|p| p.name == "Shape")
        .map(|p| (p.owner.as_str(), p))
        .collect()
}
struct Resolver<'a> {
    by_id: FastMap<&'a str, &'a PropertyRecord>,
    shapes: FastMap<&'a str, &'a PropertyRecord>,
    unique: FastMap<(&'a str, &'a str), Option<&'a PropertyRecord>>,
    occurrences: FastMap<(&'a str, &'a str, usize), Option<&'a str>>,
    precedes: &'a dyn Fn(&str, &str) -> bool,
    faces: FastMap<&'a str, &'a FaceId>,
    edges: FastMap<&'a str, &'a EdgeId>,
    outputs: &'a dyn Fn(&str) -> Option<Vec<BodyId>>,
}

impl<'a> Resolver<'a> {
    fn resolve(&self, selection: Resolvable<'_>) {
        match selection {
            Resolvable::Faces(read) => {
                if let Some(faces) = self.named(&read.selection.property, "Face", &self.faces) {
                    read.resolved = faces;
                }
            }
            Resolvable::Path(read) => {
                if let Some(edges) = self.named(&read.selection.property, "Edge", &self.edges) {
                    read.resolved = edges;
                }
            }
            Resolvable::Edges(ReadEdges::All(_)) => {}
            Resolvable::Edges(ReadEdges::Named {
                base,
                numbers,
                resolved,
            }) => {
                let numbered = || self.numbered(&base.property, &numbers.as_ref()?.1);
                if let Some(edges) = self
                    .named(&base.property, "Edge", &self.edges)
                    .or_else(numbered)
                {
                    *resolved = edges;
                }
            }
            Resolvable::Mirror(read) => {
                if let Some(bodies) = self.bodies(&read.source.property) {
                    read.resolved = bodies;
                }
            }
        }
    }

    fn bodies(&self, property: &str) -> Option<Vec<BodyId>> {
        let selection = self.by_id.get(property)?;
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

    fn named<T: Clone>(
        &self,
        property: &str,
        indexed_name: &'static str,
        entities: &FastMap<&str, &T>,
    ) -> Option<Vec<T>> {
        self.subelements(property, indexed_name)?
            .into_iter()
            .map(|(shape, index)| self.entity(shape, indexed_name, index, entities))
            .collect()
    }

    fn subelements(
        &self,
        property: &str,
        indexed_name: &'static str,
    ) -> Option<Vec<(&'a PropertyRecord, usize)>> {
        let selection = self.by_id.get(property)?;
        let mut named = Vec::new();
        for link in selection.links() {
            let link = link.as_ref()?;
            let object = link.object()?;
            if link.document().is_some()
                || link.subelements().is_empty()
                || !(self.precedes)(selection.owner.as_str(), object)
            {
                return None;
            }
            let shape = *self.shapes.get(object)?;
            for subelement in link.subelements() {
                let (kind, index) = indexed(subelement)?;
                if kind != indexed_name {
                    return None;
                }
                named.push((shape, index));
            }
        }
        (!named.is_empty()).then_some(named)
    }

    fn numbered(&self, base: &str, numbers: &[i32]) -> Option<Vec<EdgeId>> {
        self.numbered_subelements(base, numbers)?
            .into_iter()
            .map(|(shape, index)| self.entity(shape, "Edge", index, &self.edges))
            .collect()
    }

    fn numbered_subelements(
        &self,
        base: &str,
        numbers: &[i32],
    ) -> Option<Vec<(&'a PropertyRecord, usize)>> {
        let distinct = numbers.iter().collect::<BTreeSet<_>>();
        if numbers.is_empty()
            || distinct.len() != numbers.len()
            || numbers.iter().any(|number| *number <= 0)
        {
            return None;
        }
        let base = self.by_id.get(base)?;
        if base.name != "Base" || base.type_name != "App::PropertyLink" {
            return None;
        }
        self.unique.get(&(base.owner.as_str(), "Edges"))?.as_ref()?;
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
        let shape = self.unique.get(&(target, "Shape")).copied().flatten()?;
        numbers
            .iter()
            .map(|number| Some((shape, usize::try_from(*number).ok()?)))
            .collect()
    }

    fn against(&self, edges: &ReadEdges, uses: &EdgeUses<'_>) -> Option<Vec<bool>> {
        let ReadEdges::Named { base, numbers, .. } = edges else {
            return None;
        };
        let numbered = || self.numbered_subelements(&base.property, &numbers.as_ref()?.1);
        self.subelements(&base.property, "Edge")
            .or_else(numbered)?
            .into_iter()
            .map(|(shape, index)| {
                let edge = occurrence_id(&self.occurrences, shape.id.as_str(), "Edge", index)?;
                uses.first_face_is_against(&shape.id, edge)
            })
            .collect()
    }

    fn entity<T: Clone>(
        &self,
        shape: &PropertyRecord,
        indexed_name: &'static str,
        index: usize,
        entities: &FastMap<&str, &T>,
    ) -> Option<T> {
        let id = occurrence_id(&self.occurrences, shape.id.as_str(), indexed_name, index)?;
        entities.get(id).copied().cloned()
    }
}

pub(super) fn index_occurrences(
    occurrences: &[cadmpeg_brep::topology_transfer::TopologyOccurrence],
) -> HashMap<(&str, &str, usize), Option<&str>> {
    occurrences_by_key(occurrences)
}

fn occurrences_by_key<S: std::hash::BuildHasher + Default>(
    occurrences: &[TopologyOccurrence],
) -> HashMap<(&str, &str, usize), Option<&str>, S> {
    let mut index = HashMap::with_capacity_and_hasher(occurrences.len(), S::default());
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

pub(crate) fn collect_pick_witnesses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
) -> Result<FastMap<String, Witness>, CodecError> {
    if ir.design.features.is_empty() && ir.design.sketches.is_empty() {
        return Ok(FastMap::default());
    }
    let owners = feature_owners(ir);
    let index = occurrences_by_key::<FastBuildHasher>(occurrences);
    let mut needed = FastMap::<&str, &'static str>::default();
    let shapes = shapes_by_owner(properties);
    let mut needs = NamedPicks(|pick: &Picked| {
        if pick.resolved.is_some() || pick.witness.is_some() {
            return;
        }
        if let Some((kind, id)) = native_occurrence(pick, &owners, &shapes, &index) {
            needed.entry(id).or_insert(kind);
        }
    });
    for feature in &ir.design.features {
        feature.definition.operation.walk(ctx, &mut needs)?;
    }
    for sketch in &ir.design.sketches {
        sketch.plane.walk(ctx, &mut needs)?;
    }
    if needed.is_empty() {
        return Ok(FastMap::default());
    }
    let mut witnesses = FastMap::<String, Witness>::default();
    let topology = &ir.geometry;
    let lookup = WitnessIndex {
        vertices: topology
            .vertices
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        points: topology
            .points
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        edges: topology
            .edges
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        curves: topology
            .curves
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        procedural_curves: topology
            .procedural_curves
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        surfaces: topology
            .surfaces
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
        faces: topology
            .faces
            .iter()
            .enumerate()
            .rev()
            .map(|(i, item)| (item.id.as_str(), i))
            .collect(),
    };
    for (id, kind) in needed {
        let witness = if kind == "Edge" {
            edge_witness(&ir.geometry, &lookup, id)?
        } else {
            face_witness(&ir.geometry, &lookup, id)
        };
        if let Some(witness) = witness {
            witnesses.insert(id.to_owned(), witness);
        }
    }
    Ok(witnesses)
}

pub(crate) fn resolve_state_picks(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    state_ids: &HashMap<FeatureId, HashMap<String, String>>,
    witnesses: &FastMap<String, Witness>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::refs::Member;
    if ir.design.features.is_empty() && ir.design.sketches.is_empty() {
        return Ok(());
    }
    let stateless = ir
        .design
        .features
        .iter()
        .filter(|feature| feature.is_stateless())
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    let mut entering = HashMap::new();
    for container in &ir.design.containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        let mut previous: Option<&FeatureId> = None;
        for member in members {
            if let Member::Feature(feature) = member {
                if let Some(prev) = previous {
                    entering.insert(feature.clone(), prev.clone());
                }
                if !stateless.contains(feature) {
                    previous = Some(feature);
                }
            }
        }
    }
    let sketch_owners = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => Some((sketch.clone(), feature.id.clone())),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let owners = feature_owners(ir);
    let index = occurrences_by_key::<FastBuildHasher>(occurrences);
    let current_entities = current_state_entities(ir);
    let picks = StatePickContext {
        owners: &owners,
        properties: &shapes_by_owner(properties),
        occurrences: &index,
        state_ids,
        current_entities: &current_entities,
        witnesses,
    };
    for feature in &mut ir.design.features {
        let mut resolving = EnteringPicks {
            picks: &picks,
            entering: entering.get(&feature.id),
        };
        feature.definition.operation.walk_mut(ctx, &mut resolving)?;
    }
    for sketch in &mut ir.design.sketches {
        let mut resolving = EnteringPicks {
            picks: &picks,
            entering: sketch_owners
                .get(&sketch.id)
                .and_then(|feature_id| entering.get(feature_id)),
        };
        sketch.plane.walk_mut(ctx, &mut resolving)?;
    }
    Ok(())
}

fn current_state_entities(ir: &CadIr) -> HashSet<String> {
    let Some(scope) = ir.design.scopes.first() else {
        return HashSet::new();
    };
    let bodies = scope
        .current
        .iter()
        .flat_map(|state| state.bodies.iter())
        .chain(scope.unproduced.iter())
        .collect::<HashSet<_>>();
    if bodies.is_empty() {
        return HashSet::new();
    }
    let index = BodyIndex::new(&ir.geometry);
    let mut reached = HashSet::new();
    let mut entities = HashSet::new();
    for body in bodies {
        index.walk(UsedRecord::Body(body), |record| {
            let new = reached.insert(record);
            if new && matches!(record, UsedRecord::Face(_) | UsedRecord::Edge(_)) {
                entities.insert(record.as_str().to_owned());
            }
            new
        });
    }
    entities
}

struct NamedPicks<F>(F);

impl<'a, F: FnMut(&'a Picked)> Visit<'a> for NamedPicks<F> {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        if let Picks::Named(members) = &selection.picks {
            members.as_slice().iter().for_each(&mut self.0);
        }
        Ok(())
    }
}

struct EnteringPicks<'p, 'a> {
    picks: &'p StatePickContext<'a>,
    entering: Option<&'p FeatureId>,
}

impl VisitMut for EnteringPicks<'_, '_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        self.picks.resolve_selection(selection, self.entering)
    }
}

struct StatePickContext<'a> {
    owners: &'a HashMap<FeatureId, String>,
    properties: &'a FastMap<&'a str, &'a PropertyRecord>,
    occurrences: &'a FastMap<(&'a str, &'a str, usize), Option<&'a str>>,
    state_ids: &'a HashMap<FeatureId, HashMap<String, String>>,
    current_entities: &'a HashSet<String>,
    witnesses: &'a FastMap<String, Witness>,
}

impl StatePickContext<'_> {
    fn resolve_selection<O: MemberOrder>(
        &self,
        selection: &mut Selection<O>,
        entering_feature: Option<&FeatureId>,
    ) -> Result<(), CodecError> {
        use cadmpeg_ir::design::refs::EntityRef;
        use cadmpeg_ir::design::selection::{Anchor, Members, NativeOwner, PickTarget};
        let Picks::Named(members) = &mut selection.picks else {
            return Ok(());
        };
        let anchored_feature = match &selection.at {
            Anchor::Input => entering_feature,
            Anchor::Pinned(at) => at.feature(),
            _ => None,
        };
        let anchored_state_ids = anchored_feature.and_then(|id| self.state_ids.get(id));
        let mut picks = members.as_slice().to_vec();
        let current_complete = selection.at == Anchor::Current
            && picks.iter().all(|pick| {
                if pick.resolved.is_some() {
                    return true;
                }
                match &pick.target {
                    PickTarget::Native {
                        within: Some(NativeOwner::Feature(_)),
                    } => native_occurrence(pick, self.owners, self.properties, self.occurrences)
                        .is_some_and(|(_, payload_id)| self.current_entities.contains(payload_id)),
                    _ => true,
                }
            });
        let mut changed = false;
        for pick in &mut picks {
            if pick.resolved.is_some() {
                continue;
            }
            let Some((kind, payload_id)) =
                native_occurrence(pick, self.owners, self.properties, self.occurrences)
            else {
                continue;
            };
            let resolved_id = if selection.at == Anchor::Current {
                current_complete.then_some(payload_id)
            } else {
                let owner_matches = matches!(
                    (&pick.target, anchored_feature),
                    (
                        PickTarget::Native {
                            within: Some(NativeOwner::Feature(owner)),
                        },
                        Some(anchored),
                    ) if owner == anchored
                );
                if owner_matches {
                    anchored_state_ids
                        .and_then(|ids| ids.get(payload_id))
                        .map(String::as_str)
                } else {
                    None
                }
            };
            if let Some(id) = resolved_id {
                let entity = if kind == "Edge" {
                    EntityRef::Edge(
                        EdgeId::mint(id.to_owned())
                            .map_err(|error| CodecError::malformed(error.to_string()))?,
                    )
                } else {
                    EntityRef::Face(
                        FaceId::mint(id.to_owned())
                            .map_err(|error| CodecError::malformed(error.to_string()))?,
                    )
                };
                pick.resolved = Some(vec![entity]);
                changed = true;
                continue;
            }
            if pick.witness.is_none() {
                if let Some(witness) = self.witnesses.get(payload_id) {
                    pick.witness = Some(witness.clone());
                    changed = true;
                }
            }
        }
        if changed {
            *members = Members::new(picks).map_err(CodecError::malformed)?;
        }
        Ok(())
    }
}

fn feature_owners(ir: &CadIr) -> HashMap<FeatureId, String> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| {
            Some((
                feature.id.clone(),
                feature.native_ref.as_ref()?.as_str().to_owned(),
            ))
        })
        .collect()
}

/// The kind and the number of the edge or the face that the sub-element name
/// `name` ends with, after the last `.` of a mapped name.
fn indexed(name: &str) -> Option<(&'static str, usize)> {
    let indexed = name.rsplit('.').next()?;
    ["Edge", "Face"]
        .into_iter()
        .find_map(|kind| Some((kind, indexed.strip_prefix(kind)?.parse().ok()?)))
}

/// The unique topology record mapped to `(property, kind, index)`.
fn occurrence_id<'a>(
    occurrences: &FastMap<(&'a str, &'a str, usize), Option<&'a str>>,
    property: &str,
    kind: &str,
    index: usize,
) -> Option<&'a str> {
    *occurrences.get(&(property, kind, index))?
}

fn native_occurrence<'a>(
    pick: &Picked,
    owners: &HashMap<FeatureId, String>,
    properties: &FastMap<&str, &PropertyRecord>,
    occurrences: &FastMap<(&'a str, &'a str, usize), Option<&'a str>>,
) -> Option<(&'static str, &'a str)> {
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};
    let PickTarget::Native {
        within: Some(NativeOwner::Feature(owner)),
    } = &pick.target
    else {
        return None;
    };
    let object = owners.get(owner)?;
    let shape = properties.get(object.as_str())?;
    let name = pick.native.as_ref()?;
    let NativeNameValue::Text(name) = &name.value else {
        return None;
    };
    let (kind, index) = indexed(name.as_str())?;
    let id = occurrence_id(occurrences, shape.id.as_str(), kind, index)?;
    Some((kind, id))
}

struct WitnessIndex<'a> {
    vertices: HashMap<&'a str, usize>,
    points: HashMap<&'a str, usize>,
    edges: HashMap<&'a str, usize>,
    curves: HashMap<&'a str, usize>,
    procedural_curves: HashMap<&'a str, usize>,
    surfaces: HashMap<&'a str, usize>,
    faces: HashMap<&'a str, usize>,
}
fn edge_witness(
    topology: &cadmpeg_ir::brep::Topology,
    lookup: &WitnessIndex<'_>,
    edge_id: &str,
) -> Result<Option<Witness>, CodecError> {
    let Some(edge) = lookup.edges.get(edge_id).map(|at| &topology.edges[*at]) else {
        return Ok(None);
    };
    let vertex_point = |id: &cadmpeg_ir::ids::VertexId| {
        let vertex = &topology.vertices[*lookup.vertices.get(id.as_str())?];
        let point = &topology.points[*lookup.points.get(vertex.point.as_str())?];
        Some(point.position())
    };
    let endpoints = edge
        .ends
        .as_ref()
        .and_then(|ends| Some([vertex_point(&ends.start)?, vertex_point(&ends.end)?]));
    let curve = edge.curve().and_then(|id| {
        lookup
            .curves
            .get(id.as_str())
            .map(|&at| &topology.curves[at])
    });
    let construction = curve
        .and_then(|curve| curve.geometry.procedural_construction())
        .and_then(|id| lookup.procedural_curves.get(id.as_str()))
        .map(|&at| &topology.procedural_curves[at]);
    let witness = Witness::of_edge(edge, curve, construction, endpoints)?;
    Ok((witness != Witness::default()).then_some(witness))
}

fn face_witness(
    topology: &cadmpeg_ir::brep::Topology,
    lookup: &WitnessIndex<'_>,
    face_id: &str,
) -> Option<Witness> {
    let face = &topology.faces[*lookup.faces.get(face_id)?];
    let surface = &topology.surfaces[*lookup.surfaces.get(face.surface.as_str())?];
    let witness = Witness::of_face(face, &surface.geometry);
    (witness != Witness::default()).then_some(witness)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::design::selection::{
        Anchor, Members, NativeOwner, PickTarget, Picked, Picks, Selection,
    };
    use cadmpeg_ir::CadIr;

    use crate::native::{PropertyBody, PropertyFamily, PropertyRecord, RetainedXml, ValueRecord};
    use cadmpeg_brep::topology_transfer::TopologyOccurrence;

    #[test]
    fn input_anchor_after_stateless_sketch_resolves_prior_stateful_feature() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

        let body_id = ContainerId::mint("fcstd:design:container#Body").unwrap();
        let pad_id = FeatureId::mint("fcstd:design:feature#Pad1").unwrap();
        let sketch_id = FeatureId::mint("fcstd:design:feature#Sketch2").unwrap();
        let pocket_id = FeatureId::mint("fcstd:design:feature#Pocket1").unwrap();
        let sk_id = SketchId::mint("fcstd:design:sketch#Sketch2").unwrap();

        let pick = Picked {
            native: crate::facts::native_name("Face1"),
            ..Picked::new(PickTarget::Native {
                within: Some(NativeOwner::Feature(pad_id.clone())),
            })
        };
        let sel = Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(vec![pick]).unwrap()),
        );

        let mut pad = Feature::new(
            pad_id.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("fcstd:PartDesign::Pad"),
                marker: None,
                geometry: None,
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            }),
        );
        pad.native_ref =
            cadmpeg_ir::native::native_record_id("fcstd:native:object#Pad1".to_owned());

        let mut sk_feat = Feature::new(
            sketch_id.clone(),
            FeatureDefinition::new(FeatureOperation::Sketch(sk_id)),
        );
        sk_feat.native_ref =
            cadmpeg_ir::native::native_record_id("fcstd:native:object#Sketch2".to_owned());

        let mut pocket = Feature::new(
            pocket_id.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("fcstd:PartDesign::Pocket"),
                marker: None,
                geometry: None,
                native_options: BTreeMap::from([(
                    cadmpeg_ir::codec_name!("fcstd:Support"),
                    NativeOption::Selection(sel),
                )]),
                source_settings: BTreeMap::default(),
            }),
        );
        pocket.native_ref =
            cadmpeg_ir::native::native_record_id("fcstd:native:object#Pocket1".to_owned());

        let mut ir = CadIr::empty();
        ir.design.containers.push(Container::Ordered {
            id: body_id,
            name: None,
            kind: OrderedKind::Body,
            members: vec![
                Member::Feature(pad_id.clone()),
                Member::Feature(sketch_id),
                Member::Feature(pocket_id),
            ],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
        ir.design.features = vec![pad, sk_feat, pocket];

        let properties = vec![PropertyRecord {
            id: "fcstd:native:property#Pad1:Shape".to_owned(),
            owner: "fcstd:native:object#Pad1".to_owned(),
            name: "Shape".to_owned(),
            type_name: "Part::PropertyPartShape".to_owned(),
            family: PropertyFamily::Unknown,
            status: None,
            order: 0,
            body: PropertyBody::Persisted {
                values: vec![ValueRecord {
                    tag: "Part".to_owned(),
                    order: 0,
                    attributes: BTreeMap::from([("file".to_owned(), "Pad1.brp".to_owned())]),
                    text: None,
                    raw_xml: String::new(),
                }],
                links: Vec::new(),
                side_entries: Vec::new(),
                dynamic: None,
            },
            xml: RetainedXml::from_text("<Property/>".to_owned(), 0).unwrap(),
        }];
        let occurrences = vec![TopologyOccurrence {
            property: "fcstd:native:property#Pad1:Shape".to_owned(),
            indexed_name: "Face",
            source_index: 1,
            topology_id: "fcstd:model:face#Pad1:Shape:Pad1.brp:1".to_owned(),
        }];
        let state_ids = HashMap::from([(
            pad_id,
            HashMap::from([(
                "fcstd:model:face#Pad1:Shape:Pad1.brp:1".to_owned(),
                "fcstd:model:face#state1:1".to_owned(),
            )]),
        )]);
        super::resolve_state_picks(
            &ctx,
            &mut ir,
            &properties,
            &occurrences,
            &state_ids,
            &HashMap::default(),
        )
        .unwrap();
        let FeatureOperation::Native { native_options, .. } =
            &ir.design.features[2].definition.operation
        else {
            panic!("expected native")
        };
        let NativeOption::Selection(sel) =
            &native_options[&cadmpeg_ir::codec_name!("fcstd:Support")]
        else {
            panic!("expected selection")
        };
        let Picks::Named(members) = &sel.picks else {
            panic!("expected named picks")
        };
        assert!(
            members.as_slice()[0].resolved.is_some(),
            "Anchor::Input after stateless Sketch2 must resolve against Pad1"
        );
    }
}
