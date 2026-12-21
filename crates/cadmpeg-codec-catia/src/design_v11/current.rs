// SPDX-License-Identifier: Apache-2.0
//! Current states of a part's bodies (§5.5): each transferred body that the
//! stored result of a design body names.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::ids::{BodyId, Identity};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;

use super::classes;
use super::history::member_feature_id;
use crate::ids::neutral_history_id;
use crate::native::feature_tree::{
    CatiaFeatureContainer, CatiaFeatureMember, CatiaFeatureReference, CatiaSegmentValue,
};

const BODY_CLASSES: [&str; 2] = ["MechanicalTool", "HybridBody"];
const PATTERN_CLASSES: [&str; 3] = ["RectPattern", "CircPattern", "UserPattern"];
const SHEET_METAL: [&str; 10] = [
    "ShePart",
    "PredefinedFlange",
    "CATSmd_Stamp",
    "CATSmCorner",
    "CATSmCutOut",
    "CATSmd_Extrusion",
    "CATSmd_Wall",
    "CATSmd_NewWallOnEdge",
    "CATSm_ExtrudedHolePunch",
    "CATSmd_BendExtremity",
];

/// State one current state per joined body. A body the rule does not join
/// stays for [`super::state_unproduced`].
///
/// `owners` holds the `BagRep` join entity of each geometry body, in body
/// order. An empty slice leaves the unique-solid and named-`Solid` joins.
pub(super) fn assign(ir: &mut CadIr, owners: &[Option<u32>]) {
    if ir.design.scopes.is_empty() {
        return;
    }
    let Some(namespace) = ir.native.namespace("catia") else {
        return;
    };
    let Ok(containers) = namespace.arena_as::<CatiaFeatureContainer>("feature_containers") else {
        return;
    };
    let Some(root) = part_root(&containers) else {
        return;
    };
    let Some(graph_offset) = graph_offset(&root.id) else {
        return;
    };
    let Some(main_entity) = token_entity(root, "MainTool") else {
        return;
    };
    let in_graph = containers
        .iter()
        .filter(|container| container.object_graph == root.object_graph)
        .collect::<Vec<_>>();
    let by_entity = in_graph
        .iter()
        .map(|container| (container.entity_id, *container))
        .collect::<BTreeMap<_, _>>();
    let bodies = in_graph
        .iter()
        .copied()
        .filter(|container| is_body(container, main_entity))
        .collect::<Vec<_>>();
    if bodies.is_empty() && owners.iter().all(Option::is_none) {
        return;
    }
    let produced = bodies
        .iter()
        .filter_map(|body| {
            result_member(body, &by_entity, ir, graph_offset).map(|feature| (*body, feature))
        })
        .collect::<Vec<_>>();
    if produced.is_empty() && owners.iter().all(Option::is_none) {
        return;
    }
    let mut joins = join_solids(ir, &produced, main_entity, graph_offset, owners, &by_entity);
    join_feature_owners(ir, owners, graph_offset, &mut joins);
    if joins.bodies.is_empty() && joins.features.is_empty() {
        return;
    }
    let design_objects = ir
        .native
        .namespace("catia")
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
        let Some(container) = ir
            .design
            .containers
            .iter()
            .find(|container| container.id() == &body)
        else {
            continue;
        };
        let result = produced
            .iter()
            .find(|(native, _)| container_id(&native.id).as_ref() == Some(&body))
            .map(|(_, feature)| feature);
        let Some(at) = current_position(container, result) else {
            continue;
        };
        let native_ref = body_native_ref(graph_offset, entity_of(body.as_str()), &design_objects);
        current.push(CurrentState {
            at,
            bodies: members,
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref,
        });
    }
    for (feature, members) in joins.features {
        current.push(CurrentState {
            at: Position::After(Member::Feature(feature.clone())),
            bodies: members,
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: body_native_ref(graph_offset, entity_of(feature.as_str()), &design_objects),
        });
    }
    if current.is_empty() {
        return;
    }
    ir.design.scopes[0].current = current;
}

fn part_root(containers: &[CatiaFeatureContainer]) -> Option<&CatiaFeatureContainer> {
    let named = containers
        .iter()
        .filter(|container| container.class.name == "MechanicalPart")
        .collect::<Vec<_>>();
    if let [root] = named.as_slice() {
        return Some(*root);
    }
    if !named.is_empty() {
        return None;
    }
    let shaped = containers
        .iter()
        .filter(|container| part_root_fields(container))
        .collect::<Vec<_>>();
    let [root] = shaped.as_slice() else {
        return None;
    };
    Some(*root)
}

fn part_root_fields(container: &CatiaFeatureContainer) -> bool {
    if container.unsegmented_payload_offset.is_some() {
        return false;
    }
    let mut lists = 0usize;
    let mut tools = 0usize;
    let mut planes = 0usize;
    for segment in &container.segments {
        match (segment.name.as_str(), &segment.value) {
            ("_FtrList", CatiaSegmentValue::List(_)) => lists += 1,
            ("MainTool", CatiaSegmentValue::Token(_)) => tools += 1,
            ("_ReferencePlanes", CatiaSegmentValue::List(_)) => planes += 1,
            _ => {}
        }
    }
    lists == 1 && tools == 1 && planes == 1
}

fn is_body(container: &CatiaFeatureContainer, main_entity: u32) -> bool {
    if !BODY_CLASSES.contains(&container.class.name.as_str()) {
        return false;
    }
    if container.class.name == "MechanicalTool" || container.entity_id == main_entity {
        return true;
    }
    members(container).is_some_and(|listed| {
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
    ir: &CadIr,
    graph_offset: u64,
) -> Option<FeatureId> {
    let listed = members(body)?;
    let container_id = container_id(&body.id)?;
    let container = ir
        .design
        .containers
        .iter()
        .find(|container| container.id() == &container_id)?;
    let at = rollback_limit(container, listed, graph_offset).unwrap_or(listed.len());
    if let Some(entity) = result_out_feature(body, listed, at, by_entity) {
        return feature_id(ir, graph_offset, entity);
    }
    listed[..at].iter().rev().find_map(|member| {
        let class = member_class(member, by_entity)?;
        produces_body(class)
            .then(|| feature_id(ir, graph_offset, member.entity_id))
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
        class == "Solid"
    } else {
        produces_body(class)
    };
    selects.then_some(entity)
}

struct Joins {
    bodies: BTreeMap<ContainerId, Vec<BodyId>>,
    features: BTreeMap<FeatureId, Vec<BodyId>>,
}

fn join_solids(
    ir: &CadIr,
    produced: &[(&CatiaFeatureContainer, FeatureId)],
    main_entity: u32,
    graph_offset: u64,
    owners: &[Option<u32>],
    by_entity: &BTreeMap<u32, &CatiaFeatureContainer>,
) -> Joins {
    let mut assigned = BTreeSet::new();
    let mut joins = Joins {
        bodies: BTreeMap::new(),
        features: BTreeMap::new(),
    };
    if owners.len() == ir.geometry.bodies.len() {
        for (body, owner) in ir.geometry.bodies.iter().zip(owners) {
            let Some(entity) = owner else {
                continue;
            };
            let Some(native) = by_entity.get(entity) else {
                continue;
            };
            if !produced.iter().any(|(body, _)| body.entity_id == *entity) {
                continue;
            }
            let Some(id) = container_id(&native.id) else {
                continue;
            };
            assigned.insert(body.id.clone());
            joins.bodies.entry(id).or_default().push(body.id.clone());
        }
    }
    let solids = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .collect::<Vec<_>>();
    if let [solid] = solids.as_slice() {
        if !assigned.contains(&solid.id) {
            let target = produced
                .iter()
                .find(|(body, _)| body.entity_id == main_entity)
                .or_else(|| {
                    let [only] = produced else {
                        return None;
                    };
                    Some(only)
                });
            if let Some((body, _)) = target {
                if let Some(id) = container_id(&body.id) {
                    assigned.insert(solid.id.clone());
                    joins.bodies.entry(id).or_default().push(solid.id.clone());
                }
            }
        }
    }
    let names = ir
        .design
        .features
        .iter()
        .filter_map(|feature| Some((feature.id.clone(), feature.name.clone()?)))
        .collect::<BTreeMap<_, _>>();
    for solid in solids {
        if assigned.contains(&solid.id) {
            continue;
        }
        let Some(name) = solid.name.as_deref() else {
            continue;
        };
        let hits = produced
            .iter()
            .filter(|(body, _)| {
                members(body).is_some_and(|listed| {
                    listed.iter().any(|member| {
                        member_class_is_solid(member)
                            && feature_id(ir, graph_offset, member.entity_id)
                                .and_then(|id| names.get(&id).map(String::as_str))
                                == Some(name)
                    })
                })
            })
            .collect::<Vec<_>>();
        let [(body, _)] = hits.as_slice() else {
            continue;
        };
        let Some(id) = container_id(&body.id) else {
            continue;
        };
        assigned.insert(solid.id.clone());
        joins.bodies.entry(id).or_default().push(solid.id.clone());
    }
    joins
}

fn join_feature_owners(ir: &CadIr, owners: &[Option<u32>], graph_offset: u64, joins: &mut Joins) {
    if owners.len() != ir.geometry.bodies.len() {
        return;
    }
    let held = joins
        .bodies
        .values()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>();
    for (body, owner) in ir.geometry.bodies.iter().zip(owners) {
        if held.contains(&body.id) {
            continue;
        }
        let Some(entity) = owner else {
            continue;
        };
        let Some(feature) = feature_id(ir, graph_offset, *entity) else {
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
        Container::Ordered {
            id,
            members,
            rollback,
            kind,
            ..
        } => {
            if *kind != OrderedKind::Body {
                return None;
            }
            match rollback {
                None => Some(Position::After(Member::Container(id.clone()))),
                Some(Rollback::End) => Some(last_feature_or_start(id, members, members.len())),
                Some(Rollback::Before(member)) => {
                    let at = members.iter().position(|listed| listed == member)?;
                    Some(last_feature_or_start(id, members, at))
                }
            }
        }
        Container::Unordered { members, .. } => {
            let feature = result?;
            members
                .iter()
                .any(|member| member == &Member::Feature(feature.clone()))
                .then(|| Position::After(Member::Feature(feature.clone())))
        }
        Container::Unstated { .. } => None,
    }
}

fn last_feature_or_start(id: &ContainerId, members: &[Member], at: usize) -> Position {
    members[..at]
        .iter()
        .rev()
        .find(|member| matches!(member, Member::Feature(_)))
        .map_or_else(
            || Position::Start(id.clone()),
            |feature| Position::After(feature.clone()),
        )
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

fn produces_body(class: &str) -> bool {
    classes::BODY_FEATURES.contains(&class)
        || classes::boolean(class).is_some()
        || PATTERN_CLASSES.contains(&class)
        || SHEET_METAL.contains(&class)
        || matches!(
            class,
            "Solid" | "GSMLoft" | "MultiPad" | "CATSHM_RectPattern"
        )
        || class.starts_with("Manifold Solid")
}

fn members(container: &CatiaFeatureContainer) -> Option<&[CatiaFeatureMember]> {
    let mut hits = container
        .segments
        .iter()
        .filter(|segment| segment.name == "_FtrList");
    match (hits.next(), hits.next()) {
        (Some(segment), None) => match &segment.value {
            CatiaSegmentValue::List(members) => Some(members),
            _ => None,
        },
        (None, _) if container.unsegmented_payload_offset.is_none() => Some(&[]),
        _ => None,
    }
}

fn token_entity(container: &CatiaFeatureContainer, name: &str) -> Option<u32> {
    let mut hits = container
        .segments
        .iter()
        .filter(|segment| segment.name == name);
    match (hits.next(), hits.next()) {
        (Some(segment), None) => match &segment.value {
            CatiaSegmentValue::Token(CatiaFeatureReference { entity_id, .. }) => Some(*entity_id),
            _ => None,
        },
        _ => None,
    }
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

fn member_class_is_solid(member: &CatiaFeatureMember) -> bool {
    member
        .target
        .as_ref()
        .and_then(|target| target.class.as_ref())
        .is_some_and(|class| class.name == "Solid" || class.name.starts_with("Manifold Solid"))
}

fn feature_id(ir: &CadIr, graph_offset: u64, entity_id: u32) -> Option<FeatureId> {
    let id = member_feature_id(graph_offset, entity_id).ok()?;
    ir.design
        .features
        .iter()
        .any(|feature| feature.id == id)
        .then_some(id)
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

    use super::result_out_feature;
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
}
