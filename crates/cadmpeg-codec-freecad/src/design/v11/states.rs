// SPDX-License-Identifier: Apache-2.0
//! The states of a `PartDesign::Body` other than its current state (§5.4),
//! and the home of every other shape a Body member stores.
//!
//! `FreeCAD` stores each state of a Body in full. The `Shape` of a member that
//! builds the Body's solid (an object that stores `BaseFeature`) holds the
//! state after that member, and the `AddSubShape` of an additive or
//! subtractive feature or a hole holds its tool body (`AddShape` and
//! `SubShape` in documents that name it by the feature's effect). The Body's own `Shape`
//! repeats its `Tip`'s and is the Body's current state (§5.5, D33).
//! `CadIr.geometry` holds only the current model, so every other stored state
//! is an evaluation: `State(After(m))`, based on the nearest earlier stored
//! state of its Body, with its records' ids minted by the full-snapshot
//! procedure, and `Tool(f)`, based on `Empty` with every record its own.
//!
//! The other shapes a document keeps beside its current model are no states
//! and no geometry of it: the `Tip`'s repeat of the current state, a sketch's
//! shape, a datum's display shape (a datum has no topology, §6.2), a binder's
//! copy, the shape of a pattern's stage or of a member the design states no
//! feature for, a suppressed member's copy of the state before it, and the
//! material a dress-up or a pattern adds or removes (§5.4, Rule N case (b)).
//! Each stays in its object's native record, whose shape payload holds the
//! parsed B-rep.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::ErasedSerialize;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateContent, StateDelta};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, EdgeId, ProceduralCurveId, ProceduralSurfaceId, ProductDefinitionId, ShellId,
};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::{
    Body, Coedge, Edge, Face, Loop, Point, Region, RegionUnstated, Shell, Vertex,
};
use serde::Serialize;

use super::Source;
use crate::design::IntermediatePayload;
use crate::loss::FreecadLossCode;
use crate::native::{id_key, payload_of, ObjectRecord, PropertyRecord};

mod key;

use key::Key;

/// Expand `$callback` with the arenas of a `Topology` in wire order, each
/// with its record type and its `RecordRef` variant.
macro_rules! with_arenas {
    ($callback:ident) => {
        $callback! {
            bodies: Body => Body,
            regions: Region => Region,
            shells: Shell => Shell,
            faces: Face => Face,
            loops: Loop => Loop,
            coedges: Coedge => Coedge,
            edges: Edge => Edge,
            vertices: Vertex => Vertex,
            points: Point => Point,
            surfaces: Surface => Surface,
            curves: Curve => Curve,
            subds: SubdSurface => Subd,
            pcurves: Pcurve => Pcurve,
            procedural_surfaces: ProceduralSurface => ProceduralSurface,
            procedural_curves: ProceduralCurve => ProceduralCurve
        }
    };
}

/// Where a shape the document keeps beside its current model is stated.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Home {
    /// A definition lists one of its bodies: it stays in the geometry.
    Listed,
    /// The `Tip`'s shape where the current state of Body `.0` holds no body:
    /// it is that current state.
    Current(usize),
    /// The state after member `member` of Body `body`.
    State { body: usize, member: usize },
    /// The tool body of a feature.
    Tool(FeatureId),
    /// No typed record: the object's native record keeps it.
    Native,
}

/// A `PartDesign::Body` the design states: an ordered `Body` container.
struct BodyStates {
    members: Vec<FeatureId>,
    /// The index of its current state in the scope's `current`.
    current: usize,
    /// The member at whose position that current state is, the `Tip`.
    tip: Option<usize>,
}

/// What the design states about the document's Bodies.
struct Design {
    scope: ProductDefinitionId,
    bodies: Vec<BodyStates>,
    /// Each Body member's Body and position.
    member_of: HashMap<FeatureId, (usize, usize)>,
    /// The feature of each object the design states one for.
    feature_of: HashMap<String, FeatureId>,
}

impl Design {
    fn of(ir: &CadIr) -> Option<Self> {
        let scope = ir.design.scopes.first()?;
        let mut bodies = Vec::new();
        let mut member_of = HashMap::new();
        for container in &ir.design.containers {
            let Container::Ordered {
                id,
                kind: OrderedKind::Body,
                members,
                ..
            } = container
            else {
                continue;
            };
            let members = members
                .iter()
                .filter_map(|member| match member {
                    Member::Feature(feature) => Some(feature.clone()),
                    Member::Container(_) => None,
                })
                .collect::<Vec<_>>();
            let Some(current) = scope.current.iter().position(|state| match &state.at {
                Position::After(Member::Feature(feature)) => members.contains(feature),
                Position::Start(container) | Position::After(Member::Container(container)) => {
                    container == id
                }
            }) else {
                continue;
            };
            let tip = match &scope.current[current].at {
                Position::After(Member::Feature(feature)) => {
                    members.iter().position(|member| member == feature)
                }
                _ => None,
            };
            for (index, member) in members.iter().enumerate() {
                member_of.insert(member.clone(), (bodies.len(), index));
            }
            bodies.push(BodyStates {
                members,
                current,
                tip,
            });
        }
        let feature_of = ir
            .design
            .features
            .iter()
            .filter_map(|feature| {
                Some((
                    feature.native_ref.clone()?.into_string(),
                    feature.id.clone(),
                ))
            })
            .collect();
        Some(Self {
            scope: scope.definition.clone(),
            bodies,
            member_of,
            feature_of,
        })
    }
}

/// State each intermediate payload where the specification puts it, and
/// take every one that is no part of the current model out of
/// `CadIr.geometry`, with the model-class records that name its records.
///
/// # Errors
///
/// Returns a codec error where a moved record's id or a state's records do
/// not round-trip, or the decode's resource policy refuses the work.
pub(crate) fn state(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    intermediate: &[IntermediatePayload<'_>],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let states = stated(ctx, ir, intermediate, objects, properties, losses)?;
    restate_dress_up_edges(ir, &states);
    Ok(())
}

/// Each payload stated as a Body state, by its key: the state's evaluation,
/// and each record's id in the state where it differs from its id in the
/// payload.
type PayloadStates = HashMap<String, (EvaluationId, HashMap<String, String>)>;

/// Does the work of [`state`] before the dress-up edges are restated, and
/// gives the states it makes.
fn stated(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    intermediate: &[IntermediatePayload<'_>],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<PayloadStates, CodecError> {
    let mut states_of = PayloadStates::new();
    if intermediate.is_empty() {
        return Ok(states_of);
    }
    let source = Source::of(objects, properties);
    let types = objects
        .iter()
        .map(|object| (object.id().as_str(), object.type_name.as_str()))
        .collect::<HashMap<_, _>>();
    let design = Design::of(ir);
    let listed = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            definition.bodies.iter().chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|instance| &instance.bodies),
            )
        })
        .map(BodyId::as_str)
        .collect::<HashSet<_>>();
    let keys = intermediate
        .iter()
        .map(|payload| id_key(&payload.payload.id))
        .collect::<HashSet<_>>();
    let held =
        ir.geometry
            .bodies
            .iter()
            .fold(HashMap::<&str, Vec<&str>>::new(), |mut held, body| {
                if let Some(key) = payload_of(body.id.as_str(), |key| keys.contains(key)) {
                    held.entry(key).or_default().push(body.id.as_str());
                }
                held
            });
    let mut homes = BTreeMap::new();
    for payload in intermediate {
        let key = id_key(&payload.payload.id);
        let bodies = held.get(key).map_or(&[][..], Vec::as_slice);
        let home = if bodies.iter().any(|body| listed.contains(body)) {
            Home::Listed
        } else {
            home(ir, design.as_ref(), payload, &types, &source)
        };
        homes.insert(key.to_owned(), (home, payload));
    }

    // The `Tip`'s shape becomes its Body's current state where the Body's
    // own shape holds none.
    for (key, (home, _)) in &homes {
        if let (Home::Current(body), Some(design)) = (home, &design) {
            let current = &mut ir.design.scopes[0].current[design.bodies[*body].current];
            current.bodies.extend(
                held.get(key.as_str())
                    .into_iter()
                    .flatten()
                    .map(|body| BodyId::mint(*body).map_err(CodecError::malformed))
                    .collect::<Result<Vec<_>, _>>()?,
            );
            current.bodies.sort();
            current.bodies.dedup();
        }
    }
    let moving = homes
        .iter()
        .filter(|(_, (home, _))| !matches!(home, Home::Listed | Home::Current(_)))
        .map(|(key, _)| key.as_str())
        .collect::<HashSet<_>>();
    if moving.is_empty() {
        return Ok(states_of);
    }
    let mut drained = drain(&mut ir.geometry, &moving);

    let mut evaluations = Vec::new();
    // Each body a state holds, by its id in the payload, and its id in the
    // state.
    let mut moved = HashMap::<String, String>::new();
    // The payloads whose shapes are states.
    let mut payload_states = HashSet::<String>::new();
    if let Some(design) = &design {
        let states = homes
            .iter()
            .filter_map(|(key, (home, payload))| match home {
                Home::State { body, member } => Some(((*body, *member), (key.as_str(), *payload))),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        for (index, body) in design.bodies.iter().enumerate() {
            let current = &ir.design.scopes[0].current[body.current];
            let current_base = |ir: &CadIr| -> Result<Option<Base>, CodecError> {
                let bodies = &ir.design.scopes[0].current[body.current].bodies;
                if bodies.is_empty() {
                    return Ok(None);
                }
                Ok(Some(Base::current(
                    ir,
                    ir.design.scopes[0].current[body.current].at.clone(),
                    bodies,
                )))
            };
            let mut base = if matches!(current.at, Position::After(Member::Feature(_))) {
                None
            } else {
                current_base(ir)?
            };
            for (member, feature) in body.members.iter().enumerate() {
                if body.tip == Some(member) {
                    base = current_base(ir)?;
                }
                let Some((key, payload)) = states.get(&(index, member)) else {
                    continue;
                };
                let Some(topology) = drained.remove(*key) else {
                    continue;
                };
                if topology.bodies.is_empty() {
                    continue;
                }
                ctx.charge_entities(1, "state a FreeCAD Body state")?;
                let (reference, resolved) = base.take().map_or_else(
                    || (StateBase::Empty, Resolved::default()),
                    |base| (base.reference, base.resolved),
                );
                let snapshot = snapshot(ctx, topology, resolved)?;
                let of = Evaluated::State(Position::After(Member::Feature(feature.clone())));
                let id = evaluation_id(key)?;
                states_of.insert((*key).to_owned(), (id.clone(), snapshot.ids.clone()));
                moved.extend(snapshot.renamed);
                payload_states.insert((*key).to_owned());
                evaluations.push(Evaluation {
                    id: id.clone(),
                    scope: design.scope.clone(),
                    configuration: None,
                    of,
                    status: source.status(payload.owner),
                    content: Some(StateContent {
                        base: reference,
                        delta: StateDelta {
                            records: snapshot.records,
                            removed: snapshot.removed,
                            ..StateDelta::default()
                        },
                    }),
                    native_ref: native_record_id(payload.payload.id.clone()),
                });
                base = Some(Base {
                    reference: StateBase::Evaluation(id),
                    resolved: snapshot.resolved,
                });
            }
        }
        for (key, (home, payload)) in &homes {
            let Home::Tool(feature) = home else {
                continue;
            };
            let Some(topology) = drained.remove(key.as_str()) else {
                continue;
            };
            if topology.bodies.is_empty() {
                continue;
            }
            ctx.charge_entities(1, "state a FreeCAD tool body")?;
            let of = Evaluated::Tool(feature.clone());
            moved.extend(topology.bodies.iter().map(|body| {
                let id = body.id.as_str().to_owned();
                (id.clone(), id)
            }));
            payload_states.insert(key.clone());
            evaluations.push(Evaluation {
                id: evaluation_id(key)?,
                scope: design.scope.clone(),
                configuration: None,
                of,
                status: source.status(payload.owner),
                content: Some(StateContent {
                    base: StateBase::Empty,
                    delta: StateDelta {
                        records: topology,
                        ..StateDelta::default()
                    },
                }),
                native_ref: native_record_id(payload.payload.id.clone()),
            });
        }
    }
    // Every payload not stated as a state is kept by its native record.
    let native = moving
        .iter()
        .filter(|key| !payload_states.contains(**key))
        .map(|key| (*key).to_owned())
        .collect::<HashSet<_>>();
    ir.design.evaluations.extend(evaluations);
    ir.design.evaluations.sort_by(|a, b| a.id.cmp(&b.id));
    restate_references(
        ir,
        &moved,
        &payload_states,
        &native,
        design.as_ref(),
        &homes,
        losses,
    )?;
    Ok(states_of)
}

/// Gives a dress-up's edge picks the records of its input state.
/// [`crate::design::resolve`] resolves each `EdgeN` into the shape that the
/// `Base` of the dress-up links. Each resolved edge is kept under its id in
/// the stored state of that shape: an evaluation, or the current state at
/// the Body tip. A pick with an edge outside that state states no
/// `resolved` (§5.8). Members that change no solid (a sketch, a datum, a
/// binder) can come between that state and the dress-up. The document then
/// stores no state that enters the dress-up, and the picks are pinned to
/// the state after the member that the shape is of.
fn restate_dress_up_edges(ir: &mut CadIr, states: &PayloadStates) {
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::selection::Anchor;
    let Some(design) = Design::of(ir) else {
        return;
    };
    let mut restated = Vec::new();
    for (index, feature) in ir.design.features.iter().enumerate() {
        if !matches!(
            feature.definition.operation,
            FeatureOperation::Fillet(_) | FeatureOperation::Chamfer(_)
        ) {
            continue;
        }
        let Some(&(body, member)) = design.member_of.get(&feature.id) else {
            continue;
        };
        let body = &design.bodies[body];
        let input = (0..member).rev().find_map(|earlier| {
            let previous = body.members.get(earlier)?;
            let of = Evaluated::State(Position::After(Member::Feature(previous.clone())));
            let evaluation = ir
                .design
                .evaluations
                .iter()
                .find(|evaluation| evaluation.of == of);
            (evaluation.is_some() || body.tip == Some(earlier))
                .then_some((earlier, previous, evaluation))
        });
        let Some((previous, previous_id, evaluation)) = input else {
            continue;
        };
        let stored = match evaluation {
            Some(evaluation) => states.iter().find(|(_, (id, _))| *id == evaluation.id),
            None => None,
        };
        if evaluation.is_some() && stored.is_none() {
            continue;
        }
        let anchor = (previous + 1 != member)
            .then(|| Anchor::Pinned(Position::After(Member::Feature(previous_id.clone()))));
        restated.push((index, stored, anchor));
    }
    let current = ir
        .geometry
        .edges
        .iter()
        .map(|edge| edge.id.as_str())
        .collect::<HashSet<_>>();
    for (index, stored, anchor) in restated {
        let in_state = |edge: &str| match stored {
            Some((key, (_, ids))) => {
                payload_of(edge, |payload| payload == key)?;
                Some(ids.get(edge).cloned().unwrap_or_else(|| edge.to_owned()))
            }
            None => current.contains(edge).then(|| edge.to_owned()),
        };
        let Some(feature) = ir.design.features.get_mut(index) else {
            continue;
        };
        match &mut feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                for set in &mut fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        restate_picks(edges, &in_state, anchor.as_ref());
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for set in &mut chamfer.sets {
                    restate_picks(&mut set.edges, &in_state, anchor.as_ref());
                }
            }
            _ => {}
        }
    }
}

/// Puts each resolved edge of an `Input` selection under its id that
/// `in_state` gives, and anchors the selection at `anchor` where a pick
/// keeps its edges.
fn restate_picks<O: cadmpeg_ir::design::selection::MemberOrder>(
    selection: &mut cadmpeg_ir::design::selection::Selection<O>,
    in_state: &dyn Fn(&str) -> Option<String>,
    anchor: Option<&cadmpeg_ir::design::selection::Anchor>,
) {
    use cadmpeg_ir::design::selection::{Anchor, Members, Picks};
    let Picks::Named(members) = &selection.picks else {
        return;
    };
    if selection.at != Anchor::Input {
        return;
    }
    let mut picks = members.as_slice().to_vec();
    for pick in &mut picks {
        pick.resolved = pick.resolved.take().and_then(|resolved| {
            resolved
                .iter()
                .map(|entity| match entity {
                    EntityRef::Edge(edge) => EdgeId::mint(in_state(edge.as_str())?)
                        .ok()
                        .map(EntityRef::Edge),
                    _ => None,
                })
                .collect()
        });
    }
    let kept = picks.iter().any(|pick| pick.resolved.is_some());
    if let Ok(members) = Members::new(picks) {
        selection.picks = Picks::Named(members);
        if let (true, Some(anchor)) = (kept, anchor) {
            selection.at = anchor.clone();
        }
    }
}

/// Where the specification states intermediate payload `payload`, which no
/// definition lists.
fn home(
    ir: &CadIr,
    design: Option<&Design>,
    payload: &IntermediatePayload<'_>,
    types: &HashMap<&str, &str>,
    source: &Source<'_>,
) -> Home {
    let Some(design) = design else {
        return Home::Native;
    };
    let Some(feature) = design.feature_of.get(payload.owner) else {
        return Home::Native;
    };
    let Some(&(body, member)) = design.member_of.get(feature) else {
        return Home::Native;
    };
    let stateless = ir.is_stateless(feature, None).unwrap_or(true);
    match payload.property {
        "Shape" if design.bodies[body].tip == Some(member) => {
            let current = &ir.design.scopes[0].current[design.bodies[body].current];
            if current.bodies.is_empty() {
                Home::Current(body)
            } else {
                Home::Native
            }
        }
        "Shape"
            if !stateless
                && source
                    .properties
                    .contains_key(&(payload.owner, "BaseFeature")) =>
        {
            Home::State { body, member }
        }
        "AddSubShape" | "AddShape" | "SubShape"
            if !stateless
                && types
                    .get(payload.owner)
                    .is_some_and(|kind| crate::design::stores_tool_body(kind))
                && !ir.design.features.iter().any(|candidate| {
                    &candidate.id == feature
                        && match &candidate.definition.operation {
                            FeatureOperation::Stored { .. } => true,
                            FeatureOperation::Extrude(value) => matches!(
                                value.output.boolean,
                                Some(cadmpeg_ir::design::options::Boolean::NewBody)
                            ),
                            FeatureOperation::Revolve(value) => matches!(
                                value.output.boolean,
                                Some(cadmpeg_ir::design::options::Boolean::NewBody)
                            ),
                            FeatureOperation::Primitive(value) => matches!(
                                value.output.boolean,
                                Some(cadmpeg_ir::design::options::Boolean::NewBody)
                            ),
                            FeatureOperation::Loft(value) => matches!(
                                value.output.boolean,
                                Some(cadmpeg_ir::design::options::Boolean::NewBody)
                            ),
                            _ => false,
                        }
                }) =>
        {
            Home::Tool(feature.clone())
        }
        _ => Home::Native,
    }
}

/// The evaluation of the state a payload holds, keyed by the payload.
fn evaluation_id(payload: &str) -> Result<EvaluationId, CodecError> {
    EvaluationId::mint(format!("fcstd:design:evaluation#{payload}")).map_err(CodecError::malformed)
}

/// Take the records of the payloads `keys` out of `geometry`, by payload.
fn drain(geometry: &mut Topology, keys: &HashSet<&str>) -> HashMap<String, Topology> {
    let mut out = HashMap::<String, Topology>::new();
    macro_rules! split {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            for record in std::mem::take(&mut geometry.$arena) {
                match payload_of(record.id.as_str(), |key| keys.contains(key)) {
                    Some(key) => {
                        let key = key.to_owned();
                        out.entry(key).or_default().$arena.push(record);
                    }
                    None => geometry.$arena.push(record),
                }
            }
        )*};
    }
    with_arenas!(split);
    out
}

/// The id of every record of `topology`.
pub(crate) fn record_ids(topology: &Topology) -> Vec<String> {
    let mut ids = Vec::new();
    macro_rules! collect {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            ids.extend(topology.$arena.iter().map(|record| record.id.as_str().to_owned()));
        )*};
    }
    with_arenas!(collect);
    ids
}

/// A record of an arena of a `Topology`.
trait Record: Clone + Serialize + RewriteIdentities + ArenaRecord + Share {
    /// The reference to the record.
    fn reference(&self) -> RecordRef;
}

macro_rules! records {
    ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
        impl Record for $ty {
            fn reference(&self) -> RecordRef {
                RecordRef::$variant(self.id.clone())
            }
        }
    )*};
}
with_arenas!(records);

/// Equality of two records on the wire but for `source_object` (§5.4, Full
/// snapshots).
trait Share {
    /// Whether `self` equals `base` on the wire but for `source_object`.
    /// Where it does, `self` takes `base`'s `source_object`. `owners` holds
    /// the carriers of the constructions of the new state and of the base.
    fn share(&mut self, base: &Self, owners: &[Owners; 2]) -> bool;
}

macro_rules! share_equal {
    ($($ty:ty),*) => {$(
        impl Share for $ty {
            fn share(&mut self, base: &Self, _: &[Owners; 2]) -> bool {
                self == base
            }
        }
    )*};
}
share_equal!(Body, Region, Shell, Face, Loop, Coedge, Edge, Vertex, Pcurve);

macro_rules! share_but_source_object {
    ($($ty:ty),*) => {$(
        impl Share for $ty {
            fn share(&mut self, base: &Self, _: &[Owners; 2]) -> bool {
                let own = std::mem::replace(&mut self.source_object, base.source_object.clone());
                let shared = self == base;
                if !shared {
                    self.source_object = own;
                }
                shared
            }
        }
    )*};
}
share_but_source_object!(Point, SubdSurface);

impl Share for Surface {
    fn share(&mut self, base: &Self, _: &[Owners; 2]) -> bool {
        let Self {
            id,
            geometry,
            source_object: _,
        } = self;
        let shared = *id == base.id && shown(geometry) == shown(&base.geometry);
        if shared {
            self.source_object.clone_from(&base.source_object);
        }
        shared
    }
}

impl Share for Curve {
    fn share(&mut self, base: &Self, _: &[Owners; 2]) -> bool {
        let Self {
            id,
            geometry,
            parameter_range,
            source_object: _,
        } = self;
        let shared = *id == base.id
            && *parameter_range == base.parameter_range
            && shown_curve(geometry) == shown_curve(&base.geometry);
        if shared {
            self.source_object.clone_from(&base.source_object);
        }
        shared
    }
}

impl Share for ProceduralSurface {
    fn share(&mut self, base: &Self, [new, old]: &[Owners; 2]) -> bool {
        self == base && new.surfaces.get(self.id.as_str()) == old.surfaces.get(base.id.as_str())
    }
}

impl Share for ProceduralCurve {
    fn share(&mut self, base: &Self, [new, old]: &[Owners; 2]) -> bool {
        self == base && new.curves.get(self.id.as_str()) == old.curves.get(base.id.as_str())
    }
}

/// The geometry a surface's wire value states: its solved geometry, or its
/// cache where it is procedural and holds one; else its construction.
fn shown(geometry: &SurfaceGeometry) -> Result<&SolvedSurfaceGeometry, &SurfaceGeometry> {
    geometry.solved().ok_or(geometry)
}

/// The geometry a curve's wire value states, as [`shown`] for a surface.
fn shown_curve(geometry: &CurveGeometry) -> Result<&SolvedCurveGeometry, &CurveGeometry> {
    geometry.solved().ok_or(geometry)
}

/// A shown geometry as a key states it.
struct Shown<'a, S, G>(Result<&'a S, &'a G>);

impl<S: Serialize, G: Serialize> Serialize for Shown<'_, S, G> {
    fn serialize<W: serde::Serializer>(&self, serializer: W) -> Result<W::Ok, W::Error> {
        match self.0 {
            Ok(solved) => serializer.serialize_newtype_variant("Shown", 0, "solved", solved),
            Err(geometry) => serializer.serialize_newtype_variant("Shown", 1, "full", geometry),
        }
    }
}

/// The carrier that produces each procedural construction, by construction:
/// the carrier whose geometry names it.
#[derive(Default)]
struct Owners {
    surfaces: HashMap<String, String>,
    curves: HashMap<String, String>,
}

impl Owners {
    /// The owners of the constructions of `topology`, with ids under
    /// `rename`.
    fn of(topology: &Topology, rename: &dyn Fn(&str) -> String) -> Self {
        Self {
            surfaces: topology
                .surfaces
                .iter()
                .filter_map(|carrier| {
                    let construction = carrier.geometry.procedural_construction()?;
                    Some((rename(construction.as_str()), rename(carrier.id.as_str())))
                })
                .collect(),
            curves: topology
                .curves
                .iter()
                .filter_map(|carrier| {
                    let construction = carrier.geometry.procedural_construction()?;
                    Some((rename(construction.as_str()), rename(carrier.id.as_str())))
                })
                .collect(),
        }
    }
}

/// The record of `records`, sorted by id, whose id is `id`.
fn find<'t, T: ArenaRecord>(records: &'t [T], id: &str) -> Option<(usize, &'t T)> {
    records
        .binary_search_by(|record| record.record_identity().cmp(id))
        .ok()
        .map(|index| (index, &records[index]))
}

fn sort<T: ArenaRecord>(records: &mut [T]) {
    records.sort_unstable_by(|a, b| a.record_identity().cmp(b.record_identity()));
}

/// The plain shells of `region`, without its mark's list.
fn shells(region: &Region) -> impl Iterator<Item = &ShellId> {
    let marked = match &region.unstated {
        Some(RegionUnstated::Exterior { voids }) => voids.len(),
        Some(RegionUnstated::Unclassified { shells }) => shells.len(),
        Some(RegionUnstated::Voids) | None => 0,
    };
    let count = region.stated_shells().count() - marked;
    region.stated_shells().take(count)
}

/// A state's records, each arena sorted by id, and the order of its bodies.
#[derive(Default)]
struct Resolved {
    records: Topology,
    bodies: Vec<String>,
}

/// A stored state a later state is based on.
struct Base {
    reference: StateBase,
    resolved: Resolved,
}

impl Base {
    /// The extent of the current state at `at`: its bodies and the records
    /// of the payloads that hold them.
    fn current(ir: &CadIr, at: Position, bodies: &[BodyId]) -> Self {
        let keys = bodies
            .iter()
            .filter_map(|body| id_key(body.as_str()).rsplit_once(':'))
            .map(|(key, _)| key)
            .collect::<HashSet<_>>();
        let mut records = Topology::default();
        macro_rules! select {
            ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
                records.$arena = ir
                    .geometry
                    .$arena
                    .iter()
                    .filter(|record| payload_of(record.id.as_str(), |key| keys.contains(key)).is_some())
                    .cloned()
                    .collect();
            )*};
        }
        with_arenas!(select);
        records.finalize();
        Self {
            reference: StateBase::Current(at),
            resolved: Resolved {
                records,
                bodies: bodies.iter().map(|body| body.as_str().to_owned()).collect(),
            },
        }
    }
}

/// A state as a delta on its base.
struct Snapshot {
    records: Topology,
    removed: Vec<RecordRef>,
    /// Each body's id in the payload and in the state, in body order.
    renamed: Vec<(String, String)>,
    resolved: Resolved,
    /// Each record's id in the state, by its id in the payload, where they
    /// differ.
    ids: HashMap<String, String>,
}

/// The state whose stored shape is `topology`, as a delta on `base` (`None`
/// is `Empty`), with ids minted by the full-snapshot procedure (§5.4): a
/// body keeps its base body's id by position, and so do the regions of that
/// body and the shells of those regions; every other record that equals a
/// base record but for `source_object` once the ids it holds are mapped,
/// a carrier with the constructions that produce it, keeps the base record's
/// id and `source_object` and is shared; every other record is new and keeps
/// the key of the shape that holds it.
fn snapshot(
    ctx: &DecodeContext<'_>,
    mut topology: Topology,
    base: Resolved,
) -> Result<Snapshot, CodecError> {
    topology.finalize();
    let map = matches(&topology, &base)?;
    let in_state = |id: &str| map.get(id).cloned().unwrap_or_else(|| id.to_owned());
    let owners = [
        Owners::of(&topology, &in_state),
        Owners::of(&base.records, &str::to_owned),
    ];
    let renamed = topology
        .bodies
        .iter()
        .map(|body| (body.id.as_str().to_owned(), in_state(body.id.as_str())))
        .collect::<Vec<_>>();

    // The state: every record under its id in the state; a record equal to
    // the base's record of that id but for `source_object` is shared and
    // keeps the base's `source_object`, every other is in the delta. What
    // remains of the base is removed.
    let mut identities = IdentityMap::new(|id: &str| Ok(in_state(id)));
    let mut state = Topology::default();
    let mut stated = Topology::default();
    let mut removed = Vec::new();
    let base = base.records;
    macro_rules! restate_arenas {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            (state.$arena, stated.$arena) = restate(
                ctx,
                topology.$arena,
                &base.$arena,
                &mut identities,
                &owners,
                &mut removed,
            )?;
        )*};
    }
    with_arenas!(restate_arenas);
    identities.finish()?;
    close(ctx, &state, &mut stated)?;
    let bodies = renamed.iter().map(|(_, id)| id.clone()).collect();
    Ok(Snapshot {
        ids: map.clone(),
        records: stated,
        removed,
        renamed,
        resolved: Resolved {
            records: state,
            bodies,
        },
    })
}

/// The records of one arena of a state and of its delta, each sorted by id:
/// each of `rows` with its ids mapped by `identities`, shared where it
/// equals the record of `base` of its id. The records of `base` no row
/// shares or replaces go to `removed`.
fn restate<T: Record>(
    ctx: &DecodeContext<'_>,
    rows: Vec<T>,
    base: &[T],
    identities: &mut IdentityMap<'_>,
    owners: &[Owners; 2],
    removed: &mut Vec<RecordRef>,
) -> Result<(Vec<T>, Vec<T>), CodecError> {
    let mut kept = vec![false; base.len()];
    let mut state = Vec::with_capacity(rows.len());
    let mut stated = Vec::new();
    for row in rows {
        let mut row = row.rewrite_identities(ctx, identities)?;
        let shared = find(base, row.record_identity()).is_some_and(|(index, base)| {
            kept[index] = true;
            row.share(base, owners)
        });
        if !shared {
            stated.push(row.clone());
        }
        state.push(row);
    }
    removed.extend(
        base.iter()
            .zip(kept)
            .filter(|(_, kept)| !kept)
            .map(|(record, _)| record.reference()),
    );
    sort(&mut state);
    sort(&mut stated);
    Ok((state, stated))
}

/// Add to the delta `stated` every carrier of `state` that a carrier of it
/// names on the wire: a procedural construction's basis and carrier, and a
/// procedural carrier's construction where the carrier holds no cache. A
/// carrier of the delta whose construction stays out of it states its cache.
fn close(
    ctx: &DecodeContext<'_>,
    state: &Topology,
    stated: &mut Topology,
) -> Result<(), CodecError> {
    let owners = Owners::of(state, &str::to_owned);
    let mut held = HashSet::<String>::new();
    let mut pending = Vec::new();
    macro_rules! name_all {
        ($($arena:ident),*) => {$(
            for record in &stated.$arena {
                held.insert(record.id.as_str().to_owned());
                named(ctx, record, &owners, &mut pending)?;
            }
        )*};
    }
    name_all!(surfaces, curves, procedural_surfaces, procedural_curves);
    while let Some(target) = pending.pop() {
        if held.contains(&target) {
            continue;
        }
        macro_rules! restate_named {
            ($($arena:ident),*) => {$(
                if let Some((_, record)) = find(&state.$arena, &target) {
                    held.insert(target.clone());
                    named(ctx, record, &owners, &mut pending)?;
                    stated.$arena.push(record.clone());
                }
            )*};
        }
        restate_named!(surfaces, curves, procedural_surfaces, procedural_curves);
    }
    sort(&mut stated.surfaces);
    sort(&mut stated.curves);
    sort(&mut stated.procedural_surfaces);
    sort(&mut stated.procedural_curves);
    let surfaces = stated
        .procedural_surfaces
        .iter()
        .map(|construction| construction.id.as_str())
        .collect::<HashSet<_>>();
    for carrier in &mut stated.surfaces {
        if let SurfaceGeometry::Procedural {
            construction,
            cache: Some(cache),
        } = &carrier.geometry
        {
            if !surfaces.contains(construction.as_str()) {
                carrier.geometry = SurfaceGeometry::Solved(cache.clone());
            }
        }
    }
    let curves = stated
        .procedural_curves
        .iter()
        .map(|construction| construction.id.as_str())
        .collect::<HashSet<_>>();
    for carrier in &mut stated.curves {
        if let CurveGeometry::Procedural {
            construction,
            cache: Some(cache),
        } = &carrier.geometry
        {
            if !curves.contains(construction.as_str()) {
                carrier.geometry = CurveGeometry::Solved(cache.clone());
            }
        }
    }
    Ok(())
}

/// Push to `names` every id `record` names on the wire.
fn named<T: Carrier>(
    ctx: &DecodeContext<'_>,
    record: &T,
    owners: &Owners,
    names: &mut Vec<String>,
) -> Result<(), CodecError> {
    let hidden = record.hidden();
    record.visit_identity_references(ctx, &mut |id| {
        if Some(id) != hidden {
            names.push(id.to_owned());
        }
        Ok(())
    })?;
    names.extend(record.owner(owners).map(str::to_owned));
    Ok(())
}

/// A record that full-snapshot matching pairs by content (§5.4).
trait Carrier: Record + Sized {
    /// Append to `key` what matching compares of the record of `side`: its
    /// wire value but its id and `source_object`, and the constructions that
    /// produce it.
    fn content(&self, _side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        key.value(self, &["id", "source_object"])
    }

    /// The construction the record's wire value does not name.
    fn hidden(&self) -> Option<&str> {
        None
    }

    /// The carrier the record names as the construction that produces it.
    fn owner<'o>(&self, _owners: &'o Owners) -> Option<&'o str> {
        None
    }
}

impl Carrier for Point {}
impl Carrier for Pcurve {}
impl Carrier for SubdSurface {}
impl Carrier for Vertex {}
impl Carrier for Edge {}

impl Carrier for Surface {
    fn content(&self, side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        key.value(&Shown(shown(&self.geometry)), &[])?;
        match side.surface_producers.get(self.id.as_str()) {
            Some(construction) => {
                key.tag(b'(');
                key.value(*construction, &["id"])?;
                key.tag(b')');
            }
            None => key.tag(b'n'),
        }
        Ok(())
    }

    fn hidden(&self) -> Option<&str> {
        self.geometry.solved_cache()?;
        self.geometry
            .procedural_construction()
            .map(ProceduralSurfaceId::as_str)
    }
}

impl Carrier for Curve {
    fn content(&self, side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        key.value(
            &(Shown(shown_curve(&self.geometry)), &self.parameter_range),
            &[],
        )?;
        match side.curve_producers.get(self.id.as_str()) {
            Some(construction) => {
                key.tag(b'(');
                key.value(*construction, &["id"])?;
                key.tag(b')');
            }
            None => key.tag(b'n'),
        }
        Ok(())
    }

    fn hidden(&self) -> Option<&str> {
        self.geometry.solved_cache()?;
        self.geometry
            .procedural_construction()
            .map(ProceduralCurveId::as_str)
    }
}

impl Carrier for ProceduralSurface {
    fn content(&self, side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        match side.surface_owners.get(self.id.as_str()) {
            Some(owner) => key.string(owner),
            None => key.tag(b'n'),
        }
        key.value(self, &["id"])
    }

    fn owner<'o>(&self, owners: &'o Owners) -> Option<&'o str> {
        owners.surfaces.get(self.id.as_str()).map(String::as_str)
    }
}

impl Carrier for ProceduralCurve {
    fn content(&self, side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        match side.curve_owners.get(self.id.as_str()) {
            Some(owner) => key.string(owner),
            None => key.tag(b'n'),
        }
        key.value(self, &["id"])
    }

    fn owner<'o>(&self, owners: &'o Owners) -> Option<&'o str> {
        owners.curves.get(self.id.as_str()).map(String::as_str)
    }
}

/// The records of one side of a match, with the carrier of each
/// construction and the construction of each carrier.
struct Side<'a> {
    records: &'a Topology,
    surface_owners: HashMap<&'a str, &'a str>,
    curve_owners: HashMap<&'a str, &'a str>,
    surface_producers: HashMap<&'a str, &'a ProceduralSurface>,
    curve_producers: HashMap<&'a str, &'a ProceduralCurve>,
}

impl<'a> Side<'a> {
    fn of(records: &'a Topology) -> Self {
        let surface_owners = records
            .surfaces
            .iter()
            .filter_map(|carrier| {
                Some((
                    carrier.geometry.procedural_construction()?.as_str(),
                    carrier.id.as_str(),
                ))
            })
            .collect::<HashMap<_, _>>();
        let curve_owners = records
            .curves
            .iter()
            .filter_map(|carrier| {
                Some((
                    carrier.geometry.procedural_construction()?.as_str(),
                    carrier.id.as_str(),
                ))
            })
            .collect::<HashMap<_, _>>();
        let surface_producers = records
            .procedural_surfaces
            .iter()
            .filter_map(|construction| {
                Some((*surface_owners.get(construction.id.as_str())?, construction))
            })
            .collect();
        let curve_producers = records
            .procedural_curves
            .iter()
            .filter_map(|construction| {
                Some((*curve_owners.get(construction.id.as_str())?, construction))
            })
            .collect();
        Self {
            records,
            surface_owners,
            curve_owners,
            surface_producers,
            curve_producers,
        }
    }
}

/// The unused base records of one carrier arena by content, each in id order.
type ByContent<'a> = HashMap<Vec<u8>, VecDeque<&'a str>>;

fn by_content<'a, T: Carrier>(
    rows: &'a [T],
    side: &Side<'_>,
    used: &HashSet<String>,
) -> Result<ByContent<'a>, CodecError> {
    let unmapped = HashMap::new();
    let mut by_content = ByContent::new();
    for row in rows {
        let id = row.record_identity();
        if used.contains(id) {
            continue;
        }
        let mut key = Key::new(&unmapped, None);
        row.content(side, &mut key)?;
        by_content.entry(key.finish().0).or_default().push_back(id);
    }
    Ok(by_content)
}

/// Pair each unpaired row of `rows` with the first unused base record of
/// `by_content` whose content its own equals under `map`; whether any pairs.
fn pair_by_content<T: Carrier>(
    rows: &[T],
    side: &Side<'_>,
    by_content: &mut ByContent<'_>,
    map: &mut HashMap<String, String>,
    used: &mut HashSet<String>,
) -> Result<bool, CodecError> {
    let mut matched = false;
    for row in rows {
        let id = row.record_identity();
        if map.contains_key(id) {
            continue;
        }
        let mut key = Key::new(map, None);
        row.content(side, &mut key)?;
        let Some(old) = by_content.get_mut(&key.finish().0).and_then(|candidates| {
            while candidates
                .front()
                .is_some_and(|candidate| used.contains(*candidate))
            {
                candidates.pop_front();
            }
            candidates.front().copied()
        }) else {
            continue;
        };
        if used.insert(old.to_owned()) {
            map.insert(id.to_owned(), old.to_owned());
        }
        matched = true;
    }
    Ok(matched)
}

/// Each record of `topology` that full-snapshot matching pairs with a record
/// of `base`, by its id in the payload, with the base record's id (§5.4).
fn matches(topology: &Topology, base: &Resolved) -> Result<HashMap<String, String>, CodecError> {
    let mut map = HashMap::<String, String>::new();
    let mut used = HashSet::<String>::new();
    let pair =
        |map: &mut HashMap<String, String>, used: &mut HashSet<String>, new: &str, old: &str| {
            if used.insert(old.to_owned()) {
                map.insert(new.to_owned(), old.to_owned());
            }
        };

    // Bodies, their regions, and those regions' shells, by position.
    for (body, base_body) in topology
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .zip(&base.bodies)
    {
        pair(&mut map, &mut used, body, base_body);
        let regions = topology
            .regions
            .iter()
            .filter(|region| region.body.as_str() == body);
        let base_regions = base
            .records
            .regions
            .iter()
            .filter(|region| region.body.as_str() == base_body.as_str());
        for (region, base_region) in regions.zip(base_regions) {
            pair(
                &mut map,
                &mut used,
                region.id.as_str(),
                base_region.id.as_str(),
            );
            for (shell, base_shell) in shells(region).zip(shells(base_region)) {
                pair(&mut map, &mut used, shell.as_str(), base_shell.as_str());
            }
        }
    }

    // Carriers, vertices, and edges, by content, until no further match. A
    // carrier's content holds the constructions that produce it.
    let new = Side::of(topology);
    let old = Side::of(&base.records);
    macro_rules! carriers {
        ($($arena:ident),*) => {
            let mut by_content = ($(by_content(&old.records.$arena, &old, &used)?,)*);
            loop {
                let mut matched = false;
                let ($($arena,)*) = &mut by_content;
                $(
                    if !$arena.is_empty() {
                        matched |= pair_by_content(&new.records.$arena, &new, $arena, &mut map, &mut used)?;
                    }
                )*
                if !matched {
                    break;
                }
            }
        };
    }
    carriers!(
        points,
        pcurves,
        curves,
        surfaces,
        procedural_curves,
        procedural_surfaces,
        subds,
        vertices,
        edges
    );

    // Loops, coedges, and faces together.
    for (new, old) in couple(&coupled(topology), &coupled(&base.records), &map, &used)? {
        pair(&mut map, &mut used, new, old);
    }
    Ok(map)
}

/// The records of one coupled arena, each as its id and its wire value.
type Rows<'a> = (&'static str, Vec<(&'a str, &'a dyn ErasedSerialize)>);

/// The loops, coedges, and faces of `records`.
fn coupled(records: &Topology) -> [Rows<'_>; 3] {
    fn rows<T: ArenaRecord + Serialize>(records: &[T]) -> Vec<(&str, &dyn ErasedSerialize)> {
        records
            .iter()
            .map(|record| {
                let value: &dyn ErasedSerialize = record;
                (record.record_identity(), value)
            })
            .collect()
    }
    [
        ("loops", rows(&records.loops)),
        ("coedges", rows(&records.coedges)),
        ("faces", rows(&records.faces)),
    ]
}

/// The pairs of a new and a base loop, coedge, or face that full-snapshot
/// matching makes (§5.4), sorted by the new record's id.
///
/// The largest set of pairs under which every pair is equal with its
/// references mapped through `map` and through the set itself is the
/// relation "same class" of the coarsest partition of the records that keeps
/// records of different arena or shape apart and the records each record
/// holds, position by position, in equal classes. Each new record in id order
/// takes the first base record of its class, in id order, that neither
/// `used` nor an earlier new record holds; then every pair whose references do
/// not map through the chosen pairs leaves, until none does.
fn couple<'a>(
    records: &[Rows<'a>],
    base: &[Rows<'a>],
    map: &HashMap<String, String>,
    used: &HashSet<String>,
) -> Result<Vec<(&'a str, &'a str)>, CodecError> {
    let unmapped = HashMap::new();
    let mut nodes = Vec::<(&str, &str, &dyn ErasedSerialize, bool)>::new();
    for ((arena, base), (_, new)) in base.iter().zip(records) {
        nodes.extend(base.iter().map(|&(id, value)| (*arena, id, value, false)));
        nodes.extend(new.iter().map(|&(id, value)| (*arena, id, value, true)));
    }
    let place = nodes
        .iter()
        .enumerate()
        .map(|(index, &(_, id, _, new))| ((new, id), index))
        .collect::<HashMap<_, _>>();
    // A reference to no record of its side resolves to that side's sink,
    // which is in no class with any record.
    let sinks = [nodes.len(), nodes.len() + 1];
    let mut colors = Vec::with_capacity(nodes.len() + 2);
    let mut successors = Vec::with_capacity(nodes.len() + 2);
    let mut labels = HashMap::<(&str, Vec<u8>), usize>::new();
    for &(arena, _, value, new) in &nodes {
        let open = |id: &str| {
            place.get(&(new, id)).copied().or_else(|| {
                place
                    .contains_key(&(!new, id))
                    .then_some(sinks[usize::from(new)])
            })
        };
        let mut key = Key::new(if new { map } else { &unmapped }, Some(&open));
        key.value(value, &["id", "source_object"])?;
        let (shape, held) = key.finish();
        let fresh = labels.len();
        colors.push(*labels.entry((arena, shape)).or_insert(fresh));
        successors.push(held);
    }
    colors.extend([labels.len(), labels.len() + 1]);
    successors.extend([Vec::new(), Vec::new()]);

    let mut count = labels.len() + 2;
    loop {
        let mut signatures = HashMap::<(usize, Vec<usize>), usize>::new();
        let refined = colors
            .iter()
            .zip(&successors)
            .map(|(&color, successors)| {
                let signature = (color, successors.iter().map(|&node| colors[node]).collect());
                let fresh = signatures.len();
                *signatures.entry(signature).or_insert(fresh)
            })
            .collect::<Vec<_>>();
        colors = refined;
        if signatures.len() == count {
            break;
        }
        count = signatures.len();
    }

    let mut classes = HashMap::<usize, VecDeque<usize>>::new();
    for index in (0..nodes.len()).filter(|&index| !nodes[index].3) {
        classes.entry(colors[index]).or_default().push_back(index);
    }
    let mut order = (0..nodes.len())
        .filter(|&index| nodes[index].3)
        .collect::<Vec<_>>();
    order.sort_unstable_by_key(|&index| nodes[index].1);
    let mut chosen = HashMap::<usize, usize>::new();
    for new in order {
        let Some(class) = classes.get_mut(&colors[new]) else {
            continue;
        };
        while class
            .front()
            .is_some_and(|&old| used.contains(nodes[old].1))
        {
            class.pop_front();
        }
        if let Some(old) = class.pop_front() {
            chosen.insert(new, old);
        }
    }
    let mut dependents = vec![Vec::new(); successors.len()];
    for &new in chosen.keys() {
        for &held in &successors[new] {
            dependents[held].push(new);
        }
    }
    let mut pending = chosen.keys().copied().collect::<Vec<_>>();
    while let Some(new) = pending.pop() {
        let Some(&old) = chosen.get(&new) else {
            continue;
        };
        let consistent = successors[new]
            .iter()
            .zip(&successors[old])
            .all(|(held, base_held)| chosen.get(held) == Some(base_held));
        if !consistent {
            chosen.remove(&new);
            pending.extend(&dependents[new]);
        }
    }
    let mut pairs = chosen
        .into_iter()
        .map(|(new, old)| (nodes[new].1, nodes[old].1))
        .collect::<Vec<_>>();
    pairs.sort_unstable();
    Ok(pairs)
}

/// Restate the model-class and design records that name a record the pass
/// moved out of the geometry: an appearance binding or a tessellation of it
/// stays in its source record, with a loss; and a stored-geometry feature
/// names the bodies of the state after it (§5.10).
fn restate_references(
    ir: &mut CadIr,
    moved: &HashMap<String, String>,
    payload_states: &HashSet<String>,
    native: &HashSet<String>,
    design: Option<&Design>,
    homes: &BTreeMap<String, (Home, &IntermediatePayload<'_>)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let dropped = |id: &str| payload_of(id, |key| native.contains(key)).is_some();
    // The presentation records of a moved shape stay in the GUI document and
    // the shape payload record: the validator resolves a model-class record's
    // target in the current geometry.
    let away = |id: &str| {
        payload_of(id, |key| {
            native.contains(key) || payload_states.contains(key)
        })
        .is_some()
    };
    let before = ir.model.appearance_bindings.len();
    ir.model.appearance_bindings.retain(|binding| {
        let entity = match &binding.target.entity {
            AppearanceTarget::Body(id) => id.as_str(),
            AppearanceTarget::Face(id) => id.as_str(),
            AppearanceTarget::Edge(id) => id.as_str(),
            AppearanceTarget::Vertex(id) => id.as_str(),
            AppearanceTarget::Surface(id) => id.as_str(),
            AppearanceTarget::Curve(id) => id.as_str(),
            AppearanceTarget::Point(id) => id.as_str(),
            AppearanceTarget::Tessellation(id)
            | AppearanceTarget::TriangleGroup {
                tessellation: id, ..
            } => id.as_str(),
            _ => return true,
        };
        !away(entity)
    });
    let bindings = before - ir.model.appearance_bindings.len();
    let before = ir.model.tessellations.len();
    ir.model
        .tessellations
        .retain(|tessellation| !away(tessellation.id.as_str()));
    let tessellations = before - ir.model.tessellations.len();
    if bindings + tessellations > 0 {
        losses.push(FreecadLossCode::AppearanceStateNotTransferred.note(format!(
            "{bindings} appearance binding(s) and {tessellations} tessellation(s) of shapes held outside the current geometry remain in the GUI document and the shape payload records"
        )));
    }

    // A stored-geometry feature names the bodies of the state after it: an
    // evaluation's, or the current state's where it is the `Tip`.
    let tip_repeats = homes
        .iter()
        .filter(|(_, (home, payload))| {
            *home == Home::Native
                && payload.property == "Shape"
                && design.is_some_and(|design| {
                    design.feature_of.get(payload.owner).is_some_and(|feature| {
                        design
                            .member_of
                            .get(feature)
                            .is_some_and(|(body, member)| design.bodies[*body].tip == Some(*member))
                    })
                })
        })
        .filter_map(|(key, (_, payload))| {
            let design = design?;
            let feature = design.feature_of.get(payload.owner)?;
            let (body, _) = design.member_of.get(feature)?;
            Some((key.as_str(), design.bodies[*body].current))
        })
        .collect::<HashMap<_, _>>();
    let current = ir
        .design
        .scopes
        .first()
        .map(|scope| scope.current.clone())
        .unwrap_or_default();
    for feature in &mut ir.design.features {
        let FeatureOperation::Stored {
            bodies: Some(named),
            ..
        } = &mut feature.definition.operation
        else {
            continue;
        };
        let mut restated = Vec::new();
        for body in named.iter() {
            if let Some(state) = payload_of(body.as_str(), |key| tip_repeats.contains_key(key))
                .map(|key| tip_repeats[key])
            {
                restated.extend(current[state].bodies.iter().cloned());
            } else if let Some(id) = moved.get(body.as_str()) {
                restated.push(mint(id.clone())?);
            } else if !dropped(body.as_str()) {
                restated.push(body.clone());
            }
        }
        restated.dedup();
        *named = restated;
    }
    Ok(())
}

fn mint<T: TryFrom<String>>(id: String) -> Result<T, CodecError>
where
    T::Error: std::fmt::Display,
{
    T::try_from(id).map_err(|error| CodecError::malformed(error.to_string()))
}

#[cfg(test)]
mod tests;
