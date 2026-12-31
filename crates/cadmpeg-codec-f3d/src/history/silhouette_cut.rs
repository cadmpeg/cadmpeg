// SPDX-License-Identifier: Apache-2.0
//! The plane that a solid-body `SilhouetteSplit` cuts by.

use super::topology_rows::plane_of_face;
use crate::design::scope_histories::ScopeHistories;
use cadmpeg_f3d_native::history_records::keyed_rows::sole_owners;
use cadmpeg_f3d_native::history_records::states::{histories_of_scope, scope_state_pair};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_ir::geometry::revolved::apex_height;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use std::collections::BTreeSet;

const EPS_SILHOUETTE_CUT_MM: f64 = 1.0e-6;

const EPS_SILHOUETTE_CUT_SINE: f64 = 1.0e-9;

const EPS_SILHOUETTE_OUTLINE_MM: f64 = 1.0e-5;

const EPS_SILHOUETTE_OUTLINE_SINE: f64 = 1.0e-6;

pub(super) struct SilhouetteCutJob {
    scope_index: usize,
    pub(super) state_index: usize,
    direction: Vector3,
}

pub(super) fn prepare_silhouette_cuts(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &ScopeHistories,
) -> Vec<(usize, usize, SilhouetteCutJob)> {
    let mut jobs = Vec::new();
    for (scope_index, scope) in scopes.iter_mut().enumerate() {
        let DesignScopePayload::SilhouetteSplit(Some(operation)) = scope.payload() else {
            continue;
        };
        let direction = operation
            .carrier
            .as_ref()
            .and_then(|carrier| Vector3::from(carrier.direction.map(FiniteReal::get)).unit());
        let held = histories_of_scope(scope_histories.of(&scope.id), histories);
        let job_meta = scope_state_pair(scope, held).zip(direction).and_then(
            |((history, state, previous), direction)| {
                let (history_index, previous_index) =
                    super::binding_histories::history_state_indexes(histories, history, previous)?;
                let state_index = history
                    .states()
                    .iter()
                    .position(|candidate| std::ptr::eq(candidate, state))?;
                Some((history_index, previous_index, state_index, direction))
            },
        );
        if let DesignScopePayloadMut::SilhouetteSplit(Some(operation)) = scope.payload_mut() {
            operation.planar_cut = false;
        }
        if let Some((history_index, previous_index, state_index, direction)) = job_meta {
            jobs.push((
                history_index,
                previous_index,
                SilhouetteCutJob {
                    scope_index,
                    state_index,
                    direction,
                },
            ));
        }
    }
    jobs
}

pub(super) fn visit_silhouette_cut_job(
    history: &AsmHistory,
    before: &AsmHistoricalTopology,
    after_opt: Option<&AsmHistoricalTopology>,
    job: &SilhouetteCutJob,
) -> Option<(usize, bool)> {
    let owned;
    let after = match after_opt {
        Some(topo) => topo,
        None => {
            owned = history.topology(history.states().get(job.state_index)?)?;
            &owned
        }
    };
    let planar = is_planar_cut(before, after, job.direction);
    Some((job.scope_index, planar))
}

pub(super) fn finish_silhouette_cuts(
    outcomes: impl IntoIterator<Item = (usize, bool)>,
    scopes: &mut [DesignParameterScope],
) {
    for (scope_index, planar) in outcomes {
        if let Some(scope) = scopes.get_mut(scope_index) {
            if let DesignScopePayloadMut::SilhouetteSplit(Some(operation)) = scope.payload_mut() {
                operation.planar_cut = planar;
            }
        }
    }
}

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

fn is_planar_cut(
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
    direction: Vector3,
) -> bool {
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
    let caps = after
        .faces
        .iter()
        .copied()
        .filter(|face| !divided.contains(face) && !before.faces.contains(face))
        .collect::<BTreeSet<_>>();
    let planes = caps
        .iter()
        .map(|face| plane_of_face(after, *face))
        .collect::<Option<Vec<_>>>();
    let Some([first, others @ ..]) = planes.as_deref() else {
        return false;
    };
    let Some(normal) = UnitVector3::normalized(first.normal) else {
        return false;
    };
    let plane = (first.origin, normal);
    others.iter().all(|other| {
        UnitVector3::normalized(other.normal)
            .and_then(|along| {
                parallel::planes(plane, (other.origin, along), EPS_SILHOUETTE_CUT_SINE)
            })
            .is_some_and(|(_, apart)| apart.abs() <= EPS_SILHOUETTE_CUT_MM)
    }) && holds_outline(after, &caps, plane, direction)
}

fn holds_outline(
    topology: &AsmHistoricalTopology,
    caps: &BTreeSet<i64>,
    plane: (Point3, UnitVector3),
    direction: Vector3,
) -> bool {
    let loop_faces = sole_owners(&topology.face_loops);
    let uses = topology
        .coedge_topology
        .iter()
        .filter_map(|coedge| Some((coedge.edge, (*loop_faces.get(&coedge.owner_loop)?)?)))
        .collect::<Vec<_>>();
    let cut_edges = uses
        .iter()
        .filter(|(_, face)| caps.contains(face))
        .map(|(edge, _)| *edge)
        .collect::<BTreeSet<_>>();
    let pieces = uses
        .iter()
        .filter(|(edge, face)| cut_edges.contains(edge) && !caps.contains(face))
        .map(|(_, face)| *face)
        .collect::<BTreeSet<_>>();
    let mut fixed = false;
    for piece in pieces {
        let Some(sample) = topology
            .face_samples
            .iter()
            .find(|sample| sample.face == piece)
        else {
            return false;
        };
        match outline(&sample.surface, direction) {
            Outline::Everywhere | Outline::Nowhere => {}
            Outline::Plane { through, along }
                if parallel::planes(plane, (through, along), EPS_SILHOUETTE_OUTLINE_SINE)
                    .is_some_and(|(_, apart)| apart.abs() <= EPS_SILHOUETTE_OUTLINE_MM) =>
            {
                fixed = true;
            }
            Outline::Plane { .. } | Outline::Unread => return false,
        }
    }
    fixed
}

#[derive(Debug, PartialEq)]
enum Outline {
    Everywhere,
    Nowhere,
    Plane { through: Point3, along: UnitVector3 },
    Unread,
}

fn outline(surface: &HistoricalFaceSurface, direction: Vector3) -> Outline {
    let across = |axis: Vector3, factor: f64| {
        let projection = axis.scale(factor * direction.dot(axis));
        Vector3::new(
            direction.x - projection.x,
            direction.y - projection.y,
            direction.z - projection.z,
        )
    };
    let (through, along) = match surface {
        HistoricalFaceSurface::Plane(plane) => {
            let normal = Vector3::from(*plane.frame().axis());
            return if normal.dot(direction).abs() <= EPS_SILHOUETTE_OUTLINE_SINE {
                Outline::Everywhere
            } else {
                Outline::Nowhere
            };
        }
        HistoricalFaceSurface::Cylinder(cylinder) => {
            let along = across(Vector3::from(*cylinder.frame().axis()), 1.0);
            if along.norm() <= EPS_SILHOUETTE_OUTLINE_SINE {
                return Outline::Everywhere;
            }
            (cylinder.origin().get(), along)
        }
        HistoricalFaceSurface::Cone(cone)
            if (cone.ratio().get() - 1.0).abs() <= super::topology_rows::EPS_CONE_SLOPE =>
        {
            let axis = Vector3::from(*cone.frame().axis());
            let slope = cone.half_angle().get().tan();
            let Some(height) = apex_height(cone.radius().get(), slope) else {
                return Outline::Unread;
            };
            let apex = cone.origin().get().translated(axis, height);
            if !apex.is_finite() {
                return Outline::Unread;
            }
            (apex, across(axis, slope.mul_add(slope, 1.0)))
        }
        HistoricalFaceSurface::Sphere(sphere) => (sphere.center().get(), direction),
        HistoricalFaceSurface::Torus(torus) => {
            let axis = Vector3::from(*torus.frame().axis());
            if direction.cross(axis).norm() > EPS_SILHOUETTE_OUTLINE_SINE {
                return Outline::Unread;
            }
            (torus.center().get(), direction)
        }
        HistoricalFaceSurface::Cone(_) | HistoricalFaceSurface::Nurbs(_) => return Outline::Unread,
    };
    UnitVector3::normalized(along)
        .map_or(Outline::Unread, |along| Outline::Plane { through, along })
}

#[cfg(test)]
mod tests;
