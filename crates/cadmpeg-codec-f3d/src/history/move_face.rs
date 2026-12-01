// SPDX-License-Identifier: Apache-2.0
//! Selected faces of a `MoveFace` or `OffsetFaces` feature, from the transitions
//! that move them and from the bounded-face recipes of the group members.

use super::output_chain::OutputChain;
use super::surface_rows::{Carrier, StateRows};
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistory};
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::features::direct_edit::FaceMotion;
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::math::Vector3;
use std::collections::{BTreeSet, HashSet};

/// Millimetres between a stored surface position and the position the motion
/// states.
const FACE_MOTION_POSITION_TOLERANCE: f64 = 1.0e-6;
/// Distance between two unit directions that a motion leaves unchanged.
const FACE_MOTION_DIRECTION_TOLERANCE: f64 = 1.0e-9;

fn same_direction(left: Vector3, right: Vector3) -> Option<bool> {
    Some((left.unit()? - right.unit()?).norm() <= FACE_MOTION_DIRECTION_TOLERANCE)
}

/// Whether a surface row follows the motion. A row carries the rigid copy of
/// its surface, so a translation moves the origin of a plane whose translation
/// lies in the plane.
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
            let shift = after.origin.vector_from(before.origin);
            same_direction(before.normal, after.normal) == Some(true)
                && (shift - direction.scale(distance.get())).norm()
                    <= FACE_MOTION_POSITION_TOLERANCE
        }
        (FaceMotion::Transform { transform }, Carrier::Plane(before), Carrier::Plane(after)) => {
            let (Some(origin), Some(normal)) = (
                transform.apply_point(before.origin),
                transform.apply_normal(before.normal),
            ) else {
                return false;
            };
            (after.origin.vector_from(before.origin).norm() > FACE_MOTION_POSITION_TOLERANCE
                || same_direction(before.normal, after.normal) == Some(false))
                && origin.get().vector_from(after.origin).norm() <= FACE_MOTION_POSITION_TOLERANCE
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
            same_direction(before.axis, after.axis) == Some(true)
                && close(after.radius - before.radius)
                && (shift - direction.scale(distance.get())).norm()
                    <= FACE_MOTION_POSITION_TOLERANCE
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
            same_direction(before.axis, after.axis) == Some(true)
                && close(after.half_angle - before.half_angle)
                && (shift - direction.scale(distance.get())).norm()
                    <= FACE_MOTION_POSITION_TOLERANCE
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
                && close(after.half_angle - before.half_angle)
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
        _ => false,
    }
}

/// A rotation as the complete matrix that it states. Every other motion is
/// its own statement.
fn complete_motion(motion: &FaceMotion) -> Option<FaceMotion> {
    let FaceMotion::Rotate {
        axis_origin,
        axis_dir,
        angle,
    } = motion
    else {
        return Some(motion.clone());
    };
    let (origin, axis) = (axis_origin.get(), axis_dir.get().unit()?);
    let (sine, cosine) = angle.get().sin_cos();
    let a = [axis.x, axis.y, axis.z];
    let cross = [
        [0.0, -axis.z, axis.y],
        [axis.z, 0.0, -axis.x],
        [-axis.y, axis.x, 0.0],
    ];
    let mut rows = [[0.0; 4]; 3];
    for row in 0..3 {
        for column in 0..3 {
            let diagonal = if row == column { cosine } else { 0.0 };
            rows[row][column] =
                diagonal + (1.0 - cosine) * a[row] * a[column] + sine * cross[row][column];
        }
        let point = [origin.x, origin.y, origin.z];
        rows[row][3] = point[row]
            - (0..3)
                .map(|column| rows[row][column] * point[column])
                .sum::<f64>();
    }
    Some(FaceMotion::Transform {
        transform: cadmpeg_ir::transform::Transform::affine(rows)?,
    })
}

/// Whether a cylinder row is unchanged by a translation along its axis. The
/// row states the whole surface, which a shift along the axis maps onto
/// itself, so the row can belong to a moved face without following the shift.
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

/// Faces of the input state that the motion moves, sorted: the updated faces
/// whose plane, cylinder or cone row follows the motion. `None` when an updated
/// face has no such row in either state, the motion is an offset and a row is
/// a cone, or the distance is zero. The
/// list is empty when no updated row follows the motion.
fn moved_faces(
    motion: &FaceMotion,
    updated: &BTreeSet<i64>,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    moved_faces_and_blends(motion, updated, input, output).map(|rows| rows.moved)
}

/// The faces that a motion moves, and the faces that it may move.
struct MovedFaces {
    /// The faces whose rows follow the motion.
    moved: Vec<i64>,
    /// The moved faces that lie on a cone. Such a face that follows
    /// the motion is carried by the selected face that it adjoins, so it is
    /// not a member of the group.
    blends: Vec<i64>,
    /// The faces whose cylinder row a translation along its axis leaves
    /// unchanged.
    slid: Vec<i64>,
}

/// The moved faces of `moved_faces` with the faces that lie on a cone and the
/// faces whose rows a translation leaves unchanged.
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
        if blend && matches!(motion, FaceMotion::Offset { .. }) {
            return None;
        }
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

/// Faces of the input state that a `MoveFace` or `OffsetFaces` feature selects,
/// sorted.
///
/// The motion moves every selected face, and a face tangent to a selected face
/// can move with it. When no face is deleted and every updated face has a plane
/// or cylinder row, the moved faces therefore hold the whole selection, so a
/// moved set with one face per distinct member is the selection.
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

/// Whether two rows state the same surface.
fn rows_equal(before: Carrier<'_>, after: Carrier<'_>) -> bool {
    let close = |value: f64| value.abs() <= FACE_MOTION_POSITION_TOLERANCE;
    match (before, after) {
        (Carrier::Plane(before), Carrier::Plane(after)) => {
            let Some(normal) = before.normal.unit() else {
                return false;
            };
            same_direction(before.normal, after.normal) == Some(true)
                && close(after.origin.vector_from(before.origin).dot(normal))
        }
        (Carrier::Cylinder(before), Carrier::Cylinder(after)) => {
            let Some(axis) = before.axis.unit() else {
                return false;
            };
            same_direction(before.axis, after.axis) == Some(true)
                && close(after.radius - before.radius)
                && after.origin.vector_from(before.origin).cross(axis).norm()
                    <= FACE_MOTION_POSITION_TOLERANCE
        }
        (Carrier::Cone(before), Carrier::Cone(after)) => {
            same_direction(before.axis, after.axis) == Some(true)
                && close(after.half_angle - before.half_angle)
                && after.apex.vector_from(before.apex).norm() <= FACE_MOTION_POSITION_TOLERANCE
        }
        _ => false,
    }
}

/// The deleted input faces that the motion moves and the transitions insert
/// again, and the deleted input faces that nothing replaces. A deleted face
/// that an inserted face repeats unchanged is a rebuilt neighbour.
/// `None` when a deleted face has no plane, cylinder or cone row.
fn deleted_faces(
    motion: &FaceMotion,
    changes: &FaceChanges,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<(Vec<i64>, Vec<i64>)> {
    let input_rows = StateRows::new(input);
    let output_rows = StateRows::new(output);
    let inserted = changes
        .inserted
        .iter()
        .filter(|face| output.faces.contains(face))
        .filter_map(|&face| output_rows.moving_carrier(face))
        .collect::<Vec<_>>();
    let mut recreated = Vec::new();
    let mut vanished = Vec::new();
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
            recreated.push(face);
        } else if !inserted.iter().any(|&after| rows_equal(before, after)) {
            vanished.push(face);
        }
    }
    Some((recreated, vanished))
}

/// The selection of a group from the faces that the transitions update,
/// delete and insert.
fn selection_among(
    members: &[u32],
    motion: &FaceMotion,
    changes: &FaceChanges,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let motion = &complete_motion(motion)?;
    let MovedFaces {
        mut moved,
        blends,
        slid,
    } = moved_faces_and_blends(motion, &changes.updated, input, output)?;
    let (recreated, vanished) = deleted_faces(motion, changes, input, output)?;
    moved.extend(recreated);
    moved.sort_unstable();
    let distinct_members = members.iter().collect::<HashSet<_>>().len();
    if blends.is_empty() && !moved.is_empty() && moved.len() == distinct_members {
        return Some(moved);
    }
    let carried = moved
        .iter()
        .copied()
        .filter(|face| !blends.contains(face))
        .collect::<Vec<_>>();
    if !carried.is_empty() && carried.len() == distinct_members {
        return Some(carried);
    }
    for extra in [
        slid.clone(),
        vanished.clone(),
        slid.iter().chain(&vanished).copied().collect(),
    ] {
        if !carried.is_empty()
            && !extra.is_empty()
            && carried.len() + extra.len() == distinct_members
        {
            let mut selected = carried.clone();
            selected.extend(extra);
            selected.sort_unstable();
            return Some(selected);
        }
    }
    (!moved.is_empty() && moved.len() == distinct_members).then_some(moved)
}

/// Faces of the input state that a one-member group selects when the motion
/// moves several faces of one surface, sorted.
///
/// The faces of one surface move together. The moved set is the selection
/// when every moved face lies on one input surface and one recipe reference of
/// the member names exactly the moved faces.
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
    let surfaces = moved
        .iter()
        .map(|face| rows.surface(*face))
        .collect::<Option<BTreeSet<_>>>()?;
    if surfaces.len() != 1 {
        return None;
    }
    let moved_set: BTreeSet<i64> = moved.iter().copied().collect();
    operand
        .recipe_references
        .iter()
        .filter(|reference| reference.design_reference >= 0)
        .any(|reference| {
            super::face_resolution::effective_faces(reference)
                .iter()
                .map(|face| super::body_closures::stable_ref(face.as_str()))
                .collect::<Option<BTreeSet<_>>>()
                .is_some_and(|named| named == moved_set)
        })
        .then(|| moved.to_vec())
}

/// Faces that the transitions from the input state to the output state touch.
struct FaceChanges {
    /// Faces that keep their identity and change.
    updated: BTreeSet<i64>,
    /// Input faces that the transitions delete.
    deleted: BTreeSet<i64>,
    /// Output faces that the transitions insert.
    inserted: BTreeSet<i64>,
}

impl FaceChanges {
    fn updated(updated: &BTreeSet<i64>) -> Self {
        Self {
            updated: updated.clone(),
            deleted: BTreeSet::new(),
            inserted: BTreeSet::new(),
        }
    }
}

/// Faces that the transitions from `previous_state_id` to `state` update,
/// delete and insert, or `None` when the transitions form no chain.
fn face_changes(
    histories: &[AsmHistory],
    history: &AsmHistory,
    state: &AsmDeltaState,
    previous_state_id: i64,
) -> Option<FaceChanges> {
    let chain = OutputChain::resolve(
        histories,
        state.state_id,
        previous_state_id,
        Some(&history.id),
    )?;
    let mut changes = FaceChanges::updated(&BTreeSet::new());
    for state_id in &chain.states {
        let mut matching = history
            .states()
            .iter()
            .filter(|member| member.state_id == *state_id);
        let (Some(member), None) = (matching.next(), matching.next()) else {
            return None;
        };
        let faces = &member.transition.as_ref()?.topology.faces;
        changes.updated.extend(faces.updated.iter().copied());
        changes.deleted.extend(faces.deleted.iter().copied());
        changes.inserted.extend(faces.inserted.iter().copied());
    }
    Some(changes)
}

/// Faces of the input state that the bounded-face recipes of a `MoveFace` or
/// `OffsetFaces` group select, sorted: one distinct face per distinct member.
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

/// The selection of a group from its direct transition reading, its member
/// recipes, and the shared-surface reading. The shared-surface reading is
/// taken only when neither of the others states a selection.
fn group_selection(
    direct: Option<Vec<i64>>,
    recipes: Option<Vec<i64>>,
    shared: impl FnOnce() -> Option<Vec<i64>>,
) -> Option<Vec<i64>> {
    let moved = match (direct, &recipes) {
        (Some(direct), _) => Some(direct),
        (None, None) => shared(),
        (None, Some(_)) => None,
    };
    agreed_selection(moved, recipes)
}

/// The selection that the transitions and the member recipes state. Two
/// different selections state none.
fn agreed_selection(moved: Option<Vec<i64>>, recipes: Option<Vec<i64>>) -> Option<Vec<i64>> {
    match (moved, recipes) {
        (Some(moved), Some(recipes)) => (moved == recipes).then_some(moved),
        (moved, recipes) => moved.or(recipes),
    }
}

/// The states that one `MoveFace` or `OffsetFaces` feature spans.
pub(super) struct MoveFaceStates<'a> {
    pub(super) histories: &'a [AsmHistory],
    pub(super) history: &'a AsmHistory,
    pub(super) state: &'a AsmDeltaState,
    pub(super) previous: &'a AsmDeltaState,
}

/// Bind a selection that still names its operand group to the faces that its
/// transitions move or its member recipes select. When both state a selection,
/// they agree or the group stays native.
pub(super) fn bind_move_face_selection(
    selection: &mut FaceSelection,
    motion: &FaceMotion,
    feature_id: &cadmpeg_ir::features::FeatureId,
    scope: &crate::records::feature::scope::DesignParameterScope,
    groups: &[crate::records::topology::construction::DesignConstructionOperandGroup],
    operands: &[DesignFaceOperand],
    states: &MoveFaceStates<'_>,
) -> Option<String> {
    let MoveFaceStates {
        histories,
        history,
        state,
        previous,
    } = *states;
    let FaceSelection::Native(native) = selection else {
        return None;
    };
    let mut matching = groups.iter().filter(|group| group.id == *native);
    let (Some(group), None) = (matching.next(), matching.next()) else {
        return Some("the scope has no one marked face group".to_owned());
    };
    if group.scope_record_index != scope.record_index {
        return Some("the marked face group belongs to another scope".to_owned());
    }
    let members: Vec<u32> = group.members().iter().map(|member| member.value).collect();
    let Some(input) = history.topology(previous) else {
        return Some("the input state has no topology".to_owned());
    };
    let stream = crate::ids::native_stream(&scope.id);
    let group_operands: Vec<_> = operands
        .iter()
        .filter(|operand| {
            crate::ids::native_stream(&operand.id) == stream
                && operand.scope_record_index == scope.record_index
                && operand.group_record_index() == Some(group.record_index)
        })
        .collect();
    let recipes = recipe_face_selection(&members, &group_operands, input);
    let recipes_selected = recipes.is_some();
    let output = history.topology(state);
    let changes = output.and_then(|_| face_changes(histories, history, state, previous.state_id));
    let direct = output
        .zip(changes.as_ref())
        .and_then(|(output, changes)| selection_among(&members, motion, changes, input, output));
    let Some(faces) = group_selection(direct, recipes, || {
        let (output, changes) = output.zip(changes.as_ref())?;
        let moved = moved_faces(motion, &changes.updated, input, output)?;
        shared_surface_selection(&members, &moved, &group_operands, input)
    }) else {
        return Some(unbound_reason(
            &members,
            motion,
            output,
            changes.as_ref(),
            input,
            recipes_selected,
        ));
    };
    let prefix = crate::ids::feature_input_prefix(feature_id, previous.state_id);
    let selected = faces
        .into_iter()
        .map(|slot| {
            crate::ids::history_input_face_id(&prefix, cadmpeg_ir::ids::IdentityKey::from(slot))
        })
        .collect();
    if let Ok(historical) = FaceSelection::historical(
        crate::ids::history_input_state_id(&prefix),
        selected,
        native.clone(),
    ) {
        *selection = historical;
    }
    None
}

/// Why the transitions and recipes of a group select no face.
fn unbound_reason(
    members: &[u32],
    motion: &FaceMotion,
    output: Option<&AsmHistoricalTopology>,
    changes: Option<&FaceChanges>,
    input: &AsmHistoricalTopology,
    recipes: bool,
) -> String {
    let distinct = members.iter().collect::<HashSet<_>>().len();
    let (Some(output), Some(changes)) = (output, changes) else {
        return format!(
            "the output state has no topology or the transitions form no chain; {distinct} distinct members"
        );
    };
    let updated = &changes.updated;
    let deleted = deleted_faces(motion, changes, input, output);
    match moved_faces_and_blends(motion, updated, input, output) {
        None => format!(
            "{} updated faces, one without a plane, cylinder or cone row, or the motion is an offset over a cone or a null distance; {distinct} distinct members",
            updated.len()
        ),
        Some(rows) => format!(
            "{} updated faces, {} moved of which {} on a cone, {} cylinders unchanged by the translation, {} deleted faces ({}); {distinct} distinct members; member recipes select {}",
            updated.len(),
            rows.moved.len(),
            rows.blends.len(),
            rows.slid.len(),
            changes.deleted.len(),
            deleted.map_or_else(
                || "one without a plane, cylinder or cone row".to_owned(),
                |(recreated, vanished)| format!("{} moved again, {} replaced by nothing", recreated.len(), vanished.len())
            ),
            if recipes { "a face set that the transitions contradict" } else { "no face" }
        ),
    }
}

#[cfg(test)]
mod tests;
