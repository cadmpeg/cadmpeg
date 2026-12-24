// SPDX-License-Identifier: Apache-2.0
//! Move Face in the v11 design layer (§6.3): the faces of its marked group and
//! the motion of its marked transform record.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::transform::{Transform, Turn};
use cadmpeg_ir::units::UnitVector3;

use super::bodies::assume_references;
use super::body::Source;
use cadmpeg_ir::math::{Point3, Vector3};
/// Largest rounding of a motion that is stated again as a turn or a distance:
/// of an axis image, and of a translation relative to the lengths it comes
/// from.
const EPS_MOVE_FACE_MOTION_ROUNDING: f64 = 32.0 * f64::EPSILON;
use crate::design::components::neutral_affine;
use crate::history::face_motion::FaceMotion;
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
            direction: Construction::new(
                Vec::new(),
                Some(UnitVector3::normalized(direction.get())?),
            ),
            distance: Some(Dimension::Literal(*distance)),
        },
        FaceMotion::Rotate {
            axis_origin,
            axis_dir,
            angle,
        } => TransformStep::Rotate {
            axis: Construction::new(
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
    neutral_affine(operation.transform.rows())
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
    if bound.is_none() && group.is_some() {
        source.assume(
            F3dLossCode::FeatureMoveFaceSelectionUnbound,
            "the source history and member recipes do not select one face set",
        );
    }
    let faces = match bound {
        Some(picks) => {
            source.bound_move_faces = true;
            source.selection(picks, "the moved faces")
        }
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

pub(super) fn move_face_motion(transform: &[[f64; 4]; 4]) -> Option<FaceMotion> {
    use cadmpeg_ir::units::{DirectionAboveEpsilon, FinitePoint3, ProperRigidTransform};

    let transform = neutral_affine(*transform)?;
    let rows = transform.affine_rows();
    let translation = Vector3::new(rows[0][3], rows[1][3], rows[2][3]);
    let rotation = ProperRigidTransform::new(transform).and_then(|rigid| rigid.axis_angle());
    if let Some((axis, angle)) = rotation {
        let direction = *axis.as_raw();
        if translation.dot(direction) == 0.0 {
            let cotangent = (angle.get() * 0.5).tan().recip();
            let center = (translation + direction.cross(translation).scale(cotangent)).scale(0.5);
            if let Some(axis_origin) = FinitePoint3::new(Point3::new(center.x, center.y, center.z))
            {
                let turned = Turn::new(axis, angle.get()).transform(axis_origin.get());
                if turned.is_some_and(|turned| {
                    transform.agrees_with(
                        turned.into(),
                        EPS_MOVE_FACE_MOTION_ROUNDING * (translation.norm() + center.norm()),
                        EPS_MOVE_FACE_MOTION_ROUNDING,
                    )
                }) {
                    return Some(FaceMotion::Rotate {
                        axis_origin,
                        axis_dir: DirectionAboveEpsilon::from(axis),
                        angle,
                    });
                }
            }
        }
    } else if rows
        .iter()
        .zip(Transform::identity().affine_rows())
        .all(|(row, unit)| row[..3] == unit[..3])
    {
        if let (Some(direction), Some(distance)) = (
            UnitVector3::normalized(translation),
            cadmpeg_ir::scalar::Length::new(translation.norm()),
        ) {
            let direction = DirectionAboveEpsilon::from(direction);
            let rebuilt = direction.get().scale(distance.get());
            if [
                (translation.x, rebuilt.x),
                (translation.y, rebuilt.y),
                (translation.z, rebuilt.z),
            ]
            .into_iter()
            .all(|(source, rebuilt)| move_face_component_preserved(source, rebuilt))
            {
                return Some(FaceMotion::Translate {
                    direction,
                    distance,
                });
            }
        }
    }
    Some(FaceMotion::Transform { transform })
}

fn move_face_component_preserved(source: f64, rebuilt: f64) -> bool {
    if source == 0.0 {
        rebuilt.abs() <= EPS_MOVE_FACE_MOTION_ROUNDING
    } else {
        rebuilt != 0.0 && (source - rebuilt).abs() <= EPS_MOVE_FACE_MOTION_ROUNDING * source.abs()
    }
}
