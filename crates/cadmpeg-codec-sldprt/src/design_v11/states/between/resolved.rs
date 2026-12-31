// SPDX-License-Identifier: Apache-2.0
//! The records of a stored state that the picks of the next feature resolve
//! to (§5.8), joined by the `FACE_ID_2001` lists the picks store. Each list
//! that the partition stores on a face of the state names that face; a face of
//! merged faces is named by each of its lists.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NameKind, NativeNameValue};
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection, SelectionRule,
    SetSelection, Witness,
};
use cadmpeg_ir::design::walk::{Visit, VisitMut, Walk, WalkMut};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{EdgeId, FaceId, VertexId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds};
use serde_json::Value;

use crate::brep::attrib::NativeIdentity;
use crate::design_v11::break_corner::{Carrier, Corner};
use crate::design_v11::names::is_face_set_of_body;
use crate::resolved_features::hops::face_lists;
use crate::sole::{same_ends, sole};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

pub(super) struct StateLookup<'a> {
    state: &'a HeldState,
    identities: &'a [NativeIdentity<FaceId>],
    records: OnceCell<Records<'a>>,
}

impl<'a> StateLookup<'a> {
    pub(super) const fn new(
        state: &'a HeldState,
        identities: &'a [NativeIdentity<FaceId>],
    ) -> Self {
        Self {
            state,
            identities,
            records: OnceCell::new(),
        }
    }

    fn records(&self) -> &Records<'a> {
        self.records
            .get_or_init(|| Records::new(self.state, self.identities))
    }
}

struct Adjacency<'a> {
    edges: FastMap<&'a FaceId, Vec<&'a EdgeId>>,
    beside: FastMap<&'a EdgeId, Vec<&'a FaceId>>,
    around: OnceCell<FastMap<&'a VertexId, Vec<&'a FaceId>>>,
}

impl<'a> Adjacency<'a> {
    fn new(state: &'a HeldState, topology: &TopologyRecords<'a>) -> Self {
        let mut edges = FastMap::<_, Vec<_>>::default();
        let mut beside = FastMap::<_, Vec<_>>::default();
        for coedge in &state.records.coedges {
            let Some(face) = topology
                .loops(coedge.owner_loop.as_str())
                .map(|owner| &owner.face)
            else {
                continue;
            };
            edges.entry(face).or_default().push(&coedge.edge);
            beside.entry(&coedge.edge).or_default().push(face);
        }
        Self {
            edges,
            beside,
            around: OnceCell::new(),
        }
    }

    fn around(
        &self,
        state: &'a HeldState,
        topology: &TopologyRecords<'a>,
    ) -> &FastMap<&'a VertexId, Vec<&'a FaceId>> {
        self.around.get_or_init(|| {
            let mut around = FastMap::<_, Vec<_>>::default();
            for coedge in &state.records.coedges {
                let Some(face) = topology
                    .loops(coedge.owner_loop.as_str())
                    .map(|owner| &owner.face)
                else {
                    continue;
                };
                for vertex in topology
                    .edges(coedge.edge.as_str())
                    .into_iter()
                    .flat_map(Edge::vertices)
                {
                    let faces = around.entry(vertex).or_default();
                    if !faces.contains(&face) {
                        faces.push(face);
                    }
                }
            }
            around
        })
    }
}

struct Records<'a> {
    state: &'a HeldState,
    faces: FastMap<&'a [u32], Vec<&'a FaceId>>,
    adjacency: OnceCell<Adjacency<'a>>,
    topology: TopologyRecords<'a>,
}

impl<'a> Records<'a> {
    fn new(state: &'a HeldState, identities: &'a [NativeIdentity<FaceId>]) -> Self {
        let held = state
            .records
            .faces
            .iter()
            .map(|face| &face.id)
            .collect::<FastSet<_>>();
        let mut faces = FastMap::<&'a [u32], Vec<&'a FaceId>>::default();
        for identity in identities {
            if !held.contains(&identity.target) {
                continue;
            }
            let named = faces.entry(identity.values.as_slice()).or_default();
            if !named.contains(&&identity.target) {
                named.push(&identity.target);
            }
        }
        Self {
            state,
            faces,
            adjacency: OnceCell::new(),
            topology: TopologyRecords::new(&state.records),
        }
    }

    fn adjacency(&self) -> &Adjacency<'a> {
        self.adjacency
            .get_or_init(|| Adjacency::new(self.state, &self.topology))
    }

    fn around(&self) -> &FastMap<&'a VertexId, Vec<&'a FaceId>> {
        self.adjacency().around(self.state, &self.topology)
    }

    fn entity(&self, lists: &[&[i64]]) -> Option<EntityRef> {
        match lists {
            [list] => sole(self.faces(list).iter().copied())
                .cloned()
                .map(EntityRef::Face),
            [first, second, ends @ ..] => {
                let mut edges = self.between(self.faces(first), self.faces(second));
                match (edges.len(), ends) {
                    (2.., [end]) => {
                        let end = self.faces(end);
                        edges.retain(|edge| {
                            self.ends(edge).is_some_and(|ends| {
                                self.vertex_meets(&ends.start, end)
                                    || self.vertex_meets(&ends.end, end)
                            })
                        });
                    }
                    (2.., [start, end]) => {
                        let (start, end) = (self.faces(start), self.faces(end));
                        edges.retain(|edge| self.ends_at(edge, start, end));
                    }
                    _ => {}
                }
                sole(edges).cloned().map(EntityRef::Edge)
            }
            [] => None,
        }
    }

    fn faces(&self, list: &[i64]) -> &[&'a FaceId] {
        let mut stack = [0u32; 8];
        if list.len() <= stack.len() {
            for (slot, &value) in stack.iter_mut().zip(list) {
                let Ok(value) = u32::try_from(value) else {
                    return &[];
                };
                *slot = value;
            }
            return self
                .faces
                .get(&stack[..list.len()])
                .map_or(&[], Vec::as_slice);
        }
        let Some(values) = list
            .iter()
            .map(|&value| u32::try_from(value).ok())
            .collect::<Option<Vec<_>>>()
        else {
            return &[];
        };
        self.faces.get(values.as_slice()).map_or(&[], Vec::as_slice)
    }

    fn between(&self, first: &[&FaceId], second: &[&FaceId]) -> FastSet<&'a EdgeId> {
        let adjacency = self.adjacency();
        let lies = |edge: &&EdgeId| {
            adjacency.beside.get(edge).is_some_and(|faces| {
                let &[one, other] = faces.as_slice() else {
                    return false;
                };
                same_ends([first, second], [&one, &other], <[&FaceId]>::contains)
            })
        };
        first
            .iter()
            .filter_map(|face| adjacency.edges.get(face))
            .flatten()
            .copied()
            .filter(lies)
            .collect()
    }

    fn ends(&self, edge: &EdgeId) -> Option<&'a EdgeEnds> {
        self.topology.edges(edge.as_str())?.ends.as_ref()
    }

    fn vertex_meets(&self, vertex: &VertexId, faces: &[&FaceId]) -> bool {
        self.around()
            .get(vertex)
            .is_some_and(|around| faces.iter().any(|face| around.contains(face)))
    }

    fn ends_at(&self, edge: &EdgeId, first: &[&FaceId], second: &[&FaceId]) -> bool {
        let meets = |vertex: &VertexId, faces: &[&FaceId]| self.vertex_meets(vertex, faces);
        self.ends(edge)
            .is_some_and(|ends| same_ends([&ends.start, &ends.end], [first, second], meets))
    }

    fn corner(&self, edge: &EdgeId) -> Result<Option<Corner>, ResourceLimit> {
        let Some(&[first, second]) = self.adjacency().beside.get(edge).map(Vec::as_slice) else {
            return Ok(None);
        };
        let normal = |id: &FaceId| {
            let face = self.topology.faces(id.as_str())?;
            let surface = self.topology.surfaces(face.surface.as_str())?;
            match Carrier::of(surface.geometry.solved()?)? {
                Carrier::Plane { normal, .. } => Some(normal),
                Carrier::Cylinder { .. } => None,
            }
        };
        let (Some(first), Some(second)) = (normal(first), normal(second)) else {
            return Ok(None);
        };
        let Some(witness) = self.edge_witness(edge)? else {
            return Ok(None);
        };
        let [InlineCurve::Line(_)] = witness.curves.as_slice() else {
            return Ok(None);
        };
        Ok(witness
            .point
            .zip(witness.direction)
            .map(|(point, along)| Corner {
                point: point.get(),
                along: *along.as_raw(),
                normals: [first, second],
            }))
    }

    fn vertex(&self, lists: &[&[i64]]) -> Option<&'a VertexId> {
        let &[first, second, end] = lists else {
            return None;
        };
        let end = self.faces(end);
        let edges = self.between(self.faces(first), self.faces(second));
        let around = self.around();
        let vertices = edges
            .iter()
            .filter_map(|edge| self.ends(edge))
            .flat_map(|ends| [&ends.start, &ends.end])
            .filter(|vertex| {
                around
                    .get(vertex)
                    .is_some_and(|around| end.iter().any(|face| around.contains(face)))
            })
            .collect::<FastSet<_>>();
        sole(vertices)
    }

    fn vertex_point(&self, vertex: &VertexId) -> Option<FinitePoint3> {
        let vertex = self.topology.vertices(vertex.as_str())?;
        Some(self.topology.points(vertex.point.as_str())?.position())
    }

    fn edge_witness(&self, edge_id: &EdgeId) -> Result<Option<Witness>, ResourceLimit> {
        let Some(edge) = self.topology.edges(edge_id.as_str()) else {
            return Ok(None);
        };
        let endpoints = edge.ends.as_ref().and_then(|ends| {
            Some([
                self.vertex_point(&ends.start)?,
                self.vertex_point(&ends.end)?,
            ])
        });
        let curve = edge
            .curve()
            .and_then(|id| self.topology.curves(id.as_str()));
        let construction = curve
            .and_then(|curve| curve.geometry.procedural_construction())
            .and_then(|id| self.topology.procedural_curves(id.as_str()));
        let mut witness = Witness::of_edge(edge, curve, construction, endpoints)?;
        witness.curves = curve
            .and_then(|curve| curve.geometry.solved())
            .and_then(InlineCurve::from_solved)
            .into_iter()
            .collect();
        Ok((witness != Witness::default()).then_some(witness))
    }
}

pub(super) fn has_source_geometry(witness: &Witness) -> bool {
    !witness.curves.is_empty() || (witness.point.is_some() && witness.endpoints.is_some())
}

pub(super) struct Resolution {
    pub(super) resolved: Option<(FeatureOperation, Vec<FieldName>)>,
    pub(super) geometry_only: Option<(FeatureOperation, Vec<FieldName>)>,
    pub(super) blend_unavailable: Vec<&'static str>,
    pub(super) corners: Vec<Corner>,
}

#[cfg(test)]
pub(super) fn resolve_operation(
    ctx: &DecodeContext<'_>,
    operation: &FeatureOperation,
    state: &HeldState,
    identities: &[NativeIdentity<FaceId>],
) -> Result<Resolution, CodecError> {
    let lookup = StateLookup::new(state, identities);
    resolve_operation_in(ctx, operation, &lookup)
}

pub(super) fn resolve_operation_in(
    ctx: &DecodeContext<'_>,
    operation: &FeatureOperation,
    lookup: &StateLookup<'_>,
) -> Result<Resolution, CodecError> {
    let mut resolve = Resolve {
        lookup,
        wanted: Wanted::NamedEntity,
        stated: false,
        derived: false,
    };
    let mut resolution = Resolution {
        resolved: None,
        geometry_only: None,
        blend_unavailable: Vec::new(),
        corners: Vec::new(),
    };
    if let Some(corners) = broken_corners(operation) {
        let Some(corners) = resolve.corners(corners)? else {
            return Ok(resolution);
        };
        resolution.corners = corners;
    }
    let mut candidate = NeedsResolve(false);
    operation.walk(ctx, &mut candidate)?;
    if !candidate.0 {
        for pick in blend_picks(operation) {
            resolution
                .blend_unavailable
                .extend(resolve.unavailable(pick));
        }
        return Ok(resolution);
    }
    let stated = operation;
    let mut operation = operation.clone();
    let mut starts = chain_starts(&mut operation)
        .into_iter()
        .map(Option::take)
        .collect::<Vec<_>>();
    operation.walk_mut(ctx, &mut resolve)?;
    resolve.wanted = Wanted::Vertex;
    for start in starts.iter_mut().flatten() {
        resolve.selection(start)?;
    }
    for (place, start) in chain_starts(&mut operation).into_iter().zip(starts) {
        *place = start;
    }
    let mut derived = Vec::new();
    if resolve.derived {
        let value = json::to_value(&operation).map_err(CodecError::malformed)?;
        collect_paths(
            None,
            &value,
            "definition.operation",
            &mut derived,
            &|_, name, field| {
                let entity = field.get(0).and_then(|first| first.get("kind")?.as_str());
                name == "resolved" && matches!(entity, Some("edge" | "vertex"))
            },
        );
        operation.walk_mut(ctx, &mut EdgeWitnesses(resolve.records()))?;
    }
    for pick in blend_picks(&operation) {
        resolution
            .blend_unavailable
            .extend(resolve.unavailable(pick));
    }
    if resolve.stated {
        if resolve.derived {
            resolution.geometry_only = geometry_only(ctx, stated, &mut operation)?;
        }
        resolution.resolved = Some((operation, derived));
    }
    Ok(resolution)
}

struct NeedsResolve(bool);

impl<'a> Visit<'a> for NeedsResolve {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        if self.0 || selection.at != Anchor::Input {
            return Ok(());
        }
        let check = |members: &Members<Picked, O>| {
            members
                .as_slice()
                .iter()
                .any(|pick| pick.context.is_none() && stored_lists(pick).is_some())
        };
        self.0 = match &selection.picks {
            Picks::Named(named) => check(named),
            Picks::Rule { terms, .. } => terms
                .iter()
                .filter(|term| matches!(term.rule, SelectionRule::Explicit))
                .any(|term| check(&term.seeds)),
            Picks::Unread => false,
        };
        Ok(())
    }
}

/// Copies only added witness geometry onto the operation as it was stated.
fn geometry_only(
    ctx: &DecodeContext<'_>,
    stated: &FeatureOperation,
    resolved: &mut FeatureOperation,
) -> Result<Option<(FeatureOperation, Vec<FieldName>)>, CodecError> {
    #[derive(Default)]
    struct Witnesses(VecDeque<Option<Witness>>);

    impl VisitMut for Witnesses {
        fn selection<O: MemberOrder>(
            &mut self,
            selection: &mut Selection<O>,
        ) -> Result<(), CodecError> {
            each_member_if_changed(selection, |pick| {
                self.0.push_back(pick.witness.clone());
                Ok(None)
            })
        }
    }

    struct Geometry {
        witnesses: Witnesses,
        changed: bool,
    }

    impl VisitMut for Geometry {
        fn selection<O: MemberOrder>(
            &mut self,
            selection: &mut Selection<O>,
        ) -> Result<(), CodecError> {
            each_member_if_changed(selection, |pick| {
                let witness = self.witnesses.0.pop_front().ok_or_else(|| {
                    CodecError::malformed("resolved selection differs from the stated selection")
                })?;
                if pick.witness.is_none() && witness.is_some() {
                    let mut updated = pick.clone();
                    updated.witness = witness;
                    self.changed = true;
                    return Ok(Some(updated));
                }
                Ok(None)
            })
        }
    }

    let mut witnesses = Witnesses::default();
    resolved.walk_mut(ctx, &mut witnesses)?;
    let mut geometry = Geometry {
        witnesses,
        changed: false,
    };
    let mut operation = stated.clone();
    operation.walk_mut(ctx, &mut geometry)?;
    if !geometry.witnesses.0.is_empty() {
        return Err(CodecError::malformed(
            "resolved selection differs from the stated selection",
        ));
    }
    if !geometry.changed {
        return Ok(None);
    }
    let before = json::to_value(stated).map_err(CodecError::malformed)?;
    let after = json::to_value(&operation).map_err(CodecError::malformed)?;
    let mut derived = Vec::new();
    collect_paths(
        Some(&before),
        &after,
        "definition.operation",
        &mut derived,
        &|before, name, _| name == "witness" && before.is_some_and(|b| b.get(name).is_none()),
    );
    Ok(Some((operation, derived)))
}

fn collect_paths(
    before: Option<&Value>,
    after: &Value,
    at: &str,
    paths: &mut Vec<FieldName>,
    matches: &impl Fn(Option<&Value>, &str, &Value) -> bool,
) {
    match after {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_paths(
                    before.map(|b| &b[index]),
                    item,
                    &format!("{at}.{index}"),
                    paths,
                    matches,
                );
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                let path = format!("{at}.{name}");
                if matches(before, name, field) {
                    paths.extend(FieldName::try_from(path));
                } else {
                    collect_paths(before.map(|b| &b[name]), field, &path, paths, matches);
                }
            }
        }
        _ => {}
    }
}

/// The corner selection of a break corner.
fn broken_corners(operation: &FeatureOperation) -> Option<&SetSelection> {
    let FeatureOperation::SheetMetal(sheet) = operation else {
        return None;
    };
    match &sheet.kind {
        SheetMetalKind::BreakCorner { corners, .. } => Some(corners),
        _ => None,
    }
}

/// The vertex selections at which the radii of a variable fillet start.
fn chain_starts(operation: &mut FeatureOperation) -> Vec<&mut Option<SetSelection>> {
    let FeatureOperation::Fillet(fillet) = operation else {
        return Vec::new();
    };
    fillet
        .sets
        .iter_mut()
        .filter_map(|set| match set {
            FilletSet::Edges { section, .. } => match &mut section.size {
                Some(FilletSize::Variable(stations)) => Some(&mut stations.chain_start),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The picks by generated identity of the edges that a fillet or a chamfer
/// blends.
pub(super) fn blend_picks(operation: &FeatureOperation) -> Vec<&Picked> {
    fn explicit<'a, O: MemberOrder>(selection: &'a Selection<O>, picks: &mut Vec<&'a Picked>) {
        match &selection.picks {
            Picks::Named(members) => picks.extend(members.as_slice()),
            Picks::Rule { terms, .. } => picks.extend(
                terms
                    .iter()
                    .filter(|term| matches!(term.rule, SelectionRule::Explicit))
                    .flat_map(|term| term.seeds.as_slice()),
            ),
            Picks::Unread => {}
        }
    }
    let mut picks = Vec::new();
    match operation {
        FeatureOperation::Fillet(fillet) => {
            for set in &fillet.sets {
                if let FilletSet::Edges { edges, .. } = set {
                    explicit(edges, &mut picks);
                }
            }
        }
        FeatureOperation::Chamfer(chamfer) => {
            for set in &chamfer.sets {
                explicit(&set.edges, &mut picks);
            }
        }
        _ => {}
    }
    picks.retain(|pick| matches!(pick.target, PickTarget::Entity(_)));
    picks
}

/// States the source geometry of each resolved edge whose pick states none.
struct EdgeWitnesses<'a, 'b>(&'a Records<'b>);

impl VisitMut for EdgeWitnesses<'_, '_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        each_member_if_changed(selection, |pick| {
            if let (Some([EntityRef::Edge(edge)]), None) = (pick.resolved.as_deref(), &pick.witness)
            {
                if let Some(witness) = self.0.edge_witness(edge)? {
                    let mut updated = pick.clone();
                    updated.witness = Some(witness);
                    return Ok(Some(updated));
                }
            }
            Ok(None)
        })
    }
}

/// Changes, with `change`, each pick of `selection` that names one entity of
/// the state the feature reads, cloning the slice only when a pick changes.
fn each_member_if_changed<O: MemberOrder>(
    selection: &mut Selection<O>,
    mut change: impl FnMut(&Picked) -> Result<Option<Picked>, CodecError>,
) -> Result<(), CodecError> {
    let mut members = |members: &mut Members<Picked, O>| -> Result<(), CodecError> {
        let mut owned: Option<Vec<Picked>> = None;
        for (index, pick) in members.as_slice().iter().enumerate() {
            if pick.context.is_some() {
                continue;
            }
            if let Some(updated) = change(pick)? {
                let picks = owned.get_or_insert_with(|| members.as_slice().to_vec());
                picks[index] = updated;
            }
        }
        if let Some(picks) = owned {
            if let Ok(changed) = Members::new(picks) {
                *members = changed;
            }
        }
        Ok(())
    };
    if selection.at != Anchor::Input {
        return Ok(());
    }
    match &mut selection.picks {
        Picks::Named(named) => members(named),
        Picks::Rule { terms, .. } => terms
            .iter_mut()
            .filter(|term| matches!(term.rule, SelectionRule::Explicit))
            .try_for_each(|term| members(&mut term.seeds)),
        Picks::Unread => Ok(()),
    }
}

/// What the face lists of a pick stand for where its target states no kind.
enum Wanted {
    /// The face of one list, or the edge between the faces of two.
    NamedEntity,
    /// The vertex where the faces of three lists meet.
    Vertex,
}

struct Resolve<'a, 'l> {
    lookup: &'l StateLookup<'a>,
    wanted: Wanted,
    /// Whether a pick resolved.
    stated: bool,
    /// Whether a pick resolved to an edge or a vertex.
    derived: bool,
}

impl VisitMut for Resolve<'_, '_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        each_member_if_changed(selection, |pick| {
            let Some(entity) = self.entity(pick) else {
                return Ok(None);
            };
            self.stated = true;
            self.derived |= matches!(entity, EntityRef::Edge(_) | EntityRef::Vertex(_));
            let mut updated = pick.clone();
            updated.resolved = Some(vec![entity]);
            Ok(Some(updated))
        })
    }
}

/// The `FACE_ID_2001` lists that `pick` stores.
fn stored_lists(pick: &Picked) -> Option<Vec<&[i64]>> {
    let NativeNameValue::Integers(values) = &pick.native.as_ref()?.value else {
        return None;
    };
    face_lists(values)
}

impl<'a> Resolve<'a, '_> {
    fn records(&self) -> &Records<'a> {
        self.lookup.records()
    }

    /// The one entity of the state that `pick` names, of a kind that the name
    /// it targets derives.
    fn entity(&self, pick: &Picked) -> Option<EntityRef> {
        let lists = stored_lists(pick)?;
        let kinds = match &pick.target {
            PickTarget::Entity(name) => {
                if matches!(lists.as_slice(), [list] if is_face_set_of_body(name, list)) {
                    return None;
                }
                name.kinds()
            }
            _ => BTreeSet::new(),
        };
        if matches!(self.wanted, Wanted::Vertex) || kinds.contains(&NameKind::Vertex) {
            let vertex = self.records().vertex(&lists)?;
            return Some(EntityRef::Vertex(vertex.clone()));
        }
        let entity = self.records().entity(&lists)?;
        let kind = match &entity {
            EntityRef::Face(_) => NameKind::Face,
            _ => NameKind::Edge,
        };
        (kinds.is_empty() || kinds.contains(&kind)).then_some(entity)
    }

    /// Why the state gives no source geometry of the edge that `pick` names.
    fn unavailable(&self, pick: &Picked) -> Option<&'static str> {
        if pick.witness.as_ref().is_some_and(has_source_geometry) {
            return None;
        }
        match pick.resolved.as_deref() {
            None => Some(self.diagnose_unresolved(pick)),
            Some([EntityRef::Edge(edge)]) => pick
                .witness
                .as_ref()
                .is_none_or(|witness| !has_source_geometry(witness))
                .then(|| self.diagnose_edge_witness(edge)),
            Some(_) => Some("the pick resolves to an entity that is not an edge"),
        }
    }

    fn diagnose_unresolved(&self, pick: &Picked) -> &'static str {
        let lists = stored_lists(pick).unwrap_or_default();
        let [first, second, ends @ ..] = lists.as_slice() else {
            return "the pick carries no face-list identity";
        };
        let records = self.records();
        let (first_faces, second_faces) = (records.faces(first), records.faces(second));
        if first_faces.is_empty() || second_faces.is_empty() {
            return "a bounding face is not in the stored input state";
        }
        let edges = records.between(first_faces, second_faces);
        if edges.is_empty() {
            return "no edge lies between the bounding faces in the stored input state";
        }
        if ends.is_empty() {
            return "multiple edges lie between the bounding faces without end faces";
        }
        "the end faces do not select one edge in the stored input state"
    }

    fn diagnose_edge_witness(&self, edge_id: &EdgeId) -> &'static str {
        let records = self.records();
        let Some(edge) = records.topology.edges(edge_id.as_str()) else {
            return "the resolved edge is not in the stored input state";
        };
        let curve_id = match &edge.carrier {
            EdgeCarrier::Bounded(curve_id, _) | EdgeCarrier::Curve(curve_id) => curve_id,
            EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => {
                return "the resolved edge carries no curve";
            }
        };
        let Some(curve) = records.topology.curves(curve_id.as_str()) else {
            return "the resolved edge's carrier curve is not in the stored input state";
        };
        if curve.geometry.solved().is_none() {
            return "the resolved edge's carrier curve is unsolved";
        }
        "the resolved edge has no inline curve or midpoint"
    }

    /// The corner edges that `selection` picks, each the one edge between its
    /// two bounding faces; `None` where a pick names no such edge, and empty
    /// where an edge is not a straight edge between plane faces.
    fn corners(&self, selection: &SetSelection) -> Result<Option<Vec<Corner>>, ResourceLimit> {
        let Picks::Named(members) = &selection.picks else {
            return Ok(None);
        };
        let records = self.records();
        let mut corners = Vec::new();
        for pick in members.as_slice() {
            let lists = stored_lists(pick).unwrap_or_default();
            let Some(EntityRef::Edge(edge)) = records.entity(&lists) else {
                return Ok(None);
            };
            corners.push(records.corner(&edge)?);
        }
        Ok(Some(
            corners
                .into_iter()
                .collect::<Option<_>>()
                .unwrap_or_default(),
        ))
    }
}

#[cfg(test)]
mod tests;
