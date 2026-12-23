// SPDX-License-Identifier: Apache-2.0
//! Move Face in the v11 design layer (§6.3): the faces of its marked group and
//! the motion of its marked transform record.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{MemberOrder, Selection};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use super::bodies::assume_references;
use super::body::{Source, MM_PER_CM};
use super::read::BoundFaces;
use cadmpeg_ir::math::Vector3;
const DESIGN_LENGTH_TO_MILLIMETRE: f64 = 10.0;
const EPS_MOVE_FACE_MOTION_ROUNDING: f64 = 32.0 * f64::EPSILON;
use crate::history::face_motion::FaceMotion;
use crate::loss::F3dLossCode;
use crate::records::feature::direct_face::DesignMoveOperation;
use crate::records::topology::extrude_selection::DesignOperandRole;

struct AxisAngle {
    direction: cadmpeg_ir::units::DirectionAboveEpsilon,
    angle: cadmpeg_ir::scalar::Angle,
}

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
    let stored: &[[f64; 4]; 4] = operation.transform.as_ref();
    let mut rows = [[0.0; 4]; 3];
    for (row, stored) in rows.iter_mut().zip(stored) {
        *row = *stored;
        row[3] *= MM_PER_CM;
    }
    Transform::affine(rows)
}

/// The selection of the faces that a scope moves.
pub(super) fn bound_faces<O: MemberOrder>(
    bound: BoundFaces,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Selection<O> {
    source.bound_move_faces = true;
    if bound.named {
        source.assume(
            F3dLossCode::FeatureFaceRecipeOwnNameAssumed,
            "a member recipe binds no complete counted boundary and selects the face that its first prefix operand names",
        );
    }
    source.selection(bound.picks, operand)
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
        Some(bound) => bound_faces(bound, "the moved faces", source),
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
    use cadmpeg_ir::units::{DirectionAboveEpsilon, FinitePoint3};

    let translation = Vector3::new(
        transform[0][3] * DESIGN_LENGTH_TO_MILLIMETRE,
        transform[1][3] * DESIGN_LENGTH_TO_MILLIMETRE,
        transform[2][3] * DESIGN_LENGTH_TO_MILLIMETRE,
    );
    if let Some(rotation) = matrix_axis_angle(transform) {
        let axis = rotation.direction.get();
        if translation.dot(axis) == 0.0 {
            let cotangent = (rotation.angle.get() * 0.5).tan().recip();
            let origin = (translation + axis.cross(translation).scale(cotangent)).scale(0.5);
            if let Some(axis_origin) =
                FinitePoint3::new(cadmpeg_ir::math::Point3::new(origin.x, origin.y, origin.z))
            {
                if move_face_rotation_preserves_matrix(transform, translation, &rotation, origin) {
                    return Some(FaceMotion::Rotate {
                        axis_origin,
                        axis_dir: rotation.direction,
                        angle: rotation.angle,
                    });
                }
            }
        }
    } else if (0..3).all(|row| {
        (0..3).all(|column| transform[row][column] == if row == column { 1.0 } else { 0.0 })
    }) {
        if let (Some(direction), Some(distance)) = (
            cadmpeg_ir::units::UnitVector3::normalized(translation),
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
    let mut rows = [transform[0], transform[1], transform[2]];
    for (row, component) in rows
        .iter_mut()
        .zip([translation.x, translation.y, translation.z])
    {
        row[3] = component;
    }
    Some(FaceMotion::Transform {
        transform: cadmpeg_ir::transform::Transform::affine(rows)?,
    })
}

fn move_face_rotation_preserves_matrix(
    transform: &[[f64; 4]; 4],
    translation: Vector3,
    rotation: &AxisAngle,
    origin: Vector3,
) -> bool {
    let axis = rotation.direction.get();
    let coordinates = [axis.x, axis.y, axis.z];
    let (sine, cosine) = rotation.angle.get().sin_cos();
    let cross = [
        [0.0, -axis.z, axis.y],
        [axis.z, 0.0, -axis.x],
        [-axis.y, axis.x, 0.0],
    ];
    let basis = std::array::from_fn::<_, 3, _>(|row| {
        std::array::from_fn::<_, 3, _>(|column| {
            let diagonal = if row == column { cosine } else { 0.0 };
            diagonal
                + (1.0 - cosine) * coordinates[row] * coordinates[column]
                + sine * cross[row][column]
        })
    });
    let point = [origin.x, origin.y, origin.z];
    let target = [translation.x, translation.y, translation.z];
    (0..3).all(|row| {
        (0..3)
            .all(|column| move_face_component_preserved(transform[row][column], basis[row][column]))
            && move_face_component_preserved(
                target[row],
                point[row]
                    - (0..3)
                        .map(|column| basis[row][column] * point[column])
                        .sum::<f64>(),
            )
    })
}

fn move_face_component_preserved(source: f64, rebuilt: f64) -> bool {
    if source == 0.0 {
        rebuilt.abs() <= EPS_MOVE_FACE_MOTION_ROUNDING
    } else {
        rebuilt != 0.0 && (source - rebuilt).abs() <= EPS_MOVE_FACE_MOTION_ROUNDING * source.abs()
    }
}

fn matrix_axis_angle(transform: &[[f64; 4]; 4]) -> Option<AxisAngle> {
    use cadmpeg_ir::scalar::Angle;

    let trace = transform[0][0] + transform[1][1] + transform[2][2];
    let sine = 0.5
        * (transform[2][1] - transform[1][2])
            .hypot(transform[0][2] - transform[2][0])
            .hypot(transform[1][0] - transform[0][1]);
    let angle = sine.atan2(((trace - 1.0) * 0.5).clamp(-1.0, 1.0));
    if angle.abs() <= EPS_FEATURE_PROJECT_MATRIX_AXIS_ANGLE_E12 {
        return None;
    }
    let (x, y, z) =
        if (std::f64::consts::PI - angle).abs() <= EPS_FEATURE_PROJECT_MATRIX_AXIS_ANGLE_E8 {
            // The largest diagonal supplies a nonzero axis component at a half-turn.
            // Recover the other signs from its row; the X component may be zero.
            let pivot = (0..3).max_by(|&a, &b| transform[a][a].total_cmp(&transform[b][b]))?;
            let mut axis = [0.0; 3];
            axis[pivot] = ((transform[pivot][pivot] + 1.0) * 0.5).max(0.0).sqrt();
            if axis[pivot] == 0.0 {
                return None;
            }
            for other in 0..3 {
                if other != pivot {
                    axis[other] =
                        (transform[pivot][other] + transform[other][pivot]) / (4.0 * axis[pivot]);
                }
            }
            // Away from an exact half-turn the skew terms still state the
            // orientation. The diagonal alone cannot distinguish opposite axes.
            let skew = [
                transform[2][1] - transform[1][2],
                transform[0][2] - transform[2][0],
                transform[1][0] - transform[0][1],
            ];
            if axis
                .iter()
                .zip(skew)
                .map(|(axis, skew)| axis * skew)
                .sum::<f64>()
                < 0.0
            {
                axis = axis.map(|value| -value);
            }
            (axis[0], axis[1], axis[2])
        } else {
            let scale = 2.0 * angle.sin();
            (
                (transform[2][1] - transform[1][2]) / scale,
                (transform[0][2] - transform[2][0]) / scale,
                (transform[1][0] - transform[0][1]) / scale,
            )
        };
    let norm = x.hypot(y).hypot(z);
    (norm > EPS_FEATURE_PROJECT_MATRIX_AXIS_ANGLE_E12).then_some(AxisAngle {
        direction: cadmpeg_ir::units::DirectionAboveEpsilon::new(Vector3::new(
            x / norm,
            y / norm,
            z / norm,
        ))?,
        angle: Angle::new(angle)?,
    })
}

const EPS_FEATURE_PROJECT_MATRIX_AXIS_ANGLE_E12: f64 = 1.0e-12;
const EPS_FEATURE_PROJECT_MATRIX_AXIS_ANGLE_E8: f64 = 1.0e-8;
