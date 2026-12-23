// SPDX-License-Identifier: Apache-2.0
//! The plane that a solid-body `SilhouetteSplit` cuts by.

use crate::history_records::states::{
    bound_history_state_pair, effective_scope_previous_history_state_id, unique_history_state_pair,
};
use crate::history_records::{AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory};
use crate::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use std::collections::{BTreeSet, HashMap};

/// Largest distance, in millimetres, between the planes of the new faces.
const EPS_SILHOUETTE_CUT_MM: f64 = 1.0e-6;

/// Largest sine of the angle between the normals of these planes.
const EPS_SILHOUETTE_CUT_SINE: f64 = 1.0e-9;

/// State for each `SilhouetteSplit` whether its transition is a planar cut.
pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for scope in scopes {
        if !matches!(
            scope.payload(),
            DesignScopePayload::SilhouetteSplit(Some(_))
        ) {
            continue;
        }
        let planar = scope
            .history_state_id()
            .zip(effective_scope_previous_history_state_id(scope, histories))
            .and_then(|(state, previous)| {
                if scope_histories.contains_key(&scope.id) {
                    bound_history_state_pair(&scope.id, state, previous, scope_histories, histories)
                } else {
                    unique_history_state_pair(histories, state, previous)
                }
            })
            .and_then(|(history, state, previous)| {
                Some((history.topology(previous)?, history.topology(state)?))
            })
            .is_some_and(|(before, after)| is_planar_cut(&before, &after));
        if let DesignScopePayloadMut::SilhouetteSplit(Some(operation)) = scope.payload_mut() {
            operation.planar_cut = planar;
        }
    }
}

/// The names of the faces of `topology`: the token and one Design reference.
fn face_names(topology: &AsmHistoricalTopology) -> BTreeSet<(i64, &str, i64)> {
    topology
        .persistent_subentity_tags
        .iter()
        .filter(|tag| tag.entity_kind == AsmHistoricalEntityKind::Face)
        .flat_map(|tag| {
            tag.design_references
                .iter()
                .map(|reference| (tag.entity_ref, tag.token.as_str(), *reference))
        })
        .collect()
}

/// Whether the transition from `before` to `after` adds a body, and every face
/// that carries no name of a face of `before` lies in one plane.
fn is_planar_cut(before: &AsmHistoricalTopology, after: &AsmHistoricalTopology) -> bool {
    if after.bodies.len() <= before.bodies.len() {
        return false;
    }
    let earlier = face_names(before)
        .into_iter()
        .map(|(_, token, reference)| (token, reference))
        .collect::<BTreeSet<_>>();
    let divided = face_names(after)
        .into_iter()
        .filter(|(_, token, reference)| earlier.contains(&(*token, *reference)))
        .map(|(face, ..)| face)
        .collect::<BTreeSet<_>>();
    let planes = after
        .faces
        .iter()
        .filter(|face| !divided.contains(*face) && !before.faces.contains(face))
        .map(|face| face_plane(*face, after))
        .collect::<Option<Vec<_>>>();
    let Some([first, others @ ..]) = planes.as_deref() else {
        return false;
    };
    let Some(normal) = first.normal.unit() else {
        return false;
    };
    others.iter().all(|other| {
        other
            .normal
            .unit()
            .is_some_and(|along| along.cross(normal).norm() <= EPS_SILHOUETTE_CUT_SINE)
            && other.origin.vector_from(first.origin).dot(normal).abs() <= EPS_SILHOUETTE_CUT_MM
    })
}

/// The plane of `face`, where its surface is a plane.
fn face_plane(face: i64, topology: &AsmHistoricalTopology) -> Option<&AsmHistoricalPlane> {
    let surface = topology
        .face_surfaces
        .iter()
        .find(|binding| binding.entity == face)?
        .carrier;
    topology
        .surface_planes
        .iter()
        .find(|plane| plane.surface == surface)
}

#[cfg(test)]
mod tests;
