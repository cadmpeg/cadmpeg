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
//! procedure; a flat pattern's, which is the one state of its own timeline, is
//! based on `Empty`; and `Tool(f)`, based on `Empty` with every record its own.
//!
//! The other shapes a document keeps beside its current model are no states
//! and no geometry of it: the `Tip`'s repeat of the current state, a sketch's
//! shape, a datum's display shape (a datum has no topology, §6.2), a binder's
//! copy, the shape of a pattern's stage or of a member the design states no
//! feature for, a suppressed member's copy of the state before it, and the
//! material a dress-up or a pattern adds or removes (§5.4, Rule N case (b)).
//! Each stays in its shape property's native record and the side entry
//! that property names, whose entry record holds the B-rep bytes.

use std::collections::HashMap as SelectionMap;
use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;
type HashMap<K, V> = std::collections::HashMap<K, V, FastBuildHasher>;
type HashSet<T> = std::collections::HashSet<T, FastBuildHasher>;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::evaluation::{BaseChain, Evaluation, StateBase, StateContent, StateDelta};
use cadmpeg_ir::design::feature::{builds_tool_body, FeatureOperation};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameEntry, NameTable};
use cadmpeg_ir::design::refs::{
    EntityRef, Evaluated, InState, Member, Position, RecordRef, StateRef,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, Surface, SurfaceGeometry,
};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{
    BodyId, EdgeId, FaceId, ProceduralCurveId, ProceduralSurfaceId, ProductDefinitionId, ShellId,
    VertexId,
};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::queries::{EditError, ExtentIndex};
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
use crate::native::element_map::NameResolver;
use crate::native::{id_key, payload_of, ObjectRecord, PropertyRecord};

mod key;
mod repeated;

use key::Key;

type IdMap = HashMap<String, String>;
type RecordIds<'a> = HashSet<&'a str>;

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Home {
    Listed,
    Current(usize),
    State { body: usize, member: usize },
    Tool(FeatureId),
    Native,
}

struct BodyStates {
    members: Vec<FeatureId>,
    current: Option<usize>,
    tip: Option<usize>,
}

struct Design {
    scope: ProductDefinitionId,
    bodies: Vec<BodyStates>,
    member_of: HashMap<FeatureId, (usize, usize)>,
    no_tool_body: HashSet<FeatureId>,
    feature_of: HashMap<String, FeatureId>,
}

impl Design {
    fn of(ir: &CadIr) -> Option<Self> {
        let scope = ir.design.scopes.first()?;
        let mut current_by_feature = HashMap::default();
        let mut current_by_container = HashMap::default();
        // Of two current states of one feature or container, neither is read.
        let (mut features_twice, mut containers_twice) = (Vec::new(), Vec::new());
        for (index, state) in scope.current.iter().enumerate() {
            match &state.at {
                Position::After(Member::Feature(feature)) => {
                    if current_by_feature.insert(feature, index).is_some() {
                        features_twice.push(feature);
                    }
                }
                Position::Start(container) | Position::After(Member::Container(container)) => {
                    if current_by_container.insert(container, index).is_some() {
                        containers_twice.push(container);
                    }
                }
            }
        }
        for feature in features_twice {
            current_by_feature.remove(feature);
        }
        for container in containers_twice {
            current_by_container.remove(container);
        }
        let mut bodies = Vec::new();
        let mut member_of = HashMap::default();
        for container in &ir.design.containers {
            let Container::Ordered {
                id,
                kind: kind @ (OrderedKind::Body | OrderedKind::Timeline),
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
            let current = members
                .iter()
                .filter_map(|feature| current_by_feature.get(feature))
                .chain(current_by_container.get(id))
                .min()
                .copied();
            if current.is_none() && *kind == OrderedKind::Body {
                continue;
            }
            let tip = current
                .and_then(|current| scope.current[current].at.feature())
                .and_then(|feature| members.iter().position(|member| member == feature));
            for (index, member) in members.iter().enumerate() {
                member_of.insert(member.clone(), (bodies.len(), index));
            }
            bodies.push(BodyStates {
                members,
                current,
                tip,
            });
        }
        let mut feature_of = ir
            .design
            .features
            .iter()
            .filter_map(|feature| {
                Some((
                    feature.native_ref.clone()?.as_str().to_owned(),
                    feature.id.clone(),
                ))
            })
            .collect::<HashMap<_, _>>();
        feature_of.extend(
            super::unfolds::derived(&ir.design.features)
                .into_iter()
                .map(|(object, unfold)| (object.to_owned(), unfold.clone())),
        );
        Some(Self {
            scope: scope.definition.clone(),
            bodies,
            member_of,
            no_tool_body: ir
                .design
                .features
                .iter()
                .filter(|f| builds_tool_body(&f.definition.operation) == Some(false))
                .map(|f| f.id.clone())
                .collect(),
            feature_of,
        })
    }
}

pub(crate) struct NameSources<'a> {
    pub(crate) schema: crate::persistence::Vocabulary,
    pub(crate) objects: &'a [ObjectRecord],
    pub(crate) properties: &'a [PropertyRecord],
    pub(crate) element_maps: &'a [crate::native::element_map::ElementMapRecord],
    pub(crate) occurrences: &'a [cadmpeg_brep::topology_transfer::TopologyOccurrence],
}

pub(crate) fn state(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    intermediate: &[IntermediatePayload<'_>],
    sources: &NameSources<'_>,
    losses: &mut Vec<LossNote>,
    state_ids: &mut SelectionMap<FeatureId, SelectionMap<String, String>>,
) -> Result<(), CodecError> {
    let NameSources {
        schema,
        objects,
        properties,
        element_maps,
        occurrences,
    } = *sources;
    if intermediate.is_empty() {
        populate_current_names(ir, element_maps, occurrences)?;
        return Ok(());
    }
    let source = Source::of(objects, properties, schema);
    let types = objects
        .iter()
        .map(|object| (object.id().as_str(), object.type_name.as_str()))
        .collect::<HashMap<_, _>>();
    let design = Design::of(ir);
    let listed = ir
        .model
        .product_definitions
        .iter()
        .flat_map(cadmpeg_ir::products::ProductDefinition::listed_bodies)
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
            .fold(HashMap::<&str, Vec<&str>>::default(), |mut held, body| {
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

    for (key, (home, _)) in &homes {
        if let (Home::Current(body), Some(design)) = (home, &design) {
            let Some(current) = design.bodies[*body].current else {
                continue;
            };
            let current = &mut ir.design.scopes[0].current[current];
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
    let tip_shapes = design.as_ref().map_or_else(HashMap::default, |design| {
        homes
            .iter()
            .filter_map(|(key, (home, payload))| {
                if payload.property != "Shape" {
                    return None;
                }
                let feature = design.feature_of.get(payload.owner)?;
                let &(body, member) = design.member_of.get(feature)?;
                (design.bodies[body].tip == Some(member))
                    .then_some((feature.clone(), (key.as_str(), home)))
            })
            .collect::<HashMap<_, _>>()
    });
    let moving = homes
        .iter()
        .filter(|(_, (home, _))| !matches!(home, Home::Listed | Home::Current(_)))
        .map(|(key, _)| key.as_str())
        .collect::<HashSet<_>>();
    if moving.is_empty() {
        populate_current_names(ir, element_maps, occurrences)?;
        if let Some(design) = &design {
            let mut empty = HashMap::default();
            let extents = OnceLock::new();
            for body in &design.bodies {
                let (Some(tip), Some(current)) = (body.tip, body.current) else {
                    continue;
                };
                let feature = &body.members[tip];
                let current_state = &ir.design.scopes[0].current[current];
                if current_state.bodies.is_empty() {
                    continue;
                }
                let mut current = Base::current(
                    ctx,
                    extent_index(&extents, &ir.geometry)?,
                    current_state.at.clone(),
                    &current_state.bodies,
                )?;
                if let Some(&(key, home)) = tip_shapes.get(feature) {
                    state_ids
                        .entry(feature.clone())
                        .or_default()
                        .extend(tip_state_ids(home, key, &mut current, &mut empty)?);
                }
            }
        }
        return Ok(());
    }
    let mut drained = drain(&mut ir.geometry, &moving);
    close_carriers(ctx, &mut ir.geometry, &mut drained)?;
    populate_current_names(ir, element_maps, occurrences)?;
    let maps_by_property = name_resolvers(element_maps);
    let mut occurrences_by_property =
        HashMap::<&str, Vec<&cadmpeg_brep::topology_transfer::TopologyOccurrence>>::default();
    for occurrence in occurrences {
        occurrences_by_property
            .entry(occurrence.property.as_str())
            .or_default()
            .push(occurrence);
    }

    let mut evaluations = Vec::new();
    let mut rebound = HashMap::<String, (String, StateRef)>::default();
    let mut payload_states = HashSet::<String>::default();
    if let Some(design) = &design {
        let states = homes
            .iter()
            .filter_map(|(key, (home, payload))| match home {
                Home::State { body, member } => Some(((*body, *member), (key.as_str(), *payload))),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        let mut inputs = design
            .bodies
            .iter()
            .map(|_| HashMap::default())
            .collect::<Vec<_>>();
        for (&(index, _), &(key, _)) in &states {
            if let Some(records) = drained.remove(key) {
                inputs[index].insert(key, records);
            }
        }
        for (index, body) in design.bodies.iter().enumerate() {
            if let Some(&(key, Home::Native)) =
                body.tip.and_then(|tip| tip_shapes.get(&body.members[tip]))
            {
                if let Some(records) = drained.remove(key) {
                    inputs[index].insert(key, records);
                }
            }
        }
        let inputs = inputs
            .into_iter()
            .map(std::sync::Mutex::new)
            .collect::<Vec<_>>();
        let extents = OnceLock::new();
        let run = |ctx: &DecodeContext<'_>, index: usize| {
            let mut drained = std::mem::take(
                &mut *inputs[index]
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            let body = &design.bodies[index];
            let mut evaluations = Vec::new();
            let mut rebound = HashMap::default();
            let mut payload_states = HashSet::default();
            let mut selections = Vec::new();
            let current = body
                .current
                .map(|current| &ir.design.scopes[0].current[current]);
            let current_base = || -> Result<Option<Base>, CodecError> {
                let Some(current) = current.filter(|current| !current.bodies.is_empty()) else {
                    return Ok(None);
                };
                Ok(Some(Base::current(
                    ctx,
                    extent_index(&extents, &ir.geometry)?,
                    current.at.clone(),
                    &current.bodies,
                )?))
            };
            let mut base = if current.is_some_and(|current| current.at.feature().is_some()) {
                None
            } else {
                current_base()?
            };
            let mut base_names = base
                .as_ref()
                .map(|base| current_state_names(ir, &base.resolved.records))
                .unwrap_or_default();
            for (member, feature) in body.members.iter().enumerate() {
                if body.tip == Some(member) {
                    base = current_base()?;
                    base_names = base
                        .as_ref()
                        .map(|base| current_state_names(ir, &base.resolved.records))
                        .unwrap_or_default();
                    if let (Some(current), Some(&(key, home))) =
                        (&mut base, tip_shapes.get(feature))
                    {
                        selections.push((
                            feature.clone(),
                            tip_state_ids(home, key, current, &mut drained)?,
                        ));
                    }
                }
                let Some((key, payload)) = states.get(&(index, member)) else {
                    continue;
                };
                let topology = drained.remove(*key);
                if topology
                    .as_ref()
                    .is_none_or(|topology| topology.bodies.is_empty())
                {
                    let status = source.status(payload.owner);
                    if status == cadmpeg_ir::design::evaluation::EvaluationStatus::Stale {
                        ctx.charge_entities(1, "state a FreeCAD Body state")?;
                        let id = evaluation_id(key)?;
                        let of =
                            Evaluated::State(Position::After(Member::Feature(feature.clone())));
                        evaluations.push(Evaluation {
                            native_ref: native_record_id(payload.payload.property.clone()),
                            ..Evaluation::new(id, design.scope.clone(), of, status)
                        });
                    }
                    continue;
                }
                let Some(topology) = topology else {
                    continue;
                };
                ctx.charge_entities(1, "state a FreeCAD Body state")?;
                let id = evaluation_id(key)?;
                let (mut chain, resolved) = base.take().map_or_else(
                    || {
                        let limits = &ctx.policy().limits;
                        (
                            BaseChain::new(StateBase::Empty, 0, limits),
                            Resolved::default(),
                        )
                    },
                    |base| (base.chain, base.resolved),
                );
                let reference = chain.link(id.clone())?;
                let snapshot = snapshot(ctx, topology, resolved)?;
                let of = Evaluated::State(Position::After(Member::Feature(feature.clone())));
                let state_names = element_names_for_state(
                    payload.payload.property.as_str(),
                    &maps_by_property,
                    &occurrences_by_property,
                    &snapshot.id_map,
                    &snapshot.resolved.records,
                )?;
                let delta_names = StateDelta::entries_between(&state_names, &base_names);
                selections.push((feature.clone(), snapshot.selection_ids));
                let state = StateRef::new(of.clone());
                rebound.extend(
                    snapshot
                        .renamed
                        .into_iter()
                        .chain(snapshot.bound_ids)
                        .map(|(old, new)| (old, (new, state.clone()))),
                );
                payload_states.insert((*key).to_owned());
                evaluations.push(Evaluation {
                    content: Some(StateContent {
                        base: reference,
                        delta: StateDelta {
                            records: snapshot.records,
                            removed: snapshot.removed,
                            names: delta_names,
                            ..StateDelta::default()
                        },
                    }),
                    native_ref: native_record_id(payload.payload.property.clone()),
                    ..Evaluation::new(id, design.scope.clone(), of, source.status(payload.owner))
                });
                base = Some(Base {
                    chain,
                    resolved: snapshot.resolved,
                });
                base_names = state_names;
            }
            Ok::<_, CodecError>((evaluations, rebound, payload_states, selections))
        };
        let schedule = cadmpeg_core::parallelism::Schedule {
            serial_span: std::time::Duration::ZERO,
            ..Default::default()
        };
        let work = schedule.ordered(
            inputs.len(),
            |index| run(ctx, index),
            || {
                let start = ctx.checkpoint();
                let arena = cadmpeg_core::decode::DecodeArena::new();
                start
                    .resume(&arena)
                    .charge_entities(
                        cadmpeg_core::decode::u64_from_index(states.len()),
                        "state a FreeCAD Body state",
                    )
                    .ok()?;
                Some(start)
            },
            |start, index| {
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let worker = start.resume(&arena);
                let result = run(&worker, index);
                (result, worker.take_trace())
            },
        );
        let parallel = work.parallel.into_iter().map(|(result, trace)| {
            let result = result?;
            if !ctx.accept_trace(&trace) {
                return Err(CodecError::malformed(
                    "Body state charges exceed their admitted extent",
                ));
            }
            Ok(result)
        });
        for result in work.serial.into_iter().chain(parallel) {
            let (states, bound, payloads, ids) = result?;
            evaluations.extend(states);
            rebound.extend(bound);
            payload_states.extend(payloads);
            for (feature, names) in ids {
                state_ids.entry(feature).or_default().extend(names);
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
            let state = StateRef::new(of.clone());
            rebound.extend(
                topology
                    .bodies
                    .iter()
                    .map(|record| record.id.as_str())
                    .chain(topology.faces.iter().map(|record| record.id.as_str()))
                    .chain(topology.edges.iter().map(|record| record.id.as_str()))
                    .chain(topology.vertices.iter().map(|record| record.id.as_str()))
                    .map(|id| (id.to_owned(), (id.to_owned(), state.clone()))),
            );
            payload_states.insert(key.clone());
            evaluations.push(Evaluation {
                content: Some(StateContent {
                    base: StateBase::Empty,
                    delta: StateDelta {
                        records: topology,
                        ..StateDelta::default()
                    },
                }),
                native_ref: native_record_id(payload.payload.property.clone()),
                ..Evaluation::new(
                    evaluation_id(key)?,
                    design.scope.clone(),
                    of,
                    source.status(payload.owner),
                )
            });
        }
    }
    let native = moving
        .iter()
        .filter(|key| !payload_states.contains(**key))
        .map(|key| (*key).to_owned())
        .collect::<HashSet<_>>();
    ir.design.evaluations.extend(evaluations);
    ir.design.evaluations.sort_by(|a, b| a.id.cmp(&b.id));
    restate_references(
        ir,
        &rebound,
        &payload_states,
        &native,
        design.as_ref(),
        &homes,
        losses,
    )
}

fn extent_index<'e, 't>(
    extents: &'e OnceLock<Result<ExtentIndex<'t>, EditError>>,
    geometry: &'t Topology,
) -> Result<&'e ExtentIndex<'t>, CodecError> {
    extents
        .get_or_init(|| ExtentIndex::new(geometry))
        .as_ref()
        .map_err(CodecError::malformed)
}

fn tip_state_ids(
    home: &Home,
    key: &str,
    current: &mut Base,
    drained: &mut HashMap<&str, Topology>,
) -> Result<Vec<(String, String)>, CodecError> {
    let mut ids = Vec::new();
    match home {
        Home::Current(_) | Home::Listed => {
            for id in current
                .resolved
                .records
                .edges
                .iter()
                .map(|edge| edge.id.as_str())
                .chain(
                    current
                        .resolved
                        .records
                        .faces
                        .iter()
                        .map(|face| face.id.as_str()),
                )
            {
                ids.push((id.to_owned(), id.to_owned()));
            }
        }
        Home::Native => {
            if let Some(topology) = drained.get_mut(key) {
                if !topology.bodies.is_empty() {
                    topology.finalize();
                    let mut map = matches(topology, &mut current.resolved)?;
                    repeated::pair(topology, &current.resolved.records, &mut map)?;
                    for id in topology
                        .edges
                        .iter()
                        .map(|edge| edge.id.as_str())
                        .chain(topology.faces.iter().map(|face| face.id.as_str()))
                    {
                        if let Some(current_id) = map.get(id) {
                            ids.push((id.to_owned(), current_id.clone()));
                        }
                    }
                }
            }
        }
        Home::State { .. } | Home::Tool(_) => {}
    }
    Ok(ids)
}

struct EntityIds<'a> {
    faces: HashSet<&'a str>,
    edges: HashSet<&'a str>,
    vertices: HashSet<&'a str>,
}

impl<'a> EntityIds<'a> {
    fn new(faces: &'a [Face], edges: &'a [Edge], vertices: &'a [Vertex]) -> Self {
        Self {
            faces: faces.iter().map(|face| face.id.as_str()).collect(),
            edges: edges.iter().map(|edge| edge.id.as_str()).collect(),
            vertices: vertices.iter().map(|vertex| vertex.id.as_str()).collect(),
        }
    }
}

fn name_resolvers(
    element_maps: &[crate::native::element_map::ElementMapRecord],
) -> HashMap<&str, NameResolver<'_>> {
    element_maps
        .iter()
        .map(|map| (map.property.as_str(), NameResolver::new(&map.maps)))
        .collect()
}

fn name_occurrence(
    entries: &mut BTreeMap<EntityRef, NameEntry>,
    held: &EntityIds<'_>,
    map: &NameResolver<'_>,
    occurrence: &cadmpeg_brep::topology_transfer::TopologyOccurrence,
    id: &str,
) -> Result<(), CodecError> {
    let holds = match occurrence.indexed_name {
        "Face" => held.faces.contains(id),
        "Edge" => held.edges.contains(id),
        "Vertex" => held.vertices.contains(id),
        _ => false,
    };
    if !holds {
        return Ok(());
    }
    let Some(mapped) = map.resolve(occurrence.indexed_name, occurrence.source_index) else {
        return Ok(());
    };
    let Some(text) = NonBlankString::new(mapped) else {
        return Ok(());
    };
    let native =
        crate::facts::native_name_from(cadmpeg_ir::design::names::NativeNameValue::Text(text));
    let entity = mint_entity(occurrence.indexed_name, id)?;
    entries.entry(entity).or_insert(NameEntry {
        native: Some(native),
        ..NameEntry::new()
    });
    Ok(())
}

fn populate_current_names(
    ir: &mut CadIr,
    element_maps: &[crate::native::element_map::ElementMapRecord],
    occurrences: &[cadmpeg_brep::topology_transfer::TopologyOccurrence],
) -> Result<(), CodecError> {
    if ir.design.scopes.is_empty() || element_maps.is_empty() {
        return Ok(());
    }
    let held = EntityIds::new(
        &ir.geometry.faces,
        &ir.geometry.edges,
        &ir.geometry.vertices,
    );
    let maps = name_resolvers(element_maps);
    let mut entries = ir.design.names.entries().clone();
    for occurrence in occurrences {
        let Some(map) = maps.get(occurrence.property.as_str()) else {
            continue;
        };
        let id = occurrence.topology_id.as_str();
        name_occurrence(&mut entries, &held, map, occurrence, id)?;
    }
    ir.design.names = NameTable::from(entries);
    Ok(())
}

fn current_state_names(ir: &CadIr, records: &Topology) -> BTreeMap<EntityRef, NameEntry> {
    let names = ir.design.names.entries();
    records
        .faces
        .iter()
        .map(|face| EntityRef::Face(face.id.clone()))
        .chain(
            records
                .edges
                .iter()
                .map(|edge| EntityRef::Edge(edge.id.clone())),
        )
        .chain(
            records
                .vertices
                .iter()
                .map(|vertex| EntityRef::Vertex(vertex.id.clone())),
        )
        .filter_map(|entity| {
            let entry = names.get(&entity)?.clone();
            Some((entity, entry))
        })
        .collect()
}

fn element_names_for_state(
    property: &str,
    maps: &HashMap<&str, NameResolver<'_>>,
    occurrences: &HashMap<&str, Vec<&cadmpeg_brep::topology_transfer::TopologyOccurrence>>,
    id_map: &IdMap,
    records: &Topology,
) -> Result<BTreeMap<EntityRef, NameEntry>, CodecError> {
    let Some(map) = maps.get(property) else {
        return Ok(BTreeMap::new());
    };
    let Some(items) = occurrences.get(property) else {
        return Ok(BTreeMap::new());
    };
    let held = EntityIds::new(&records.faces, &records.edges, &records.vertices);
    let mut entries = BTreeMap::new();
    for occurrence in items {
        let id = id_map
            .get(occurrence.topology_id.as_str())
            .map_or(occurrence.topology_id.as_str(), String::as_str);
        name_occurrence(&mut entries, &held, map, occurrence, id)?;
    }
    Ok(entries)
}

fn mint_entity(indexed_name: &str, id: &str) -> Result<EntityRef, CodecError> {
    match indexed_name {
        "Face" => Ok(EntityRef::Face(
            FaceId::mint(id).map_err(CodecError::malformed)?,
        )),
        "Edge" => Ok(EntityRef::Edge(
            EdgeId::mint(id).map_err(CodecError::malformed)?,
        )),
        _ => Ok(EntityRef::Vertex(
            VertexId::mint(id).map_err(CodecError::malformed)?,
        )),
    }
}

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
    let configuration = ir
        .design
        .scopes
        .first()
        .and_then(|scope| scope.active_configuration.as_ref());
    let stateless = ir.is_stateless(feature, configuration).unwrap_or(true);
    match payload.property {
        "Shape" if design.bodies[body].tip == Some(member) => {
            let empty = design.bodies[body]
                .current
                .is_some_and(|current| ir.design.scopes[0].current[current].bodies.is_empty());
            if empty {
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
                && !design.no_tool_body.contains(feature) =>
        {
            Home::Tool(feature.clone())
        }
        _ => Home::Native,
    }
}

fn evaluation_id(payload: &str) -> Result<EvaluationId, CodecError> {
    EvaluationId::mint(format!("fcstd:design:evaluation#{payload}")).map_err(CodecError::malformed)
}

fn drain<'a>(geometry: &mut Topology, keys: &HashSet<&'a str>) -> HashMap<&'a str, Topology> {
    let mut out = HashMap::<&str, Topology>::default();
    // The arena list of this module names every arena, or this does not compile.
    macro_rules! listed {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {
            let Topology { $($arena: _),* } = geometry;
        };
    }
    with_arenas!(listed);
    macro_rules! split {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            for record in std::mem::take(&mut geometry.$arena) {
                match payload_of(record.id.as_str(), |key| keys.contains(key)).and_then(|key| keys.get(key)) {
                    Some(&key) => out.entry(key).or_default().$arena.push(record),
                    None => geometry.$arena.push(record),
                }
            }
        )*};
    }
    with_arenas!(split);
    out
}

pub(crate) fn record_ids(topology: &Topology) -> RecordIds<'_> {
    topology.identities().collect()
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
        let shared = share_solved(
            self.id == base.id,
            &self.geometry,
            &base.geometry,
            true,
            SurfaceGeometry::solved,
        );
        if shared {
            self.source_object.clone_from(&base.source_object);
        }
        shared
    }
}

impl Share for Curve {
    fn share(&mut self, base: &Self, _: &[Owners; 2]) -> bool {
        let shared = share_solved(
            self.id == base.id,
            &self.geometry,
            &base.geometry,
            self.parameter_range == base.parameter_range,
            CurveGeometry::solved,
        );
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

/// Ids match, `extra` holds (a curve's parameter range; true for a surface),
/// and the solved geometry matches. A carrier with no solved geometry is
/// compared as itself, so a solved carrier and an unsolved one do not share.
fn share_solved<G, S>(
    ids_match: bool,
    geometry: &G,
    base: &G,
    extra: bool,
    solved: impl for<'a> Fn(&'a G) -> Option<&'a S>,
) -> bool
where
    G: PartialEq,
    S: PartialEq,
{
    if !(ids_match && extra) {
        return false;
    }
    match (solved(geometry), solved(base)) {
        (Some(left), Some(right)) => left == right,
        (None, None) => geometry == base,
        _ => false,
    }
}

#[derive(Default)]
struct Owners {
    surfaces: HashMap<String, String>,
    curves: HashMap<String, String>,
}

impl Owners {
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

fn find<'t, T: ArenaRecord>(records: &'t [T], id: &str) -> Option<(usize, &'t T)> {
    records
        .binary_search_by(|record| record.record_identity().cmp(id))
        .ok()
        .map(|index| (index, &records[index]))
}

fn sort<T: ArenaRecord>(records: &mut [T]) {
    records.sort_unstable_by(|a, b| a.record_identity().cmp(b.record_identity()));
}

fn shells(region: &Region) -> impl Iterator<Item = &ShellId> {
    let marked = match &region.unstated {
        Some(RegionUnstated::Exterior { voids }) => voids.len(),
        Some(RegionUnstated::Unclassified { shells }) => shells.len(),
        Some(RegionUnstated::Voids) | None => 0,
    };
    let count = region.stated_shells().count() - marked;
    region.stated_shells().take(count)
}

#[derive(Default)]
struct Resolved {
    keys: BaseKeyCache,
    records: Topology,
    bodies: Vec<String>,
}

struct Base {
    chain: BaseChain,
    resolved: Resolved,
}

impl Base {
    fn current(
        ctx: &DecodeContext<'_>,
        extents: &ExtentIndex<'_>,
        at: Position,
        bodies: &[BodyId],
    ) -> Result<Self, CodecError> {
        let mut records = extents.records(bodies).map_err(CodecError::malformed)?;
        records.finalize();
        Ok(Self {
            chain: BaseChain::new(StateBase::Current(at), 0, &ctx.policy().limits),
            resolved: Resolved {
                keys: BaseKeyCache::default(),
                records,
                bodies: bodies.iter().map(|body| body.as_str().to_owned()).collect(),
            },
        })
    }
}

fn close_carriers(
    ctx: &DecodeContext<'_>,
    current: &mut Topology,
    drained: &mut HashMap<&str, Topology>,
) -> Result<(), CodecError> {
    current.finalize();
    for records in drained.values_mut() {
        records.finalize();
    }
    let mut keys = drained.keys().copied().collect::<Vec<_>>();
    keys.sort_unstable();
    let mut partitions = vec![&*current];
    partitions.extend(keys.iter().map(|key| &drained[key]));
    let count = partitions
        .iter()
        .map(|records| {
            records.points.len()
                + records.surfaces.len()
                + records.curves.len()
                + records.subds.len()
                + records.pcurves.len()
                + records.procedural_surfaces.len()
                + records.procedural_curves.len()
        })
        .sum();
    let mut carriers = HashMap::with_capacity_and_hasher(count, FastBuildHasher::default());
    let mut owners = Owners::default();
    for records in &partitions {
        macro_rules! index {
            ($($arena:ident),*) => {$(for record in &records.$arena {
                carriers.insert(record.id.as_str(), *records);
            })*};
        }
        index!(
            points,
            surfaces,
            curves,
            subds,
            pcurves,
            procedural_surfaces,
            procedural_curves
        );
        let local = Owners::of(records, &str::to_owned);
        owners.surfaces.extend(local.surfaces);
        owners.curves.extend(local.curves);
    }
    let extras = ctx
        .map_ordered(&partitions, |worker, records| {
            missing_carriers(worker, records, &carriers, &owners)
        })
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    drop(carriers);
    drop(partitions);
    let mut extras = extras.into_iter();
    if let Some(extra) = extras.next() {
        append_carriers(current, extra);
    }
    for (key, extra) in keys.into_iter().zip(extras) {
        if let Some(records) = drained.get_mut(key) {
            append_carriers(records, extra);
        }
    }
    Ok(())
}

fn missing_carriers(
    ctx: &DecodeContext<'_>,
    topology: &Topology,
    carriers: &HashMap<&str, &Topology>,
    owners: &Owners,
) -> Result<Topology, CodecError> {
    let external = |id: &str| {
        carriers
            .get(id)
            .copied()
            .filter(|other| !std::ptr::eq(*other, topology))
    };
    let mut records: Vec<&(dyn Names + Sync)> = Vec::with_capacity(topology.entity_count());
    macro_rules! records {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            for record in &topology.$arena {
                let record: &(dyn Names + Sync) = record;
                records.push(record);
            }
        )*};
    }
    with_arenas!(records);
    let blocks = records.chunks(NAMES_BLOCK).collect::<Vec<_>>();
    let mut pending = Vec::new();
    for block in ctx.map_ordered(&blocks, |ctx, block| {
        let mut pending = Vec::new();
        for record in *block {
            record.names(ctx, &mut |id| {
                if external(id).is_some() {
                    pending.push(id.to_owned());
                }
                Ok(())
            })?;
        }
        Ok::<_, CodecError>(pending)
    }) {
        pending.extend(block?);
    }
    let mut added = HashSet::<String>::default();
    let mut extra = Topology::default();
    while let Some(id) = pending.pop() {
        if !added.insert(id.clone()) {
            continue;
        }
        let Some(records) = external(&id) else {
            continue;
        };
        macro_rules! append {
            ($($arena:ident),*) => {$(
                if let Some((_, record)) = find(&records.$arena, &id) {
                    named(ctx, record, owners, &mut pending)?;
                    extra.$arena.push(record.clone());
                }
            )*};
        }
        append!(
            points,
            surfaces,
            curves,
            subds,
            pcurves,
            procedural_surfaces,
            procedural_curves
        );
    }
    Ok(extra)
}

const NAMES_BLOCK: usize = 1024;

/// A record whose typed references name other records.
trait Names {
    fn names(
        &self,
        ctx: &DecodeContext<'_>,
        visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError>;
}

impl<T: RewriteIdentities> Names for T {
    fn names(
        &self,
        ctx: &DecodeContext<'_>,
        visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.visit_identity_references(ctx, visit)
    }
}

fn append_carriers(topology: &mut Topology, mut extra: Topology) {
    if extra.entity_count() == 0 {
        return;
    }
    macro_rules! extend {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            topology.$arena.append(&mut extra.$arena);
        )*};
    }
    with_arenas!(extend);
    topology.finalize();
}

struct Snapshot {
    records: Topology,
    removed: Vec<RecordRef>,
    renamed: Vec<(String, String)>,
    selection_ids: Vec<(String, String)>,
    bound_ids: Vec<(String, String)>,
    id_map: IdMap,
    resolved: Resolved,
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
    mut base: Resolved,
) -> Result<Snapshot, CodecError> {
    topology.finalize();
    let map = matches(&topology, &mut base)?;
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

    let bound_ids = topology
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .chain(topology.edges.iter().map(|edge| edge.id.as_str()))
        .chain(topology.vertices.iter().map(|vertex| vertex.id.as_str()))
        .map(|id| (id.to_owned(), in_state(id)))
        .collect::<Vec<_>>();

    let selection_ids = topology
        .edges
        .iter()
        .map(|edge| edge.id.as_str())
        .chain(topology.faces.iter().map(|face| face.id.as_str()))
        .map(|id| (id.to_owned(), in_state(id)))
        .collect();

    let mut state = Topology::default();
    let mut stated = Topology::default();
    let mut keys = base.keys;
    let base = base.records;
    let mut restate = Restate {
        ctx,
        workers: cadmpeg_core::parallelism::parallelism(),
        identities: IdentityMap::new(|id: &str| Ok(in_state(id))),
        in_state: &in_state,
        owners: &owners,
        removed: Vec::new(),
    };
    macro_rules! restate_arenas {
        ($($arena:ident: $ty:ty => $variant:ident),*) => {$(
            (state.$arena, stated.$arena) = restate.arena(topology.$arena, &base.$arena)?;
        )*};
    }
    with_arenas!(restate_arenas);
    let removed = restate.finish()?;
    drop(owners);
    keys.invalidate(&stated, &removed, &base, &state);
    close(ctx, &state, &mut stated)?;
    let bodies = renamed.iter().map(|(_, id)| id.clone()).collect();
    Ok(Snapshot {
        records: stated,
        removed,
        renamed,
        selection_ids,
        bound_ids,
        id_map: map,
        resolved: Resolved {
            keys,
            records: state,
            bodies,
        },
    })
}

const RESTATE_CHUNK: usize = 256;

const KEY_CHUNK: usize = 256;

struct Restate<'s, 'c> {
    ctx: &'s DecodeContext<'c>,
    workers: usize,
    identities: IdentityMap<'s>,
    in_state: &'s (dyn Fn(&str) -> String + Sync),
    owners: &'s [Owners; 2],
    removed: Vec<RecordRef>,
}

impl Restate<'_, '_> {
    fn finish(self) -> Result<Vec<RecordRef>, CodecError> {
        self.identities.finish()?;
        Ok(self.removed)
    }

    fn arena<T: Record + Send + Sync>(
        &mut self,
        rows: Vec<T>,
        base: &[T],
    ) -> Result<(Vec<T>, Vec<T>), CodecError> {
        let Self {
            ctx,
            workers,
            ref mut identities,
            in_state,
            owners,
            ref mut removed,
        } = *self;
        let mut kept = vec![false; base.len()];
        let mut state = Vec::with_capacity(rows.len());
        let mut stated = Vec::new();
        let mut push = |row: T, shared: bool| {
            if !shared {
                stated.push(row.clone());
            }
            state.push(row);
        };
        let share = |row: &mut T, kept: &mut [bool]| {
            find(base, row.record_identity()).is_some_and(|(index, base)| {
                kept[index] = true;
                row.share(base, owners)
            })
        };
        let mut done = 0;
        if workers > 1 && rows.len() > RESTATE_CHUNK {
            let chunks = rows.chunks(RESTATE_CHUNK).collect::<Vec<_>>();
            let forks = ctx.fork_each(workers, &chunks, |ctx, chunk| {
                let mut local = IdentityMap::new(|id: &str| Ok(in_state(id)));
                let rows = chunk
                    .iter()
                    .map(|row| {
                        let mut row = row.clone().rewrite_identities(ctx, &mut local).ok()?;
                        let found = find(base, row.record_identity())
                            .map(|(index, base)| (index, row.share(base, owners)));
                        Some((row, found))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((rows, Some(local.into_replacements()?)))
            });
            for mut forked in forks {
                let merged = forked
                    .value
                    .1
                    .take()
                    .is_some_and(|replacements| identities.merge(replacements));
                if !merged || !ctx.commit_fork(&forked) {
                    break;
                }
                for (row, found) in forked.value.0 {
                    let shared = found.is_some_and(|(index, shared)| {
                        kept[index] = true;
                        shared
                    });
                    push(row, shared);
                }
                done += 1;
            }
        }
        for row in rows.into_iter().skip(done * RESTATE_CHUNK) {
            let mut row = row.rewrite_identities(ctx, identities)?;
            let shared = share(&mut row, &mut kept);
            push(row, shared);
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
}

fn close(
    ctx: &DecodeContext<'_>,
    state: &Topology,
    stated: &mut Topology,
) -> Result<(), CodecError> {
    let owners = Owners::of(state, &str::to_owned);
    let mut held = HashSet::<String>::default();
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
    /// produce it. A carrier states its construction without the id, which
    /// pairs only through the carrier.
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

/// Solved value, then the construction that produces it in parentheses, or `n`.
fn produced<V: Serialize, P: Serialize>(
    key: &mut Key<'_>,
    value: &V,
    producer: Option<&P>,
) -> Result<(), CodecError> {
    key.value(value, &[])?;
    match producer {
        Some(construction) => {
            key.tag(b'(');
            key.value(construction, &["id"])?;
            key.tag(b')');
        }
        None => key.tag(b'n'),
    }
    Ok(())
}

/// The owning carrier's id, or `n`, then this construction without its own id.
fn owned<V: Serialize>(
    key: &mut Key<'_>,
    owner: Option<&str>,
    value: &V,
) -> Result<(), CodecError> {
    match owner {
        Some(owner) => key.string(owner),
        None => key.tag(b'n'),
    }
    key.value(value, &["id"])
}

impl Carrier for Point {}
impl Carrier for Pcurve {}
impl Carrier for SubdSurface {}
impl Carrier for Vertex {}
impl Carrier for Edge {}

impl Carrier for Surface {
    fn content(&self, side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        produced(
            key,
            &self.geometry.solved(),
            side.surface_producers.get(self.id.as_str()).copied(),
        )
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
        produced(
            key,
            &(self.geometry.solved(), &self.parameter_range),
            side.curve_producers.get(self.id.as_str()).copied(),
        )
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
        owned(
            key,
            side.surface_owners.get(self.id.as_str()).copied(),
            self,
        )
    }

    fn owner<'o>(&self, owners: &'o Owners) -> Option<&'o str> {
        owners.surfaces.get(self.id.as_str()).map(String::as_str)
    }
}

impl Carrier for ProceduralCurve {
    fn content(&self, side: &Side<'_>, key: &mut Key<'_>) -> Result<(), CodecError> {
        owned(key, side.curve_owners.get(self.id.as_str()).copied(), self)
    }

    fn owner<'o>(&self, owners: &'o Owners) -> Option<&'o str> {
        owners.curves.get(self.id.as_str()).map(String::as_str)
    }
}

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

#[derive(Default)]
struct BaseKeyCache(HashMap<String, Vec<u8>>);

impl BaseKeyCache {
    fn invalidate(
        &mut self,
        delta: &Topology,
        removed: &[RecordRef],
        old: &Topology,
        new: &Topology,
    ) {
        macro_rules! invalidate {
            ($($arena:ident: $ty:ty => $variant:ident),*) => {
                for removed in removed {
                    let id = match removed { $(RecordRef::$variant(id) => id.as_str(),)* };
                    self.0.remove(id);
                }
                $(for row in &delta.$arena { self.0.remove(row.record_identity()); })*
            };
        }
        with_arenas!(invalidate);
        for records in [old, new] {
            macro_rules! linked {
                ($rows:ident) => {
                    for row in &records.$rows {
                        if let Some(id) = row.geometry.procedural_construction() {
                            if !self.0.contains_key(id.as_str())
                                || !self.0.contains_key(row.id.as_str())
                            {
                                self.0.remove(id.as_str());
                                self.0.remove(row.id.as_str());
                            }
                        }
                    }
                };
            }
            linked!(surfaces);
            linked!(curves);
        }
    }

    fn fill(&mut self, side: &Side<'_>) -> Result<(), CodecError> {
        let unmapped = IdMap::default();
        macro_rules! fill {
            ($($arena:ident),*) => {$( {
                let missing = side.records.$arena.iter().filter(|row| !self.0.contains_key(row.record_identity())).collect::<Vec<_>>();
                let keys = Schedule::default().map_chunks(&missing, KEY_CHUNK, |row| {
                    let mut key = Key::new(&unmapped, None);
                    row.content(side, &mut key).map(|()| key.finish().0)
                });
                for (row, key) in missing.into_iter().zip(keys) {
                    self.0.insert(row.record_identity().to_owned(), key?);
                }
            } )*};
        }
        fill!(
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
        Ok(())
    }
}

type ByContent<'a> = HashMap<&'a [u8], (&'a str, VecDeque<&'a str>)>;

fn by_content<'a, T: Carrier>(
    rows: &'a [T],
    keys: &'a BaseKeyCache,
    used: &RecordIds<'_>,
) -> ByContent<'a> {
    let mut by_content =
        ByContent::with_capacity_and_hasher(rows.len(), FastBuildHasher::default());
    for row in rows {
        let id = row.record_identity();
        if !used.contains(id) {
            by_content
                .entry(keys.0[id].as_slice())
                .and_modify(|(_, more)| more.push_back(id))
                .or_insert_with(|| (id, VecDeque::new()));
        }
    }
    by_content
}

fn pair_by_content<'a, T: Carrier + Sync>(
    rows: &[T],
    side: &Side<'_>,
    by_content: &mut ByContent<'a>,
    map: &mut IdMap,
    used: &mut RecordIds<'a>,
    missed: &mut [Option<Vec<String>>],
    unpaired: &mut Vec<usize>,
) -> Result<bool, CodecError> {
    let due = |map: &IdMap, id: &str, missed: &Option<Vec<String>>| {
        !map.contains_key(id)
            && missed
                .as_ref()
                .is_none_or(|names| names.iter().any(|name| map.contains_key(name)))
    };
    unpaired.retain(|&index| !map.contains_key(rows[index].record_identity()));
    let due_now = unpaired
        .iter()
        .copied()
        .filter(|&index| due(map, rows[index].record_identity(), &missed[index]))
        .collect::<Vec<_>>();
    let keyed = {
        let map = &*map;
        Schedule::default().map_chunks(&due_now, KEY_CHUNK, |&index| {
            let mut key = Key::recording_misses(map);
            rows[index]
                .content(side, &mut key)
                .map(|()| key.finish_with_misses())
        })
    };
    let mut keyed = due_now.into_iter().zip(keyed).peekable();
    let mut paired = HashSet::<&str>::default();
    let mut matched = false;
    for &index in &*unpaired {
        let (row, missed) = (&rows[index], &mut missed[index]);
        let id = row.record_identity();
        let early = keyed
            .next_if(|(at, _)| *at == index)
            .map(|(_, keyed)| keyed);
        if !due(map, id, missed) {
            continue;
        }
        let (key, names) = match early {
            Some(Ok((key, names))) if !names.iter().any(|name| paired.contains(name.as_str())) => {
                (key, names)
            }
            _ => {
                let mut key = Key::recording_misses(map);
                row.content(side, &mut key)?;
                key.finish_with_misses()
            }
        };
        *missed = Some(names);
        let Some(old) = by_content
            .get_mut(key.as_slice())
            .and_then(|(first, more)| {
                while used.contains(*first) {
                    *first = more.pop_front()?;
                }
                Some(*first)
            })
        else {
            continue;
        };
        used.insert(old);
        map.insert(id.to_owned(), old.to_owned());
        paired.insert(id);
        matched = true;
    }
    Ok(matched)
}

/// Each record of `topology` that full-snapshot matching pairs with a record
/// of `base`, by its id in the payload, with the base record's id (§5.4).
fn matches(topology: &Topology, base: &mut Resolved) -> Result<IdMap, CodecError> {
    fn pair<'a>(map: &mut IdMap, used: &mut RecordIds<'a>, new: &str, old: &'a str) {
        if used.insert(old) {
            map.insert(new.to_owned(), old.to_owned());
        }
    }

    let records = topology.entity_count();
    let mut map = IdMap::with_capacity_and_hasher(records, FastBuildHasher::default());
    let mut used = RecordIds::with_capacity_and_hasher(records, FastBuildHasher::default());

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

    let new = Side::of(topology);
    let old = Side::of(&base.records);
    base.keys.fill(&old)?;
    macro_rules! carriers {
        ($($arena:ident),*) => {
            let mut pairing = ($((
                by_content(&old.records.$arena, &base.keys, &used),
                new.records.$arena.iter().map(|_| None).collect::<Vec<_>>(),
                (0..new.records.$arena.len()).collect::<Vec<_>>(),
            ),)*);
            loop {
                let mut matched = false;
                let ($($arena,)*) = &mut pairing;
                $(
                    let (by_content, missed, unpaired) = $arena;
                    if !by_content.is_empty() {
                        matched |= pair_by_content(&new.records.$arena, &new, by_content, &mut map, &mut used, missed, unpaired)?;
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

    for (new, old) in couple(&coupled(topology), &coupled(&base.records), &map, &used)? {
        pair(&mut map, &mut used, new, old);
    }
    Ok(map)
}

/// A loop, coedge or face contributes its wire value to the initial partition.
trait Coupled {
    fn label(&self, key: &mut Key<'_>) -> Result<(), CodecError>;
}

impl<T: Serialize> Coupled for T {
    fn label(&self, key: &mut Key<'_>) -> Result<(), CodecError> {
        key.value(self, &["id", "source_object"])
    }
}

type Rows<'a> = (&'static str, Vec<(&'a str, &'a (dyn Coupled + Sync))>);

fn coupled(records: &Topology) -> [Rows<'_>; 3] {
    fn rows<T: ArenaRecord + Serialize + Sync>(
        records: &[T],
    ) -> Vec<(&str, &(dyn Coupled + Sync))> {
        records
            .iter()
            .map(|record| {
                let value: &(dyn Coupled + Sync) = record;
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
    map: &IdMap,
    used: &RecordIds<'_>,
) -> Result<Vec<(&'a str, &'a str)>, CodecError> {
    let unmapped = IdMap::default();
    let mut nodes = Vec::<(&str, &str, &(dyn Coupled + Sync), bool)>::new();
    for ((arena, base), (_, new)) in base.iter().zip(records) {
        nodes.extend(base.iter().map(|&(id, value)| (*arena, id, value, false)));
        nodes.extend(new.iter().map(|&(id, value)| (*arena, id, value, true)));
    }
    let place = nodes
        .iter()
        .enumerate()
        .map(|(index, &(_, id, _, new))| ((new, id), index))
        .collect::<HashMap<_, _>>();
    let sinks = [nodes.len(), nodes.len() + 1];
    let mut colors = Vec::with_capacity(nodes.len() + 2);
    let mut successors = Vec::with_capacity(nodes.len() + 2);
    let keyed = Schedule::default().map_chunks(&nodes, KEY_CHUNK, |&(_, _, value, new)| {
        let open = |id: &str| {
            place.get(&(new, id)).copied().or_else(|| {
                place
                    .contains_key(&(!new, id))
                    .then_some(sinks[usize::from(new)])
            })
        };
        let mut key = Key::new(if new { map } else { &unmapped }, Some(&open));
        value.label(&mut key).map(|()| key.finish())
    });
    let mut labels = HashMap::<(&str, Vec<u8>), usize>::default();
    for (&(arena, ..), keyed) in nodes.iter().zip(keyed) {
        let (shape, held) = keyed?;
        let fresh = labels.len();
        colors.push(*labels.entry((arena, shape)).or_insert(fresh));
        successors.push(held);
    }
    colors.extend([labels.len(), labels.len() + 1]);
    successors.extend([Vec::new(), Vec::new()]);

    let mut count = labels.len() + 2;
    drop(place);
    drop(labels);
    let mut scratch = Vec::with_capacity(successors.iter().map(Vec::len).sum());
    let mut refined = Vec::with_capacity(colors.len());
    let mut classes = loop {
        scratch.clear();
        scratch.extend(successors.iter().flatten().map(|&node| colors[node]));
        let mut remaining = scratch.as_slice();
        let mut signatures =
            HashMap::with_capacity_and_hasher(colors.len(), FastBuildHasher::default());
        refined.clear();
        for (&color, edges) in colors.iter().zip(&successors) {
            let (signature, rest) = remaining.split_at(edges.len());
            remaining = rest;
            let fresh = signatures.len();
            refined.push(*signatures.entry((color, signature)).or_insert(fresh));
        }
        std::mem::swap(&mut colors, &mut refined);
        if signatures.len() == count {
            break vec![VecDeque::new(); signatures.len()];
        }
        count = signatures.len();
    };
    for index in (0..nodes.len()).filter(|&index| !nodes[index].3) {
        classes[colors[index]].push_back(index);
    }
    let mut order = (0..nodes.len())
        .filter(|&index| nodes[index].3)
        .collect::<Vec<_>>();
    order.sort_unstable_by_key(|&index| nodes[index].1);
    let mut chosen = vec![None; successors.len()];
    let mut dependents = vec![Vec::new(); successors.len()];
    let mut pending = Vec::new();
    for new in order {
        let class = &mut classes[colors[new]];
        while class
            .front()
            .is_some_and(|&old| used.contains(nodes[old].1))
        {
            class.pop_front();
        }
        let Some(old) = class.pop_front() else {
            continue;
        };
        chosen[new] = Some(old);
        pending.push(new);
        for &held in &successors[new] {
            dependents[held].push(new);
        }
    }
    while let Some(new) = pending.pop() {
        let Some(old) = chosen[new] else {
            continue;
        };
        let consistent = successors[new]
            .iter()
            .zip(&successors[old])
            .all(|(held, base_held)| chosen[*held] == Some(*base_held));
        if !consistent {
            chosen[new] = None;
            pending.extend(&dependents[new]);
        }
    }
    let mut pairs = nodes
        .iter()
        .zip(chosen)
        .filter_map(|(new, old)| Some((new.1, nodes[old?].1)))
        .collect::<Vec<_>>();
    pairs.sort_unstable();
    Ok(pairs)
}

/// Restate the model-class and design records that name a record the pass
/// moved out of the geometry: one of a record that a state holds names it in
/// that state; an appearance binding or a tessellation of any other moved
/// record stays in its source record, with a loss; and a stored-geometry feature
/// names the bodies of the state after it (§5.10).
fn restate_references(
    ir: &mut CadIr,
    rebound: &HashMap<String, (String, StateRef)>,
    payload_states: &HashSet<String>,
    native: &HashSet<String>,
    design: Option<&Design>,
    homes: &BTreeMap<String, (Home, &IntermediatePayload<'_>)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let dropped = |id: &str| payload_of(id, |key| native.contains(key)).is_some();
    ir.place_targets_in_states(|id| {
        let (id, state) = rebound.get(id)?;
        let id = Some(id.as_str());
        Some(InState {
            id,
            ..InState::new(state)
        })
    })?;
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
            Some((key.as_str(), design.bodies[*body].current?))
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
        let mut push_unique = |id: cadmpeg_ir::ids::BodyId| {
            if !restated.contains(&id) {
                restated.push(id);
            }
        };
        for body in named.iter() {
            if let Some(state) = payload_of(body.as_str(), |key| tip_repeats.contains_key(key))
                .map(|key| tip_repeats[key])
            {
                for id in &current[state].bodies {
                    push_unique(id.clone());
                }
            } else if let Some((id, _)) = rebound.get(body.as_str()) {
                push_unique(mint(id.clone())?);
            } else if !dropped(body.as_str()) {
                push_unique(body.clone());
            }
        }
        *named = restated;
    }
    let appearances = ir
        .model
        .appearances
        .iter()
        .map(|appearance| (appearance.id.as_str(), appearance))
        .collect::<HashMap<_, _>>();
    let uniform_current = uniform_current_appearances(
        &ir.model.appearance_bindings,
        &current,
        &tip_repeats,
        &appearances,
    );
    let away = |id: &str| {
        payload_of(id, |key| {
            native.contains(key) || payload_states.contains(key)
        })
        .is_some()
    };
    let mut bindings = 0usize;
    ir.model.appearance_bindings.retain(|binding| {
        let entity = binding.target.entity.record_id();
        if binding.target.state.is_some() || !entity.is_some_and(away) {
            return true;
        }
        let redundant = binding.target.path.is_none()
            && binding.channels.is_empty()
            && entity
                .and_then(|id| {
                    let key = payload_of(id, |key| tip_repeats.contains_key(key))?;
                    let state = tip_repeats[key];
                    let kind = tip_entity_kind(&binding.target.entity)?;
                    let current = uniform_current.get(&(state, kind))?.as_ref()?;
                    let tip = appearances.get(binding.appearance.as_str())?;
                    Some(same_appearance_value(current, tip))
                })
                .unwrap_or(false);
        if !redundant {
            bindings += 1;
        }
        false
    });
    let before = ir.model.tessellations.len();
    ir.model
        .tessellations
        .retain(|mesh| mesh.state.is_some() || !away(mesh.id.as_str()));
    let tessellations = before - ir.model.tessellations.len();
    if bindings + tessellations > 0 {
        losses.push(FreecadLossCode::AppearanceStateNotTransferred.note(format!(
            "{bindings} appearance binding(s) and {tessellations} tessellation(s) of records held outside the current geometry that no state binding names remain in the GUI document and the side entries of their shapes"
        )));
    }
    Ok(())
}

fn tip_entity_kind(target: &cadmpeg_ir::appearance::AppearanceTarget) -> Option<u8> {
    use cadmpeg_ir::appearance::AppearanceTarget;
    match target {
        AppearanceTarget::Body(_) => Some(0),
        AppearanceTarget::Face(_) => Some(1),
        AppearanceTarget::Edge(_) => Some(2),
        AppearanceTarget::Vertex(_) => Some(3),
        _ => None,
    }
}

fn same_appearance_value(
    left: &cadmpeg_ir::appearance::Appearance,
    right: &cadmpeg_ir::appearance::Appearance,
) -> bool {
    left.base_color == right.base_color
        && left.properties == right.properties
        && left.asset_guid == right.asset_guid
        && left.library_id == right.library_id
        && left.visual_guid == right.visual_guid
        && left.physical_token == right.physical_token
        && left.schema == right.schema
        && left.category == right.category
        && left.textures == right.textures
}

/// For each current state referenced by a `Tip` repeat, record the single
/// uniform appearance held on that Body's current geometry for each entity
/// kind (`Body`, `Face`, `Edge`, `Vertex`). A non-uniform kind stores `None`
/// so a `Tip` binding of that kind is never assumed to match.
fn uniform_current_appearances<'a>(
    appearance_bindings: &[cadmpeg_ir::appearance::AppearanceBinding],
    current: &[cadmpeg_ir::design::evaluation::CurrentState],
    tip_repeats: &HashMap<&str, usize>,
    appearances: &HashMap<&str, &'a cadmpeg_ir::appearance::Appearance>,
) -> HashMap<(usize, u8), Option<&'a cadmpeg_ir::appearance::Appearance>> {
    let mut state_by_payload = HashMap::<&str, usize>::default();
    let wanted_states = tip_repeats.values().copied().collect::<HashSet<_>>();
    for state in wanted_states {
        let Some(entry) = current.get(state) else {
            continue;
        };
        for body in &entry.bodies {
            if let Some(key) = id_key(body.as_str())
                .rsplit_once(':')
                .map(|(prefix, _)| prefix)
            {
                state_by_payload.insert(key, state);
            }
        }
    }
    if state_by_payload.is_empty() {
        return HashMap::default();
    }
    let mut uniform =
        HashMap::<(usize, u8), Option<&'a cadmpeg_ir::appearance::Appearance>>::default();
    for binding in appearance_bindings {
        if binding.target.state.is_some()
            || binding.target.path.is_some()
            || !binding.channels.is_empty()
        {
            continue;
        }
        let Some(kind) = tip_entity_kind(&binding.target.entity) else {
            continue;
        };
        let Some(entity) = binding.target.entity.record_id() else {
            continue;
        };
        let Some(key) = payload_of(entity, |key| state_by_payload.contains_key(key)) else {
            continue;
        };
        let Some(&appearance) = appearances.get(binding.appearance.as_str()) else {
            continue;
        };
        let state = state_by_payload[key];
        uniform
            .entry((state, kind))
            .and_modify(|existing| {
                if existing.is_some_and(|first| !same_appearance_value(first, appearance)) {
                    *existing = None;
                }
            })
            .or_insert(Some(appearance));
    }
    uniform
}

fn mint<T: TryFrom<String>>(id: String) -> Result<T, CodecError>
where
    T::Error: std::fmt::Display,
{
    T::try_from(id).map_err(|error| CodecError::malformed(error.to_string()))
}

#[cfg(test)]
mod tests;
