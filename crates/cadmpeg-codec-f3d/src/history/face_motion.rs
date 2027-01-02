// SPDX-License-Identifier: Apache-2.0
//! Face motion classification and historical transition face binding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::{Transform, Turn};

use crate::design::components::neutral_motion;

pub(crate) mod binding;

/// Largest rounding of a motion that is stated again as a turn or a distance:
/// of an axis image, and of a translation relative to the lengths it comes
/// from.
const EPS_MOVE_FACE_MOTION_ROUNDING: f64 = 32.0 * f64::EPSILON;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FaceMotion {
    Translate {
        direction: cadmpeg_ir::scalar::DirectionAboveEpsilon,
        distance: cadmpeg_ir::scalar::Length,
    },
    Rotate {
        axis_origin: cadmpeg_ir::scalar::FinitePoint3,
        axis_dir: cadmpeg_ir::scalar::DirectionAboveEpsilon,
        angle: cadmpeg_ir::scalar::Angle,
    },
    Transform {
        transform: Transform,
    },
    Offset {
        distance: cadmpeg_ir::scalar::Length,
    },
}

/// The motion of a stored Move Face matrix.
pub(crate) fn move_face_motion(transform: &[[f64; 4]; 4]) -> Option<FaceMotion> {
    use cadmpeg_ir::scalar::{DirectionAboveEpsilon, FinitePoint3};
    use cadmpeg_ir::transform::ProperRigidTransform;

    let transform = neutral_motion(*transform)?;
    let rows = transform.affine_rows();
    let translation = Vector3::new(rows[0][3], rows[1][3], rows[2][3]);
    let rotation = ProperRigidTransform::new(transform).and_then(|rigid| rigid.axis_angle());
    if let Some((axis, angle)) = rotation {
        let direction = *axis.as_raw();
        if translation.is_perpendicular_to(direction, EPS_MOVE_FACE_MOTION_ROUNDING) {
            let cotangent = (angle.get() * 0.5).tan().recip();
            let turned_translation = direction.cross(translation).scale(cotangent);
            let center = Vector3::new(
                translation.x + turned_translation.x,
                translation.y + turned_translation.y,
                translation.z + turned_translation.z,
            )
            .scale(0.5);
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

#[cfg(test)]
mod tests;
