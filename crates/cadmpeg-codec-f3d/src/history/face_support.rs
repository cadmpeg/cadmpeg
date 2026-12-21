// SPDX-License-Identifier: Apache-2.0
//! Support contexts of historical face selections in the preceding state.

use super::body_closures::stable_ref;
use super::face_boundaries::face_boundary_contexts_for_slots;
use crate::history::topology_cache::TopologyQueryCache;
use crate::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_ir::index::FastBuildHasher;
use std::collections::{HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;

fn surface_planes_for(
    topology: &AsmHistoricalTopology,
    surface: i64,
    sorted: bool,
) -> &[crate::history_records::AsmHistoricalPlane] {
    let rows = &topology.surface_planes;
    if !sorted {
        return rows;
    }
    let start = rows.partition_point(|row| row.surface < surface);
    let end = start + rows[start..].partition_point(|row| row.surface == surface);
    &rows[start..end]
}

fn surface_cylinders_for(
    topology: &AsmHistoricalTopology,
    surface: i64,
    sorted: bool,
) -> &[crate::history_records::AsmHistoricalCylinder] {
    let rows = &topology.surface_cylinders;
    if !sorted {
        return rows;
    }
    let start = rows.partition_point(|row| row.surface < surface);
    let end = start + rows[start..].partition_point(|row| row.surface == surface);
    &rows[start..end]
}

/// The plane or cylinder geometry that `topology` states once for `surface`.
fn historical_surface_geometry(
    topology: &AsmHistoricalTopology,
    surface: i64,
    planes_sorted: bool,
    cylinders_sorted: bool,
) -> Option<crate::records::topology::historical_context::DesignHistoricalSurfaceGeometry> {
    use crate::records::topology::historical_context::DesignHistoricalSurfaceGeometry;
    let mut planes = surface_planes_for(topology, surface, planes_sorted)
        .iter()
        .filter(|row| row.surface == surface);
    let mut cylinders = surface_cylinders_for(topology, surface, cylinders_sorted)
        .iter()
        .filter(|row| row.surface == surface);
    match (planes.next(), cylinders.next()) {
        (Some(plane), None) if planes.next().is_none() => {
            Some(DesignHistoricalSurfaceGeometry::Plane {
                origin: plane.origin,
                normal: plane.normal,
            })
        }
        (None, Some(cylinder)) if cylinders.next().is_none() => {
            Some(DesignHistoricalSurfaceGeometry::Cylinder {
                origin: cylinder.origin,
                axis: cylinder.axis,
                radius: cylinder.radius,
            })
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CarrierSummary {
    Single(i64),
    Multiple,
}

fn summarize_missing_carriers_from_history(
    missing_faces: &FastSet<i64>,
    history: &AsmHistory,
) -> FastMap<i64, CarrierSummary> {
    if missing_faces.is_empty() {
        return FastMap::default();
    }
    let states = history.states();
    if let Some(order) = history.validated_state_chain() {
        if !order.is_empty()
            && order.len() == states.len()
            && order[1..]
                .iter()
                .all(|&index| states[index].transition.is_some())
        {
            if let Some(head_topology) = history.topology(&states[order[0]]) {
                return summarize_missing_carriers_from_deltas(
                    missing_faces,
                    states,
                    order,
                    &head_topology,
                );
            }
        }
    }
    summarize_missing_carriers_materialized(missing_faces, history)
}

fn summarize_missing_carriers_from_deltas(
    missing_faces: &FastSet<i64>,
    states: &[crate::history_records::AsmDeltaState],
    order: &[usize],
    head_topology: &AsmHistoricalTopology,
) -> FastMap<i64, CarrierSummary> {
    let mut summary = FastMap::<i64, CarrierSummary>::default();
    summary.reserve(missing_faces.len());
    let mut seen_in_state = FastMap::<i64, CarrierSummary>::default();
    for binding in &head_topology.face_surfaces {
        if !missing_faces.contains(&binding.entity) {
            continue;
        }
        seen_in_state
            .entry(binding.entity)
            .and_modify(|entry| *entry = CarrierSummary::Multiple)
            .or_insert(CarrierSummary::Single(binding.carrier));
    }
    for (&entity, &entry) in &seen_in_state {
        summary.insert(entity, entry);
    }
    for &index in &order[1..] {
        let Some(transition) = &states[index].transition else {
            continue;
        };
        if transition.rows.face_surfaces.set.is_empty()
            && transition.rows.face_surfaces.removed.is_empty()
        {
            continue;
        }
        seen_in_state.clear();
        for binding in &transition.rows.face_surfaces.set {
            if !missing_faces.contains(&binding.entity) {
                continue;
            }
            seen_in_state
                .entry(binding.entity)
                .and_modify(|entry| *entry = CarrierSummary::Multiple)
                .or_insert(CarrierSummary::Single(binding.carrier));
        }
        for (&entity, &entry) in &seen_in_state {
            summary
                .entry(entity)
                .and_modify(|existing| {
                    if *existing != entry || entry == CarrierSummary::Multiple {
                        *existing = CarrierSummary::Multiple;
                    }
                })
                .or_insert(entry);
        }
    }
    summary
}

fn summarize_missing_carriers_materialized(
    missing_faces: &FastSet<i64>,
    history: &AsmHistory,
) -> FastMap<i64, CarrierSummary> {
    let mut summary = FastMap::<i64, CarrierSummary>::default();
    summary.reserve(missing_faces.len());
    let mut per_state = FastMap::<i64, CarrierSummary>::default();
    for topology in history
        .states()
        .iter()
        .filter_map(|state| history.topology(state))
    {
        per_state.clear();
        for binding in &topology.face_surfaces {
            if !missing_faces.contains(&binding.entity) {
                continue;
            }
            per_state
                .entry(binding.entity)
                .and_modify(|entry| *entry = CarrierSummary::Multiple)
                .or_insert(CarrierSummary::Single(binding.carrier));
        }
        for (&entity, &entry) in &per_state {
            summary
                .entry(entity)
                .and_modify(|existing| {
                    if *existing != entry || entry == CarrierSummary::Multiple {
                        *existing = CarrierSummary::Multiple;
                    }
                })
                .or_insert(entry);
        }
    }
    summary
}

pub(in crate::history) fn historical_face_support_contexts<'a>(
    candidates: &[cadmpeg_ir::ids::FaceId],
    history: &'a AsmHistory,
    preceding_topology: &'a AsmHistoricalTopology,
    changed_faces: &HashSet<i64>,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Vec<crate::records::topology::historical_context::DesignHistoricalFaceSupportContext> {
    let mut preceding_faces = FastSet::default();
    preceding_faces.reserve(preceding_topology.faces.len());
    for face in &preceding_topology.faces {
        preceding_faces.insert(*face);
    }

    let mut preceding_face_carriers = FastMap::<i64, CarrierSummary>::default();
    preceding_face_carriers.reserve(preceding_topology.face_surfaces.len());
    let mut carrier_preceding_faces = FastMap::<i64, Vec<i64>>::default();
    for binding in &preceding_topology.face_surfaces {
        preceding_face_carriers
            .entry(binding.entity)
            .and_modify(|entry| *entry = CarrierSummary::Multiple)
            .or_insert(CarrierSummary::Single(binding.carrier));
        if preceding_faces.contains(&binding.entity) {
            carrier_preceding_faces
                .entry(binding.carrier)
                .or_default()
                .push(binding.entity);
        }
    }

    let mut parsed_candidates = Vec::with_capacity(candidates.len());
    let mut missing_faces = FastSet::default();
    for candidate in candidates {
        let Some(active_face_slot) = stable_ref(candidate.as_str()) else {
            continue;
        };
        if !preceding_face_carriers.contains_key(&active_face_slot) {
            missing_faces.insert(active_face_slot);
        }
        parsed_candidates.push(active_face_slot);
    }
    if parsed_candidates.is_empty() {
        return Vec::new();
    }

    let fallback_carriers = summarize_missing_carriers_from_history(&missing_faces, history);
    let planes_sorted = preceding_topology
        .surface_planes
        .windows(2)
        .all(|pair| pair[0].surface <= pair[1].surface);
    let cylinders_sorted = preceding_topology
        .surface_cylinders
        .windows(2)
        .all(|pair| pair[0].surface <= pair[1].surface);

    let mut contexts = Vec::new();
    for active_face_slot in parsed_candidates {
        let surface_slot = match preceding_face_carriers.get(&active_face_slot).copied() {
            Some(CarrierSummary::Single(carrier)) => carrier,
            Some(CarrierSummary::Multiple) => continue,
            None => match fallback_carriers.get(&active_face_slot).copied() {
                Some(CarrierSummary::Single(carrier)) => carrier,
                Some(CarrierSummary::Multiple) | None => continue,
            },
        };
        let Some(slots) = carrier_preceding_faces.get_mut(&surface_slot) else {
            continue;
        };
        slots.sort_unstable_by(Ord::cmp);
        slots.dedup();
        if slots.is_empty() {
            continue;
        }
        let preceding_face_slots = slots.clone();
        let changed_preceding_face_slots = preceding_face_slots
            .iter()
            .copied()
            .filter(|face| changed_faces.contains(face))
            .collect::<Vec<_>>();
        let preceding_face_boundaries = face_boundary_contexts_for_slots(
            &preceding_face_slots,
            preceding_topology,
            topology_queries,
        );

        let preceding_surface = historical_surface_geometry(
            preceding_topology,
            surface_slot,
            planes_sorted,
            cylinders_sorted,
        );
        contexts.push(
            crate::records::topology::historical_context::DesignHistoricalFaceSupportContext {
                active_face_slot,
                surface_slot,
                preceding_face_slots,
                preceding_face_boundaries,
                changed_preceding_face_slots,
                preceding_surface,
            },
        );
    }
    contexts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCylinder, AsmHistoricalPlane,
    };

    #[test]
    fn delta_carrier_summary_matches_materialized_scan() {
        let mut s0 = crate::test_support::history::linked_state(3, Some(2));
        s0.1 = Some(AsmHistoricalTopology {
            faces: vec![1, 2],
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 1,
                    carrier: 100,
                },
                AsmHistoricalCarrierBinding {
                    entity: 2,
                    carrier: 200,
                },
            ]
            .into(),
            ..Default::default()
        });
        let mut s1 = crate::test_support::history::linked_state(2, Some(1));
        s1.1 = Some(AsmHistoricalTopology {
            faces: vec![1, 3, 4],
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 1,
                    carrier: 100,
                },
                AsmHistoricalCarrierBinding {
                    entity: 3,
                    carrier: 300,
                },
                AsmHistoricalCarrierBinding {
                    entity: 4,
                    carrier: 400,
                },
            ]
            .into(),
            ..Default::default()
        });
        let mut s2 = crate::test_support::history::linked_state(1, None);
        s2.1 = Some(AsmHistoricalTopology {
            faces: vec![1, 3, 4],
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 1,
                    carrier: 100,
                },
                AsmHistoricalCarrierBinding {
                    entity: 3,
                    carrier: 300,
                },
                AsmHistoricalCarrierBinding {
                    entity: 4,
                    carrier: 401,
                },
            ]
            .into(),
            ..Default::default()
        });
        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![s0, s1, s2],
        );

        let missing: FastSet<i64> = [1, 2, 3, 4, 5].into_iter().collect();
        let fast = summarize_missing_carriers_from_history(&missing, &history);
        let oracle = summarize_missing_carriers_materialized(&missing, &history);
        assert_eq!(fast, oracle);
        assert_eq!(fast.get(&3), Some(&CarrierSummary::Single(300)));
        assert_eq!(fast.get(&4), Some(&CarrierSummary::Multiple));
        assert_eq!(fast.get(&5), None);
    }

    #[test]
    fn binary_search_surface_geometry_matches_unsorted_and_sorted() {
        let planes = vec![
            AsmHistoricalPlane {
                surface: 20,
                origin: [1.0, 2.0, 3.0].into(),
                normal: [0.0, 0.0, 1.0].into(),
            },
            AsmHistoricalPlane {
                surface: 10,
                origin: [0.0, 0.0, 0.0].into(),
                normal: [0.0, 1.0, 0.0].into(),
            },
        ];
        let cylinders = vec![AsmHistoricalCylinder {
            surface: 30,
            origin: [0.0, 0.0, 0.0].into(),
            axis: [0.0, 0.0, 1.0].into(),
            radius: 5.0,
        }];
        let mut sorted_topo = AsmHistoricalTopology {
            surface_planes: planes.clone().into(),
            surface_cylinders: cylinders.clone().into(),
            ..Default::default()
        };
        let unsorted_topo = sorted_topo.clone();
        sorted_topo.surface_planes.sort_by_key(|row| row.surface);
        for surface in [10, 20, 30, 99] {
            assert_eq!(
                historical_surface_geometry(&sorted_topo, surface, true, true),
                historical_surface_geometry(&unsorted_topo, surface, false, false),
            );
        }
    }
}
