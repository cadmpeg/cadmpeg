// SPDX-License-Identifier: Apache-2.0
//! Selected faces of a `MoveFace` or `OffsetFaces` feature, from the transitions
//! that move them and from the bounded-face recipes of the group members.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::face_resolve::effective_faces;
use crate::history::body_closures::stable_ref;
use crate::history::face_boundaries::{
    face_delta_across_state_chain, FaceDeltaSummary as FaceChanges,
};
use crate::history::face_motion::FaceMotion;
use cadmpeg_f3d_native::history_records::surface_rows::{Carrier, StateRows};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCone, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::transform::Turn;
use std::collections::{BTreeSet, HashSet};

const FACE_MOTION_POSITION_TOLERANCE: f64 = 1.0e-6;
const FACE_MOTION_DIRECTION_TOLERANCE: f64 = 1.0e-9;

fn same_half_angle(before: &AsmHistoricalCone, after: &AsmHistoricalCone) -> bool {
    (after.half_angle - before.half_angle).abs() <= FACE_MOTION_DIRECTION_TOLERANCE
}

fn same_direction(left: Vector3, right: Vector3) -> Option<bool> {
    let sense = parallel::directions(
        UnitVector3::normalized(left)?,
        UnitVector3::normalized(right)?,
        FACE_MOTION_DIRECTION_TOLERANCE,
    );
    Some(sense == Some(Sense::Forward))
}

fn row_follows(before: Carrier<'_>, after: Carrier<'_>, motion: &FaceMotion) -> bool {
    let close = |value: f64| value.abs() <= FACE_MOTION_POSITION_TOLERANCE;
    match (motion, before, after) {
        (
            FaceMotion::Translate {
                direction,
                distance,
            },
            Carrier::Plane(before),
            Carrier::Plane(after),
        ) => {
            let Some(normal) = before.normal.unit() else {
                return false;
            };
            let shift = direction.get().scale(distance.get());
            let plane_shift = shift.dot(normal);
            plane_shift.abs() > FACE_MOTION_POSITION_TOLERANCE
                && same_direction(before.normal, after.normal) == Some(true)
                && close(after.origin.vector_from(before.origin).dot(normal) - plane_shift)
        }
        (FaceMotion::Transform { transform }, Carrier::Plane(before), Carrier::Plane(after)) => {
            let (Some(origin), Some(normal), Some(unit_before), Some(unit_after)) = (
                transform.apply_point(before.origin),
                transform.apply_normal(before.normal),
                before.normal.unit(),
                after.normal.unit(),
            ) else {
                return false;
            };
            (after
                .origin
                .vector_from(before.origin)
                .dot(unit_before)
                .abs()
                > FACE_MOTION_POSITION_TOLERANCE
                || same_direction(before.normal, after.normal) == Some(false))
                && origin.get().vector_from(after.origin).dot(unit_after).abs()
                    <= FACE_MOTION_POSITION_TOLERANCE
                && same_direction(*normal.as_raw(), after.normal) == Some(true)
        }
        (
            FaceMotion::Transform { transform },
            Carrier::Cylinder(before),
            Carrier::Cylinder(after),
        ) => {
            let (Some(origin), Some(axis)) = (
                transform.apply_point(before.origin),
                transform.apply_vector(before.axis),
            ) else {
                return false;
            };
            (after.origin.vector_from(before.origin).norm() > FACE_MOTION_POSITION_TOLERANCE
                || same_direction(before.axis, after.axis) == Some(false))
                && origin.get().vector_from(after.origin).norm() <= FACE_MOTION_POSITION_TOLERANCE
                && same_direction(axis.get(), after.axis) == Some(true)
                && close(after.radius - before.radius)
        }
        (
            FaceMotion::Translate {
                direction,
                distance,
            },
            Carrier::Cylinder(before),
            Carrier::Cylinder(after),
        ) => {
            let shift = after.origin.vector_from(before.origin);
            let expected = direction.get().scale(distance.get());
            let residual = Vector3::new(
                shift.x - expected.x,
                shift.y - expected.y,
                shift.z - expected.z,
            );
            same_direction(before.axis, after.axis) == Some(true)
                && close(after.radius - before.radius)
                && residual.norm() <= FACE_MOTION_POSITION_TOLERANCE
        }
        (
            FaceMotion::Translate {
                direction,
                distance,
            },
            Carrier::Cone(before),
            Carrier::Cone(after),
        ) => {
            let shift = after.apex.vector_from(before.apex);
            let expected = direction.get().scale(distance.get());
            let residual = Vector3::new(
                shift.x - expected.x,
                shift.y - expected.y,
                shift.z - expected.z,
            );
            same_direction(before.axis, after.axis) == Some(true)
                && same_half_angle(before, after)
                && residual.norm() <= FACE_MOTION_POSITION_TOLERANCE
        }
        (FaceMotion::Transform { transform }, Carrier::Cone(before), Carrier::Cone(after)) => {
            let (Some(apex), Some(axis)) = (
                transform.apply_point(before.apex),
                transform.apply_vector(before.axis),
            ) else {
                return false;
            };
            (after.apex.vector_from(before.apex).norm() > FACE_MOTION_POSITION_TOLERANCE
                || same_direction(before.axis, after.axis) == Some(false))
                && apex.get().vector_from(after.apex).norm() <= FACE_MOTION_POSITION_TOLERANCE
                && same_direction(axis.get(), after.axis) == Some(true)
                && same_half_angle(before, after)
        }
        (FaceMotion::Offset { distance }, Carrier::Plane(before), Carrier::Plane(after)) => {
            let Some(normal) = before.normal.unit() else {
                return false;
            };
            same_direction(before.normal, after.normal) == Some(true)
                && close(
                    after.origin.vector_from(before.origin).dot(normal).abs()
                        - distance.get().abs(),
                )
        }
        (FaceMotion::Offset { distance }, Carrier::Cylinder(before), Carrier::Cylinder(after)) => {
            let Some(axis) = before.axis.unit() else {
                return false;
            };
            same_direction(before.axis, after.axis) == Some(true)
                && after.origin.vector_from(before.origin).cross(axis).norm()
                    <= FACE_MOTION_POSITION_TOLERANCE
                && close((after.radius - before.radius).abs() - distance.get().abs())
        }
        (FaceMotion::Offset { distance }, Carrier::Cone(before), Carrier::Cone(after)) => {
            let Some(axis) = before.axis.unit() else {
                return false;
            };
            // The apex moves along the axis, and the distance between the two
            // surfaces is the part of that shift across them.
            let shift = after.apex.vector_from(before.apex);
            same_direction(before.axis, after.axis) == Some(true)
                && close(after.half_angle - before.half_angle)
                && shift.cross(axis).norm() <= FACE_MOTION_POSITION_TOLERANCE
                && close((shift.dot(axis) * before.half_angle.sin()).abs() - distance.get().abs())
        }
        _ => false,
    }
}

fn complete_motion(motion: &FaceMotion) -> Option<FaceMotion> {
    let FaceMotion::Rotate {
        axis_origin,
        axis_dir,
        angle,
    } = motion
    else {
        return Some(motion.clone());
    };
    let axis = UnitVector3::normalized(axis_dir.get())?;
    Some(FaceMotion::Transform {
        transform: Turn::new(axis, angle.get())
            .transform(axis_origin.get())?
            .into(),
    })
}

fn row_slides(before: Carrier<'_>, after: Carrier<'_>, motion: &FaceMotion) -> bool {
    let (
        FaceMotion::Translate { direction, .. },
        Carrier::Cylinder(before),
        Carrier::Cylinder(after),
    ) = (motion, before, after)
    else {
        return false;
    };
    let Some(axis) = before.axis.unit() else {
        return false;
    };
    same_direction(before.axis, after.axis) == Some(true)
        && (after.radius - before.radius).abs() <= FACE_MOTION_POSITION_TOLERANCE
        && after.origin.vector_from(before.origin).cross(axis).norm()
            <= FACE_MOTION_POSITION_TOLERANCE
        && direction.get().cross(axis).norm() <= FACE_MOTION_DIRECTION_TOLERANCE
}

fn moved_faces(
    motion: &FaceMotion,
    changes: &FaceChanges,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let mut moved = moved_faces_and_blends(motion, &changes.updated, input, output)?.moved;
    let rows = StateRows::new(input);
    let carriers = moved
        .iter()
        .filter_map(|&face| rows.moving_carrier(face))
        .collect::<Vec<_>>();
    let merged = changes.deleted.iter().copied().filter(|face| {
        input.faces.contains(face)
            && !output.faces.contains(face)
            && rows
                .moving_carrier(*face)
                .is_some_and(|before| carriers.iter().any(|&other| rows_equal(before, other)))
    });
    moved.extend(merged);
    moved.sort_unstable();
    Some(moved)
}

struct MovedFaces {
    moved: Vec<i64>,
    blends: Vec<i64>,
    slid: Vec<i64>,
}

fn moved_faces_and_blends(
    motion: &FaceMotion,
    updated: &BTreeSet<i64>,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<MovedFaces> {
    let motion = &complete_motion(motion)?;
    match motion {
        FaceMotion::Offset { distance } | FaceMotion::Translate { distance, .. } => {
            if distance.get().abs() <= FACE_MOTION_POSITION_TOLERANCE {
                return None;
            }
        }
        FaceMotion::Rotate { .. } => return None,
        FaceMotion::Transform { .. } => {}
    }
    let input_rows = StateRows::new(input);
    let output_rows = StateRows::new(output);
    let mut moved = Vec::new();
    let mut blends = Vec::new();
    let mut slid = Vec::new();
    for &face in updated {
        let (before, after) = (
            input_rows.moving_carrier(face)?,
            output_rows.moving_carrier(face)?,
        );
        let blend = [before, after]
            .iter()
            .any(|carrier| matches!(carrier, Carrier::Cone(_)));
        if row_follows(before, after, motion) {
            moved.push(face);
            if blend {
                blends.push(face);
            }
        } else if row_slides(before, after, motion) {
            slid.push(face);
        }
    }
    Some(MovedFaces {
        moved,
        blends,
        slid,
    })
}

#[cfg(test)]
fn moved_face_selection(
    members: &[u32],
    motion: &FaceMotion,
    updated: &BTreeSet<i64>,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    selection_among(
        members,
        motion,
        &FaceChanges::updated(updated),
        input,
        output,
    )
}

fn rows_equal(before: Carrier<'_>, after: Carrier<'_>) -> bool {
    before.same_surface(
        after,
        FACE_MOTION_POSITION_TOLERANCE,
        FACE_MOTION_DIRECTION_TOLERANCE,
    ) == Some(Sense::Forward)
}

struct DeletedFaces {
    recreated: Vec<i64>,
    recreated_cones: Vec<i64>,
    resting: Vec<i64>,
    vanished: Vec<i64>,
}

fn deleted_faces(
    motion: &FaceMotion,
    changes: &FaceChanges,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<DeletedFaces> {
    let input_rows = StateRows::new(input);
    let output_rows = StateRows::new(output);
    let inserted = changes
        .inserted
        .iter()
        .filter(|face| output.faces.contains(face))
        .filter_map(|&face| output_rows.moving_carrier(face))
        .collect::<Vec<_>>();
    let mut deleted = DeletedFaces {
        recreated: Vec::new(),
        recreated_cones: Vec::new(),
        resting: Vec::new(),
        vanished: Vec::new(),
    };
    for &face in changes
        .deleted
        .iter()
        .filter(|face| input.faces.contains(face))
    {
        let before = input_rows.moving_carrier(face)?;
        if inserted
            .iter()
            .any(|&after| row_follows(before, after, motion))
        {
            if matches!(before, Carrier::Cone(_)) {
                deleted.recreated_cones.push(face);
            } else {
                deleted.recreated.push(face);
            }
        } else if !inserted.iter().any(|&after| rows_equal(before, after)) {
            deleted.vanished.push(face);
        } else if inserted
            .iter()
            .any(|&after| row_slides(before, after, motion))
        {
            deleted.resting.push(face);
        }
    }
    Some(deleted)
}

/// The faces that the transitions of a group change, by the part that each can
/// have in the selection of its distinct members.
struct GroupFit {
    /// Faces that follow the motion, without the cones of [`Self::cones`].
    carried: BTreeSet<i64>,
    /// Cones that follow a move, as members or beside one.
    cones: BTreeSet<i64>,
    /// Cylinders that a translation along their axis leaves unchanged.
    slid: BTreeSet<i64>,
    /// Such cylinders that a transition deletes and stores again.
    resting: BTreeSet<i64>,
    /// Deleted faces that no inserted face replaces.
    vanished: BTreeSet<i64>,
    members: usize,
}

impl GroupFit {
    fn read(
        members: &[u32],
        motion: &FaceMotion,
        changes: &FaceChanges,
        input: &AsmHistoricalTopology,
        output: &AsmHistoricalTopology,
    ) -> Option<Self> {
        let motion = &complete_motion(motion)?;
        let updated = moved_faces_and_blends(motion, &changes.updated, input, output)?;
        let deleted = deleted_faces(motion, changes, input, output)?;
        let mut carried = updated
            .moved
            .into_iter()
            .chain(deleted.recreated)
            .collect::<BTreeSet<_>>();
        let mut cones = updated
            .blends
            .into_iter()
            .chain(deleted.recreated_cones)
            .collect::<BTreeSet<_>>();
        if matches!(motion, FaceMotion::Offset { .. }) {
            // A cone beside an offset face does not move across itself.
            carried.append(&mut cones);
        } else {
            carried.retain(|face| !cones.contains(face));
        }
        Some(Self {
            carried,
            cones,
            slid: updated.slid.into_iter().collect(),
            resting: deleted.resting.into_iter().collect(),
            vanished: deleted.vanished.into_iter().collect(),
            members: members.iter().collect::<HashSet<_>>().len(),
        })
    }

    /// Members beyond the faces that follow the motion on another carrier than
    /// a cone.
    fn missing(&self) -> Option<usize> {
        self.members.checked_sub(self.carried.len())
    }

    fn candidates(&self) -> [&BTreeSet<i64>; 4] {
        [&self.cones, &self.slid, &self.resting, &self.vanished]
    }

    /// Whether a cone and another face can take the same member. Cones that
    /// number the missing members take them when the other faces are too few to.
    fn is_open(&self) -> bool {
        let unchanged = !self.slid.is_empty() || !self.resting.is_empty();
        let others = self
            .slid
            .len()
            .checked_add(self.resting.len())
            .and_then(|count| count.checked_add(self.vanished.len()));
        let Some(missing) = self.missing() else {
            return false;
        };
        let more_than_missing = others
            .and_then(|others| self.cones.len().checked_add(others))
            .is_none_or(|total| total > missing);
        let enough_others = others.is_none_or(|others| others >= missing);
        missing > 0
            && more_than_missing
            && (self.cones.len() != missing || enough_others)
            && !self.carried.is_empty()
            && !self.cones.is_empty()
            && (unchanged || self.cones.len() == missing && self.vanished.len() >= missing)
    }

    fn stated(&self) -> Option<Vec<i64>> {
        let missing = self.missing()?;
        if self.is_open() || self.members == 0 {
            return None;
        }
        let with = |extra: &[&BTreeSet<i64>]| {
            let extra = extra.iter().copied().flatten().collect::<BTreeSet<_>>();
            (extra.len() == missing).then(|| {
                let faces = self.carried.iter().chain(extra).copied();
                faces.collect::<BTreeSet<_>>().into_iter().collect()
            })
        };
        if missing == 0 {
            return with(&[]);
        }
        if self.carried.is_empty() {
            return with(&[&self.cones]);
        }
        with(&[&self.slid])
            .or_else(|| with(&[&self.vanished]))
            .or_else(|| with(&[&self.slid, &self.vanished]))
            .or_else(|| with(&[&self.cones]))
            .or_else(|| with(&self.candidates()))
    }

    /// Whether `face` moves or is a candidate for a member.
    fn has(&self, face: i64) -> bool {
        if self.carried.is_empty() {
            return self.cones.contains(&face);
        }
        self.carried.contains(&face) || self.candidates().iter().any(|part| part.contains(&face))
    }

    /// Whether `faces` can be the selection that the transitions show. Beside
    /// a cone, another moved face can be a tangent neighbour of a member too.
    fn admits(&self, faces: &[i64]) -> bool {
        let carried = if self.cones.is_empty() {
            self.carried.iter().all(|face| faces.contains(face))
        } else {
            let moves = |face: &i64| self.carried.contains(face) || self.cones.contains(face);
            faces.iter().any(moves)
        };
        carried && faces.len() == self.members && faces.iter().all(|&face| self.has(face))
    }

    /// Whether the count leaves the selection open and `face` is in no
    /// selection that the transitions show.
    fn excludes(&self, face: i64) -> bool {
        self.is_open() && !self.has(face)
    }
}

#[cfg(test)]
fn selection_among(
    members: &[u32],
    motion: &FaceMotion,
    changes: &FaceChanges,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    GroupFit::read(members, motion, changes, input, output)?.stated()
}

fn shared_surface_selection(
    members: &[u32],
    moved: &[i64],
    operands: &[&DesignFaceOperand],
    input: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let [member, rest @ ..] = members else {
        return None;
    };
    if rest.iter().any(|other| other != member) || moved.len() < 2 {
        return None;
    }
    let mut matching = operands
        .iter()
        .filter(|operand| operand.record_index() == *member);
    let (Some(operand), None) = (matching.next(), matching.next()) else {
        return None;
    };
    let rows = StateRows::new(input);
    let carriers = moved
        .iter()
        .map(|&face| rows.moving_carrier(face))
        .collect::<Option<Vec<_>>>()?;
    if carriers
        .windows(2)
        .any(|pair| matches!(*pair, [left, right] if !rows_equal(left, right)))
    {
        return None;
    }
    let moved_set: BTreeSet<i64> = moved.iter().copied().collect();
    operand
        .recipe_references
        .iter()
        .filter(|reference| reference.design_reference >= 0)
        .any(|reference| {
            effective_faces(reference)
                .iter()
                .map(|face| stable_ref(face.as_str()))
                .collect::<Option<BTreeSet<_>>>()
                .is_some_and(|named| named == moved_set)
        })
        .then(|| moved.to_vec())
}

fn recipe_face_selection(
    members: &[u32],
    operands: &[&DesignFaceOperand],
    input: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let mut seen = HashSet::new();
    let mut faces = BTreeSet::new();
    for member in members {
        if !seen.insert(member) {
            continue;
        }
        let mut matching = operands
            .iter()
            .filter(|operand| operand.record_index() == *member);
        let (Some(operand), None) = (matching.next(), matching.next()) else {
            return None;
        };
        if operand.recipe_kind != ConstructionRecipeKind::BoundedFace {
            return None;
        }
        let [face] = operand.resolved_face_slots.as_slice() else {
            return None;
        };
        if !input.faces.contains(face) || !faces.insert(*face) {
            return None;
        }
    }
    (!faces.is_empty()).then(|| faces.into_iter().collect())
}

fn group_selection(
    fit: Option<&GroupFit>,
    recipes: Option<Vec<i64>>,
    shared: impl FnOnce() -> Option<Vec<i64>>,
) -> Option<Vec<i64>> {
    let stated = fit.and_then(GroupFit::stated);
    match (fit, recipes) {
        (_, None) => shared().or(stated),
        (Some(fit), Some(recipes)) if fit.admits(&recipes) => Some(recipes),
        (Some(fit), Some(_)) if fit.is_open() => None,
        (_, Some(recipes)) => stated.is_none().then_some(recipes),
    }
}

pub(crate) fn selected(
    members: &[u32],
    motion: &FaceMotion,
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous: &AsmDeltaState,
    operands: &[&DesignFaceOperand],
) -> Option<Vec<i64>> {
    let input = history.topology(previous)?;
    let output = history.topology(state)?;
    selected_in_topologies(
        members,
        motion,
        history,
        (state, previous),
        (&input, &output),
        operands,
    )
}

fn kept_changes(
    history: &AsmHistory,
    (state, previous): (&AsmDeltaState, &AsmDeltaState),
    (input, output): (&AsmHistoricalTopology, &AsmHistoricalTopology),
) -> Option<FaceChanges> {
    let mut changes = face_delta_across_state_chain(history, state, previous.state_id)?;
    changes
        .updated
        .retain(|face| input.faces.contains(face) && output.faces.contains(face));
    Some(changes)
}

/// The one face that the transitions of an offset delete, where they insert no
/// face and every face that they update keeps its surface.
pub(crate) fn consumed_face(
    motion: &FaceMotion,
    history: &AsmHistory,
    states: (&AsmDeltaState, &AsmDeltaState),
    (input, output): (&AsmHistoricalTopology, &AsmHistoricalTopology),
) -> Option<i64> {
    let changes = kept_changes(history, states, (input, output))?;
    consumed_among(motion, &changes, input, output)
}

fn consumed_among(
    motion: &FaceMotion,
    changes: &FaceChanges,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<i64> {
    if !matches!(motion, FaceMotion::Offset { .. }) || !changes.inserted.is_empty() {
        return None;
    }
    let mut deleted = changes.deleted.iter().copied();
    let (Some(face), None) = (deleted.next(), deleted.next()) else {
        return None;
    };
    if !input.faces.contains(&face) || output.faces.contains(&face) {
        return None;
    }
    let (before, after) = (StateRows::new(input), StateRows::new(output));
    let keeps_surface = |face: &i64| {
        before
            .moving_carrier(*face)
            .zip(after.moving_carrier(*face))
            .is_some_and(|(before, after)| rows_equal(before, after))
    };
    changes.updated.iter().all(keeps_surface).then_some(face)
}

/// What the transitions of a group show about one face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupFace {
    /// The face moves or is a candidate for a member.
    Shown,
    /// The selection is open, and the face is in none that the transitions show.
    Excluded,
    /// The transitions decide nothing about the face.
    Undecided,
}

/// What the transitions of the group show about `face`.
pub(crate) fn group_face(
    face: i64,
    members: &[u32],
    motion: &FaceMotion,
    history: &AsmHistory,
    states: (&AsmDeltaState, &AsmDeltaState),
    (input, output): (&AsmHistoricalTopology, &AsmHistoricalTopology),
) -> GroupFace {
    let fit = kept_changes(history, states, (input, output))
        .and_then(|changes| GroupFit::read(members, motion, &changes, input, output));
    match fit {
        Some(fit) if fit.has(face) => GroupFace::Shown,
        Some(fit) if fit.excludes(face) => GroupFace::Excluded,
        _ => GroupFace::Undecided,
    }
}

pub(crate) fn selected_in_topologies(
    members: &[u32],
    motion: &FaceMotion,
    history: &AsmHistory,
    states: (&AsmDeltaState, &AsmDeltaState),
    (input, output): (&AsmHistoricalTopology, &AsmHistoricalTopology),
    operands: &[&DesignFaceOperand],
) -> Option<Vec<i64>> {
    let changes = kept_changes(history, states, (input, output))?;
    let fit = GroupFit::read(members, motion, &changes, input, output);
    let recipes = recipe_face_selection(members, operands, input);
    group_selection(fit.as_ref(), recipes, || {
        let moved = moved_faces(motion, &changes, input, output)?;
        shared_surface_selection(members, &moved, operands, input)
    })
}
#[cfg(test)]
mod tests;
