// SPDX-License-Identifier: Apache-2.0
//! The entities of the current model that the selections of the read
//! operations name.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId};

use super::feature::ReadFeature;
use super::operand::{ReadEdges, Resolvable};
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
    for feature in read {
        for selection in feature.operation.selections() {
            resolver.resolve(selection);
        }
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

/// Collect fallback geometric witnesses for unresolved native edge and face
/// picks before intermediate payloads leave `ir.geometry`.
pub(crate) fn collect_pick_witnesses(
    ir: &CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
) -> HashMap<String, cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::design::selection::Witness;
    if ir.design.features.is_empty() && ir.design.sketches.is_empty() {
        return HashMap::new();
    }
    let owners = feature_owners(ir);
    let index = index_occurrences(occurrences);
    let mut needed = HashMap::<&str, &'static str>::new();
    visit_design_picks_ref(ir, |pick| {
        if pick.resolved.is_some() || pick.witness.is_some() {
            return;
        }
        if let Some((kind, id)) = native_occurrence(pick, &owners, properties, &index) {
            needed.entry(id).or_insert(kind);
        }
    });
    if needed.is_empty() {
        return HashMap::new();
    }
    let mut witnesses = HashMap::<String, Witness>::new();
    for (id, kind) in needed {
        let witness = if kind == "Edge" {
            edge_witness(&ir.geometry, id)
        } else {
            face_witness(&ir.geometry, id)
        };
        if let Some(witness) = witness {
            witnesses.insert(id.to_owned(), witness);
        }
    }
    witnesses
}

/// Fill Body member picks from the stored state entering each feature, and
/// attach fallback witness geometry where no stored entering state holds them.
pub(crate) fn resolve_state_picks(
    ir: &mut CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    state_ids: &HashMap<cadmpeg_ir::design::ids::FeatureId, HashMap<String, String>>,
    witnesses: &HashMap<String, cadmpeg_ir::design::selection::Witness>,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::ops::swept::Spine;
    use cadmpeg_ir::design::refs::Member;
    if state_ids.is_empty() && witnesses.is_empty() {
        return Ok(());
    }
    let mut entering = HashMap::new();
    for container in &ir.design.containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        let mut previous: Option<&cadmpeg_ir::design::ids::FeatureId> = None;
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
    let index = index_occurrences(occurrences);
    for feature in &mut ir.design.features {
        let entering_feature = entering.get(&feature.id);
        let resolve_inputs = |inputs: &mut [cadmpeg_ir::design::construction::ConstructionInput]| -> Result<(), cadmpeg_core::CodecError> {
            for input in inputs {
                if let Some(InputReference::Picks(selection)) = &mut input.reference {
                    state_selection(
                        selection,
                        entering_feature,
                        &owners,
                        properties,
                        &index,
                        state_ids,
                        witnesses,
                    )?;
                }
            }
            Ok(())
        };
        match &mut feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                for set in &mut fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        state_selection(
                            edges,
                            entering_feature,
                            &owners,
                            properties,
                            &index,
                            state_ids,
                            witnesses,
                        )?;
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for set in &mut chamfer.sets {
                    state_selection(
                        &mut set.edges,
                        entering_feature,
                        &owners,
                        properties,
                        &index,
                        state_ids,
                        witnesses,
                    )?;
                }
            }
            FeatureOperation::Shell(shell) => {
                state_selection(
                    &mut shell.removed,
                    entering_feature,
                    &owners,
                    properties,
                    &index,
                    state_ids,
                    witnesses,
                )?;
            }
            FeatureOperation::Draft(draft) => {
                for set in &mut draft.sets {
                    if let Some(faces) = &mut set.faces {
                        state_selection(
                            faces,
                            entering_feature,
                            &owners,
                            properties,
                            &index,
                            state_ids,
                            witnesses,
                        )?;
                    }
                }
                if let Some(neutral) = &mut draft.neutral {
                    resolve_inputs(&mut neutral.inputs)?;
                }
                if let Some(pull) = &mut draft.pull {
                    resolve_inputs(&mut pull.inputs)?;
                }
            }
            FeatureOperation::Sweep(sweep) => {
                state_selection(
                    &mut sweep.path,
                    entering_feature,
                    &owners,
                    properties,
                    &index,
                    state_ids,
                    witnesses,
                )?;
            }
            FeatureOperation::Loft(loft) => {
                if let Some(Spine::Path { path, .. }) = &mut loft.spine {
                    state_selection(
                        path,
                        entering_feature,
                        &owners,
                        properties,
                        &index,
                        state_ids,
                        witnesses,
                    )?;
                }
            }
            FeatureOperation::Extrude(extrude) => {
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for limit in [start.as_mut(), end.as_mut()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            state_selection(
                                target,
                                entering_feature,
                                &owners,
                                properties,
                                &index,
                                state_ids,
                                witnesses,
                            )?;
                        }
                    }
                }
            }
            FeatureOperation::Revolve(revolve) => {
                if let Some(Span::Between { start, end }) = &mut revolve.span {
                    for limit in [start.as_mut(), end.as_mut()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            state_selection(
                                target,
                                entering_feature,
                                &owners,
                                properties,
                                &index,
                                state_ids,
                                witnesses,
                            )?;
                        }
                    }
                }
            }
            FeatureOperation::Datum(datum) => match &mut datum.element {
                DatumElement::Plane(plane) => resolve_inputs(&mut plane.inputs)?,
                DatumElement::Axis(axis) => resolve_inputs(&mut axis.inputs)?,
                DatumElement::Frame(frame) => resolve_inputs(&mut frame.inputs)?,
                DatumElement::Points(points) => {
                    for point in points {
                        resolve_inputs(&mut point.inputs)?;
                    }
                }
            },
            _ => {}
        }
    }
    for sketch in &mut ir.design.sketches {
        let SketchPlane::Placed(plane) = &mut sketch.plane else {
            continue;
        };
        let entering_feature = sketch_owners
            .get(&sketch.id)
            .and_then(|feature_id| entering.get(feature_id));
        for input in &mut plane.inputs {
            if let Some(InputReference::Picks(selection)) = &mut input.reference {
                state_selection(
                    selection,
                    entering_feature,
                    &owners,
                    properties,
                    &index,
                    state_ids,
                    witnesses,
                )?;
            }
        }
    }
    Ok(())
}

fn feature_owners(ir: &CadIr) -> HashMap<cadmpeg_ir::design::ids::FeatureId, String> {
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
    pick: &cadmpeg_ir::design::selection::Picked,
    owners: &HashMap<cadmpeg_ir::design::ids::FeatureId, String>,
    properties: &[PropertyRecord],
    occurrences: &HashMap<(&'a str, &'a str, usize), Option<&'a str>>,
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
    let shape = properties
        .iter()
        .find(|p| &p.owner == object && p.name == "Shape")?;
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

fn state_selection<O: cadmpeg_ir::design::selection::MemberOrder>(
    selection: &mut cadmpeg_ir::design::selection::Selection<O>,
    entering_feature: Option<&cadmpeg_ir::design::ids::FeatureId>,
    owners: &HashMap<cadmpeg_ir::design::ids::FeatureId, String>,
    properties: &[PropertyRecord],
    occurrences: &HashMap<(&str, &str, usize), Option<&str>>,
    state_ids: &HashMap<cadmpeg_ir::design::ids::FeatureId, HashMap<String, String>>,
    witnesses: &HashMap<String, cadmpeg_ir::design::selection::Witness>,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
    use cadmpeg_ir::design::selection::{Anchor, Members, NativeOwner, PickTarget, Picks};
    let Picks::Named(members) = &mut selection.picks else {
        return Ok(());
    };
    let anchored_feature = match &selection.at {
        Anchor::Input => entering_feature,
        Anchor::Pinned(Position::After(Member::Feature(feature))) => Some(feature),
        _ => None,
    };
    let anchored_state_ids = anchored_feature.and_then(|id| state_ids.get(id));
    let mut picks = members.as_slice().to_vec();
    let mut changed = false;
    for pick in &mut picks {
        if pick.resolved.is_some() {
            continue;
        }
        let Some((kind, payload_id)) = native_occurrence(pick, owners, properties, occurrences)
        else {
            continue;
        };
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
            if let Some(id) = anchored_state_ids.and_then(|ids| ids.get(payload_id)) {
                let entity =
                    if kind == "Edge" {
                        EntityRef::Edge(EdgeId::mint(id.clone()).map_err(|error| {
                            cadmpeg_core::CodecError::malformed(error.to_string())
                        })?)
                    } else {
                        EntityRef::Face(FaceId::mint(id.clone()).map_err(|error| {
                            cadmpeg_core::CodecError::malformed(error.to_string())
                        })?)
                    };
                pick.resolved = Some(vec![entity]);
                changed = true;
                continue;
            }
        }
        if pick.witness.is_none() {
            if let Some(witness) = witnesses.get(payload_id) {
                pick.witness = Some(witness.clone());
                changed = true;
            }
        }
    }
    if changed {
        *members = Members::new(picks).map_err(cadmpeg_core::CodecError::malformed)?;
    }
    Ok(())
}

fn visit_design_picks_ref(ir: &CadIr, mut f: impl FnMut(&cadmpeg_ir::design::selection::Picked)) {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::ops::swept::Spine;
    use cadmpeg_ir::design::selection::{MemberOrder, Picks, Selection};

    fn visit_selection<O: MemberOrder>(
        selection: &Selection<O>,
        f: &mut impl FnMut(&cadmpeg_ir::design::selection::Picked),
    ) {
        if let Picks::Named(members) = &selection.picks {
            for pick in members.as_slice() {
                f(pick);
            }
        }
    }

    fn visit_inputs(
        inputs: &[cadmpeg_ir::design::construction::ConstructionInput],
        f: &mut impl FnMut(&cadmpeg_ir::design::selection::Picked),
    ) {
        for input in inputs {
            if let Some(InputReference::Picks(selection)) = &input.reference {
                visit_selection(selection, f);
            }
        }
    }

    for feature in &ir.design.features {
        match &feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                for set in &fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        visit_selection(edges, &mut f);
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for set in &chamfer.sets {
                    visit_selection(&set.edges, &mut f);
                }
            }
            FeatureOperation::Shell(shell) => visit_selection(&shell.removed, &mut f),
            FeatureOperation::Draft(draft) => {
                for set in &draft.sets {
                    if let Some(faces) = &set.faces {
                        visit_selection(faces, &mut f);
                    }
                }
                if let Some(neutral) = &draft.neutral {
                    visit_inputs(&neutral.inputs, &mut f);
                }
                if let Some(pull) = &draft.pull {
                    visit_inputs(&pull.inputs, &mut f);
                }
            }
            FeatureOperation::Sweep(sweep) => visit_selection(&sweep.path, &mut f),
            FeatureOperation::Loft(loft) => {
                if let Some(Spine::Path { path, .. }) = &loft.spine {
                    visit_selection(path, &mut f);
                }
            }
            FeatureOperation::Extrude(extrude) => {
                if let Some(Span::Between { start, end }) = &extrude.span {
                    for limit in [start.as_ref(), end.as_ref()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            visit_selection(target, &mut f);
                        }
                    }
                }
            }
            FeatureOperation::Revolve(revolve) => {
                if let Some(Span::Between { start, end }) = &revolve.span {
                    for limit in [start.as_ref(), end.as_ref()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            visit_selection(target, &mut f);
                        }
                    }
                }
            }
            FeatureOperation::Datum(datum) => match &datum.element {
                DatumElement::Plane(plane) => visit_inputs(&plane.inputs, &mut f),
                DatumElement::Axis(axis) => visit_inputs(&axis.inputs, &mut f),
                DatumElement::Frame(frame) => visit_inputs(&frame.inputs, &mut f),
                DatumElement::Points(points) => {
                    for point in points {
                        visit_inputs(&point.inputs, &mut f);
                    }
                }
            },
            _ => {}
        }
    }
    for sketch in &ir.design.sketches {
        if let SketchPlane::Placed(plane) = &sketch.plane {
            visit_inputs(&plane.inputs, &mut f);
        }
    }
}

fn edge_witness(
    topology: &cadmpeg_ir::document::Topology,
    edge_id: &str,
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::design::selection::Witness;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

    let edge = topology
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == edge_id)?;
    let vertex_point = |id: &cadmpeg_ir::ids::VertexId| -> Option<FinitePoint3> {
        let vertex = topology.vertices.iter().find(|v| &v.id == id)?;
        let point = topology.points.iter().find(|p| p.id == vertex.point)?;
        Some(point.position())
    };
    let endpoints = edge
        .ends
        .as_ref()
        .and_then(|ends| Some([vertex_point(&ends.start)?, vertex_point(&ends.end)?]));
    let curve = edge
        .curve()
        .and_then(|id| topology.curves.iter().find(|curve| &curve.id == id));
    let midpoint = endpoints.and_then(|[a, b]| {
        let (a, b) = (a.get(), b.get());
        FinitePoint3::new(Point3::new(
            0.5 * (a.x + b.x),
            0.5 * (a.y + b.y),
            0.5 * (a.z + b.z),
        ))
    });
    let (point, direction) = match curve.and_then(|c| Some((c.geometry.solved()?, c))) {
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
    face_id: &str,
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::design::selection::Witness;
    use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry};

    let face = topology
        .faces
        .iter()
        .find(|face| face.id.as_str() == face_id)?;
    let surface_record = topology
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)?;
    let solved = surface_record.geometry.solved()?;
    let (point, direction, surface) = match solved {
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
