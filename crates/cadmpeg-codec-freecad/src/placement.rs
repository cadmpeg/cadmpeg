// SPDX-License-Identifier: Apache-2.0
//! Placement property admission and quaternion frames.
use crate::native::frame::FiniteFrame;
use crate::native::PropertyRecord;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::units::{FiniteVector, ProperRigidTransform, UnitVector3};

pub(crate) fn placement_matrix(
    property: &PropertyRecord,
) -> Result<Option<FiniteFrame>, CodecError> {
    match placement_matrix_value(property) {
        Ok(value) => Ok(Some(value)),
        Err(issue) => Err(CodecError::malformed(format_args!(
            "placement property {} {issue}",
            property.id
        ))),
    }
}

#[derive(Clone, Copy)]
enum PlacementIssue {
    RuntimeType,
    ValueCount,
    ValueTag,
    Position(&'static str),
    Axis(&'static str),
    Angle,
    Quaternion(&'static str),
    Rotation,
}

impl std::fmt::Display for PlacementIssue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RuntimeType => formatter.write_str("has a non-placement runtime type"),
            Self::ValueCount => formatter.write_str("requires one placement value"),
            Self::ValueTag => formatter.write_str("requires one PropertyPlacement value"),
            Self::Position(name) => write!(formatter, "has an invalid {name} component"),
            Self::Axis(name) => write!(formatter, "has an invalid {name} axis component"),
            Self::Angle => formatter.write_str("has an invalid A angle component"),
            Self::Quaternion(name) => {
                write!(formatter, "has an invalid {name} quaternion component")
            }
            Self::Rotation => formatter.write_str("has an invalid rotation"),
        }
    }
}

fn placement_matrix_value(property: &PropertyRecord) -> Result<FiniteFrame, PlacementIssue> {
    let values = FiniteVector::from(placement_value_components(property)?);
    placement_components_admitted(values).ok_or(PlacementIssue::Rotation)
}

/// The components `px, py, pz, qx, qy, qz, qw` a placement property stores,
/// with an axis and angle as its quaternion.
pub(crate) fn placement_values(property: &PropertyRecord) -> Option<[FiniteReal; 7]> {
    placement_value_components(property).ok()
}

fn placement_value_components(
    property: &PropertyRecord,
) -> Result<[FiniteReal; 7], PlacementIssue> {
    if property.type_name != "App::PropertyPlacement" {
        return Err(PlacementIssue::RuntimeType);
    }
    if property.values().len() != 1 {
        return Err(PlacementIssue::ValueCount);
    }
    let value = &property.values()[0];
    if value.tag != "PropertyPlacement" {
        return Err(PlacementIssue::ValueTag);
    }
    let number = |name: &str| {
        value
            .attributes
            .get(name)
            .and_then(|value| value.parse().ok())
            .and_then(FiniteReal::new)
    };
    let position =
        ["Px", "Py", "Pz"].map(|name| number(name).ok_or(PlacementIssue::Position(name)));
    let [px, py, pz] = position;
    let position = [px?, py?, pz?];
    let quaternion = if value.attributes.contains_key("A") {
        let axis = ["Ox", "Oy", "Oz"].map(|name| number(name).ok_or(PlacementIssue::Axis(name)));
        let [ox, oy, oz] = axis;
        let [ox, oy, oz] = [ox?, oy?, oz?];
        let angle = number("A").ok_or(PlacementIssue::Angle)?;
        let axis = FiniteVector3::from_components(ox, oy, oz);
        let unit = UnitVector3::normalized_nonzero(axis).unwrap_or(UnitVector3::Z_AXIS);
        let unit = Vector3::from(unit);
        let (x, y, z) = (unit.x, unit.y, unit.z);
        let half_angle = angle.get() / 2.0;
        let scale = half_angle.sin();
        let components = [x * scale, y * scale, z * scale, half_angle.cos()];
        let [Some(q0), Some(q1), Some(q2), Some(q3)] = components.map(FiniteReal::new) else {
            return Err(PlacementIssue::Rotation);
        };
        [q0, q1, q2, q3]
    } else {
        let components = ["Q0", "Q1", "Q2", "Q3"]
            .map(|name| number(name).ok_or(PlacementIssue::Quaternion(name)));
        let [q0, q1, q2, q3] = components;
        [q0?, q1?, q2?, q3?]
    };
    let [px, py, pz] = position;
    let [q0, q1, q2, q3] = quaternion;
    Ok([px, py, pz, q0, q1, q2, q3])
}

pub(crate) fn placement_matrix_unreported(property: &PropertyRecord) -> Option<FiniteFrame> {
    placement_matrix_value(property).ok()
}

pub(crate) fn placement_components(values: &[f64]) -> Option<FiniteFrame> {
    let [px, py, pz, x, y, z, w] = *<&[f64; 7]>::try_from(values).ok()?;
    placement_components_admitted(FiniteVector::new([px, py, pz, x, y, z, w])?)
}

fn placement_components_admitted(values: FiniteVector<7>) -> Option<FiniteFrame> {
    let [px, py, pz, x, y, z, w] = values.get();
    let position = FiniteVector3::new(Vector3::new(px, py, pz))?;
    let rotation = ProperRigidTransform::from_quaternion([w, x, y, z])?;
    Some(rotation.with_translation(position).into())
}

/// The tolerance `FreeCAD`'s `Rotation::getYawPitchRoll` uses to detect the
/// poles of the pitch angle of a rotation.
const EPS_PITCH_POLE: f64 = 16.0 * f64::EPSILON;

/// The axis and the angle in radians that a placement property stores for
/// its rotation (`Ox`, `Oy`, `Oz`, and `A`), where it stores them.
pub(crate) fn placement_axis_angle(property: &PropertyRecord) -> Option<([f64; 3], f64)> {
    let [value] = property.values() else {
        return None;
    };
    let number = |name: &str| {
        value
            .attributes
            .get(name)?
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
    };
    Some(([number("Ox")?, number("Oy")?, number("Oz")?], number("A")?))
}

/// The intrinsic Z, Y, X angles of the rotation in `rows`, as `FreeCAD`'s
/// `Rotation::getYawPitchRoll` gives them: at a pole of the pitch the yaw is zero.
pub(crate) fn yaw_pitch_roll(rows: [[f64; 4]; 4]) -> (f64, f64, f64) {
    let sine = -rows[2][0];
    if (sine - 1.0).abs() <= EPS_PITCH_POLE {
        (
            0.0,
            std::f64::consts::FRAC_PI_2,
            rows[0][1].atan2(rows[1][1]),
        )
    } else if (sine + 1.0).abs() <= EPS_PITCH_POLE {
        (
            0.0,
            -std::f64::consts::FRAC_PI_2,
            (-rows[0][1]).atan2(rows[1][1]),
        )
    } else {
        (
            rows[1][0].atan2(rows[0][0]),
            sine.clamp(-1.0, 1.0).asin(),
            rows[2][1].atan2(rows[2][2]),
        )
    }
}

/// The greatest difference between an element of the rotation that a placement
/// property stores as a quaternion and that element of the one it stores as an
/// axis and an angle.
const EPS_STORED_TURN: f64 = 1.0e-9;

/// The axis of the turn that a placement property stores.
#[derive(Debug, Clone)]
pub(crate) enum TurnAxis {
    /// The X, Y, or Z axis, by its place in that order.
    Frame {
        axis: usize,
        /// The turn is about the opposite direction of the axis.
        reversed: bool,
    },
    /// Another axis: the rotation that turns Z onto it, and the inverse.
    Other(Box<[Transform; 2]>),
}

/// The axis of the turn that `property` stores. `None` where it stores no axis
/// and angle, or where these do not give the rotation of its quaternion.
pub(crate) fn turn_axis(property: &PropertyRecord) -> Option<TurnAxis> {
    let (axis, angle) = placement_axis_angle(property)?;
    let axis = UnitVector3::normalized(Vector3::new(axis[0], axis[1], axis[2]))?;
    let [x, y, z] = [axis.as_raw().x, axis.as_raw().y, axis.as_raw().z];
    let (sine, cosine) = (angle / 2.0).portable_sin_cos();
    let turned = rotation([x * sine, y * sine, z * sine, cosine])?.rows();
    let stored = placement_matrix_unreported(property)?.rows();
    let agrees = (0..3).all(|row| {
        (0..3).all(|column| (turned[row][column] - stored[row][column]).abs() <= EPS_STORED_TURN)
    });
    if !agrees {
        return None;
    }
    let frame = |axis, component: f64| TurnAxis::Frame {
        axis,
        reversed: component < 0.0,
    };
    Some(match [x != 0.0, y != 0.0, z != 0.0] {
        [true, false, false] => frame(0, x),
        [false, true, false] => frame(1, y),
        [false, false, true] => frame(2, z),
        _ => TurnAxis::Other(Box::new(turns_onto([x, y, z])?)),
    })
}

/// The shortest rotation that turns Z onto the unit direction `x`, `y`, `z`,
/// and its inverse. `None` for -Z.
fn turns_onto([x, y, z]: [f64; 3]) -> Option<[Transform; 2]> {
    // The scalar part is 1 + z, which loses its digits near -Z.
    let scalar = if z < 0.0 {
        (x * x + y * y) / (1.0 - z)
    } else {
        1.0 + z
    };
    Some([
        rotation([-y, x, 0.0, scalar])?.transform(),
        rotation([y, -x, 0.0, scalar])?.transform(),
    ])
}

/// The rotation of the quaternion with vector part `x`, `y`, `z` and scalar
/// part `w`, of any length but zero.
fn rotation([x, y, z, w]: [f64; 4]) -> Option<FiniteFrame> {
    placement_components(&[0.0, 0.0, 0.0, x, y, z, w])
}

#[cfg(test)]
mod tests {

    #[test]
    fn numerical_audit_quaternion_frame_is_invariant_under_nonzero_scaling() {
        for scale in [f64::from_bits(1), 1.0e-200, 1.0, 1.0e200, f64::MAX] {
            let frame =
                super::placement_components(&[2.0, 3.0, 4.0, 0.0, 0.0, scale, 0.0]).unwrap();
            assert_eq!(
                frame.rows(),
                [
                    [-1.0, 0.0, 0.0, 2.0],
                    [0.0, -1.0, 0.0, 3.0],
                    [0.0, 0.0, 1.0, 4.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
            );
        }
        assert!(super::placement_components(&[0.0; 7]).is_none());
    }

    #[test]
    fn a_turn_onto_an_axis_takes_z_to_it_and_its_inverse_takes_it_back() {
        use cadmpeg_ir::math::Vector3;

        const EPS_COMPONENT: f64 = 1.0e-14;

        for axis in [
            Vector3::new(0.6, 0.0, 0.8),
            Vector3::new(1.0, 1.0, 1.0),
            Vector3::new(-2.0, 1.0, -2.0),
            Vector3::new(1.0e-5, 0.0, -1.0),
            Vector3::new(0.0, -1.0e-9, -1.0),
        ] {
            let axis = axis.unit().unwrap();
            let [onto, back] = super::turns_onto([axis.x, axis.y, axis.z]).unwrap();
            let z = Vector3::new(0.0, 0.0, 1.0);
            for (turn, from, to) in [(onto, z, axis), (back, axis, z)] {
                let turned = *turn.apply_vector(from).unwrap().as_raw();
                for (actual, expected) in [(turned.x, to.x), (turned.y, to.y), (turned.z, to.z)] {
                    assert!((actual - expected).abs() <= EPS_COMPONENT, "{axis:?}");
                }
            }
        }
        assert!(super::turns_onto([0.0, 0.0, -1.0]).is_none());
    }
}
