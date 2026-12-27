// SPDX-License-Identifier: Apache-2.0
//! Canonical units and tolerances.
//!
//! Stored lengths and coordinates use millimeters. Angular quantities use
//! radians.

use crate::scalar::{PositiveAngle, PositiveLength};
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The units of every quantity in a document. Each kind of unit has one value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalUnits"))]
#[serde(deny_unknown_fields)]
pub(crate) struct CanonicalUnitsWire {
    /// The unit of length.
    length: CanonicalLengthUnitWire,
    /// The unit of angle.
    angle: CanonicalAngleUnitWire,
    /// The unit of mass.
    mass: CanonicalMassUnitWire,
    /// The unit of time.
    time: CanonicalTimeUnitWire,
}

/// The unit of length in a document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalLengthUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalLengthUnitWire {
    /// The millimeter.
    #[default]
    Millimeter,
}

/// The unit of angle in a document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalAngleUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalAngleUnitWire {
    /// The radian.
    #[default]
    Radian,
}

/// The unit of mass in a document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalMassUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalMassUnitWire {
    /// The kilogram.
    #[default]
    Kilogram,
}

/// The unit of time in a document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalTimeUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalTimeUnitWire {
    /// The second.
    #[default]
    Second,
}

/// The least distance, in the document's length unit, within which a decoder
/// binds a carrier to topology. Exact carriers agree to rational-weight rounding
/// (well under `1e-3` mm); real mismatches from decoder defects start orders
/// of magnitude above this bound. A decoder that binds a carrier to topology
/// applies the same bound, so a binding it accepts is one the topology
/// contract also accepts.
pub const COINCIDENCE_TOLERANCE: f64 = 0.01;

/// The rounding that binary64 evaluation leaves on a position, as a share of
/// the largest magnitude that enters the evaluation: 2⁻⁴⁴.
pub(crate) const EVALUATION_RESOLUTION: f64 = 5.684_341_886_080_802e-14;

#[doc(hidden)]
pub fn tolerance_in_force(
    linear: crate::scalar::PositiveLength,
    tolerances: &[Option<f64>],
) -> f64 {
    tolerances
        .iter()
        .map(|tolerance| tolerance.unwrap_or(linear.get()))
        .reduce(f64::max)
        .unwrap_or(linear.get())
}

#[doc(hidden)]
pub fn coincidence_allowance(in_force: f64, fits: &[Option<f64>], magnitude: f64) -> f64 {
    in_force + fits.iter().flatten().sum::<f64>() + EVALUATION_RESOLUTION * magnitude
}

/// The distance within which a decoder binds a carrier to topology, and a
/// writer takes positions as coincident: the largest of
/// [`COINCIDENCE_TOLERANCE`], the document's `linear` tolerance, and the
/// declared `tolerances` (edge, vertex, face, cache fit) that apply there.
pub fn binding_allowance(linear: crate::scalar::PositiveLength, tolerances: &[Option<f64>]) -> f64 {
    tolerances
        .iter()
        .flatten()
        .copied()
        .fold(COINCIDENCE_TOLERANCE.max(linear.get()), f64::max)
}

/// Define the concrete shim required by serde's field deserializer path.
macro_rules! named_field {
    ($name:ident, $value:ty, $field:literal) => {
        fn $name<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<$value, D::Error> {
            $crate::units::deserialize_named(deserializer, $field)
        }
    };
}

pub(crate) use named_field;

pub(crate) fn deserialize_named<'de, D, T>(deserializer: D, field: &str) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer)
        .map_err(|error| serde::de::Error::custom(format_args!("{field}: {error}")))
}

crate::units::named_field!(deserialize_linear, PositiveLength, "linear");

crate::units::named_field!(deserialize_angular, PositiveAngle, "angular");

const EPS_DOCUMENT_LINEAR_MM: f64 = 1.0e-6;

const EPS_DOCUMENT_ANGULAR_RADIANS: f64 = 1.0e-10;

const DEFAULT_LINEAR_TOLERANCE: PositiveLength = match PositiveLength::new(EPS_DOCUMENT_LINEAR_MM) {
    Some(value) => value,
    None => panic!("the default linear tolerance must be positive and finite"),
};

const DEFAULT_ANGULAR_TOLERANCE: PositiveAngle =
    match PositiveAngle::new(EPS_DOCUMENT_ANGULAR_RADIANS) {
        Some(value) => value,
        None => panic!("the default angular tolerance must be positive and finite"),
    };

/// Document-wide linear and angular tolerances.
///
/// The field types carry the units. A linear tolerance cannot be stored in
/// `angular`, and the document policy for a file that states no tolerance of
/// its own is `1.0e-6` millimetres and `1.0e-10` radians.
///
/// Moving each stated tolerance into its own field compiles:
///
/// ```
/// let stated = cadmpeg_ir::units::Tolerances::new(1.0e-3, 1.0e-4)
///     .expect("positive finite tolerances");

/// let moved = cadmpeg_ir::units::Tolerances {
///     linear: stated.linear,
///     angular: stated.angular,
/// };
/// assert_eq!(moved, stated);
/// ```
///
/// Exchanging them does not:
///
/// ```compile_fail
/// let stated = cadmpeg_ir::units::Tolerances::new(1.0e-3, 1.0e-4)
///     .expect("positive finite tolerances");
/// let swapped = cadmpeg_ir::units::Tolerances {
///     linear: stated.angular,
///     angular: stated.linear,
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Tolerances {
    /// Linear tolerance in millimeters.
    #[serde(deserialize_with = "deserialize_linear")]
    pub linear: PositiveLength,
    /// Angular tolerance in radians.
    #[serde(deserialize_with = "deserialize_angular")]
    pub angular: PositiveAngle,
}

impl Default for Tolerances {
    fn default() -> Self {
        Tolerances {
            linear: DEFAULT_LINEAR_TOLERANCE,
            angular: DEFAULT_ANGULAR_TOLERANCE,
        }
    }
}

impl Tolerances {
    /// Construct positive finite document tolerances.
    pub fn new(linear: f64, angular: f64) -> Result<Self, String> {
        Ok(Self {
            linear: PositiveLength::new(linear)
                .ok_or_else(|| "linear tolerance must be positive and finite".to_owned())?,
            angular: PositiveAngle::new(angular)
                .ok_or_else(|| "angular tolerance must be positive and finite".to_owned())?,
        })
    }

    /// The larger linear and the larger angular tolerance of two parts that
    /// one document holds.
    #[must_use]
    pub fn larger(self, other: Self) -> Self {
        Self {
            linear: if other.linear.get() > self.linear.get() {
                other.linear
            } else {
                self.linear
            },
            angular: if other.angular.get() > self.angular.get() {
                other.angular
            } else {
                self.angular
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Tolerances;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn the_tolerance_in_force_takes_linear_for_each_entity_that_states_none() {
        let linear = crate::scalar::PositiveLength::new(0.02).unwrap();
        assert_eq!(super::tolerance_in_force(linear, &[]), 0.02);
        assert_eq!(
            super::tolerance_in_force(linear, &[Some(0.001), None]),
            0.02
        );
        assert_eq!(
            super::tolerance_in_force(linear, &[Some(0.001), Some(0.003)]),
            0.003
        );
        assert_eq!(super::tolerance_in_force(linear, &[Some(0.05), None]), 0.05);
    }

    #[test]
    fn the_coincidence_allowance_is_the_sum_of_its_three_terms() {
        assert_eq!(
            super::coincidence_allowance(0.02, &[Some(0.01), None, Some(0.005)], 0.0),
            0.035
        );
        assert_eq!(
            super::coincidence_allowance(0.0, &[], 17_592_186_044_416.0),
            1.0
        );
        assert_eq!(super::EVALUATION_RESOLUTION, 2.0_f64.powi(-44));
    }

    #[test]
    fn tolerance_wire_errors_name_the_rejected_field() {
        for (wire, field) in [
            (r#"{"linear":0,"angular":1}"#, "linear"),
            (r#"{"linear":1,"angular":-1}"#, "angular"),
        ] {
            let error = serde_json::from_str::<Tolerances>(wire).expect_err("invalid tolerance");
            assert!(error.to_string().contains(field));
        }
        let value = Tolerances::new(0.25, 0.5).expect("positive finite");
        assert_eq!(
            json::to_string(&value).expect("serialize"),
            r#"{"linear":0.25,"angular":0.5}"#
        );
    }
}
