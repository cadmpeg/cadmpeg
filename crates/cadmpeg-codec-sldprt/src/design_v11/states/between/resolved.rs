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
use cadmpeg_ir::design::walk::{VisitMut, WalkMut};
use cadmpeg_ir::geometry::{Curve, InlineCurve};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, PointId, VertexId};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Vertex};
use cadmpeg_ir::units::FinitePoint3;
use serde_json::Value;

use crate::brep::attrib::NativeIdentity;
use crate::design_v11::break_corner::{Carrier, Corner};
use crate::design_v11::names::is_face_set_of_body;
use crate::resolved_features::hops::face_lists;

struct Records<'a> {
    faces: HashMap<Vec<i64>, Vec<&'a FaceId>>,
    edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    beside: HashMap<&'a EdgeId, Vec<&'a FaceId>>,
    ends: HashMap<&'a EdgeId, &'a EdgeEnds>,
    around: HashMap<&'a VertexId, HashSet<&'a FaceId>>,
    edge_by_id: HashMap<&'a EdgeId, &'a Edge>,
    curves: HashMap<&'a CurveId, &'a Curve>,
    vertices: HashMap<&'a VertexId, &'a Vertex>,
    points: HashMap<&'a PointId, FinitePoint3>,
}

impl<'a> Records<'a> {
    fn new(state: &'a HeldState, identities: &'a [NativeIdentity<FaceId>]) -> Self {
        let held = state
            .records
            .faces
            .iter()
            .map(|face| &face.id)
            .collect::<HashSet<_>>();
        let mut faces = HashMap::<_, Vec<_>>::new();
        for identity in identities {
            if !held.contains(&identity.target) {
                continue;
            }
            let list = identity.values.iter().copied().map(i64::from).collect();
            let named: &mut Vec<_> = faces.entry(list).or_default();
            if !named.contains(&&identity.target) {
                named.push(&identity.target);
            }
        }
        let loops = state
            .records
            .loops
            .iter()
            .map(|record| (&record.id, &record.face))
            .collect::<HashMap<_, _>>();
        let ends = state
            .records
            .edges
            .iter()
            .filter_map(|edge| Some((&edge.id, edge.ends.as_ref()?)))
            .collect::<HashMap<_, _>>();
        let edge_by_id = state
            .records
            .edges
            .iter()
            .map(|edge| (&edge.id, edge))
            .collect::<HashMap<_, _>>();
        let curves = state
            .records
            .curves
            .iter()
            .map(|curve| (&curve.id, curve))
            .collect::<HashMap<_, _>>();
        let vertices = state
            .records
            .vertices
            .iter()
            .map(|vertex| (&vertex.id, vertex))
            .collect::<HashMap<_, _>>();
        let points = state
            .records
            .points
            .iter()
            .map(|point| (&point.id, point.position()))
            .collect::<HashMap<_, _>>();
        let mut edges = HashMap::<_, Vec<_>>::new();
        let mut beside = HashMap::<_, Vec<_>>::new();
        let mut around = HashMap::<_, HashSet<_>>::new();
        for coedge in &state.records.coedges {
            let Some(&face) = loops.get(&coedge.owner_loop) else {
                continue;
            };
            edges.entry(face).or_default().push(&coedge.edge);
            beside.entry(&coedge.edge).or_default().push(face);
            for vertex in ends
                .get(&coedge.edge)
                .into_iter()
                .flat_map(|ends| [&ends.start, &ends.end])
            {
                around.entry(vertex).or_default().insert(face);
            }
        }
        Self {
            faces,
            edges,
            beside,
            ends,
            around,
            edge_by_id,
            curves,
            vertices,
            points,
        }
    }

    fn entity(&self, lists: &[&[i64]]) -> Option<EntityRef> {
        match lists {
            [list] => one(self.faces(list).iter().copied())
                .cloned()
                .map(EntityRef::Face),
            [first, second, ends @ ..] => {
                let mut edges = self.between(self.faces(first), self.faces(second));
                if let (2.., [start, end]) = (edges.len(), ends) {
                    let (start, end) = (self.faces(start), self.faces(end));
                    edges.retain(|edge| self.ends_at(edge, start, end));
                }
                one(edges.into_iter()).cloned().map(EntityRef::Edge)
            }
            [] => None,
        }
    }

    fn faces(&self, list: &[i64]) -> &[&'a FaceId] {
        self.faces.get(list).map_or(&[], Vec::as_slice)
    }

    fn between(&self, first: &[&FaceId], second: &[&FaceId]) -> HashSet<&'a EdgeId> {
        let lies = |edge: &&EdgeId| {
            self.beside.get(edge).is_some_and(|faces| {
                let &[one, other] = faces.as_slice() else {
                    return false;
                };
                first.contains(&one) && second.contains(&other)
                    || first.contains(&other) && second.contains(&one)
            })
        };
        first
            .iter()
            .filter_map(|face| self.edges.get(face))
            .flatten()
            .copied()
            .filter(lies)
            .collect()
    }

    fn ends_at(&self, edge: &EdgeId, first: &[&FaceId], second: &[&FaceId]) -> bool {
        let meets = |vertex: &VertexId, faces: &[&FaceId]| {
            self.around
                .get(vertex)
                .is_some_and(|around| faces.iter().any(|face| around.contains(face)))
        };
        self.ends.get(edge).is_some_and(|ends| {
            let (start, end) = (&ends.start, &ends.end);
            meets(start, first) && meets(end, second) || meets(start, second) && meets(end, first)
        })
    }

    fn corner(&self, state: &HeldState, edge: &EdgeId) -> Result<Option<Corner>, ResourceLimit> {
        let Some(&[first, second]) = self.beside.get(edge).map(Vec::as_slice) else {
            return Ok(None);
        };
        let normal = |id: &FaceId| {
            let face = state.records.faces.iter().find(|face| &face.id == id)?;
            let mut surfaces = state.records.surfaces.iter();
            let surface = surfaces.find(|surface| surface.id == face.surface)?;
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
        let vertices = edges
            .iter()
            .filter_map(|edge| self.ends.get(edge))
            .flat_map(|ends| [&ends.start, &ends.end])
            .filter(|vertex| {
                self.around
                    .get(vertex)
                    .is_some_and(|around| end.iter().any(|face| around.contains(face)))
            })
            .collect::<HashSet<_>>();
        one(vertices.into_iter())
    }

    fn vertex_point(&self, vertex: &VertexId) -> Option<FinitePoint3> {
        let point_id = &self.vertices.get(vertex)?.point;
        self.points.get(point_id).copied()
    }

    fn edge_witness(&self, edge_id: &EdgeId) -> Result<Option<Witness>, ResourceLimit> {
        let Some(edge) = self.edge_by_id.get(edge_id) else {
            return Ok(None);
        };
        let endpoints = edge.ends.as_ref().and_then(|ends| {
            Some([
                self.vertex_point(&ends.start)?,
                self.vertex_point(&ends.end)?,
            ])
        });
        let curve = edge.curve().and_then(|id| self.curves.get(id).copied());
        let mut witness = Witness::of_edge(edge, curve, endpoints)?;
        witness.curves = curve
            .and_then(|curve| curve.geometry.solved())
            .and_then(InlineCurve::from_solved)
            .into_iter()
            .collect();
        Ok((witness != Witness::default()).then_some(witness))
    }
}

fn one<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    items.next().filter(|_| items.next().is_none())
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

pub(super) fn resolve_operation(
    ctx: &DecodeContext<'_>,
    operation: &FeatureOperation,
    state: &HeldState,
    identities: &[NativeIdentity<FaceId>],
) -> Result<Resolution, CodecError> {
    let mut resolve = Resolve {
        state,
        identities,
        records: OnceCell::new(),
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
        derived_paths(&value, "definition.operation", &mut derived);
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
            each_member(selection, |pick| {
                self.0.push_back(pick.witness.clone());
                Ok(())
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
            each_member(selection, |pick| {
                let witness = self.witnesses.0.pop_front().ok_or_else(|| {
                    CodecError::malformed("resolved selection differs from the stated selection")
                })?;
                if pick.witness.is_none() && witness.is_some() {
                    pick.witness = witness;
                    self.changed = true;
                }
                Ok(())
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
    witness_paths(&before, &after, "definition.operation", &mut derived);
    Ok(Some((operation, derived)))
}

fn witness_paths(before: &Value, after: &Value, at: &str, paths: &mut Vec<FieldName>) {
    match after {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                witness_paths(&before[index], item, &format!("{at}.{index}"), paths);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                let path = format!("{at}.{name}");
                if name == "witness" && before.get(name).is_none() {
                    paths.extend(FieldName::try_from(path));
                } else {
                    witness_paths(&before[name], field, &path, paths);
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

/// The explicit edge picks that a fillet or a chamfer blends.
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
    picks.retain(|pick| {
        matches!(
            pick.target,
            PickTarget::Entity(_) | PickTarget::Native { .. }
        )
    });
    picks
}

/// The paths below `at` of the `resolved` fields of `value` that name an edge
/// or a vertex. The state stores no name of its own for either.
fn derived_paths(value: &Value, at: &str, paths: &mut Vec<FieldName>) {
    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                derived_paths(item, &format!("{at}.{index}"), paths);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                let path = format!("{at}.{name}");
                let entity = field.get(0).and_then(|first| first.get("kind")?.as_str());
                if name == "resolved" && matches!(entity, Some("edge" | "vertex")) {
                    paths.extend(FieldName::try_from(path));
                } else {
                    derived_paths(field, &path, paths);
                }
            }
        }
        _ => {}
    }
}

/// States the source geometry of each resolved edge whose pick states none.
struct EdgeWitnesses<'a, 'b>(&'a Records<'b>);

impl VisitMut for EdgeWitnesses<'_, '_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        each_member(selection, |pick| {
            if let (Some([EntityRef::Edge(edge)]), None) = (pick.resolved.as_deref(), &pick.witness)
            {
                pick.witness = self.0.edge_witness(edge)?;
            }
            Ok(())
        })
    }
}

/// Changes, with `change`, each pick of `selection` that names one entity of
/// the state the feature reads.
fn each_member<O: MemberOrder>(
    selection: &mut Selection<O>,
    mut change: impl FnMut(&mut Picked) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let mut members = |members: &mut Members<Picked, O>| -> Result<(), CodecError> {
        let mut picks = members.as_slice().to_vec();
        for pick in picks.iter_mut().filter(|pick| pick.context.is_none()) {
            change(pick)?;
        }
        if let Ok(changed) = Members::new(picks) {
            *members = changed;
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

struct Resolve<'a> {
    state: &'a HeldState,
    identities: &'a [NativeIdentity<FaceId>],
    records: OnceCell<Records<'a>>,
    wanted: Wanted,
    /// Whether a pick resolved.
    stated: bool,
    /// Whether a pick resolved to an edge or a vertex.
    derived: bool,
}

impl VisitMut for Resolve<'_> {
    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        each_member(selection, |pick| {
            if let Some(entity) = self.entity(pick) {
                self.stated = true;
                self.derived |= matches!(entity, EntityRef::Edge(_) | EntityRef::Vertex(_));
                pick.resolved = Some(vec![entity]);
            }
            Ok(())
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

impl<'a> Resolve<'a> {
    fn records(&self) -> &Records<'a> {
        self.records
            .get_or_init(|| Records::new(self.state, self.identities))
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
            Some([EntityRef::Edge(edge)]) => {
                (!pick.witness.as_ref().is_some_and(has_source_geometry))
                    .then(|| self.diagnose_edge_witness(edge))
            }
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
        if ends.len() < 2 {
            return "multiple edges lie between the bounding faces without end faces";
        }
        "the end faces do not select one edge in the stored input state"
    }

    fn diagnose_edge_witness(&self, edge_id: &EdgeId) -> &'static str {
        let records = self.records();
        let Some(edge) = records.edge_by_id.get(edge_id) else {
            return "the resolved edge is not in the stored input state";
        };
        let curve_id = match &edge.carrier {
            EdgeCarrier::Bounded(curve_id, _) | EdgeCarrier::Curve(curve_id) => curve_id,
            EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => {
                return "the resolved edge carries no curve";
            }
        };
        let Some(curve) = records.curves.get(curve_id).copied() else {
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
            let [first, second, ..] = lists.as_slice() else {
                return Ok(None);
            };
            let edges = records.between(records.faces(first), records.faces(second));
            let Some(edge) = one(edges.into_iter()) else {
                return Ok(None);
            };
            corners.push(records.corner(self.state, edge)?);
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
