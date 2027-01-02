// SPDX-License-Identifier: Apache-2.0
//! Support contexts of historical face selections in the preceding state.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::body_closures::stable_ref;
use super::face_boundaries::face_boundary_contexts_for_slots;
use super::state_index::StateIndex;
use crate::history::topology_cache::TopologyQueryCache;
use cadmpeg_core::decode::extend_unique;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::state_index::StateRows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalCarrierBinding, AsmHistory};
use std::collections::HashSet;

fn historical_surface_geometry(
    rows: &StateRows,
    surface: i64,
) -> Option<
    cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalSurfaceGeometry,
> {
    use cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalSurfaceGeometry;
    let mut planes = rows.surface_planes().each(surface);
    let mut cylinders = rows.surface_cylinders().each(surface);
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

/// Joins the carriers that one state gives the faces of `missing_faces` into
/// `summary`. A face with two carriers in one state, or with different ones in
/// two states, has `None`.
fn join_state_carriers<'a>(
    missing_faces: &FastSet<i64>,
    bindings: impl IntoIterator<Item = &'a AsmHistoricalCarrierBinding>,
    in_state: &mut FastMap<i64, Option<i64>>,
    summary: &mut FastMap<i64, Option<i64>>,
) {
    in_state.clear();
    extend_unique(
        in_state,
        bindings
            .into_iter()
            .filter(|binding| missing_faces.contains(&binding.entity))
            .map(|binding| (binding.entity, binding.carrier)),
    );
    for (&entity, &carrier) in &*in_state {
        cadmpeg_core::collections::insert_consistent_option(summary, entity, carrier);
    }
}

fn summarize_missing_carriers_from_history(
    missing_faces: &FastSet<i64>,
    history: &AsmHistory,
) -> FastMap<i64, Option<i64>> {
    if missing_faces.is_empty() {
        return FastMap::default();
    }
    let mut summary = FastMap::default();
    summary.reserve(missing_faces.len());
    let mut in_state = FastMap::default();
    let states = history.states();
    let head = history
        .validated_state_chain()
        .filter(|order| {
            !order.is_empty()
                && order.len() == states.len()
                && order[1..]
                    .iter()
                    .all(|&index| states[index].transition.is_some())
        })
        .and_then(|order| Some((order, history.topology(&states[order[0]])?)));
    if let Some((order, head_topology)) = head {
        join_state_carriers(
            missing_faces,
            &head_topology.face_surfaces,
            &mut in_state,
            &mut summary,
        );
        for &index in &order[1..] {
            let Some(transition) = &states[index].transition else {
                continue;
            };
            if transition.rows.face_surfaces.set.is_empty()
                && transition.rows.face_surfaces.removed.is_empty()
            {
                continue;
            }
            join_state_carriers(
                missing_faces,
                &transition.rows.face_surfaces.set,
                &mut in_state,
                &mut summary,
            );
        }
    } else {
        for topology in states.iter().filter_map(|state| history.topology(state)) {
            join_state_carriers(
                missing_faces,
                &topology.face_surfaces,
                &mut in_state,
                &mut summary,
            );
        }
    }
    summary
}

pub(in crate::history) fn historical_face_support_contexts<'a, S: std::hash::BuildHasher>(
    candidates: &[cadmpeg_ir::ids::FaceId],
    history: &'a AsmHistory,
    preceding_state: &'a StateIndex,
    changed_faces: &HashSet<i64, S>,
    topology_queries: &mut TopologyQueryCache<'a>,
) -> Vec<
    cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceSupportContext,
> {
    let preceding_face_carriers = preceding_state.face_carriers();
    let carrier_preceding_faces = preceding_state.surface_faces();
    let preceding_topology = preceding_state.topology();
    let rows = preceding_state
        .rows()
        .expect("state rows released before face support lookup");

    let mut parsed_candidates = Vec::with_capacity(candidates.len());
    let mut missing_faces = FastSet::default();
    for candidate in candidates {
        let Some(active_face_slot) = stable_ref(candidate.as_str()) else {
            continue;
        };
        if preceding_face_carriers.carrier(active_face_slot).is_none() {
            missing_faces.insert(active_face_slot);
        }
        parsed_candidates.push(active_face_slot);
    }
    if parsed_candidates.is_empty() {
        return Vec::new();
    }

    let fallback_carriers = summarize_missing_carriers_from_history(&missing_faces, history);

    let mut contexts = Vec::new();
    for active_face_slot in parsed_candidates {
        let Some(&Some(surface_slot)) = preceding_face_carriers
            .carrier(active_face_slot)
            .or_else(|| fallback_carriers.get(&active_face_slot))
        else {
            continue;
        };
        let preceding_face_slots = carrier_preceding_faces.unique_faces_on(surface_slot);
        if preceding_face_slots.is_empty() {
            continue;
        }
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

        let preceding_surface = historical_surface_geometry(rows, surface_slot);
        contexts.push(
            cadmpeg_f3d_native::records::topology::historical_context::DesignHistoricalFaceSupportContext {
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
