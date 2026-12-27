// SPDX-License-Identifier: Apache-2.0
//! The Newton attributes that the codec carries (spec §16.9).

use super::{Attribute, Dim, Holder, Unit, Value, DEGREES, DISTANCE, FORCE, INERTIA, MASS, TORQUE};

pub(super) const HOLDERS: &[(&str, Holder)] = &[
    ("NewtonArticulationRootAPI", Holder::Articulation),
    ("NewtonJointAPI", Holder::Joint),
    ("NewtonMimicAPI", Holder::Joint),
    ("NewtonSceneAPI", Holder::Scene),
];

const VELOCITY: Dim = Dim::new(1, 0, 0, -1, false);
const ANGULAR_VELOCITY: Dim = Dim::new(0, 0, 1, -1, true);
const LINEAR_STIFFNESS: Dim = Dim::new(0, 1, 0, -2, false);
const ANGULAR_STIFFNESS: Dim = Dim::new(2, 1, -1, -2, true);
const LINEAR_DAMPING: Dim = Dim::new(0, 1, 0, -1, false);
const ANGULAR_DAMPING: Dim = Dim::new(2, 1, -1, -1, true);

/// A `float` that the simulation can change.
const fn joint(name: &'static str, units: [Dim; 2]) -> Attribute {
    Attribute::joint("NewtonJointAPI", name, "float", false, units)
}

pub(super) const ATTRIBUTES: &[Attribute] = &[
    Attribute::new(
        "NewtonSceneAPI",
        "newton:maxSolverIterations",
        "int",
        true,
        Value::Integer,
    ),
    Attribute::new(
        "NewtonSceneAPI",
        "newton:timeStepsPerSecond",
        "int",
        true,
        Value::Integer,
    ),
    Attribute::new(
        "NewtonSceneAPI",
        "newton:gravityEnabled",
        "bool",
        false,
        Value::Bool,
    ),
    Attribute::new(
        "NewtonSceneAPI",
        "newton:deterministic",
        "token",
        true,
        Value::Token,
    ),
    Attribute::new(
        "NewtonArticulationRootAPI",
        "newton:selfCollisionEnabled",
        "bool",
        false,
        Value::Bool,
    ),
    Attribute::new(
        "NewtonArticulationRootAPI",
        "newton:jointsAddMobility",
        "bool",
        true,
        Value::Bool,
    ),
    joint("newton:armature", [MASS, INERTIA]),
    joint("newton:damping", [LINEAR_DAMPING, ANGULAR_DAMPING]),
    joint("newton:friction", [FORCE, TORQUE]),
    joint("newton:velocityLimit", [VELOCITY, ANGULAR_VELOCITY]),
    joint(
        "newton:limitStiffness",
        [LINEAR_STIFFNESS, ANGULAR_STIFFNESS],
    ),
    joint("newton:limitDamping", [LINEAR_DAMPING, ANGULAR_DAMPING]),
    Attribute::new(
        "NewtonMimicAPI",
        "newton:mimicEnabled",
        "bool",
        false,
        Value::Bool,
    ),
    Attribute::new(
        "NewtonMimicAPI",
        "newton:mimicJoint",
        "rel",
        false,
        Value::Targets,
    ),
    Attribute::joint(
        "NewtonMimicAPI",
        "newton:mimicCoef0",
        "float",
        false,
        [DISTANCE, DEGREES],
    ),
    Attribute::new(
        "NewtonMimicAPI",
        "newton:mimicCoef1",
        "float",
        false,
        Value::Real,
    )
    .measured(Unit::MimicGearing),
];
