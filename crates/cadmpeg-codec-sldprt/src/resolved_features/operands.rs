//! Scalar operand marker resolution over the link graph.

use super::relation_table::{ArrayKind, LaneHandles};
use super::selections::{
    operand_accepts_marker, operand_allows_compatible_ordinal_fallback,
    operand_uses_compatible_ordinal,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputOperand, FeatureInputOperandKind, SketchInputEntity, SketchInputKind,
};
use crate::sole::sole;
use std::collections::{HashMap, HashSet};

pub(crate) fn resolve_scalar_operand_markers<'a>(
    entities: impl IntoIterator<Item = &'a SketchInputEntity>,
    operands: &[FeatureInputOperand],
    handles: &LaneHandles,
) -> Vec<Option<&'a SketchInputEntity>> {
    let entities = entities.into_iter().collect::<Vec<_>>();
    let resolve = |operand: &FeatureInputOperand, excluded: &dyn Fn(&str) -> bool| {
        let (kind, address) = (operand.kind, operand.entity_index);
        let stated = stated_array(kind, handles);
        if let Some(marker) =
            stated.and_then(|array| record_marker(&entities, handles, array, address))
        {
            return Some(marker).filter(|marker| !excluded(marker.id()));
        }
        resolve_operand_marker_excluding(&entities, kind, address, excluded).filter(|marker| {
            let point = matches!(
                marker.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            );
            stated.is_none_or(|array| point == (array == ArrayKind::Point))
        })
    };
    let mut resolved = Vec::with_capacity(operands.len());
    let mut cache = HashMap::new();
    for operand in operands {
        let key = (operand.kind, operand.entity_index);
        resolved.push(
            *cache
                .entry(key)
                .or_insert_with(|| resolve(operand, &|_| false)),
        );
    }
    if let ([first_operand, second_operand], [Some(first), Some(second)]) =
        (operands, resolved.as_slice())
    {
        if first.id() == second.id() && first_operand.entity_index != second_operand.entity_index {
            let alternatives = [
                resolve(first_operand, &|id| id == second.id())
                    .map(|alternative| [alternative, *second]),
                resolve(second_operand, &|id| id == first.id())
                    .map(|alternative| [*first, alternative]),
            ];
            let mut alternatives = alternatives
                .into_iter()
                .flatten()
                .filter(|[left, right]| left.id() != right.id());
            if let (Some(alternative), None) = (alternatives.next(), alternatives.next()) {
                resolved[0] = Some(alternative[0]);
                resolved[1] = Some(alternative[1]);
            }
        }
    }
    let mut resolved_siblings = HashSet::new();
    for entity in resolved.iter().flatten() {
        resolved_siblings.insert(entity.id());
    }
    for (operand, target) in operands.iter().zip(&mut resolved) {
        if target.is_none() {
            *target = resolve(operand, &|id| resolved_siblings.contains(id));
        }
    }
    resolved
}

/// The record array that the lane states for the tag of an operand, where the
/// fixed reading of the tag does not know that array. A tag is a class number
/// of its lane, so the lane decides.
fn stated_array(kind: FeatureInputOperandKind, handles: &LaneHandles) -> Option<ArrayKind> {
    let tag = match kind {
        FeatureInputOperandKind::D6 => 0x80d6,
        FeatureInputOperandKind::E1 => 0x80e1,
        FeatureInputOperandKind::Native(tag) => tag.value(),
    };
    let point = match kind {
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_810F) => Some(false),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_814C) => Some(true),
        _ => {
            let point = operand_accepts_marker(kind, SketchInputKind::Point);
            (point != operand_accepts_marker(kind, SketchInputKind::LineOrCircle)).then_some(point)
        }
    };
    handles
        .kind(tag)
        .filter(|array| point != Some(*array == ArrayKind::Point))
}

fn record_marker<'a>(
    entities: &[&'a SketchInputEntity],
    handles: &LaneHandles,
    array: ArrayKind,
    slot: u16,
) -> Option<&'a SketchInputEntity> {
    let records = handles
        .records(array, slot)
        .filter_map(|record| u64::try_from(record).ok())
        .collect::<Vec<_>>();
    sole(
        entities
            .iter()
            .copied()
            .filter(|entity| records.contains(&entity.offset())),
    )
}

#[cfg(test)]
fn resolve_operand_marker<'a>(
    entities: impl IntoIterator<Item = &'a SketchInputEntity>,
    kind: FeatureInputOperandKind,
    address: u16,
) -> Option<&'a SketchInputEntity> {
    let entities = entities.into_iter().collect::<Vec<_>>();
    resolve_operand_marker_excluding(&entities, kind, address, |_| false)
}

fn resolve_operand_marker_excluding<'a>(
    entities: &[&'a SketchInputEntity],
    kind: FeatureInputOperandKind,
    address: u16,
    excluded: impl Fn(&str) -> bool,
) -> Option<&'a SketchInputEntity> {
    let excluded = &excluded;
    if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_81DD) {
        let mut points = entities
            .iter()
            .copied()
            .filter(|entity| {
                matches!(
                    entity.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                ) && entity
                    .coordinates_m
                    .is_some_and(|coordinates| coordinates.into_iter().all(f64::is_finite))
            })
            .collect::<Vec<_>>();
        points.sort_unstable_by_key(|left| left.offset());
        return points
            .get(usize::from(address))
            .copied()
            .filter(|entity| !excluded(entity.id()));
    }
    if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_81E7) {
        // In scalar relations, 81e7 addresses the solver-line roster formed
        // from coordinate points; it does not directly resolve a line marker.
        return None;
    }
    if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_810F) {
        // An 810f cell belongs to the declared line-distance family. Its
        // address is an object index when that index is present, or a local
        // identifier otherwise. A coordinate-bearing point can share either
        // address with a line handle, but it is not a line operand. Keep only
        // line/arc markers, relation handles, and coordinate-less point
        // proxies; reject every ambiguous candidate set.
        let accepts = |entity: &SketchInputEntity| {
            matches!(
                entity.kind(),
                SketchInputKind::LineOrCircle | SketchInputKind::Arc | SketchInputKind::Relation(_)
            ) || (matches!(
                entity.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            ) && entity.coordinates_m.is_none())
        };
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| accepts(entity))
            .filter(|entity| !excluded(entity.id()));
        if entities
            .iter()
            .any(|entity| entity.object_index() == Some(u32::from(address)) && accepts(entity))
        {
            return sole(indexed);
        }
        let local = entities
            .iter()
            .copied()
            .filter(|entity| entity.local_id() == Some(u32::from(address)))
            .filter(|entity| accepts(entity))
            .filter(|entity| !excluded(entity.id()));
        return sole(local);
    }
    if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C) {
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| entity.coordinates_m.is_some())
            .filter(|entity| {
                matches!(
                    entity.kind(),
                    SketchInputKind::Point
                        | SketchInputKind::ConstrainedPoint
                        | SketchInputKind::LineOrCircle
                        | SketchInputKind::Arc
                )
            })
            .filter(|entity| !excluded(entity.id()));
        if let Some(entity) = sole(indexed) {
            return Some(entity);
        }
    }
    if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC87) {
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| entity.coordinates_m.is_some())
            .filter(|entity| {
                matches!(
                    entity.kind(),
                    SketchInputKind::LineOrCircle | SketchInputKind::Arc
                )
            })
            .filter(|entity| !excluded(entity.id()));
        if let Some(entity) = sole(indexed) {
            return Some(entity);
        }
    }
    if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_814C) {
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| entity.coordinates_m.is_some())
            .filter(|entity| {
                matches!(
                    entity.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
            })
            .filter(|entity| !excluded(entity.id()));
        return sole(indexed);
    }
    if matches!(
        kind,
        FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_80CC
                | NativeOperandTag::TAG_8152
                | NativeOperandTag::TAG_8AB6
                | NativeOperandTag::TAG_929D
                | NativeOperandTag::TAG_BD69
        )
    ) {
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| entity.coordinates_m.is_some())
            .filter(|entity| operand_accepts_marker(kind, entity.kind()))
            .filter(|entity| !excluded(entity.id()));
        if let Some(entity) = sole(indexed) {
            return Some(entity);
        }
    }
    if matches!(
        kind,
        FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_80AC | NativeOperandTag::TAG_80D5 | NativeOperandTag::TAG_8138
        )
    ) {
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| operand_accepts_marker(kind, entity.kind()))
            .filter(|entity| !excluded(entity.id()));
        if entities.iter().any(|entity| {
            entity.object_index() == Some(u32::from(address))
                && operand_accepts_marker(kind, entity.kind())
        }) {
            return sole(indexed);
        }
        let local = entities
            .iter()
            .copied()
            .filter(|entity| entity.local_id() == Some(u32::from(address)))
            .filter(|entity| operand_accepts_marker(kind, entity.kind()))
            .filter(|entity| !excluded(entity.id()));
        if let Some(entity) = sole(local) {
            return Some(entity);
        }
    }
    if matches!(
        kind,
        FeatureInputOperandKind::E1 | FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386)
    ) {
        let indexed = entities
            .iter()
            .copied()
            .filter(|entity| entity.object_index() == Some(u32::from(address)))
            .filter(|entity| operand_accepts_marker(kind, entity.kind()))
            .filter(|entity| !excluded(entity.id()));
        if let Some(entity) = sole(indexed) {
            return Some(entity);
        }
        if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386) {
            let entities_by_id = entities
                .iter()
                .map(|entity| (entity.id(), *entity))
                .collect::<HashMap<_, _>>();
            let indexed_line_handles = entities
                .iter()
                .copied()
                .filter(|entity| entity.object_index() == Some(u32::from(address)))
                .filter(|entity| !excluded(entity.id()))
                .filter(|entity| {
                    linked_coordinate_line_endpoints(entity, &entities_by_id).is_some()
                });
            if let Some(entity) = sole(indexed_line_handles) {
                return Some(entity);
            }
        }
    }
    let mut compatible = entities
        .iter()
        .copied()
        .filter(|entity| operand_accepts_marker(kind, entity.kind()))
        .collect::<Vec<_>>();
    compatible.sort_unstable_by_key(|left| left.offset());
    let mut ordinal_link_graph = false;
    if operand_uses_compatible_ordinal(kind) {
        if let Some(entity) = compatible
            .get(usize::from(address))
            .filter(|entity| !excluded(entity.id()))
        {
            return Some(*entity);
        }
        if !point_operand_uses_link_graph(kind) {
            return None;
        }
        ordinal_link_graph = true;
    }
    let exact_candidates = || {
        compatible.iter().copied().filter(|entity| {
            !ordinal_link_graph
                && entity.local_id() == Some(u32::from(address))
                && !excluded(entity.id())
        })
    };
    let mut exact = exact_candidates();
    match (exact.next(), exact.next()) {
        (Some(entity), None) => Some(entity),
        (None, _) => {
            if kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386) {
                let entities_by_id = entities
                    .iter()
                    .map(|entity| (entity.id(), *entity))
                    .collect::<HashMap<_, _>>();
                let linked_line_handles = entities
                    .iter()
                    .copied()
                    .filter(|entity| entity.local_id() == Some(u32::from(address)))
                    .filter(|entity| !excluded(entity.id()))
                    .filter(|entity| {
                        linked_coordinate_line_endpoints(entity, &entities_by_id).is_some()
                    });
                if let Some(entity) = sole(linked_line_handles) {
                    return Some(entity);
                }
            }
            let mut graph = None;
            let mut indirect = if point_operand_uses_link_graph(kind) {
                let by_id = entities
                    .iter()
                    .map(|entity| (entity.id(), *entity))
                    .collect();
                let linked = linked_point_markers(entities, &by_id, address, kind, excluded);
                graph = Some(by_id);
                linked
            } else if operand_accepts_link_indirection(kind) {
                let mut first_by_id = HashMap::new();
                for &entity in entities {
                    first_by_id.entry(entity.id()).or_insert(entity);
                }
                entities
                    .iter()
                    .copied()
                    .filter(|entity| entity.local_id() == Some(u32::from(address)))
                    .flat_map(crate::records::SketchInputEntity::links)
                    .filter_map(|link| first_by_id.get(link.entity_ref.as_str()).copied())
                    .filter(|entity| operand_accepts_marker(kind, entity.kind()))
                    .filter(|entity| !excluded(entity.id()))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            indirect.sort_unstable_by(|left, right| left.id().cmp(right.id()));
            indirect.dedup_by_key(|entity| entity.id());
            match indirect.as_slice() {
                [entity] => Some(*entity),
                [] if graph.as_ref().is_some_and(|by_id| {
                    let linked = linked_point_markers(entities, by_id, address, kind, |_| false);
                    !linked.is_empty() && linked.iter().all(|entity| excluded(entity.id()))
                }) =>
                {
                    let remaining = compatible
                        .iter()
                        .copied()
                        .filter(|entity| !excluded(entity.id()));
                    sole(remaining)
                }
                [] if operand_allows_compatible_ordinal_fallback(kind) => {
                    compatible.get(usize::from(address)).copied().or_else(|| {
                        (kind == FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C))
                            .then(|| {
                                sole(entities.iter().copied().filter(|entity| {
                                    matches!(
                                        entity.kind(),
                                        SketchInputKind::LineOrCircle | SketchInputKind::Arc
                                    ) && entity.local_id() == Some(u32::from(address))
                                        && !excluded(entity.id())
                                }))
                            })
                            .flatten()
                    })
                }
                _ => None,
            }
        }
        (Some(first), Some(second)) => sole(
            [first, second]
                .into_iter()
                .chain(exact)
                .filter(|entity| entity.coordinates_m.is_some()),
        ),
    }
}

fn point_operand_uses_link_graph(kind: FeatureInputOperandKind) -> bool {
    matches!(kind, FeatureInputOperandKind::D6)
}

fn linked_point_markers<'a>(
    entities: &[&'a SketchInputEntity],
    by_id: &HashMap<&str, &'a SketchInputEntity>,
    address: u16,
    kind: FeatureInputOperandKind,
    excluded: impl Fn(&str) -> bool,
) -> Vec<&'a SketchInputEntity> {
    let mut pending = entities
        .iter()
        .copied()
        .filter(|entity| entity.local_id() == Some(u32::from(address)))
        .filter(|entity| !operand_accepts_marker(kind, entity.kind()))
        .map(SketchInputEntity::id)
        .collect::<Vec<_>>();
    let mut visited = HashSet::new();
    let mut compatible = Vec::new();
    while let Some(id) = pending.pop() {
        if visited.contains(id) {
            continue;
        }
        visited.insert(id);
        let Some(entity) = by_id.get(id).copied() else {
            continue;
        };
        if operand_accepts_marker(kind, entity.kind()) && !excluded(entity.id()) {
            compatible.push(entity);
            continue;
        }
        for link in entity.links() {
            pending.push(link.entity_ref.as_str());
        }
    }
    compatible
}

fn operand_accepts_link_indirection(kind: FeatureInputOperandKind) -> bool {
    matches!(
        kind,
        FeatureInputOperandKind::E1
            | FeatureInputOperandKind::Native(
                NativeOperandTag::TAG_8386
                    | NativeOperandTag::TAG_83FE
                    | NativeOperandTag::TAG_8DDA
                    | NativeOperandTag::TAG_BC87
            )
    )
}

pub(super) fn linked_coordinate_line_endpoints<'a>(
    marker: &SketchInputEntity,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
) -> Option<[&'a SketchInputEntity; 2]> {
    let mut links = marker
        .links()
        .iter()
        .filter(|link| link.entity_ref != marker.id());
    let (Some(first), Some(second), None) = (links.next(), links.next(), links.next()) else {
        return None;
    };
    let endpoints = [first, second].map(|link| {
        markers_by_id
            .get(link.entity_ref.as_str())
            .copied()
            .filter(|endpoint| {
                endpoint.feature_ref == marker.feature_ref && endpoint.coordinates_m.is_some()
            })
    });
    let [Some(first), Some(second)] = endpoints else {
        return None;
    };
    if matches!(marker.kind(), SketchInputKind::Relation(_))
        && ![first, second].into_iter().all(|endpoint| {
            matches!(
                endpoint.kind(),
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        })
    {
        return None;
    }
    (first.id() != second.id()).then_some([first, second])
}

pub(super) fn coordinate_line_endpoints_with_linked_point<'a>(
    marker: &'a SketchInputEntity,
    markers_by_id: &HashMap<&str, &'a SketchInputEntity>,
) -> Option<[&'a SketchInputEntity; 2]> {
    if !matches!(
        marker.kind(),
        SketchInputKind::LineOrCircle | SketchInputKind::Arc
    ) || marker.coordinates_m.is_none()
    {
        return None;
    }
    let endpoints = marker
        .links()
        .iter()
        .filter(|link| link.entity_ref != marker.id())
        .filter_map(|link| markers_by_id.get(link.entity_ref.as_str()).copied())
        .filter(|endpoint| {
            endpoint.feature_ref == marker.feature_ref
                && endpoint.coordinates_m.is_some()
                && matches!(
                    endpoint.kind(),
                    SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                )
        });
    let mut selected: Option<&'a SketchInputEntity> = None;
    for endpoint in endpoints {
        match selected {
            Some(first) if first.id() != endpoint.id() => return None,
            None => selected = Some(endpoint),
            Some(_) => {}
        }
    }
    Some([marker, selected?])
}

#[cfg(test)]
mod operands_tests;
