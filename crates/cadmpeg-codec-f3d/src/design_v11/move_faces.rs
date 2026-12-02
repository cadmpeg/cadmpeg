// SPDX-License-Identifier: Apache-2.0
//! Move Face in the v11 design layer (§6.3): the faces of its marked group and
//! the motion of its marked transform record.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::features::direct_edit::FaceMotion;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::bodies::assume_references;
use super::body::{construction, Source, MM_PER_CM};
use crate::design::feature_project::direct_face::move_face_motion;
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::DesignMoveOperation;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// The step that states `motion`, or `None` where the motion does not name a
/// direction, an axis, or a matrix the operation can state.
fn step(motion: &FaceMotion) -> Option<TransformStep> {
    Some(match motion {
        FaceMotion::Translate {
            direction,
            distance,
        } => TransformStep::Translate {
            direction: construction(Vec::new(), Some(UnitVector3::normalized(direction.get())?)),
            distance: Some(Dimension::Literal(*distance)),
        },
        FaceMotion::Rotate {
            axis_origin,
            axis_dir,
            angle,
        } => TransformStep::Rotate {
            axis: construction(
                Vec::new(),
                Some(AxisValue {
                    origin: *axis_origin,
                    direction: UnitVector3::normalized(axis_dir.get())?,
                }),
            ),
            angle: Some(Dimension::Literal(*angle)),
        },
        FaceMotion::Transform { transform } => TransformStep::Fixed(*transform),
        FaceMotion::Offset { .. } => return None,
    })
}

/// The stored matrix in canonical millimetres.
fn matrix(operation: &DesignMoveOperation) -> Option<Transform> {
    let stored: &[[f64; 4]; 4] = operation.transform.as_ref();
    let mut rows = [[0.0; 4]; 3];
    for (row, stored) in rows.iter_mut().zip(stored) {
        *row = *stored;
        row[3] *= MM_PER_CM;
    }
    Transform::affine(rows)
}

pub(super) fn move_faces(
    stored: Option<&DesignMoveOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let group = source
        .group(DesignOperandRole::ROLE_0X10)
        .filter(|group| stored.is_some_and(|stored| marked(stored, group.record_index)));
    if let (Some(stored), Some(group)) = (stored, group) {
        let table = source.scope.reference_members();
        let outside = table.values().any(|record| {
            *record != stored.transform_record_index
                && *record != group.record_index
                && !group.members().iter().any(|member| member.value == *record)
        });
        if outside {
            source.unstated("the references outside the faces and the transform");
        }
    }
    let bound = source.read.bound_move_faces(source.feature);
    let faces = match bound {
        Some(picks) => source.selection(picks, "the moved faces"),
        None => source.members(group, "the moved faces"),
    };
    let motion = stored
        .filter(|stored| stored.preserves_orientation())
        .and_then(|stored| move_face_motion(stored.transform.as_ref()));
    let (step, resolved) = match (motion.as_ref().and_then(step), stored.and_then(matrix)) {
        (Some(step), resolved) => (step, resolved),
        (None, _) => {
            source.unread.push("the motion of the faces");
            (
                TransformStep::Native(cadmpeg_core::nonblank_literal!("f3d:move-face")),
                None,
            )
        }
    };
    if let (Some(stored), Some(_)) = (stored, resolved) {
        source.assume(
            F3dLossCode::FeatureMoveFaceMatrixAssumed,
            format_args!(
                "transform record {} is read as a motion of the input faces in model coordinates, in centimetres (DR-401)",
                stored.transform_record_index
            ),
        );
        assume_references(
            F3dLossCode::FeatureMoveFaceScopeReferencesAssumed,
            stored,
            group.as_slice(),
            &[],
            " (DR-401)",
            source,
        );
    }
    FeatureOperation::MoveFaces(Box::new(MoveFaces {
        faces,
        transformation: Transformation {
            steps: vec![step],
            resolved,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// Whether the scope marks the group at `record` as its face group.
fn marked(stored: &DesignMoveOperation, record: u32) -> bool {
    stored
        .face_group
        .as_ref()
        .is_some_and(|marked| marked.value == record)
}

#[cfg(test)]
mod tests;
