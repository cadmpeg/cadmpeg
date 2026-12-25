// SPDX-License-Identifier: Apache-2.0
//! Current states of a part's bodies (§5.5): each transferred body that the
//! stored result of a design body names.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::ids::{BodyId, Identity};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;

use super::classes;
use super::history::member_feature_id;
use super::producers::Producer;
use super::StaleRecords;
use crate::ids::neutral_history_id;
use crate::native::feature_tree::{
    part_root, CatiaFeatureContainer, CatiaFeatureMember, CatiaSegmentValue,
};

const PATTERN_CLASSES: [&str; 3] = ["RectPattern", "CircPattern", "UserPattern"];

/// What the part stores about the origin of each geometry body, in body order.
/// An empty slice states nothing.
#[derive(Clone, Copy, Default)]
pub(crate) struct Origins<'a> {
    /// The `BagRep` join entity of each body.
    pub(crate) owners: &'a [Option<u32>],
    /// The result that each body is.
    pub(crate) producers: &'a [Option<Producer>],
}

/// The bodies of the stored results of a part.
#[derive(Default)]
pub(super) struct Assigned {
    /// The stored features whose body follows from the count of solids.
    pub(super) by_count: Vec<FeatureId>,
    /// Native object-record id of each container in the part's object graph.
    pub(super) container_objects: BTreeMap<ContainerId, String>,
}

/// The stated features and containers of a part by their ids.
struct Stated<'i> {
    features: BTreeMap<&'i FeatureId, &'i Feature>,
    containers: BTreeMap<&'i ContainerId, &'i Container>,
    /// The first ordered container that lists each feature, and its members.
    holders: BTreeMap<&'i FeatureId, (&'i ContainerId, &'i [Member])>,
}

impl<'i> Stated<'i> {
    fn new(ir: &'i CadIr) -> Self {
        let mut features = BTreeMap::new();
        for feature in &ir.design.features {
            features.entry(&feature.id).or_insert(feature);
        }
        let mut containers = BTreeMap::new();
        let mut holders = BTreeMap::new();
        for container in &ir.design.containers {
            containers.entry(container.id()).or_insert(container);
            let Container::Ordered { id, members, .. } = container else {
                continue;
            };
            for member in members {
                if let Member::Feature(feature) = member {
                    holders.entry(feature).or_insert((id, members.as_slice()));
                }
            }
        }
        Self {
            features,
            containers,
            holders,
        }
    }

    /// The ordered container that lists `feature`, and its members.
    fn holder(&self, feature: &FeatureId) -> Option<(&'i ContainerId, &'i [Member])> {
        self.holders.get(feature).copied()
    }

    /// The stated feature `entity_id`, where it can have a body. A datum and a
    /// sketch have none.
    fn feature_id(&self, graph_offset: u64, entity_id: u32) -> Option<FeatureId> {
        let id = member_feature_id(graph_offset, entity_id).ok()?;
        let feature = self.features.get(&id)?;
        let bodiless = matches!(
            feature.definition.operation,
            FeatureOperation::Datum(_) | FeatureOperation::Sketch(_)
        );
        (!bodiless).then_some(id)
    }
}

/// State one current state per joined body, and name in each stored feature
/// the bodies that it is. A body the rule does not join stays for
/// [`super::state_unproduced`].
pub(super) fn assign(
    ir: &mut CadIr,
    token: cadmpeg_ir::native::NativeToken,
    origins: Origins<'_>,
    stale: &StaleRecords,
) -> Assigned {
    state(ir, token, origins, stale).unwrap_or_default()
}

fn state(
    ir: &mut CadIr,
    token: cadmpeg_ir::native::NativeToken,
    origins: Origins<'_>,
    stale: &StaleRecords,
) -> Option<Assigned> {
    let namespace = ir.native.own(token)?;
    let containers = namespace
        .arena_as::<CatiaFeatureContainer>("feature_containers")
        .ok()?;
    let root = part_root(containers.iter())?;
    let graph_offset = graph_offset(&root.id)?;
    let in_graph = containers
        .iter()
        .filter(|container| container.object_graph == root.object_graph)
        .collect::<Vec<_>>();
    let container_objects = in_graph
        .iter()
        .filter_map(|container| {
            Some((
                container_id(&container.id)?,
                container.object_record.clone(),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    if ir.design.scopes.is_empty() {
        return Some(Assigned {
            by_count: Vec::new(),
            container_objects,
        });
    }
    let main_entity = root.entity_field("MainTool")?;
    let by_entity = in_graph
        .iter()
        .map(|container| (container.entity_id, *container))
        .collect::<BTreeMap<_, _>>();
    let stated = Stated::new(ir);
    let produced = produced(&stated, &by_entity, main_entity, graph_offset);
    let makers = makers(ir, &stated, origins.producers, &produced, graph_offset);
    if produced.is_empty() && origins.owners.iter().all(Option::is_none) && makers.is_empty() {
        return Some(Assigned {
            by_count: Vec::new(),
            container_objects,
        });
    }
    let mut joins = Joins {
        bodies: BTreeMap::new(),
        features: BTreeMap::new(),
    };
    join_bagrep_body_owners(ir, &stated, origins.owners, &by_entity, &mut joins);
    join_feature_owners(ir, &stated, origins.owners, graph_offset, &mut joins);
    join_makers(ir, &stated, &makers, &mut joins);
    let named_by_tree = joins
        .bodies
        .values()
        .flatten()
        .cloned()
        .chain(joins.features.values().flatten().cloned())
        .collect::<BTreeSet<_>>();
    join_unique_solid(ir, &produced, main_entity, &named_by_tree, &mut joins);
    if joins.bodies.is_empty() && joins.features.is_empty() {
        return Some(Assigned {
            by_count: Vec::new(),
            container_objects,
        });
    }
    let sources = sole_sources(&stated, &by_entity, main_entity, graph_offset);
    let mut results = BTreeMap::new();
    for (native, feature) in &produced {
        if let Some(id) = container_id(&native.id) {
            results.entry(id).or_insert(feature);
        }
    }
    let design_objects = ir
        .native
        .own(token)
        .and_then(|namespace| {
            namespace
                .arenas()
                .iter()
                .find(|(name, _)| name.as_str() == "design_objects")
                .map(|(_, records)| {
                    records
                        .iter()
                        .map(|record| record.id().to_owned())
                        .collect::<BTreeSet<_>>()
                })
        })
        .unwrap_or_default();
    let mut current = Vec::new();
    for (body, members) in joins.bodies {
        let Some(container) = stated.containers.get(&body) else {
            continue;
        };
        let Some(at) = current_position(container, results.get(&body).copied()) else {
            continue;
        };
        let status = state_status(&stated, &container_objects, stale, &at);
        let native_ref = body_native_ref(graph_offset, entity_of(body.as_str()), &design_objects);
        current.push(CurrentState {
            at,
            bodies: members,
            poses: BTreeMap::new(),
            status,
            native_ref,
        });
    }
    for (feature, members) in joins.features {
        let at = Position::After(Member::Feature(feature.clone()));
        let status = state_status(&stated, &container_objects, stale, &at);
        current.push(CurrentState {
            at,
            bodies: members,
            poses: BTreeMap::new(),
            status,
            native_ref: body_native_ref(graph_offset, entity_of(feature.as_str()), &design_objects),
        });
    }
    if current.is_empty() {
        return Some(Assigned {
            by_count: Vec::new(),
            container_objects,
        });
    }
    let mut assigned = name_stored(ir, &current, &makers, &sources, &named_by_tree);
    assigned.container_objects = container_objects;
    ir.design.scopes[0].current = current;
    Some(assigned)
}

/// The feature whose result each body is. A solid that a later member of an
/// ordered body replaces has none.
fn makers(
    ir: &CadIr,
    stated: &Stated<'_>,
    producers: &[Option<Producer>],
    produced: &[(&CatiaFeatureContainer, FeatureId)],
    graph_offset: u64,
) -> BTreeMap<BodyId, FeatureId> {
    if producers.len() != ir.geometry.bodies.len() {
        return BTreeMap::new();
    }
    let results = produced
        .iter()
        .filter_map(|(native, result)| Some((container_id(&native.id)?, result)))
        .collect::<BTreeMap<_, _>>();
    let replaced = |feature: &FeatureId| {
        stated.holder(feature).is_some_and(|(container, members)| {
            results
                .get(container)
                .is_some_and(|result| follows(members, result, feature))
        })
    };
    ir.geometry
        .bodies
        .iter()
        .zip(producers)
        .filter_map(|(body, producer)| {
            let Producer { entity, owner } = (*producer)?;
            let feature = stated
                .feature_id(graph_offset, entity)
                .or_else(|| stated.feature_id(graph_offset, owner?))?;
            let solid = body.kind == BodyKind::Solid;
            (!solid || !replaced(&feature)).then(|| (body.id.clone(), feature))
        })
        .collect()
}

/// Join each body without a join to the ordered body that lists the feature that
/// makes it, or to that feature where no ordered container lists it.
fn join_makers(
    ir: &CadIr,
    stated: &Stated<'_>,
    makers: &BTreeMap<BodyId, FeatureId>,
    joins: &mut Joins,
) {
    let joined = joins
        .bodies
        .values()
        .chain(joins.features.values())
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>();
    for body in &ir.geometry.bodies {
        let Some(maker) = makers.get(&body.id).filter(|_| !joined.contains(&body.id)) else {
            continue;
        };
        let bodies = match stated.holder(maker) {
            Some((container, _)) => joins.bodies.entry(container.clone()).or_default(),
            None => joins.features.entry(maker.clone()).or_default(),
        };
        bodies.push(body.id.clone());
    }
}

/// Whether `members` lists `later` after `feature`.
fn follows(members: &[Member], later: &FeatureId, feature: &FeatureId) -> bool {
    let position = |feature: &FeatureId| {
        members
            .iter()
            .position(|member| matches!(member, Member::Feature(id) if id == feature))
    };
    position(later) > position(feature)
}

/// The stored solid of each body in which no other member makes or changes
/// material.
fn sole_sources(
    stated: &Stated<'_>,
    by_entity: &BTreeMap<u32, &CatiaFeatureContainer>,
    main_entity: u32,
    graph_offset: u64,
) -> BTreeMap<ContainerId, FeatureId> {
    let mut sources = BTreeMap::new();
    for body in by_entity
        .values()
        .filter(|container| is_body(container, main_entity))
    {
        let (Some(listed), Some(id)) = (body.members(), container_id(&body.id)) else {
            continue;
        };
        let mut makers = listed.iter().filter(|member| {
            let set = by_entity
                .get(&member.entity_id)
                .is_some_and(|set| set.is_body_or_set() && !is_body(set, main_entity));
            let passive = member_class(member, by_entity)
                .map(classes::operation)
                .is_some_and(|operation| operation.keeps_solid());
            !set && !passive
        });
        let (Some(only), None) = (makers.next(), makers.next()) else {
            continue;
        };
        if member_class(only, by_entity) == Some(classes::STORED_SOLID) {
            if let Some(feature) = stated.feature_id(graph_offset, only.entity_id) {
                sources.insert(id, feature);
            }
        }
    }
    sources
}

/// Name in each stored feature the bodies of the current states that it is:
/// the bodies that its result names, or the body of a container that holds no
/// other source of material.
fn name_stored(
    ir: &mut CadIr,
    current: &[CurrentState],
    makers: &BTreeMap<BodyId, FeatureId>,
    sources: &BTreeMap<ContainerId, FeatureId>,
    joined: &BTreeSet<BodyId>,
) -> Assigned {
    let mut assigned = Assigned::default();
    let mut named = BTreeMap::<FeatureId, Vec<BodyId>>::new();
    let stated = Stated::new(ir);
    let solids = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| body.id.clone())
        .collect::<BTreeSet<_>>();
    for state in current {
        for body in &state.bodies {
            let solid = solids.contains(body);
            let source = |container| sources.get(container).filter(|_| solid);
            let made = makers.get(body);
            let maker = match (made, &state.at) {
                (Some(feature), _) => stated
                    .holder(feature)
                    .and_then(|(container, _)| source(container))
                    .or(made),
                (None, Position::After(Member::Feature(feature))) => match stated.holder(feature) {
                    Some((container, _)) => source(container),
                    None => Some(feature),
                },
                (None, Position::After(Member::Container(container))) => source(container),
                (None, _) => None,
            };
            let Some(maker) = maker else {
                continue;
            };
            named.entry(maker.clone()).or_default().push(body.clone());
            if !joined.contains(body) {
                assigned.by_count.push(maker.clone());
            }
        }
    }
    for state in current {
        if let Position::After(Member::Feature(feature)) = &state.at {
            if let Some(bodies) = named.get_mut(feature) {
                bodies.retain(|body| state.bodies.contains(body));
            }
        }
    }
    let mut stored = BTreeSet::new();
    for feature in &mut ir.design.features {
        if let FeatureOperation::Stored { bodies, .. } = &mut feature.definition.operation {
            stored.insert(feature.id.clone());
            *bodies = named
                .remove(&feature.id)
                .filter(|bodies| !bodies.is_empty());
        }
    }
    assigned.by_count.retain(|feature| stored.contains(feature));
    assigned
}

/// The bodies that have a producing result, and the feature of each result.
fn produced<'a>(
    stated: &Stated<'_>,
    by_entity: &BTreeMap<u32, &'a CatiaFeatureContainer>,
    main_entity: u32,
    graph_offset: u64,
) -> Vec<(&'a CatiaFeatureContainer, FeatureId)> {
    by_entity
        .values()
        .filter(|container| is_body(container, main_entity))
        .filter_map(|body| {
            let feature = result_member(body, by_entity, stated, graph_offset)?;
            Some((*body, feature))
        })
        .collect()
}

/// The body whose current solid is the one solid of a part, where the scene
/// tree gives no owner for that solid.
///
/// `containers` holds the containers of the part's graph by entity.
pub(crate) fn body_of_one_solid(
    ir: &CadIr,
    containers: &BTreeMap<u32, &CatiaFeatureContainer>,
    root: &CatiaFeatureContainer,
) -> Option<u32> {
    let main_entity = root.entity_field("MainTool")?;
    let produced = produced(
        &Stated::new(ir),
        containers,
        main_entity,
        graph_offset(&root.id)?,
    );
    Some(main_or_only(&produced, main_entity)?.entity_id)
}

/// The main body where it has a result, or else the one body that has one.
fn main_or_only<'a>(
    produced: &[(&'a CatiaFeatureContainer, FeatureId)],
    main_entity: u32,
) -> Option<&'a CatiaFeatureContainer> {
    let main = produced
        .iter()
        .find(|(body, _)| body.entity_id == main_entity);
    match (main, produced) {
        (Some((body, _)), _) | (None, [(body, _)]) => Some(body),
        _ => None,
    }
}

fn is_body(container: &CatiaFeatureContainer, main_entity: u32) -> bool {
    if !container.is_body_or_set() {
        return false;
    }
    if container.class.name == "MechanicalTool"
        || container.class.name == "GSMTool"
        || container.class.name == "Open_body"
        || container.entity_id == main_entity
    {
        return true;
    }
    container.members().is_some_and(|listed| {
        listed.iter().any(|member| {
            member
                .target
                .as_ref()
                .and_then(|target| target.class.as_ref())
                .is_some_and(|class| produces_body(&class.name))
        })
    })
}

fn result_member(
    body: &CatiaFeatureContainer,
    by_entity: &BTreeMap<u32, &CatiaFeatureContainer>,
    stated: &Stated<'_>,
    graph_offset: u64,
) -> Option<FeatureId> {
    let listed = body.members()?;
    let container_id = container_id(&body.id)?;
    let container = stated.containers.get(&container_id)?;
    let at = rollback_limit(container, listed, graph_offset).unwrap_or(listed.len());
    if let Some(entity) = result_out_feature(body, listed, at, by_entity) {
        return stated.feature_id(graph_offset, entity);
    }
    listed[..at].iter().rev().find_map(|member| {
        let class = member_class(member, by_entity)?;
        produces_body(class)
            .then(|| stated.feature_id(graph_offset, member.entity_id))
            .flatten()
    })
}

fn result_out_feature(
    body: &CatiaFeatureContainer,
    listed: &[CatiaFeatureMember],
    at: usize,
    by_entity: &BTreeMap<u32, &CatiaFeatureContainer>,
) -> Option<u32> {
    let mut hits = body
        .segments
        .iter()
        .filter(|segment| segment.name == "ResultOUT");
    let segment = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    let (entity, token) = match &segment.value {
        CatiaSegmentValue::FieldOf { record, name, .. } if name == "ResultOUT" => {
            (record.entity_id, false)
        }
        CatiaSegmentValue::Token(reference) => (reference.entity_id, true),
        _ => return None,
    };
    listed[..at]
        .iter()
        .any(|member| member.entity_id == entity)
        .then_some(())?;
    let class = listed[..at]
        .iter()
        .find(|member| member.entity_id == entity)
        .and_then(|member| member_class(member, by_entity))?;
    let selects = if token {
        class == classes::STORED_SOLID
    } else {
        produces_body(class)
    };
    selects.then_some(entity)
}

struct Joins {
    bodies: BTreeMap<ContainerId, Vec<BodyId>>,
    features: BTreeMap<FeatureId, Vec<BodyId>>,
}

fn join_bagrep_body_owners(
    ir: &CadIr,
    stated: &Stated<'_>,
    owners: &[Option<u32>],
    by_entity: &BTreeMap<u32, &CatiaFeatureContainer>,
    joins: &mut Joins,
) {
    if owners.len() != ir.geometry.bodies.len() {
        return;
    }
    for (body, owner) in ir.geometry.bodies.iter().zip(owners) {
        let Some(entity) = owner else {
            continue;
        };
        let Some(native) = by_entity.get(entity) else {
            continue;
        };
        if !native.is_body_or_set() {
            continue;
        }
        let Some(id) = container_id(&native.id) else {
            continue;
        };
        if !stated.containers.contains_key(&id) {
            continue;
        }
        joins.bodies.entry(id).or_default().push(body.id.clone());
    }
}

fn join_unique_solid(
    ir: &CadIr,
    produced: &[(&CatiaFeatureContainer, FeatureId)],
    main_entity: u32,
    named_by_tree: &BTreeSet<BodyId>,
    joins: &mut Joins,
) {
    let solids = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .collect::<Vec<_>>();
    if let [solid] = solids.as_slice() {
        if !named_by_tree.contains(&solid.id) {
            if let Some(body) = main_or_only(produced, main_entity) {
                if let Some(id) = container_id(&body.id) {
                    joins.bodies.entry(id).or_default().push(solid.id.clone());
                }
            }
        }
    }
}

fn join_feature_owners(
    ir: &CadIr,
    stated: &Stated<'_>,
    owners: &[Option<u32>],
    graph_offset: u64,
    joins: &mut Joins,
) {
    if owners.len() != ir.geometry.bodies.len() {
        return;
    }
    let joined = joins
        .bodies
        .values()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>();
    for (body, owner) in ir.geometry.bodies.iter().zip(owners) {
        if joined.contains(&body.id) {
            continue;
        }
        let Some(entity) = owner else {
            continue;
        };
        let Some(feature) = stated.feature_id(graph_offset, *entity) else {
            continue;
        };
        joins
            .features
            .entry(feature)
            .or_default()
            .push(body.id.clone());
    }
}

fn current_position(container: &Container, result: Option<&FeatureId>) -> Option<Position> {
    match container {
        Container::Ordered { kind, .. } => (*kind == OrderedKind::Body)
            .then(|| rollback_position(container))
            .flatten(),
        Container::Unordered { members, .. } => {
            if let Some(feature) = result {
                members
                    .iter()
                    .any(|member| member == &Member::Feature(feature.clone()))
                    .then(|| Position::After(Member::Feature(feature.clone())))
            } else {
                None
            }
        }
        Container::Unstated { .. } => None,
    }
}

/// The position up to which an ordered container is built.
fn rollback_position(container: &Container) -> Option<Position> {
    match container {
        Container::Ordered {
            id, rollback: None, ..
        } => Some(Position::After(Member::Container(id.clone()))),
        _ => container.rollback_position(),
    }
}

/// The current positions of the bodies and the ordered sets that no stated
/// current state holds. A body that a Boolean absorbs has none.
pub(super) fn unstated_positions(ir: &CadIr) -> Vec<Position> {
    let stated = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .map(|state| &state.at)
        .collect::<Vec<_>>();
    let absorbed = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Combine(combine) => match &combine.tools.picks {
                Picks::Named(picks) => Some(picks.as_slice()),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .filter_map(|pick| match &pick.target {
            PickTarget::ContainerResult(container) => Some(container),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    ir.design
        .containers
        .iter()
        .filter_map(|container| {
            let Container::Ordered { id, members, .. } = container else {
                return None;
            };
            let held = stated.iter().any(|at| match at {
                Position::Start(of) | Position::After(Member::Container(of)) => of == id,
                Position::After(member) => members.contains(member),
            });
            (!members.is_empty() && !held && !absorbed.contains(id)).then_some(())?;
            rollback_position(container).filter(|at| matches!(at, Position::After(_)))
        })
        .collect()
}

/// The update status of the current state at `at`.
pub(super) fn status_of_position(
    ir: &CadIr,
    container_objects: &BTreeMap<ContainerId, String>,
    stale: &StaleRecords,
    at: &Position,
) -> EvaluationStatus {
    state_status(&Stated::new(ir), container_objects, stale, at)
}

fn state_status(
    stated: &Stated<'_>,
    container_objects: &BTreeMap<ContainerId, String>,
    stale: &StaleRecords,
    at: &Position,
) -> EvaluationStatus {
    let container_stale = |id: &ContainerId| {
        container_objects
            .get(id)
            .is_some_and(|obj| stale.containers.contains(obj.as_str()))
    };
    let feature_stale = |id: &FeatureId| {
        stated.features.get(id).is_some_and(|feature| {
            feature.suppressed != Some(Dimension::Literal(true))
                && feature
                    .native_ref
                    .as_ref()
                    .is_some_and(|nat| stale.solid_features.contains(nat.as_str()))
        })
    };
    let any_member_stale = |members: &[Member]| {
        members.iter().any(|member| match member {
            Member::Feature(id) => feature_stale(id),
            Member::Container(_) => false,
        })
    };
    let is_stale = match at {
        Position::Start(id) => container_stale(id),
        Position::After(Member::Container(id)) => {
            container_stale(id)
                || stated
                    .containers
                    .get(id)
                    .is_some_and(|container| match container {
                        Container::Ordered { members, .. } => any_member_stale(members),
                        Container::Unordered { members, .. } => members.iter().any(
                            |member| matches!(member, Member::Feature(id) if feature_stale(id)),
                        ),
                        Container::Unstated { .. } => false,
                    })
        }
        Position::After(Member::Feature(feature)) => match stated.holder(feature) {
            Some((container, members)) => {
                let end = members
                    .iter()
                    .position(|member| matches!(member, Member::Feature(id) if id == feature))
                    .map_or(members.len(), |idx| idx + 1);
                container_stale(container) || any_member_stale(&members[..end])
            }
            None => feature_stale(feature),
        },
    };
    if is_stale {
        EvaluationStatus::Stale
    } else {
        EvaluationStatus::Current
    }
}

/// The current state at `at`, whose bodies do not transfer.
pub(super) fn without_bodies(at: Position, status: EvaluationStatus) -> CurrentState {
    CurrentState {
        at,
        bodies: Vec::new(),
        poses: BTreeMap::new(),
        status,
        native_ref: None,
    }
}

fn rollback_limit(
    container: &Container,
    listed: &[CatiaFeatureMember],
    graph_offset: u64,
) -> Option<usize> {
    let Container::Ordered { rollback, .. } = container else {
        return Some(listed.len());
    };
    match rollback {
        None | Some(Rollback::End) => Some(listed.len()),
        Some(Rollback::Before(Member::Feature(feature))) => listed.iter().position(|member| {
            member_feature_id(graph_offset, member.entity_id)
                .ok()
                .as_ref()
                == Some(feature)
        }),
        Some(Rollback::Before(Member::Container(_))) => None,
    }
}

/// Whether `class` is a body-producing feature other than a stored `Solid`.
pub(super) fn is_solid_feature(class: &str) -> bool {
    produces_body(class) && class != classes::STORED_SOLID
}

fn produces_body(class: &str) -> bool {
    classes::BODY_FEATURES.contains(&class)
        || classes::boolean(class).is_some()
        || PATTERN_CLASSES.contains(&class)
        || classes::SHEET_METAL.contains(&class)
        || matches!(class, classes::STORED_SOLID | "GSMLoft" | "MultiPad")
        || class.starts_with("Manifold Solid")
}

fn member_class<'a>(
    member: &'a CatiaFeatureMember,
    by_entity: &BTreeMap<u32, &'a CatiaFeatureContainer>,
) -> Option<&'a str> {
    member
        .target
        .as_ref()
        .and_then(|target| target.class.as_ref())
        .map(|class| class.name.as_str())
        .or_else(|| {
            by_entity
                .get(&member.entity_id)
                .map(|container| container.class.name.as_str())
        })
}

fn container_id(native_id: &str) -> Option<ContainerId> {
    neutral_history_id(native_id, &cadmpeg_ir::identity_component!("container"))
        .ok()
        .map(ContainerId::from)
}

fn graph_offset(native_id: &str) -> Option<u64> {
    native_id
        .rsplit_once('#')?
        .1
        .split_once('-')?
        .0
        .parse()
        .ok()
}

fn entity_of(id: &str) -> Option<u32> {
    id.rsplit_once('-')?.1.parse().ok()
}

/// The design object of `entity_id`, only when the native design objects
/// hold it.
fn body_native_ref(
    graph_offset: u64,
    entity_id: Option<u32>,
    design_objects: &BTreeSet<String>,
) -> Option<Identity> {
    let id = crate::native::design_object_id(graph_offset, entity_id?);
    if !design_objects.contains(&id) {
        return None;
    }
    Identity::new(id).ok()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{entity_of, result_out_feature, CadIr, FeatureOperation, Member, Position};
    use crate::native::feature_tree::{
        CatiaCompactSegment, CatiaFeatureContainer, CatiaFeatureMember, CatiaFeatureReference,
        CatiaFeatureTarget, CatiaFieldToken, CatiaSegmentValue,
    };
    use crate::native::CatiaDesignClass;

    fn class(name: &str) -> CatiaDesignClass {
        CatiaDesignClass {
            entry: name.to_owned(),
            name: name.to_owned(),
        }
    }

    fn member(entity_id: u32, class_name: &str) -> CatiaFeatureMember {
        CatiaFeatureMember {
            payload_offset: 0,
            entity_id,
            persistent_id: entity_id,
            target: Some(CatiaFeatureTarget {
                entity_record: format!("entity-{entity_id}"),
                object_record: format!("object-{entity_id}"),
                class: Some(class(class_name)),
            }),
        }
    }

    fn body_with_token_result(entity_id: u32) -> CatiaFeatureContainer {
        CatiaFeatureContainer {
            id: "body".to_owned(),
            object_graph: "graph".to_owned(),
            object_record: "object-body".to_owned(),
            entity_record: "entity-body".to_owned(),
            entity_id: 1,
            class: class("MechanicalTool"),
            segments: vec![CatiaCompactSegment {
                payload_offset: 0,
                tag: CatiaFieldToken::Tag(34),
                entry: "ResultOUT".to_owned(),
                name: "ResultOUT".to_owned(),
                value: CatiaSegmentValue::Token(CatiaFeatureReference {
                    payload_offset: 0,
                    entity_id,
                    target: None,
                }),
            }],
            unsegmented_payload_offset: None,
        }
    }

    #[test]
    fn a_token_result_selects_only_a_solid_record() {
        let listed = [member(10, "Pad"), member(11, "Solid")];
        let by_entity = BTreeMap::new();
        let to_solid = body_with_token_result(11);
        assert_eq!(
            result_out_feature(&to_solid, &listed, listed.len(), &by_entity),
            Some(11)
        );
        let to_pad = body_with_token_result(10);
        assert_eq!(
            result_out_feature(&to_pad, &listed, listed.len(), &by_entity),
            None
        );
    }

    fn assign_owner(ir: &mut CadIr, owner: u32) {
        super::assign(
            ir,
            cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
            super::Origins {
                owners: &[Some(owner)],
                producers: &[],
            },
            &super::StaleRecords::default(),
        );
    }

    fn container_id_of(entity: u32) -> cadmpeg_ir::design::ids::ContainerId {
        crate::ids::neutral_history_id(
            &format!("catia:outer:feature-container#{:010}-{entity:010}", 1),
            &cadmpeg_ir::identity_component!("container"),
        )
        .map(cadmpeg_ir::design::ids::ContainerId::from)
        .expect("container identity")
    }

    fn feature_id_of(entity: u32) -> cadmpeg_ir::design::ids::FeatureId {
        super::super::history::member_feature_id(1, entity).expect("feature identity")
    }

    fn native_container(
        entity: u32,
        class_name: &str,
        segments: Vec<CatiaCompactSegment>,
    ) -> CatiaFeatureContainer {
        CatiaFeatureContainer {
            id: format!("catia:outer:feature-container#{:010}-{entity:010}", 1),
            object_graph: "graph".to_owned(),
            object_record: format!("object-{entity}"),
            entity_record: format!("entity-{entity}"),
            entity_id: entity,
            class: class(class_name),
            segments,
            unsegmented_payload_offset: None,
        }
    }

    fn token_segment(name: &str, entity_id: u32) -> CatiaCompactSegment {
        CatiaCompactSegment {
            payload_offset: 0,
            tag: CatiaFieldToken::Tag(34),
            entry: name.to_owned(),
            name: name.to_owned(),
            value: CatiaSegmentValue::Token(CatiaFeatureReference {
                payload_offset: 0,
                entity_id,
                target: None,
            }),
        }
    }

    fn list_segment(members: Vec<CatiaFeatureMember>) -> CatiaCompactSegment {
        CatiaCompactSegment {
            payload_offset: 0,
            tag: CatiaFieldToken::Tag(34),
            entry: "_FtrList".to_owned(),
            name: "_FtrList".to_owned(),
            value: CatiaSegmentValue::List(members),
        }
    }

    fn stored_feature(entity: u32) -> cadmpeg_ir::design::feature::Feature {
        cadmpeg_ir::design::feature::Feature {
            id: feature_id_of(entity),
            name: None,
            suppressed: None,
            definition: cadmpeg_ir::design::feature::FeatureDefinition {
                operation: cadmpeg_ir::design::feature::FeatureOperation::Stored {
                    bodies: None,
                    tessellations: Vec::new(),
                    origin: cadmpeg_ir::design::feature::StoredOrigin::Base {},
                    native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                    source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
                },
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        }
    }

    fn current_ir(
        containers: &[CatiaFeatureContainer],
        features: Vec<cadmpeg_ir::design::feature::Feature>,
        design_containers: Vec<cadmpeg_ir::design::container::Container>,
    ) -> cadmpeg_ir::document::CadIr {
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: cadmpeg_ir::ids::BodyId::mint("catia:test:body#solid").expect("identity"),
            kind: cadmpeg_ir::topology::BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        ir.design.features = features;
        ir.design.containers = design_containers;
        ir.design
            .scopes
            .push(cadmpeg_ir::design::scope::DesignScope {
                definition: cadmpeg_ir::ids::ProductDefinitionId::mint(
                    "catia:test:definition#part",
                )
                .expect("identity"),
                roots: Vec::new(),
                active_configuration: None,
                active_arrangements: std::collections::BTreeSet::default(),
                occurrences: std::collections::BTreeMap::default(),
                current: Vec::new(),
                unproduced: std::collections::BTreeSet::default(),
                unstated: None,
            });
        crate::test_support::with_service_context(|ctx| {
            ir.native
                .own_mut(cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec))
                .set_arena(ctx, "feature_containers", containers)
                .expect("native containers");
        });
        ir
    }

    fn ordered_body(
        entity: u32,
        members: Vec<cadmpeg_ir::design::refs::Member>,
    ) -> cadmpeg_ir::design::container::Container {
        cadmpeg_ir::design::container::Container::Ordered {
            id: container_id_of(entity),
            name: None,
            kind: cadmpeg_ir::design::container::OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback: Some(cadmpeg_ir::design::container::Rollback::End),
            placement: None,
        }
    }

    #[test]
    fn a_feature_owner_keeps_the_solid_off_the_unique_solid_join() {
        let pad = 10;
        let mut ir = current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(
                    2,
                    "MechanicalTool",
                    vec![list_segment(vec![member(pad, "Pad")])],
                ),
            ],
            vec![stored_feature(pad)],
            vec![ordered_body(
                2,
                vec![cadmpeg_ir::design::refs::Member::Feature(feature_id_of(
                    pad,
                ))],
            )],
        );
        assign_owner(&mut ir, pad);
        let [state] = ir.design.scopes[0].current.as_slice() else {
            panic!("one current state");
        };
        assert_eq!(
            state.at,
            cadmpeg_ir::design::refs::Position::After(cadmpeg_ir::design::refs::Member::Feature(
                feature_id_of(pad)
            ))
        );
        assert_eq!(state.bodies, vec![ir.geometry.bodies[0].id.clone()]);
    }

    #[test]
    fn a_sketch_owner_leaves_the_body_unproduced() {
        let owner = 10;
        let mut drawn = stored_feature(owner);
        drawn.definition.operation = FeatureOperation::Sketch(
            cadmpeg_ir::design::ids::SketchId::mint("catia:test:sketch#1").expect("sketch"),
        );
        let containers = [
            native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
            native_container(2, "MechanicalTool", Vec::new()),
        ];
        let mut ir = current_ir(&containers, vec![drawn], vec![ordered_body(2, Vec::new())]);
        assign_owner(&mut ir, owner);
        assert!(ir.design.scopes[0].current.is_empty());
    }

    #[test]
    fn a_gsmtool_owner_without_a_producing_member_leaves_the_body_unproduced() {
        let pad = 10;
        let set = 3;
        let mut ir = current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(
                    2,
                    "MechanicalTool",
                    vec![list_segment(vec![member(pad, "Pad")])],
                ),
                native_container(set, "GSMTool", Vec::new()),
            ],
            vec![stored_feature(pad)],
            vec![
                ordered_body(
                    2,
                    vec![cadmpeg_ir::design::refs::Member::Feature(feature_id_of(
                        pad,
                    ))],
                ),
                cadmpeg_ir::design::container::Container::Unordered {
                    id: container_id_of(set),
                    name: None,
                    kind: cadmpeg_ir::design::container::UnorderedKind::GeometricalSet,
                    members: std::collections::BTreeSet::default(),
                },
            ],
        );
        assign_owner(&mut ir, set);
        assert!(
            ir.design.scopes[0]
                .current
                .iter()
                .all(|state| !state.bodies.contains(&ir.geometry.bodies[0].id)),
            "an unordered set with no producing member leaves the body unproduced"
        );
    }

    #[test]
    fn a_hybridbody_owner_without_a_producing_member_holds_the_body() {
        let pad = 10;
        let hybrid = 4;
        let mut ir = current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(
                    2,
                    "MechanicalTool",
                    vec![list_segment(vec![member(pad, "Pad")])],
                ),
                native_container(hybrid, "HybridBody", Vec::new()),
            ],
            vec![stored_feature(pad)],
            vec![
                ordered_body(
                    2,
                    vec![cadmpeg_ir::design::refs::Member::Feature(feature_id_of(
                        pad,
                    ))],
                ),
                ordered_body(hybrid, Vec::new()),
            ],
        );
        assign_owner(&mut ir, hybrid);
        let state = ir.design.scopes[0]
            .current
            .iter()
            .find(|state| state.bodies.contains(&ir.geometry.bodies[0].id))
            .expect("owned solid");
        assert_eq!(
            state.at,
            cadmpeg_ir::design::refs::Position::Start(container_id_of(hybrid))
        );
    }

    #[test]
    fn a_body_without_a_transferred_solid_has_a_position() {
        let (pad, other) = (10, 11);
        let mut ir = current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(
                    2,
                    "MechanicalTool",
                    vec![list_segment(vec![member(pad, "Pad")])],
                ),
                native_container(
                    4,
                    "MechanicalTool",
                    vec![list_segment(vec![member(other, "Pad")])],
                ),
            ],
            vec![stored_feature(pad), stored_feature(other)],
            vec![
                ordered_body(2, vec![Member::Feature(feature_id_of(pad))]),
                ordered_body(4, vec![Member::Feature(feature_id_of(other))]),
            ],
        );
        assign_owner(&mut ir, 2);
        let at = super::unstated_positions(&ir);
        assert_eq!(
            at.iter().map(entity_of_position).collect::<Vec<_>>(),
            [other]
        );
    }

    fn entity_of_position(at: &Position) -> u32 {
        match at {
            Position::After(Member::Feature(feature)) => entity_of(feature.as_str()),
            Position::After(Member::Container(container)) | Position::Start(container) => {
                entity_of(container.as_str())
            }
        }
        .expect("an entity")
    }

    #[test]
    fn a_hybridbody_owner_holds_a_transferred_sheet() {
        let pad = 10;
        let hybrid = 4;
        let mut ir = current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(
                    2,
                    "MechanicalTool",
                    vec![list_segment(vec![member(pad, "Pad")])],
                ),
                native_container(hybrid, "HybridBody", Vec::new()),
            ],
            vec![stored_feature(pad)],
            vec![
                ordered_body(
                    2,
                    vec![cadmpeg_ir::design::refs::Member::Feature(feature_id_of(
                        pad,
                    ))],
                ),
                ordered_body(hybrid, Vec::new()),
            ],
        );
        ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
        assign_owner(&mut ir, hybrid);
        let state = ir.design.scopes[0]
            .current
            .iter()
            .find(|state| state.bodies.contains(&ir.geometry.bodies[0].id))
            .expect("owned sheet");
        assert_eq!(
            state.at,
            cadmpeg_ir::design::refs::Position::Start(container_id_of(hybrid))
        );
    }

    #[test]
    fn a_named_non_main_body_keeps_the_solid_off_the_unique_solid_join() {
        let main_pad = 10;
        let other_pad = 11;
        let mut ir = current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(
                    2,
                    "MechanicalTool",
                    vec![list_segment(vec![member(main_pad, "Pad")])],
                ),
                native_container(
                    4,
                    "MechanicalTool",
                    vec![list_segment(vec![member(other_pad, "Pad")])],
                ),
            ],
            vec![stored_feature(main_pad), stored_feature(other_pad)],
            vec![
                ordered_body(
                    2,
                    vec![cadmpeg_ir::design::refs::Member::Feature(feature_id_of(
                        main_pad,
                    ))],
                ),
                ordered_body(
                    4,
                    vec![cadmpeg_ir::design::refs::Member::Feature(feature_id_of(
                        other_pad,
                    ))],
                ),
            ],
        );
        assign_owner(&mut ir, 4);
        let state = ir.design.scopes[0]
            .current
            .iter()
            .find(|state| state.bodies.contains(&ir.geometry.bodies[0].id))
            .expect("owned solid");
        assert_eq!(
            state.at,
            cadmpeg_ir::design::refs::Position::After(cadmpeg_ir::design::refs::Member::Feature(
                feature_id_of(other_pad)
            ))
        );
    }

    /// A main body with `listed` members, each of which is a stored result.
    fn stored_part(listed: &[(u32, &str)]) -> CadIr {
        let members = listed.iter().map(|(entity, class)| member(*entity, class));
        current_ir(
            &[
                native_container(1, "MechanicalPart", vec![token_segment("MainTool", 2)]),
                native_container(2, "MechanicalTool", vec![list_segment(members.collect())]),
            ],
            listed
                .iter()
                .map(|(entity, _)| stored_feature(*entity))
                .collect(),
            vec![ordered_body(
                2,
                listed
                    .iter()
                    .map(|(entity, _)| {
                        cadmpeg_ir::design::refs::Member::Feature(feature_id_of(*entity))
                    })
                    .collect(),
            )],
        )
    }

    /// The bodies that the stored feature `entity` names.
    fn stored_bodies(ir: &CadIr, entity: u32) -> Option<usize> {
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == feature_id_of(entity))
            .expect("the stored feature");
        match &feature.definition.operation {
            FeatureOperation::Stored { bodies, .. } => bodies.as_ref().map(Vec::len),
            other => panic!("a stored result: {other:?}"),
        }
    }

    /// The result that a naming report gives a body names it. The body is the
    /// result of its container where no later member changes the solid.
    #[test]
    fn a_body_is_the_result_of_its_producer() {
        let mut ir = stored_part(&[(10, "Solid"), (11, "GSMBiDim")]);
        let assigned = super::assign(
            &mut ir,
            cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
            super::Origins {
                owners: &[None],
                producers: &[Some(super::Producer {
                    entity: 90,
                    owner: Some(10),
                })],
            },
            &super::StaleRecords::default(),
        );
        assert_eq!(assigned.by_count, Vec::new());
        assert_eq!(stored_bodies(&ir, 10), Some(1));
        assert_eq!(stored_bodies(&ir, 11), None);
        assert_eq!(ir.design.scopes[0].current.len(), 1);
    }

    /// The result of a thread is the solid that the stored solid before it is.
    #[test]
    fn a_thread_keeps_the_stored_solid() {
        for (class, named) in [("Thread", Some(1)), ("Pocket", None)] {
            let mut ir = stored_part(&[(10, "Solid"), (11, class)]);
            let assigned = super::assign(
                &mut ir,
                cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
                super::Origins {
                    owners: &[None],
                    producers: &[Some(super::Producer {
                        entity: 90,
                        owner: Some(11),
                    })],
                },
                &super::StaleRecords::default(),
            );
            assert_eq!(assigned.by_count, Vec::new());
            assert_eq!(stored_bodies(&ir, 10), named, "{class}");
        }
    }

    /// A stored solid that a later member changes is not the solid of its body,
    /// also where the naming report gives no later result. The one solid of the
    /// part stays the solid of that body.
    #[test]
    fn a_replaced_stored_solid_names_no_body() {
        let mut ir = stored_part(&[(10, "Solid"), (11, "Pocket")]);
        let assigned = super::assign(
            &mut ir,
            cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
            super::Origins {
                owners: &[None],
                producers: &[Some(super::Producer {
                    entity: 90,
                    owner: Some(10),
                })],
            },
            &super::StaleRecords::default(),
        );
        assert_eq!(assigned.by_count, Vec::new());
        assert_eq!(stored_bodies(&ir, 10), None);
        assert_eq!(stored_bodies(&ir, 11), None);
        let [state] = ir.design.scopes[0].current.as_slice() else {
            panic!("one current state");
        };
        assert_eq!(state.bodies, [ir.geometry.bodies[0].id.clone()]);
    }

    /// A body that a member of an ordered body makes is in the state at the
    /// rollback of that body, also where the class of the member is unknown.
    #[test]
    fn a_body_is_current_in_the_ordered_body_that_lists_its_producer() {
        for (class, kind) in [
            ("GSMBiDim", cadmpeg_ir::topology::BodyKind::Sheet),
            ("Unknown", cadmpeg_ir::topology::BodyKind::Solid),
        ] {
            let mut ir = stored_part(&[(11, class), (12, "GSMPoint")]);
            ir.geometry.bodies[0].kind = kind;
            super::assign(
                &mut ir,
                cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
                super::Origins {
                    owners: &[None],
                    producers: &[Some(super::Producer {
                        entity: 11,
                        owner: None,
                    })],
                },
                &super::StaleRecords::default(),
            );
            assert_eq!(stored_bodies(&ir, 11), Some(1), "{class}");
            assert_eq!(stored_bodies(&ir, 12), None, "{class}");
            let [state] = ir.design.scopes[0].current.as_slice() else {
                panic!("one current state for {class}");
            };
            assert_eq!(
                state.at,
                super::Position::After(super::Member::Feature(feature_id_of(12)))
            );
        }
    }

    /// The one solid of a part is the stored solid of the body where no other
    /// member makes material, by the count alone.
    #[test]
    fn a_count_names_the_one_stored_solid() {
        let mut ir = stored_part(&[(10, "Solid"), (11, "GSMBiDim")]);
        let assigned = super::assign(
            &mut ir,
            cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
            super::Origins::default(),
            &super::StaleRecords::default(),
        );
        assert_eq!(assigned.by_count, [feature_id_of(10)]);
        assert_eq!(stored_bodies(&ir, 10), Some(1));

        let mut ir = stored_part(&[(10, "Solid"), (11, "Pad")]);
        let assigned = super::assign(
            &mut ir,
            cadmpeg_ir::codec::Codec::native_token(&crate::CatiaCodec),
            super::Origins::default(),
            &super::StaleRecords::default(),
        );
        assert_eq!(assigned.by_count, Vec::new());
        assert_eq!(stored_bodies(&ir, 10), None);
        assert_eq!(stored_bodies(&ir, 11), None);
    }
}
