// SPDX-License-Identifier: Apache-2.0
//! The Newton attributes that the codec carries (spec §16.9).

use super::{Attribute, Dim, Holder, Unit, Value};

/// The carried schemas and the kind of prim that each applies to.
pub(super) const HOLDERS: &[(&str, Holder)] = &[
    ("NewtonArticulationRootAPI", Holder::Articulation),
    ("NewtonJointAPI", Holder::Joint),
    ("NewtonMimicAPI", Holder::Joint),
    ("NewtonSceneAPI", Holder::Scene),
];

const DISTANCE: Dim = Dim::new(1, 0, 0, 0, false);
const DEGREES: Dim = Dim::new(0, 0, 1, 0, true);
const MASS: Dim = Dim::new(0, 1, 0, 0, false);
const INERTIA: Dim = Dim::new(2, 1, 0, 0, false);
const FORCE: Dim = Dim::new(1, 1, 0, -2, false);
const TORQUE: Dim = Dim::new(2, 1, 0, -2, false);
const VELOCITY: Dim = Dim::new(1, 0, 0, -1, false);
const ANGULAR_VELOCITY: Dim = Dim::new(0, 0, 1, -1, true);
const LINEAR_STIFFNESS: Dim = Dim::new(0, 1, 0, -2, false);
const ANGULAR_STIFFNESS: Dim = Dim::new(2, 1, -1, -2, true);
const LINEAR_DAMPING: Dim = Dim::new(0, 1, 0, -1, false);
const ANGULAR_DAMPING: Dim = Dim::new(2, 1, -1, -1, true);

/// A scalar joint attribute whose unit is `linear` on a linear degree of
/// freedom and `angular` on an angular one.
const fn joint(schema: &'static str, name: &'static str, linear: Dim, angular: Dim) -> Attribute {
    Attribute {
        schema,
        name,
        usd_type: "float",
        uniform: false,
        value: Value::Real,
        unit: Unit::Joint { linear, angular },
    }
}

/// An attribute with no unit.
const fn plain(
    schema: &'static str,
    name: &'static str,
    usd_type: &'static str,
    uniform: bool,
    value: Value,
) -> Attribute {
    Attribute {
        schema,
        name,
        usd_type,
        uniform,
        value,
        unit: Unit::None,
    }
}

/// The attributes of the carried schemas.
pub(super) const ATTRIBUTES: &[Attribute] = &[
    plain(
        "NewtonSceneAPI",
        "newton:maxSolverIterations",
        "int",
        true,
        Value::Integer,
    ),
    plain(
        "NewtonSceneAPI",
        "newton:timeStepsPerSecond",
        "int",
        true,
        Value::Integer,
    ),
    plain(
        "NewtonSceneAPI",
        "newton:gravityEnabled",
        "bool",
        false,
        Value::Bool,
    ),
    plain(
        "NewtonSceneAPI",
        "newton:deterministic",
        "token",
        true,
        Value::Token,
    ),
    plain(
        "NewtonArticulationRootAPI",
        "newton:selfCollisionEnabled",
        "bool",
        false,
        Value::Bool,
    ),
    plain(
        "NewtonArticulationRootAPI",
        "newton:jointsAddMobility",
        "bool",
        true,
        Value::Bool,
    ),
    joint("NewtonJointAPI", "newton:armature", MASS, INERTIA),
    joint(
        "NewtonJointAPI",
        "newton:damping",
        LINEAR_DAMPING,
        ANGULAR_DAMPING,
    ),
    joint("NewtonJointAPI", "newton:friction", FORCE, TORQUE),
    joint(
        "NewtonJointAPI",
        "newton:velocityLimit",
        VELOCITY,
        ANGULAR_VELOCITY,
    ),
    joint(
        "NewtonJointAPI",
        "newton:limitStiffness",
        LINEAR_STIFFNESS,
        ANGULAR_STIFFNESS,
    ),
    joint(
        "NewtonJointAPI",
        "newton:limitDamping",
        LINEAR_DAMPING,
        ANGULAR_DAMPING,
    ),
    plain(
        "NewtonMimicAPI",
        "newton:mimicEnabled",
        "bool",
        false,
        Value::Bool,
    ),
    plain(
        "NewtonMimicAPI",
        "newton:mimicJoint",
        "rel",
        false,
        Value::Targets,
    ),
    joint("NewtonMimicAPI", "newton:mimicCoef0", DISTANCE, DEGREES),
    Attribute {
        schema: "NewtonMimicAPI",
        name: "newton:mimicCoef1",
        usd_type: "float",
        uniform: false,
        value: Value::Real,
        unit: Unit::Fixed(Dim::new(0, 0, 0, 0, false)),
    },
];
