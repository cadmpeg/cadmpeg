// SPDX-License-Identifier: Apache-2.0
//! The plane that a solid-body `SilhouetteSplit` cuts by.

use crate::history_records::states::{histories_of_scope, scope_state_pair};
use crate::history_records::{
    AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface,
};
use crate::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::UnitVector3;
use std::collections::{BTreeSet, HashMap};

/// Largest distance, in millimetres, between the planes of the new faces.
const EPS_SILHOUETTE_CUT_MM: f64 = 1.0e-6;

/// Largest sine of the angle between the normals of these planes.
const EPS_SILHOUETTE_CUT_SINE: f64 = 1.0e-9;

/// Largest distance, in millimetres, of the centre of a divided surface from
/// the plane that holds its outline.
const EPS_SILHOUETTE_OUTLINE_MM: f64 = 1.0e-5;

/// Largest sine of the angle between the normal of the new faces and that of
/// the plane that holds the outline of a divided surface.
const EPS_SILHOUETTE_OUTLINE_SINE: f64 = 1.0e-6;

pub(super) struct SilhouetteCutJob {
    scope_index: usize,
    pub(super) state_index: usize,
    direction: Vector3,
}

pub(super) fn prepare_silhouette_cuts(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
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
        let held = histories_of_scope(&scope.id, scope_histories, histories);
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

/// Whether the transition from `before` to `after` adds a body, every face
/// that carries no name of a face of `before` lies in one plane, and this plane
/// holds the outline along the unit vector `direction`.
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
        .map(|face| face_plane(*face, after))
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

/// Whether the plane of the faces `caps` holds the outline along `direction` of
/// every face that meets one of them at an edge and has an outline. At least
/// one of these faces must have an outline that fixes the plane.
fn holds_outline(
    topology: &AsmHistoricalTopology,
    caps: &BTreeSet<i64>,
    plane: (Point3, UnitVector3),
    direction: Vector3,
) -> bool {
    let loop_faces = topology
        .face_loops
        .iter()
        .flat_map(|row| {
            row.member_refs
                .iter()
                .map(move |loop_| (*loop_, row.owner_ref))
        })
        .collect::<HashMap<_, _>>();
    let uses = topology
        .coedge_topology
        .iter()
        .filter_map(|coedge| Some((coedge.edge, *loop_faces.get(&coedge.owner_loop)?)))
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

/// Where the normal of a surface is perpendicular to a direction.
#[derive(Debug, PartialEq)]
enum Outline {
    /// At every point.
    Everywhere,
    /// At no point.
    Nowhere,
    /// On one plane, given by a point and its unit normal.
    Plane { through: Point3, along: UnitVector3 },
    /// On curves that are not read as one plane.
    Unread,
}

/// The outline of `surface` along the unit vector `direction`.
fn outline(surface: &HistoricalFaceSurface, direction: Vector3) -> Outline {
    let across = |axis: Vector3, factor: f64| direction - axis.scale(factor * direction.dot(axis));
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
        // The normal at `x` from the apex is parallel to
        // `x - (1 + slope^2) (x . axis) axis`, which is a symmetric map of `x`.
        HistoricalFaceSurface::Cone(cone) if cone.ratio().get() == 1.0 => {
            let axis = Vector3::from(*cone.frame().axis());
            let slope = cone.half_angle().get().tan();
            let apex = cone
                .origin()
                .get()
                .translated(axis, -cone.radius().get() / slope);
            if !apex.is_finite() {
                return Outline::Unread;
            }
            (apex, across(axis, slope.mul_add(slope, 1.0)))
        }
        HistoricalFaceSurface::Sphere(sphere) => (sphere.center().get(), direction),
        // Along the axis the outline is the two equators. Along another
        // direction the outline of a whole ring lies in no one plane.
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
