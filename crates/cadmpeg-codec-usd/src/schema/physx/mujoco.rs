// SPDX-License-Identifier: Apache-2.0
//! The `MuJoCo` attributes that the codec carries (spec §16.9).

use super::{Attribute, Dim, Holder, Unit, Value};

/// The carried schemas and the kind of prim that each applies to.
pub(super) const HOLDERS: &[(&str, Holder)] = &[
    ("MjcEqualityJointAPI", Holder::Joint),
    ("MjcJointAPI", Holder::Joint),
];

const NONE: Dim = Dim::new(0, 0, 0, 0, false);

/// A list of solver parameters with no unit.
const fn parameters(schema: &'static str, name: &'static str) -> Attribute {
    Attribute {
        schema,
        name,
        usd_type: "double[]",
        uniform: true,
        value: Value::Reals,
        unit: Unit::Fixed(NONE),
    }
}

/// The attributes of the carried schemas.
pub(super) const ATTRIBUTES: &[Attribute] = &[
    parameters("MjcEqualityJointAPI", "mjc:solimp"),
    parameters("MjcEqualityJointAPI", "mjc:solref"),
    Attribute {
        schema: "MjcJointAPI",
        name: "mjc:armature",
        usd_type: "double",
        uniform: true,
        value: Value::Real,
        unit: Unit::Joint {
            linear: Dim::new(0, 1, 0, 0, false),
            angular: Dim::new(2, 1, 0, 0, false),
        },
    },
    Attribute {
        schema: "MjcJointAPI",
        name: "mjc:frictionloss",
        usd_type: "double",
        uniform: true,
        value: Value::Real,
        unit: Unit::Joint {
            linear: Dim::new(1, 1, 0, -2, false),
            angular: Dim::new(2, 1, 0, -2, false),
        },
    },
];
