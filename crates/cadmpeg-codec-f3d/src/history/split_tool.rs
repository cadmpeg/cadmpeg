// SPDX-License-Identifier: Apache-2.0
//! The faces that a face recipe in the tool group of a `Split` names, where the
//! bodies of the step show the cut in the plane of these faces.

use super::blend_spine::{edge_ends, edge_points};
use super::face_operand_history::FaceOperandTransition;
use super::face_recipe::own_name::faces_with_every_name;
use super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use super::fallback_face::Withdrawals;
use super::selection::{
    coincident_mirror_plane_in_topology, mirror_planes_coincident, HistoricalMirrorPlane,
};
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::surface_rows::{Carrier, StateRows};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;

const SPLIT_PIECE_SIDE_TOLERANCE: f64 = 1.0e-6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Across,
    Above,
    Below,
}

struct StateBodies<'a> {
    surfaces: StateRows<'a>,
    regions: KeyedRows<'a, AsmHistoricalRelation>,
    shells: KeyedRows<'a, AsmHistoricalRelation>,
    faces: KeyedRows<'a, AsmHistoricalRelation>,
    loops: KeyedRows<'a, AsmHistoricalRelation>,
    coedges: KeyedRows<'a, AsmHistoricalRelation>,
    edges: KeyedRows<'a, AsmHistoricalCoedge>,
    ends: FastMap<i64, Option<[Point3; 2]>>,
    interiors: FastMap<i64, Option<Point3>>,
}

impl<'a> StateBodies<'a> {
    fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            surfaces: StateRows::new(topology),
            regions: KeyedRows::new(&topology.body_regions),
            shells: KeyedRows::new(&topology.region_shells),
            faces: KeyedRows::new(&topology.shell_faces),
            loops: KeyedRows::new(&topology.face_loops),
            coedges: KeyedRows::new(&topology.loop_coedges),
            edges: KeyedRows::new(&topology.coedge_topology),
            ends: edge_ends(topology),
            interiors: edge_points(topology),
        }
    }

    fn faces(&self, body: i64) -> Option<Vec<i64>> {
        let mut faces = Vec::new();
        for &region in self.regions.members(body)? {
            for &shell in self.shells.members(region)? {
                faces.extend_from_slice(self.faces.members(shell)?);
            }
        }
        Some(faces)
    }

    fn points(&self, body: i64) -> Option<Vec<Point3>> {
        let mut points = Vec::new();
        for face in self.faces(body)? {
            for &ring in self.loops.members(face)? {
                for &coedge in self.coedges.members(ring)? {
                    let edge = self.edges.sole(coedge)?.edge;
                    points.extend((*self.ends.get(&edge)?)?);
                    points.extend(self.interiors.get(&edge).copied().flatten());
                }
            }
        }
        Some(points)
    }

    /// The side of `plane` on which `body` lies.
    fn side(&self, body: i64, plane: &HistoricalMirrorPlane) -> Option<Side> {
        let normal = Vector3::from(UnitVector3::normalized(plane.normal)?);
        let (mut above, mut below) = (false, false);
        for point in self.points(body)? {
            let height = point.vector_from(plane.origin).dot(normal);
            above |= height > SPLIT_PIECE_SIDE_TOLERANCE;
            below |= height < -SPLIT_PIECE_SIDE_TOLERANCE;
        }
        match (above, below) {
            (true, true) => Some(Side::Across),
            (true, false) => Some(Side::Above),
            (false, true) => Some(Side::Below),
            (false, false) => None,
        }
    }

    /// The side of `plane` on which `body` lies with a face in the plane.
    fn piece_side(&self, body: i64, plane: &HistoricalMirrorPlane) -> Option<Side> {
        let side = self
            .side(body, plane)
            .filter(|side| *side != Side::Across)?;
        self.faces(body)?
            .into_iter()
            .any(|face| match self.surfaces.carrier(face) {
                Some(Carrier::Plane(row)) => mirror_planes_coincident(
                    plane,
                    &HistoricalMirrorPlane {
                        origin: row.origin,
                        normal: row.normal,
                    },
                ),
                _ => false,
            })
            .then_some(side)
    }
}

/// Whether the step cuts a body in `plane`: a body that extends on both sides of
/// the plane in `before` is a piece on one side in `after`, a body that the step
/// inserts is a piece on the other side, and each piece has a face in the plane.
fn cuts_a_body(
    plane: &HistoricalMirrorPlane,
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> bool {
    let (old, new) = (StateBodies::new(before), StateBodies::new(after));
    let (kept, inserted): (Vec<i64>, Vec<i64>) = after
        .bodies
        .iter()
        .copied()
        .partition(|body| before.bodies.contains(body));
    let kept = kept
        .into_iter()
        .filter(|body| old.side(*body, plane) == Some(Side::Across))
        .filter_map(|body| new.piece_side(body, plane))
        .collect::<Vec<_>>();
    !kept.is_empty()
        && inserted
            .into_iter()
            .filter_map(|body| new.piece_side(body, plane))
            .any(|side| kept.iter().any(|other| *other != side))
}

fn tool_faces(
    operand: &DesignFaceOperand,
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<Vec<i64>, BudgetExhausted> {
    if operand.recipe_kind != ConstructionRecipeKind::Face
        || !matches!(operand.recipe_program.as_slice(), [0, 0 | -1])
    {
        return Ok(Vec::new());
    }
    let named = faces_with_every_name(operand, before, work)?
        .into_iter()
        .collect::<Vec<_>>();
    let cut = coincident_mirror_plane_in_topology(&named, before)
        .is_some_and(|plane| cuts_a_body(&plane, before, after));
    Ok(if cut { named } else { Vec::new() })
}

fn tool_faces_loss(operand: &str, faces: &[i64]) -> LossNote {
    let slots = faces.iter().map(i64::to_string).collect::<Vec<_>>();
    let slots = slots.iter().map(String::as_str).collect::<NamedRecords>();
    F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
        "Face operand {operand} selects {} preceding face(s) as the tool of its Split, those that repeat every name of the first prefix operand of its recipe and lie in the plane in which the step cuts a body (DR-878): {slots}.",
        slots.count()
    ))
}

/// Bind the member `operand` of the tool group. The group is at reference zero of
/// the scope, and its members follow it as references of the scope.
pub(super) fn bind_tool_faces(
    operand: &mut DesignFaceOperand,
    transition: &FaceOperandTransition<'_>,
    withdrawals: &mut Withdrawals,
) {
    if operand.scope_reference_ordinal == 0 {
        return;
    }
    let Some(after) = transition
        .held
        .topology(transition.history, transition.state)
    else {
        return;
    };
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    match tool_faces(operand, transition.topology, after, &work) {
        Ok(faces) if faces.is_empty() => {}
        Ok(faces) => {
            withdrawals.losses.push(tool_faces_loss(&operand.id, &faces));
            operand.resolved_face_slots = faces;
        }
        Err(BudgetExhausted) => withdrawals.losses.push(
            F3dLossCode::FaceRecipeMatchWorkExceeded.note(format!(
                "Operand {} exhausted MAX_FACE_RECIPE_MATCH_WORK while comparing the names of the faces that a Split cuts with; its source recipe is retained.",
                operand.id
            )),
        ),
    }
}

#[cfg(test)]
mod tests;
