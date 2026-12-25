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

const EPS_SILHOUETTE_CUT_MM: f64 = 1.0e-6;

const EPS_SILHOUETTE_CUT_SINE: f64 = 1.0e-9;

const EPS_SILHOUETTE_OUTLINE_MM: f64 = 1.0e-5;

const EPS_SILHOUETTE_OUTLINE_SINE: f64 = 1.0e-6;

pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) {
    for scope in scopes {
        let DesignScopePayload::SilhouetteSplit(Some(operation)) = scope.payload() else {
            continue;
        };
        let direction = operation
            .carrier
            .as_ref()
            .and_then(|carrier| Vector3::from(carrier.direction.map(FiniteReal::get)).unit());
        let histories = histories_of_scope(&scope.id, scope_histories, histories);
        let planar = scope_state_pair(scope, histories)
            .and_then(|(history, state, previous)| {
                Some((history.topology(previous)?, history.topology(state)?))
            })
            .zip(direction)
            .is_some_and(|((before, after), direction)| is_planar_cut(&before, &after, direction));
        if let DesignScopePayloadMut::SilhouetteSplit(Some(operation)) = scope.payload_mut() {
            operation.planar_cut = planar;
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
