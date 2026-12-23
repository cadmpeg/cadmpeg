// SPDX-License-Identifier: Apache-2.0
//! The records of a stored state that the picks of the next feature resolve
//! to (§5.8), joined by the `FACE_ID_2001` lists the picks store. Each list
//! that the partition stores on a face of the state names that face; a face of
//! merged faces is named by each of its lists.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::annotations::FieldName;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind, InputReference};
use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::body::{SplitMode, SplitTool};
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize, RoundSide, Stations};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Span};
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::ops::surface::PatchBounds;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point_solved, curve_tangent};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::{Curve, InlineCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, PointId, VertexId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Vertex};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::brep::attrib::NativeIdentity;
use crate::design_v11::break_corner::{Carrier, Corner};
use crate::resolved_features::hops::face_lists;

/// The faces and edges of a state, by the lists of its faces.
struct Records<'a> {
    faces: HashMap<Vec<i64>, Vec<&'a FaceId>>,
    /// The edges of each face.
    edges: HashMap<&'a FaceId, Vec<&'a EdgeId>>,
    /// The face of each coedge of an edge.
    beside: HashMap<&'a EdgeId, Vec<&'a FaceId>>,
    ends: HashMap<&'a EdgeId, &'a EdgeEnds>,
    /// The faces of the edges that end at a vertex.
    around: HashMap<&'a VertexId, HashSet<&'a FaceId>>,
    edge_by_id: HashMap<&'a EdgeId, &'a Edge>,
    curves: HashMap<&'a CurveId, &'a Curve>,
    vertices: HashMap<&'a VertexId, &'a Vertex>,
    points: HashMap<&'a PointId, FinitePoint3>,
}

impl<'a> Records<'a> {
    /// `identities` are the `FACE_ID_2001` lists that the partition of
    /// `state` stores, one entry for each list of a face.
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

    /// The one face or edge that `lists` name: a face by its list, an edge by
    /// the lists of the two faces beside it and, where several edges lie
    /// between them, of the two at its ends.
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

    /// The edges between a face of `first` and a face of `second`.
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

    /// Whether `edge` ends at a face of `first` and at a face of `second`.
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

    /// The straight edge `edge` between two plane faces of `state`.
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

    /// The one vertex that `lists` name: the end, at a face of the third, of
    /// the edges between a face of the first and a face of the second.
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

    /// Source edge geometry (curve, endpoints, interior point, and tangent direction)
    /// for `edge_id` in this state.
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
        let (curve_id, bounded_interval) = match &edge.carrier {
            EdgeCarrier::Bounded(curve_id, interval) => {
                (Some(curve_id), Some(interval.endpoints()))
            }
            EdgeCarrier::Curve(curve_id) => (Some(curve_id), None),
            EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => (None, None),
        };
        let curve = curve_id.and_then(|id| self.curves.get(id).copied());
        let solved = curve.and_then(|record| record.geometry.solved());
        let closed_vertex = edge
            .ends
            .as_ref()
            .is_some_and(|ends| ends.start == ends.end);
        let interval = bounded_interval.or_else(|| {
            (edge.ends.is_none() || closed_vertex)
                .then(|| {
                    solved?
                        .closed_traversal_range()
                        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
                })
                .flatten()
        });
        let mut point = None;
        let mut direction = None;
        if let (Some(curve_rec), Some(solved_geom), Some([start, end])) = (curve, solved, interval)
        {
            if start < end {
                let mid = start.midpoint(end);
                point = finite_or_refusal(curve_point_solved(
                    EvaluationAdmission::Standard,
                    solved_geom,
                    mid,
                ))?;
                direction = finite_or_refusal(curve_tangent(
                    EvaluationAdmission::Standard,
                    &curve_rec.geometry,
                    mid,
                ))?
                .and_then(UnitVector3::normalized_nonzero);
            }
        }
        if point.is_none() {
            if let Some([p0, p1]) = endpoints {
                if p0 != p1 && solved.is_some_and(is_line_geometry) {
                    let a = p0.get();
                    let b = p1.get();
                    point = FinitePoint3::new(Point3::new(
                        a.x.midpoint(b.x),
                        a.y.midpoint(b.y),
                        a.z.midpoint(b.z),
                    ));
                    if direction.is_none() {
                        direction =
                            UnitVector3::normalized(Vector3::new(b.x - a.x, b.y - a.y, b.z - a.z));
                    }
                }
            }
        }
        let curves = solved
            .and_then(solved_curve_to_inline)
            .into_iter()
            .collect::<Vec<_>>();
        let witness = Witness {
            point,
            direction,
            endpoints,
            curves,
            ..Witness::default()
        };
        Ok((witness.point.is_some()
            || witness.direction.is_some()
            || witness.endpoints.is_some()
            || !witness.curves.is_empty())
        .then_some(witness))
    }
}

fn is_line_geometry(mut geometry: &SolvedCurveGeometry) -> bool {
    while let SolvedCurveGeometry::Transformed(placed) = geometry {
        geometry = placed.basis();
    }
    matches!(geometry, SolvedCurveGeometry::Line(_))
}

fn solved_curve_to_inline(curve: &SolvedCurveGeometry) -> Option<InlineCurve> {
    match curve {
        SolvedCurveGeometry::Line(c) => Some(InlineCurve::Line(*c)),
        SolvedCurveGeometry::Circle(c) => Some(InlineCurve::Circle(*c)),
        SolvedCurveGeometry::Ellipse(c) => Some(InlineCurve::Ellipse(*c)),
        SolvedCurveGeometry::Parabola(c) => Some(InlineCurve::Parabola(*c)),
        SolvedCurveGeometry::Hyperbola(c) => Some(InlineCurve::Hyperbola(*c)),
        SolvedCurveGeometry::Nurbs(c) => Some(InlineCurve::Nurbs(c.clone())),
        SolvedCurveGeometry::Polyline(c) => Some(InlineCurve::Polyline(c.clone())),
        SolvedCurveGeometry::Transformed(placed) => Some(InlineCurve::Transformed {
            basis: Box::new(solved_curve_to_inline(placed.basis())?),
            transform: *placed.transform(),
        }),
        SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => None,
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
    pub(super) blend_unavailable: Vec<&'static str>,
    /// The corner edges of a break corner between two plane faces of `state`,
    /// one for each pick; empty where a pick joins no such edge.
    pub(super) corners: Vec<Corner>,
}

/// `operation` with the records of `state`, the state it reads, that its picks
/// resolve to, and the paths of the `resolved` fields that are derived.
/// `identities` are the `FACE_ID_2001` lists of the faces of `state`.
pub(super) fn resolve_operation(
    operation: &FeatureOperation,
    state: &HeldState,
    identities: &[NativeIdentity<FaceId>],
) -> Result<Resolution, ResourceLimit> {
    let mut operation = operation.clone();
    let mut resolve = Resolve {
        state,
        identities,
        records: OnceCell::new(),
        stated: false,
        derived: Vec::new(),
        blend_unavailable: Vec::new(),
        corners: Vec::new(),
    };
    resolve.operation(&mut operation)?;
    Ok(Resolution {
        resolved: resolve.stated.then_some((operation, resolve.derived)),
        blend_unavailable: resolve.blend_unavailable,
        corners: resolve.corners,
    })
}

struct Resolve<'a> {
    state: &'a HeldState,
    identities: &'a [NativeIdentity<FaceId>],
    records: OnceCell<Records<'a>>,
    stated: bool,
    derived: Vec<FieldName>,
    blend_unavailable: Vec<&'static str>,
    corners: Vec<Corner>,
}

impl Resolve<'_> {
    fn resolved_entity(
        &self,
        pick: &Picked,
    ) -> Result<Option<(EntityRef, Option<Witness>)>, ResourceLimit> {
        let Some(NativeNameValue::Integers(values)) =
            pick.native.as_ref().map(|native| &native.value)
        else {
            return Ok(None);
        };
        let Some(lists) = face_lists(values) else {
            return Ok(None);
        };
        let records = self
            .records
            .get_or_init(|| Records::new(self.state, self.identities));
        let Some(entity) = records.entity(&lists) else {
            return Ok(None);
        };
        let witness = match &entity {
            EntityRef::Edge(edge_id) => records.edge_witness(edge_id)?,
            _ => None,
        };
        Ok(Some((entity, witness)))
    }

    fn diagnose_unresolved(&self, pick: &Picked) -> &'static str {
        let Some(NativeNameValue::Integers(values)) =
            pick.native.as_ref().map(|native| &native.value)
        else {
            return "the pick carries no face-list identity";
        };
        let Some(lists) = face_lists(values) else {
            return "the pick carries no face-list identity";
        };
        let [first, second, ends @ ..] = lists.as_slice() else {
            return "the pick carries no face-list identity";
        };
        let records = self
            .records
            .get_or_init(|| Records::new(self.state, self.identities));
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
        let records = self
            .records
            .get_or_init(|| Records::new(self.state, self.identities));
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

    /// Resolve the picks of `selection`, the field `at` of the operation.
    fn picks<O: MemberOrder>(
        &mut self,
        at: &str,
        selection: &mut Selection<O>,
    ) -> Result<(), ResourceLimit> {
        self.picks_with_blend(at, selection, false)
    }

    fn picks_with_blend<O: MemberOrder>(
        &mut self,
        at: &str,
        selection: &mut Selection<O>,
        blend: bool,
    ) -> Result<(), ResourceLimit> {
        let Picks::Named(members) = &mut selection.picks else {
            return Ok(());
        };
        let mut picks = members.as_slice().to_vec();
        let mut derived = Vec::new();
        for (index, pick) in picks.iter_mut().enumerate() {
            let generated = matches!(pick.target, PickTarget::Entity(_));
            let Some((entity, witness)) = self.resolved_entity(pick)? else {
                if blend && generated {
                    self.blend_unavailable.push(self.diagnose_unresolved(pick));
                }
                continue;
            };
            if matches!(entity, EntityRef::Edge(_)) {
                let path = format!("definition.operation.value.{at}.picks.value.{index}.resolved");
                derived.extend(FieldName::try_from(path));
                if pick.witness.is_none() {
                    pick.witness = witness;
                }
                if blend && generated && !pick.witness.as_ref().is_some_and(has_source_geometry) {
                    if let EntityRef::Edge(edge_id) = &entity {
                        self.blend_unavailable
                            .push(self.diagnose_edge_witness(edge_id));
                    }
                }
            } else if blend && generated {
                self.blend_unavailable
                    .push("the pick resolves to an entity that is not an edge");
            }
            pick.resolved = Some(vec![entity]);
            self.stated = true;
        }
        if let Ok(picks) = Members::new(picks) {
            *members = picks;
            self.derived.append(&mut derived);
        }
        Ok(())
    }

    /// Resolve the corner edges of a break corner, all of them or none: each
    /// is the one edge that lies between its two bounding faces.
    fn corners<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), ResourceLimit> {
        let Picks::Named(members) = &selection.picks else {
            return Ok(());
        };
        let records = self
            .records
            .get_or_init(|| Records::new(self.state, self.identities));
        let mut corners = Vec::new();
        for pick in members.as_slice() {
            let Some(NativeNameValue::Integers(values)) =
                pick.native.as_ref().map(|native| &native.value)
            else {
                return Ok(());
            };
            let Some(lists) = face_lists(values) else {
                return Ok(());
            };
            let [first, second, ..] = lists.as_slice() else {
                return Ok(());
            };
            let Some(edge) = one(records
                .between(records.faces(first), records.faces(second))
                .into_iter())
            else {
                return Ok(());
            };
            corners.push(records.corner(self.state, edge)?);
        }
        self.corners = corners
            .into_iter()
            .collect::<Option<_>>()
            .unwrap_or_default();
        self.picks("kind.value.corners", selection)
    }

    /// Resolve the vertex that `selection`, the field `at` of the operation,
    /// names by the faces that meet at it.
    fn vertex<O: MemberOrder>(&mut self, at: &str, selection: &mut Selection<O>) {
        let Picks::Named(members) = &mut selection.picks else {
            return;
        };
        let [pick] = members.as_slice() else {
            return;
        };
        let Some(NativeNameValue::Integers(values)) =
            pick.native.as_ref().map(|native| &native.value)
        else {
            return;
        };
        let records = self
            .records
            .get_or_init(|| Records::new(self.state, self.identities));
        let Some(vertex) = face_lists(values).and_then(|lists| records.vertex(&lists)) else {
            return;
        };
        let mut pick = pick.clone();
        pick.resolved = Some(vec![EntityRef::Vertex(vertex.clone())]);
        if let Ok(picks) = Members::new(vec![pick]) {
            *members = picks;
            let path = format!("definition.operation.value.{at}.picks.value.0.resolved");
            self.derived.extend(FieldName::try_from(path));
            self.stated = true;
        }
    }

    fn construction<K: ConstructionKind>(
        &mut self,
        at: &str,
        construction: &mut Construction<K>,
    ) -> Result<(), ResourceLimit> {
        for (index, input) in construction.inputs.iter_mut().enumerate() {
            if let Some(InputReference::Picks(picks)) = &mut input.reference {
                self.picks(&format!("{at}.inputs.{index}.reference.value"), picks)?;
            }
        }
        Ok(())
    }

    /// The operands of an operation that the codec states as stored faces or
    /// edges.
    fn operation(&mut self, operation: &mut FeatureOperation) -> Result<(), ResourceLimit> {
        match operation {
            FeatureOperation::Extrude(extrude) => {
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for (name, limit) in [("start", start), ("end", end)] {
                        if let Limit::ToGeometry { target, .. } = &mut **limit {
                            self.picks(&format!("span.{name}.value.target"), target)?;
                        }
                    }
                }
            }
            FeatureOperation::Fillet(fillet) => {
                for (index, set) in fillet.sets.iter_mut().enumerate() {
                    match set {
                        FilletSet::Edges { edges, section, .. } => {
                            self.picks_with_blend(&format!("sets.{index}.edges"), edges, true)?;
                            if let Some(FilletSize::Variable(Stations {
                                chain_start: Some(start),
                                ..
                            })) = &mut section.size
                            {
                                let at = format!("sets.{index}.section.size.value.chain_start");
                                self.vertex(&at, start);
                            }
                        }
                        FilletSet::FullRound {
                            first,
                            center,
                            second,
                        } => {
                            self.picks(&format!("sets.{index}.center"), center)?;
                            for (name, side) in [("first", first), ("second", second)] {
                                if let RoundSide::Faces(faces) = side {
                                    self.picks(&format!("sets.{index}.{name}"), faces)?;
                                }
                            }
                        }
                        FilletSet::Faces { .. } => {}
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for (index, set) in chamfer.sets.iter_mut().enumerate() {
                    self.picks_with_blend(&format!("sets.{index}.edges"), &mut set.edges, true)?;
                }
            }
            FeatureOperation::Shell(shell) => self.picks("removed", &mut shell.removed)?,
            FeatureOperation::Draft(draft) => {
                for (index, set) in draft.sets.iter_mut().enumerate() {
                    if let Some(faces) = &mut set.faces {
                        self.picks(&format!("sets.{index}.faces"), faces)?;
                    }
                }
                if let Some(neutral) = &mut draft.neutral {
                    self.construction("neutral", neutral)?;
                }
                if let Some(parting) = &mut draft.parting {
                    self.picks("parting", parting)?;
                }
            }
            FeatureOperation::Dome(dome) => self.picks("faces", &mut dome.faces)?,
            FeatureOperation::Emboss(emboss) => {
                if let Some(face) = &mut emboss.face {
                    self.picks("face", face)?;
                }
            }
            FeatureOperation::SheetMetal(sheet) => match &mut sheet.kind {
                SheetMetalKind::Convert(convert) => {
                    self.picks("kind.value.fixed", &mut convert.fixed)?;
                }
                SheetMetalKind::BreakCorner { corners, .. } => self.corners(corners)?,
                _ => {}
            },
            FeatureOperation::Hole(hole) => {
                if let Some(start) = &mut hole.start {
                    self.picks("start", start)?;
                }
            }
            FeatureOperation::Thread(thread) => self.picks("face", &mut thread.face)?,
            FeatureOperation::Thicken(thicken) => self.picks("faces", &mut thicken.faces)?,
            FeatureOperation::Offset(offset) => {
                for (index, set) in offset.sets.iter_mut().enumerate() {
                    self.picks(&format!("sets.{index}.faces"), &mut set.faces)?;
                }
            }
            FeatureOperation::Knit(knit) => self.picks("elements", &mut knit.elements)?,
            FeatureOperation::Patch(patch) => {
                if let PatchBounds::Loops { outer, .. } = &mut patch.bounds {
                    for (index, edge) in outer.iter_mut().enumerate() {
                        self.picks(&format!("bounds.outer.{index}.curve"), &mut edge.curve)?;
                    }
                }
            }
            FeatureOperation::Split(split) => {
                if let SplitMode::ByTools { targets, tools, .. } = &mut split.mode {
                    if let Some(targets) = targets {
                        self.picks("mode.targets", targets)?;
                    }
                    if let SplitTool::Geometry { tools, .. } = tools {
                        self.picks("mode.tools.tools", tools)?;
                    }
                }
            }
            FeatureOperation::DeleteFaces(delete) => self.picks("faces", &mut delete.faces)?,
            FeatureOperation::MoveFaces(moved) => self.picks("faces", &mut moved.faces)?,
            FeatureOperation::Pattern(pattern) => {
                if let PatternLayout::Mirror(mirror) = &mut pattern.layout {
                    self.construction("layout.value.plane", &mut mirror.plane)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
