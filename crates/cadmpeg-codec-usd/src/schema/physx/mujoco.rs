// SPDX-License-Identifier: Apache-2.0
//! The `MuJoCo` attributes that the codec carries (spec §16.9).

use super::{Attribute, Dim, Holder, Unit, Value, FORCE, INERTIA, MASS, TORQUE};

pub(super) const HOLDERS: &[(&str, Holder)] = &[
    ("MjcEqualityJointAPI", Holder::Joint),
    ("MjcJointAPI", Holder::Joint),
];

const fn parameters(name: &'static str) -> Attribute {
    Attribute::new("MjcEqualityJointAPI", name, "double[]", true, Value::Reals)
        .measured(Unit::Fixed(Dim::NONE))
}

const fn joint(name: &'static str, units: [Dim; 2]) -> Attribute {
    Attribute::joint("MjcJointAPI", name, "double", true, units)
}

pub(super) const ATTRIBUTES: &[Attribute] = &[
    parameters("mjc:solimp"),
    parameters("mjc:solref"),
    joint("mjc:armature", [MASS, INERTIA]),
    joint("mjc:frictionloss", [FORCE, TORQUE]),
];
