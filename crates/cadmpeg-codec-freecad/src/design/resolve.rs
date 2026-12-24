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
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId};
use cadmpeg_ir::index::FastBuildHasher;

use super::chamfer_side::EdgeUses;
use super::feature::ReadFeature;
use super::operand::{ReadEdges, Resolvable};
use super::placed;
use super::PropertyRecord;
use crate::topology_transfer::TopologyOccurrence;

/// Resolves the face, edge, and path selections of `read` into the current
/// model. A selection resolves only into the current model: the records of an
/// intermediate payload belong to a state of its Body or to the object's
/// native record, not to the geometry (§5.4, §5.5).
pub(crate) fn resolve_operation_selections(
    ir: &CadIr,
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
            unique
                .entry((p.owner.as_str(), p.name.as_str()))
                .and_modify(|slot| *slot = None)
                .or_insert(Some(p));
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
    /// Whether the second object is a dependency of the first and comes
    /// before it.
    precedes: &'a dyn Fn(&str, &str) -> bool,
    faces: FastMap<&'a str, &'a FaceId>,
    edges: FastMap<&'a str, &'a EdgeId>,
    /// The bodies of an object's shape, where each is in the current model.
    outputs: &'a dyn Fn(&str) -> Option<Vec<BodyId>>,
}

impl<'a> Resolver<'a> {
    /// Resolves one selection, where it names current entities.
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

    /// The bodies of the objects selection property `property` links, where
    /// they are distinct.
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

    /// The entities the sub-elements of selection property `property` name,
    /// where each names one of `entities`.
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

    /// The shape and the index of each sub-element that selection property
    /// `property` names.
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
                // A mapped name ends with its indexed name after the last `.`.
                let indexed = subelement.rsplit('.').next()?;
                let index = indexed.strip_prefix(indexed_name)?.parse::<usize>().ok()?;
                named.push((shape, index));
            }
        }
        (!named.is_empty()).then_some(named)
    }

    /// The edges a Part treatment numbers on the object its `Base` links.
    fn numbered(&self, base: &str, numbers: &[i32]) -> Option<Vec<EdgeId>> {
        self.numbered_subelements(base, numbers)?
            .into_iter()
            .map(|(shape, index)| self.entity(shape, "Edge", index, &self.edges))
            .collect()
    }

    /// The shape and the index of each edge a Part treatment numbers on the
    /// object its `Base` links.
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

    /// Whether the first face of each edge of `edges` goes along the edge
    /// against the edge's own direction. The shape can be an intermediate one:
    /// the result names no entity of it.
    fn against(&self, edges: &ReadEdges, uses: &EdgeUses<'_>) -> Option<Vec<bool>> {
        let ReadEdges::Named { base, numbers, .. } = edges else {
            return None;
        };
        let numbered = || self.numbered_subelements(&base.property, &numbers.as_ref()?.1);
        self.subelements(&base.property, "Edge")
            .or_else(numbered)?
            .into_iter()
            .map(|(shape, index)| {
                let edge = (*self.occurrences.get(&(shape.id.as_str(), "Edge", index))?)?;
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
        let id = (*self
            .occurrences
            .get(&(shape.id.as_str(), indexed_name, index))?)?;
        entities.get(id).copied().cloned()
    }
}

pub(super) fn index_occurrences(
    occurrences: &[crate::topology_transfer::TopologyOccurrence],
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

/// Collect fallback geometric witnesses for unresolved native edge and face
/// picks before intermediate payloads leave `ir.geometry`.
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
            edge_witness(&ir.geometry, &lookup, id)
        } else {
            face_witness(&ir.geometry, &lookup, id)
        };
        if let Some(witness) = witness {
            witnesses.insert(id.to_owned(), witness);
        }
    }
    Ok(witnesses)
}

/// Fill Body member picks from the stored state entering each feature, resolve
/// current-state native picks against `ir.geometry`, and attach fallback
/// witness geometry where no stored state holds them.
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
                previous = Some(feature);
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
    use cadmpeg_ir::topology::ShellMember;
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
    let regions = ir
        .geometry
        .regions
        .iter()
        .filter(|region| bodies.contains(&region.body))
        .map(|region| &region.id)
        .collect::<HashSet<_>>();
    let shells = ir
        .geometry
        .shells
        .iter()
        .filter(|shell| regions.contains(&shell.region))
        .collect::<Vec<_>>();
    let shell_ids = shells.iter().map(|shell| &shell.id).collect::<HashSet<_>>();
    let mut entities = HashSet::new();
    for shell in &shells {
        for member in &shell.members {
            if let ShellMember::WireEdge { id } = member {
                entities.insert(id.as_str().to_owned());
            }
        }
    }
    let mut face_ids = HashSet::new();
    for face in &ir.geometry.faces {
        if shell_ids.contains(&face.shell) {
            face_ids.insert(&face.id);
            entities.insert(face.id.as_str().to_owned());
        }
    }
    let loop_ids = ir
        .geometry
        .loops
        .iter()
        .filter(|face_loop| face_ids.contains(&face_loop.face))
        .map(|face_loop| &face_loop.id)
        .collect::<HashSet<_>>();
    for coedge in &ir.geometry.coedges {
        if loop_ids.contains(&coedge.owner_loop) {
            entities.insert(coedge.edge.as_str().to_owned());
        }
    }
    entities
}

/// Each pick that a selection of a design record names.
struct NamedPicks<F>(F);

impl<'a, F: FnMut(&'a Picked)> Visit<'a> for NamedPicks<F> {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        if let Picks::Named(members) = &selection.picks {
            members.as_slice().iter().for_each(&mut self.0);
        }
        Ok(())
    }
}

/// The state-pick resolution of the selections of one feature or sketch.
struct EnteringPicks<'p, 'a> {
    picks: &'p StatePickContext<'a>,
    /// The feature whose stored state enters the one that holds the
    /// selections.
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
        use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
        use cadmpeg_ir::design::selection::{Anchor, Members, NativeOwner, PickTarget};
        let Picks::Named(members) = &mut selection.picks else {
            return Ok(());
        };
        let anchored_feature = match &selection.at {
            Anchor::Input => entering_feature,
            Anchor::Pinned(Position::After(Member::Feature(feature))) => Some(feature),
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
    let indexed = name.as_str().rsplit('.').next()?;
    let (kind, number) = if let Some(number) = indexed.strip_prefix("Edge") {
        ("Edge", number)
    } else {
        ("Face", indexed.strip_prefix("Face")?)
    };
    let index = number.parse::<usize>().ok()?;
    let id = (*occurrences.get(&(shape.id.as_str(), kind, index))?)?;
    Some((kind, id))
}

struct WitnessIndex<'a> {
    vertices: HashMap<&'a str, usize>,
    points: HashMap<&'a str, usize>,
    edges: HashMap<&'a str, usize>,
    curves: HashMap<&'a str, usize>,
    surfaces: HashMap<&'a str, usize>,
    faces: HashMap<&'a str, usize>,
}
fn edge_witness(
    topology: &cadmpeg_ir::document::Topology,
    lookup: &WitnessIndex<'_>,
    edge_id: &str,
) -> Option<Witness> {
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

    let edge = &topology.edges[*lookup.edges.get(edge_id)?];
    let vertex_point = |id: &cadmpeg_ir::ids::VertexId| -> Option<FinitePoint3> {
        let vertex = &topology.vertices[*lookup.vertices.get(id.as_str())?];
        let point = &topology.points[*lookup.points.get(vertex.point.as_str())?];
        Some(point.position())
    };
    let endpoints = edge
        .ends
        .as_ref()
        .and_then(|ends| Some([vertex_point(&ends.start)?, vertex_point(&ends.end)?]));
    let curve = edge
        .curve()
        .and_then(|id| lookup.curves.get(id.as_str()).map(|&i| &topology.curves[i]));
    let midpoint = endpoints.and_then(|[a, b]| {
        let (a, b) = (a.get(), b.get());
        FinitePoint3::new(Point3::new(
            0.5 * (a.x + b.x),
            0.5 * (a.y + b.y),
            0.5 * (a.z + b.z),
        ))
    });
    let shown = curve.and_then(|curve| Some((placed::curve(curve)?, curve)));
    let shown = shown
        .as_ref()
        .map(|(geometry, curve)| (geometry.as_ref(), *curve));
    let (point, direction) = match shown {
        Some((SolvedCurveGeometry::Line(line), curve)) => {
            let dir = line.direction();
            let pt = midpoint
                .or_else(|| {
                    let [start, end] = curve.parameter_range.as_ref()?.endpoints();
                    let t = 0.5 * (start + end);
                    let o = line.origin().get();
                    let d = dir.as_raw();
                    FinitePoint3::new(Point3::new(o.x + d.x * t, o.y + d.y * t, o.z + d.z * t))
                })
                .or_else(|| Some(line.origin()));
            (pt, Some(dir))
        }
        Some((SolvedCurveGeometry::Circle(circle), curve)) => {
            let angle = curve.parameter_range.as_ref().map_or(0.0, |range| {
                let [start, end] = range.endpoints();
                0.5 * (start + end)
            });
            let (sin_t, cos_t) = angle.sin_cos();
            let center = circle.center().get();
            let radius = circle.radius().get();
            let u_axis = circle.frame().reference().as_raw();
            let v_axis = circle.frame().binormal();
            let v_axis = v_axis.as_raw();
            let pt = FinitePoint3::new(Point3::new(
                center.x + radius * (cos_t * u_axis.x + sin_t * v_axis.x),
                center.y + radius * (cos_t * u_axis.y + sin_t * v_axis.y),
                center.z + radius * (cos_t * u_axis.z + sin_t * v_axis.z),
            ))
            .or(midpoint);
            let dir = UnitVector3::normalized(Vector3::new(
                -sin_t * u_axis.x + cos_t * v_axis.x,
                -sin_t * u_axis.y + cos_t * v_axis.y,
                -sin_t * u_axis.z + cos_t * v_axis.z,
            ));
            (pt, dir)
        }
        _ => (midpoint, None),
    };
    if point.is_none() && direction.is_none() && endpoints.is_none() {
        return None;
    }
    Some(Witness {
        point,
        direction,
        endpoints,
        ..Witness::default()
    })
}

fn face_witness(
    topology: &cadmpeg_ir::document::Topology,
    lookup: &WitnessIndex<'_>,
    face_id: &str,
) -> Option<Witness> {
    use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry};

    let face = &topology.faces[*lookup.faces.get(face_id)?];
    let surface_record = &topology.surfaces[*lookup.surfaces.get(face.surface.as_str())?];
    let shown = placed::surface(surface_record)?;
    let (point, direction, surface) = match shown.as_ref() {
        SolvedSurfaceGeometry::Plane(plane) => {
            let normal = *plane.frame().axis();
            let normal = if matches!(face.sense, cadmpeg_ir::topology::Sense::Forward) {
                normal
            } else {
                normal.reversed()
            };
            (
                Some(plane.origin()),
                Some(normal),
                Some(InlineSurface::Plane(*plane)),
            )
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => (
            Some(cylinder.origin()),
            Some(*cylinder.frame().axis()),
            Some(InlineSurface::Cylinder(*cylinder)),
        ),
        SolvedSurfaceGeometry::Cone(cone) => (
            Some(cone.origin()),
            Some(*cone.frame().axis()),
            Some(InlineSurface::Cone(*cone)),
        ),
        SolvedSurfaceGeometry::Sphere(sphere) => (
            Some(sphere.center()),
            None,
            Some(InlineSurface::Sphere(*sphere)),
        ),
        SolvedSurfaceGeometry::Torus(torus) => (
            Some(torus.center()),
            Some(*torus.frame().axis()),
            Some(InlineSurface::Torus(*torus)),
        ),
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            (None, None, Some(InlineSurface::Nurbs(nurbs.clone())))
        }
        SolvedSurfaceGeometry::Polygonal(poly) => {
            (None, None, Some(InlineSurface::Polygonal(poly.clone())))
        }
        _ => return None,
    };
    Some(Witness {
        point,
        direction,
        surface,
        ..Witness::default()
    })
}
