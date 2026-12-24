// SPDX-License-Identifier: Apache-2.0
//! The entities of the current model that the selections of the read
//! operations name.

use std::collections::{BTreeSet, HashMap, HashSet};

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
    ir: &CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
) -> FastMap<String, cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::design::selection::Witness;
    if ir.design.features.is_empty() && ir.design.sketches.is_empty() {
        return FastMap::default();
    }
    let owners = feature_owners(ir);
    let index = occurrences_by_key::<FastBuildHasher>(occurrences);
    let mut needed = FastMap::<&str, &'static str>::default();
    let shapes = shapes_by_owner(properties);
    visit_design_picks_ref(ir, |pick| {
        if pick.resolved.is_some() || pick.witness.is_some() {
            return;
        }
        if let Some((kind, id)) = native_occurrence(pick, &owners, &shapes, &index) {
            needed.entry(id).or_insert(kind);
        }
    });
    if needed.is_empty() {
        return FastMap::default();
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
    witnesses
}

/// Fill Body member picks from the stored state entering each feature, resolve
/// current-state native picks against `ir.geometry`, and attach fallback
/// witness geometry where no stored state holds them.
pub(crate) fn resolve_state_picks(
    ir: &mut CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    state_ids: &HashMap<cadmpeg_ir::design::ids::FeatureId, HashMap<String, String>>,
    witnesses: &FastMap<String, cadmpeg_ir::design::selection::Witness>,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::container::Container;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::refs::Member;
    if ir.design.features.is_empty() && ir.design.sketches.is_empty() {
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
    let index = occurrences_by_key::<FastBuildHasher>(occurrences);
    let current_entities = current_state_entities(ir);
    let ctx = StatePickContext {
        owners: &owners,
        properties: &shapes_by_owner(properties),
        occurrences: &index,
        state_ids,
        current_entities: &current_entities,
        witnesses,
    };
    for feature in &mut ir.design.features {
        let entering_feature = entering.get(&feature.id);
        ctx.resolve_operation(&mut feature.definition.operation, entering_feature)?;
    }
    for sketch in &mut ir.design.sketches {
        let SketchPlane::Placed(plane) = &mut sketch.plane else {
            continue;
        };
        let entering_feature = sketch_owners
            .get(&sketch.id)
            .and_then(|feature_id| entering.get(feature_id));
        ctx.resolve_inputs(&mut plane.inputs, entering_feature)?;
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

struct StatePickContext<'a> {
    owners: &'a HashMap<cadmpeg_ir::design::ids::FeatureId, String>,
    properties: &'a FastMap<&'a str, &'a PropertyRecord>,
    occurrences: &'a FastMap<(&'a str, &'a str, usize), Option<&'a str>>,
    state_ids: &'a HashMap<cadmpeg_ir::design::ids::FeatureId, HashMap<String, String>>,
    current_entities: &'a HashSet<String>,
    witnesses: &'a FastMap<String, cadmpeg_ir::design::selection::Witness>,
}

impl StatePickContext<'_> {
    fn resolve_operation(
        &self,
        operation: &mut cadmpeg_ir::design::feature::FeatureOperation,
        entering: Option<&cadmpeg_ir::design::ids::FeatureId>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
        use cadmpeg_ir::design::ops::datum::DatumElement;
        use cadmpeg_ir::design::ops::dressup::{FilletSet, HolePositions};
        use cadmpeg_ir::design::ops::shared::{
            CompositeStage, Limit, LinearLayout, Locus, PatternLayout, Span,
        };
        use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
        use cadmpeg_ir::design::ops::surface::{CurveDefinition, PatchBounds};
        use cadmpeg_ir::design::ops::swept::{
            ExtrudeDirection, HelicalSection, SectionForm, Spine, SweepOrientation, SweepSection,
        };

        let resolve_linear = |linear: &mut LinearLayout| -> Result<(), cadmpeg_core::CodecError> {
            self.resolve_inputs(&mut linear.first.direction.inputs, entering)?;
            if let Some(second) = &mut linear.second {
                self.resolve_inputs(&mut second.direction.inputs, entering)?;
            }
            Ok(())
        };
        let resolve_orientation =
            |orientation: &mut SweepOrientation| -> Result<(), cadmpeg_core::CodecError> {
                match orientation {
                    SweepOrientation::Curve { path, .. } => self.resolve_selection(path, entering),
                    SweepOrientation::Direction(direction) => {
                        self.resolve_inputs(&mut direction.inputs, entering)
                    }
                    _ => Ok(()),
                }
            };

        match operation {
            FeatureOperation::Fillet(fillet) => {
                for set in &mut fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        self.resolve_selection(edges, entering)?;
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for set in &mut chamfer.sets {
                    self.resolve_selection(&mut set.edges, entering)?;
                }
            }
            FeatureOperation::Shell(shell) => {
                self.resolve_selection(&mut shell.removed, entering)?;
            }
            FeatureOperation::SheetMetal(sheet_metal) => {
                if let SheetMetalKind::Flange(flange) = &mut sheet_metal.kind {
                    self.resolve_selection(&mut flange.edges, entering)?;
                }
            }
            FeatureOperation::Offset(offset) => {
                for set in &mut offset.sets {
                    self.resolve_selection(&mut set.faces, entering)?;
                }
            }
            FeatureOperation::Draft(draft) => {
                for set in &mut draft.sets {
                    if let Some(faces) = &mut set.faces {
                        self.resolve_selection(faces, entering)?;
                    }
                }
                if let Some(neutral) = &mut draft.neutral {
                    self.resolve_inputs(&mut neutral.inputs, entering)?;
                }
                if let Some(pull) = &mut draft.pull {
                    self.resolve_inputs(&mut pull.inputs, entering)?;
                }
            }
            FeatureOperation::Sweep(sweep) => {
                if let SweepSection::Profile(profile) = &mut sweep.section {
                    self.resolve_selection(profile, entering)?;
                }
                self.resolve_selection(&mut sweep.path, entering)?;
                if let Some(orientation) = &mut sweep.controls.orientation {
                    resolve_orientation(orientation)?;
                }
            }
            FeatureOperation::Loft(loft) => {
                for section in &mut loft.sections {
                    if let SectionForm::Profile(profile) = &mut section.form {
                        self.resolve_selection(profile, entering)?;
                    }
                }
                if let Some(Spine::Path { path, controls }) = &mut loft.spine {
                    self.resolve_selection(path, entering)?;
                    if let Some(orientation) = &mut controls.orientation {
                        resolve_orientation(orientation)?;
                    }
                }
            }
            FeatureOperation::Extrude(extrude) => {
                self.resolve_selection(&mut extrude.profile, entering)?;
                if let Some(ExtrudeDirection::Along { direction, .. }) = &mut extrude.direction {
                    self.resolve_inputs(&mut direction.inputs, entering)?;
                }
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for limit in [start.as_mut(), end.as_mut()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            self.resolve_selection(target, entering)?;
                        }
                    }
                }
            }
            FeatureOperation::Revolve(revolve) => {
                self.resolve_selection(&mut revolve.profile, entering)?;
                if let Some(axis) = &mut revolve.axis {
                    self.resolve_inputs(&mut axis.inputs, entering)?;
                }
                if let Some(Span::Between { start, end }) = &mut revolve.span {
                    for limit in [start.as_mut(), end.as_mut()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            self.resolve_selection(target, entering)?;
                        }
                    }
                }
            }
            FeatureOperation::HelicalSweep(helical) => {
                if let HelicalSection::Profile(profile) = &mut helical.section {
                    self.resolve_selection(profile, entering)?;
                }
                self.resolve_inputs(&mut helical.helix.placement.inputs, entering)?;
            }
            FeatureOperation::Hole(hole) => {
                if let HolePositions::Points { points, .. } = &mut hole.positions {
                    self.resolve_selection(points, entering)?;
                }
                if let Some(direction) = &mut hole.direction {
                    self.resolve_inputs(&mut direction.inputs, entering)?;
                }
            }
            FeatureOperation::Pattern(pattern) => match &mut pattern.layout {
                PatternLayout::Linear(linear) => resolve_linear(linear)?,
                PatternLayout::Circular(circular) => {
                    self.resolve_inputs(&mut circular.axis.inputs, entering)?;
                }
                PatternLayout::Mirror(mirror) => {
                    self.resolve_inputs(&mut mirror.plane.inputs, entering)?;
                }
                PatternLayout::Scale(scale) => {
                    if let Locus::Point(point) = &mut scale.center {
                        self.resolve_inputs(&mut point.inputs, entering)?;
                    }
                }
                PatternLayout::Composite(stages) => {
                    for stage in stages {
                        match stage {
                            CompositeStage::Linear(linear) => resolve_linear(linear)?,
                            CompositeStage::Circular(circular) => {
                                self.resolve_inputs(&mut circular.axis.inputs, entering)?;
                            }
                            CompositeStage::Mirror(mirror) => {
                                self.resolve_inputs(&mut mirror.plane.inputs, entering)?;
                            }
                            CompositeStage::Scale(scale) => {
                                if let Locus::Point(point) = &mut scale.center {
                                    self.resolve_inputs(&mut point.inputs, entering)?;
                                }
                            }
                            CompositeStage::Native(_) => {}
                        }
                    }
                }
                _ => {}
            },
            FeatureOperation::Datum(datum) => match &mut datum.element {
                DatumElement::Plane(plane) => self.resolve_inputs(&mut plane.inputs, entering)?,
                DatumElement::Axis(axis) => self.resolve_inputs(&mut axis.inputs, entering)?,
                DatumElement::Frame(frame) => self.resolve_inputs(&mut frame.inputs, entering)?,
                DatumElement::Points(points) => {
                    for point in points {
                        self.resolve_inputs(&mut point.inputs, entering)?;
                    }
                }
            },
            FeatureOperation::Primitive(primitive) => {
                if let Some(placement) = &mut primitive.placement {
                    self.resolve_inputs(&mut placement.inputs, entering)?;
                }
            }
            FeatureOperation::Patch(patch) => {
                if let PatchBounds::Profile(profile) = &mut patch.bounds {
                    self.resolve_selection(profile, entering)?;
                }
            }
            FeatureOperation::Curve(curve) => match &mut curve.definition {
                CurveDefinition::Point(point) => {
                    self.resolve_inputs(&mut point.inputs, entering)?;
                }
                CurveDefinition::Constructed(constructed) => {
                    self.resolve_inputs(&mut constructed.inputs, entering)?;
                }
                CurveDefinition::Polygon { placement, .. } => {
                    self.resolve_inputs(&mut placement.inputs, entering)?;
                }
                CurveDefinition::Helix(helix) => {
                    self.resolve_inputs(&mut helix.placement.inputs, entering)?;
                }
                CurveDefinition::Intersection { first, second } => {
                    self.resolve_selection(first, entering)?;
                    self.resolve_selection(second, entering)?;
                }
                CurveDefinition::Projection { source, onto, .. } => {
                    self.resolve_selection(source, entering)?;
                    self.resolve_selection(onto, entering)?;
                }
                _ => {}
            },
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => {
                if let Some(source) = &mut link.source {
                    self.resolve_selection(source, entering)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn resolve_inputs(
        &self,
        inputs: &mut [cadmpeg_ir::design::construction::ConstructionInput],
        entering: Option<&cadmpeg_ir::design::ids::FeatureId>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        use cadmpeg_ir::design::construction::{AnyConstruction, InputReference};
        for input in inputs {
            match &mut input.reference {
                Some(InputReference::Picks(selection)) => {
                    self.resolve_selection(selection, entering)?;
                }
                Some(InputReference::Built(built)) => match built.as_mut() {
                    AnyConstruction::Point(c) => self.resolve_inputs(&mut c.inputs, entering)?,
                    AnyConstruction::Direction(c) => {
                        self.resolve_inputs(&mut c.inputs, entering)?;
                    }
                    AnyConstruction::Axis(c) => self.resolve_inputs(&mut c.inputs, entering)?,
                    AnyConstruction::Plane(c) => self.resolve_inputs(&mut c.inputs, entering)?,
                    AnyConstruction::Frame(c) => self.resolve_inputs(&mut c.inputs, entering)?,
                    AnyConstruction::Curve(c) => self.resolve_inputs(&mut c.inputs, entering)?,
                },
                None => {}
            }
        }
        Ok(())
    }

    fn resolve_selection<O: cadmpeg_ir::design::selection::MemberOrder>(
        &self,
        selection: &mut cadmpeg_ir::design::selection::Selection<O>,
        entering_feature: Option<&cadmpeg_ir::design::ids::FeatureId>,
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
                let entity =
                    if kind == "Edge" {
                        EntityRef::Edge(EdgeId::mint(id.to_owned()).map_err(|error| {
                            cadmpeg_core::CodecError::malformed(error.to_string())
                        })?)
                    } else {
                        EntityRef::Face(FaceId::mint(id.to_owned()).map_err(|error| {
                            cadmpeg_core::CodecError::malformed(error.to_string())
                        })?)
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
            *members = Members::new(picks).map_err(cadmpeg_core::CodecError::malformed)?;
        }
        Ok(())
    }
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

fn visit_design_picks_ref(ir: &CadIr, mut f: impl FnMut(&cadmpeg_ir::design::selection::Picked)) {
    use cadmpeg_ir::design::construction::{AnyConstruction, InputReference};
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    use cadmpeg_ir::design::ops::datum::DatumElement;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, HolePositions};
    use cadmpeg_ir::design::ops::shared::{
        CompositeStage, Limit, LinearLayout, Locus, PatternLayout, Span,
    };
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    use cadmpeg_ir::design::ops::surface::{CurveDefinition, PatchBounds};
    use cadmpeg_ir::design::ops::swept::{
        ExtrudeDirection, HelicalSection, SectionForm, Spine, SweepOrientation, SweepSection,
    };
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
            match &input.reference {
                Some(InputReference::Picks(selection)) => visit_selection(selection, f),
                Some(InputReference::Built(built)) => match built.as_ref() {
                    AnyConstruction::Point(c) => visit_inputs(&c.inputs, f),
                    AnyConstruction::Direction(c) => visit_inputs(&c.inputs, f),
                    AnyConstruction::Axis(c) => visit_inputs(&c.inputs, f),
                    AnyConstruction::Plane(c) => visit_inputs(&c.inputs, f),
                    AnyConstruction::Frame(c) => visit_inputs(&c.inputs, f),
                    AnyConstruction::Curve(c) => visit_inputs(&c.inputs, f),
                },
                None => {}
            }
        }
    }

    fn visit_linear(
        linear: &LinearLayout,
        f: &mut impl FnMut(&cadmpeg_ir::design::selection::Picked),
    ) {
        visit_inputs(&linear.first.direction.inputs, f);
        if let Some(second) = &linear.second {
            visit_inputs(&second.direction.inputs, f);
        }
    }

    fn visit_orientation(
        orientation: &SweepOrientation,
        f: &mut impl FnMut(&cadmpeg_ir::design::selection::Picked),
    ) {
        match orientation {
            SweepOrientation::Curve { path, .. } => visit_selection(path, f),
            SweepOrientation::Direction(direction) => visit_inputs(&direction.inputs, f),
            _ => {}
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
            FeatureOperation::SheetMetal(sheet_metal) => {
                if let SheetMetalKind::Flange(flange) = &sheet_metal.kind {
                    visit_selection(&flange.edges, &mut f);
                }
            }
            FeatureOperation::Offset(offset) => {
                for set in &offset.sets {
                    visit_selection(&set.faces, &mut f);
                }
            }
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
            FeatureOperation::Sweep(sweep) => {
                if let SweepSection::Profile(profile) = &sweep.section {
                    visit_selection(profile, &mut f);
                }
                visit_selection(&sweep.path, &mut f);
                if let Some(orientation) = &sweep.controls.orientation {
                    visit_orientation(orientation, &mut f);
                }
            }
            FeatureOperation::Loft(loft) => {
                for section in &loft.sections {
                    if let SectionForm::Profile(profile) = &section.form {
                        visit_selection(profile, &mut f);
                    }
                }
                if let Some(Spine::Path { path, controls }) = &loft.spine {
                    visit_selection(path, &mut f);
                    if let Some(orientation) = &controls.orientation {
                        visit_orientation(orientation, &mut f);
                    }
                }
            }
            FeatureOperation::Extrude(extrude) => {
                visit_selection(&extrude.profile, &mut f);
                if let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction {
                    visit_inputs(&direction.inputs, &mut f);
                }
                if let Some(Span::Between { start, end }) = &extrude.span {
                    for limit in [start.as_ref(), end.as_ref()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            visit_selection(target, &mut f);
                        }
                    }
                }
            }
            FeatureOperation::Revolve(revolve) => {
                visit_selection(&revolve.profile, &mut f);
                if let Some(axis) = &revolve.axis {
                    visit_inputs(&axis.inputs, &mut f);
                }
                if let Some(Span::Between { start, end }) = &revolve.span {
                    for limit in [start.as_ref(), end.as_ref()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            visit_selection(target, &mut f);
                        }
                    }
                }
            }
            FeatureOperation::HelicalSweep(helical) => {
                if let HelicalSection::Profile(profile) = &helical.section {
                    visit_selection(profile, &mut f);
                }
                visit_inputs(&helical.helix.placement.inputs, &mut f);
            }
            FeatureOperation::Hole(hole) => {
                if let HolePositions::Points { points, .. } = &hole.positions {
                    visit_selection(points, &mut f);
                }
                if let Some(direction) = &hole.direction {
                    visit_inputs(&direction.inputs, &mut f);
                }
            }
            FeatureOperation::Pattern(pattern) => match &pattern.layout {
                PatternLayout::Linear(linear) => visit_linear(linear, &mut f),
                PatternLayout::Circular(circular) => visit_inputs(&circular.axis.inputs, &mut f),
                PatternLayout::Mirror(mirror) => visit_inputs(&mirror.plane.inputs, &mut f),
                PatternLayout::Scale(scale) => {
                    if let Locus::Point(point) = &scale.center {
                        visit_inputs(&point.inputs, &mut f);
                    }
                }
                PatternLayout::Composite(stages) => {
                    for stage in stages {
                        match stage {
                            CompositeStage::Linear(linear) => visit_linear(linear, &mut f),
                            CompositeStage::Circular(circular) => {
                                visit_inputs(&circular.axis.inputs, &mut f);
                            }
                            CompositeStage::Mirror(mirror) => {
                                visit_inputs(&mirror.plane.inputs, &mut f);
                            }
                            CompositeStage::Scale(scale) => {
                                if let Locus::Point(point) = &scale.center {
                                    visit_inputs(&point.inputs, &mut f);
                                }
                            }
                            CompositeStage::Native(_) => {}
                        }
                    }
                }
                _ => {}
            },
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
            FeatureOperation::Primitive(primitive) => {
                if let Some(placement) = &primitive.placement {
                    visit_inputs(&placement.inputs, &mut f);
                }
            }
            FeatureOperation::Patch(patch) => {
                if let PatchBounds::Profile(profile) = &patch.bounds {
                    visit_selection(profile, &mut f);
                }
            }
            FeatureOperation::Curve(curve) => match &curve.definition {
                CurveDefinition::Point(point) => visit_inputs(&point.inputs, &mut f),
                CurveDefinition::Constructed(constructed) => {
                    visit_inputs(&constructed.inputs, &mut f);
                }
                CurveDefinition::Polygon { placement, .. } => {
                    visit_inputs(&placement.inputs, &mut f);
                }
                CurveDefinition::Helix(helix) => visit_inputs(&helix.placement.inputs, &mut f),
                CurveDefinition::Intersection { first, second } => {
                    visit_selection(first, &mut f);
                    visit_selection(second, &mut f);
                }
                CurveDefinition::Projection { source, onto, .. } => {
                    visit_selection(source, &mut f);
                    visit_selection(onto, &mut f);
                }
                _ => {}
            },
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => {
                if let Some(source) = &link.source {
                    visit_selection(source, &mut f);
                }
            }
            _ => {}
        }
    }
    for sketch in &ir.design.sketches {
        if let SketchPlane::Placed(plane) = &sketch.plane {
            visit_inputs(&plane.inputs, &mut f);
        }
    }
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
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::design::selection::Witness;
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
) -> Option<cadmpeg_ir::design::selection::Witness> {
    use cadmpeg_ir::design::selection::Witness;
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
