// SPDX-License-Identifier: Apache-2.0
//! What a plate and its bend did to the sheet
//! ([spec §13.5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#135-solid-features)).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Vector3;

use super::corner::attachment_count;
use crate::feature::edge_selection::EdgeInventory;
use crate::feature::history_views::StateModel;
use crate::feature::maps::{ProfileRead, RegionRead};
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{Operation, Operations};
use crate::feature::{FeatureInventory, ProjectionIndex};

const EPS_JOINT_LENGTH: f64 = 1.0e-6;
const EPS_JOINT_DIRECTION: f64 = 1.0e-9;

/// Whether the naming tags of every history state are read and none of them
/// lists `source`.
pub(super) fn generated_nothing(source: u32, names: &EdgeInventory) -> bool {
    names.generated_sources_complete
        && names
            .generated_sources
            .as_ref()
            .is_some_and(|sources| !sources.contains_key(&source))
}

fn generated_faces(source: u32, names: &EdgeInventory) -> bool {
    names
        .generated_sources
        .as_ref()
        .and_then(|sources| sources.get(&source))
        .is_some_and(|names| names.face_revisions > 0)
}

fn source_indices(inventory: &FeatureInventory) -> HashMap<String, Option<u32>> {
    unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source.header.source_index)),
    )
}

/// States a plate that stores no attachment as a wall, and its bend as a bend
/// that leaves the body unchanged, where the plate made faces and the bend
/// made none.
pub(in crate::feature) fn settle_unattached(
    nodes: &[Node],
    operations: &mut Operations,
    inventory: &FeatureInventory,
) {
    let sources = source_indices(inventory);
    let index = |node: &Node| sources.get(&node.record).copied().flatten();
    let in_part = |node: &&Node| node.active() && !node.flat_pattern;
    for bend in nodes.iter().filter(in_part) {
        let Some(Operation::BendWithUnreadLine {
            inside_radius,
            plate: Some(pair),
            controls,
            ..
        }) = bend.operation(operations)
        else {
            continue;
        };
        let Some(plate) = nodes
            .iter()
            .filter(in_part)
            .find(|node| node.id == pair.plate)
        else {
            continue;
        };
        let Some(Operation::WallWithUnreadAttachment {
            profile: profile @ ProfileRead::Regions { .. },
            thickness,
            side: Some(side),
            selection: None,
            ..
        }) = plate.operation(operations)
        else {
            continue;
        };
        if !index(plate).is_some_and(|source| generated_faces(source, &inventory.edge_inputs))
            || !index(bend).is_some_and(|source| generated_nothing(source, &inventory.edge_inputs))
        {
            continue;
        }
        let wall = Operation::Wall {
            profile: profile.clone(),
            thickness: *thickness,
            side: *side,
        };
        let unchanged = Operation::UnchangedBend {
            plate: pair.clone(),
            inside_radius: *inside_radius,
            controls: controls.clone(),
        };
        operations.insert(plate.record.clone(), wall);
        operations.insert(bend.record.clone(), unchanged);
    }
}

/// The plates and bends whose history step proves that the bend takes the
/// whole joined edge. The step leaves no bend end inside the edge, so it cuts
/// no relief, makes no transition, and meets no second bend at a corner.
pub(in crate::feature) fn whole_edge_joints(
    ctx: &DecodeContext<'_>,
    nodes: Nodes<'_>,
    inventory: &FeatureInventory,
    index: &ProjectionIndex<'_>,
) -> Result<HashSet<FeatureId>, CodecError> {
    let mut proved = HashSet::new();
    let Some(states) = index.result_states else {
        return Ok(proved);
    };
    let sources = source_indices(inventory);
    for (node, operation) in nodes.stated() {
        let Operation::Bend(bend) = operation else {
            continue;
        };
        if attachment_count(&bend.attachment) != Some(1) {
            continue;
        }
        let Some((
            plate,
            Operation::AttachedPlate {
                profile, thickness, ..
            },
        )) = nodes.stated().find(|(plate, _)| plate.id == bend.plate)
        else {
            continue;
        };
        let Some((normal, sides)) = straight_outline(profile, index) else {
            continue;
        };
        let source = |node: &Node| sources.get(&node.record).copied().flatten();
        let (Some(first), Some(last)) = (source(plate), source(node)) else {
            continue;
        };
        let before = states.before(ctx, first)?;
        let after = states.after(ctx, last)?;
        let (StateModel::Model(before), StateModel::Model(after)) = (&*before, &*after) else {
            continue;
        };
        let joint = Joint {
            normal,
            sides,
            thickness: thickness.get(),
            inside_radius: bend.inside_radius.get(),
        };
        if joint.takes_whole_edge(&before.geometry, &after.geometry) {
            proved.extend([plate.id.clone(), node.id.clone()]);
        }
    }
    Ok(proved)
}

/// The plane normal and the side count of a profile that is one region with
/// one boundary of whole line entities.
fn straight_outline(
    profile: &ProfileRead,
    index: &ProjectionIndex<'_>,
) -> Option<(Vector3, usize)> {
    let ProfileRead::Regions { sketch, regions } = profile else {
        return None;
    };
    let [RegionRead::Loops { outer, holes }] = regions.as_slice() else {
        return None;
    };
    let lines = outer.iter().all(|id| {
        index
            .neutral_entities
            .get(id.as_str())
            .is_some_and(|entity| matches!(entity.curve.planar, Some(PlanarCurve::Line { .. })))
    });
    let sketch = index.sketches_by_id.get(sketch.as_str())?;
    (holes.is_empty() && lines).then_some((*sketch.axes.normal.as_raw(), outer.len()))
}

struct Joint {
    normal: Vector3,
    sides: usize,
    thickness: f64,
    inside_radius: f64,
}

impl Joint {
    /// Whether the step replaces one plane, the end face of the sheet at the
    /// joined edge, with exactly the faces of the plate and of one bend. A
    /// bend that ends inside the edge leaves part of that end face or adds the
    /// faces of a relief.
    fn takes_whole_edge(&self, before: &Topology, after: &Topology) -> bool {
        let (Some(before), Some(after)) = (carriers(before), carriers(after)) else {
            return false;
        };
        let [SolvedSurfaceGeometry::Plane(end)] = without(&before, &after)[..] else {
            return false;
        };
        let mut planes = Vec::new();
        let mut cylinders = Vec::new();
        for surface in without(&after, &before) {
            match surface {
                SolvedSurfaceGeometry::Plane(plane) => planes.push(plane),
                SolvedSurfaceGeometry::Cylinder(cylinder) => cylinders.push(cylinder),
                _ => return false,
            }
        }
        let [first, second] = cylinders[..] else {
            return false;
        };
        let axis = *first.frame().axis().as_raw();
        let one_axis = cadmpeg_ir::topology::parallel::lines(
            (first.origin().get(), *first.frame().axis()),
            (second.origin().get(), *second.frame().axis()),
            EPS_JOINT_DIRECTION,
        )
        .is_some_and(|(_, apart)| apart <= EPS_JOINT_LENGTH);
        let radii = [first, second].map(|cylinder| cylinder.radius().get());
        let same = |a: f64, b: f64| (a - b).abs() <= EPS_JOINT_LENGTH;
        if !one_axis
            || !same(radii[0].min(radii[1]), self.inside_radius)
            || !same(radii[0].max(radii[1]), self.inside_radius + self.thickness)
            || !perpendicular(axis, self.normal)
            || !perpendicular(axis, *end.frame().axis().as_raw())
        {
            return false;
        }
        let normal = |plane: &PlaneSurface| *plane.frame().axis().as_raw();
        let (broad, edges): (Vec<&PlaneSurface>, Vec<&PlaneSurface>) = planes
            .into_iter()
            .partition(|plane| parallel(normal(plane), self.normal));
        let [near, far] = broad[..] else {
            return false;
        };
        same(near.project(far.origin().get()).1.abs(), self.thickness)
            && edges
                .iter()
                .all(|plane| perpendicular(normal(plane), self.normal))
            && edges
                .iter()
                .filter(|plane| parallel(normal(plane), axis))
                .count()
                >= BEND_CAPS
            && self
                .sides
                .checked_sub(1)
                .and_then(|rest| rest.checked_add(BEND_CAPS))
                == Some(edges.len())
    }
}

const BEND_CAPS: usize = 2;

fn parallel(a: Vector3, b: Vector3) -> bool {
    a.cross(b).norm() <= EPS_JOINT_DIRECTION * a.norm() * b.norm()
}

fn perpendicular(a: Vector3, b: Vector3) -> bool {
    a.dot(b).abs() <= EPS_JOINT_DIRECTION * a.norm() * b.norm()
}

type Carriers<'a> = HashMap<&'a str, &'a SolvedSurfaceGeometry>;

fn carriers(geometry: &Topology) -> Option<Carriers<'_>> {
    let records = TopologyRecords::new(geometry);
    geometry
        .faces
        .iter()
        .map(|face| {
            match records
                .surfaces(face.surface.as_str())
                .map(|surface| &surface.geometry)?
            {
                SurfaceGeometry::Solved(solved)
                | SurfaceGeometry::Procedural {
                    cache: Some(solved),
                    ..
                } => Some((face.id.as_str(), solved)),
                SurfaceGeometry::Procedural { cache: None, .. } => None,
            }
        })
        .collect()
}

/// The faces of `state` that `other` does not hold on the same carrier. A
/// history state keeps the slot, and so the identity, of an unchanged face.
fn without<'a>(state: &Carriers<'a>, other: &Carriers<'_>) -> Vec<&'a SolvedSurfaceGeometry> {
    state
        .iter()
        .filter(|(id, surface)| other.get(*id).is_none_or(|kept| kept != *surface))
        .map(|(_, surface)| *surface)
        .collect()
}

#[cfg(test)]
mod tests;
