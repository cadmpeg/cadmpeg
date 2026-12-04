// SPDX-License-Identifier: Apache-2.0
//! Canonical units and tolerances.
//!
//! Stored lengths and coordinates use millimeters. Angular quantities use
//! radians.

use crate::math::portable::Portable;
use crate::math::sum::ScaledValue;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::{FiniteReal, PositiveAngle, PositiveLength, PositiveReal};
use crate::transform::Transform;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalUnits"))]
#[serde(deny_unknown_fields)]
pub(crate) struct CanonicalUnitsWire {
    length: CanonicalLengthUnitWire,
    angle: CanonicalAngleUnitWire,
    mass: CanonicalMassUnitWire,
    time: CanonicalTimeUnitWire,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalLengthUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalLengthUnitWire {
    #[default]
    Millimeter,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalAngleUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalAngleUnitWire {
    #[default]
    Radian,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalMassUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalMassUnitWire {
    #[default]
    Kilogram,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "CanonicalTimeUnit"))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum CanonicalTimeUnitWire {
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
pub const EVALUATION_RESOLUTION: f64 = 5.684_341_886_080_802e-14;

/// The tolerance in force where a rule compares positions of faces, edges,
/// and vertices: the largest of their `tolerances`, each that states none
/// taking `linear`, and `linear` where the rule compares none.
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

/// The coincidence allowance of part 10: the tolerance in force, plus the
/// fit tolerance of each stored approximation the two positions are
/// evaluated through, plus the [`EVALUATION_RESOLUTION`] of `magnitude`, the
/// largest magnitude that enters their evaluation.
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

/// An array of finite coordinates.
#[derive(Debug, Clone, Copy, PartialEq, cadmpeg_derive::StructuralOrd)]
pub struct FiniteVector<const N: usize>([f64; N]);

impl<const N: usize> FiniteVector<N> {
    /// Construct finite coordinates.
    pub fn new(value: [f64; N]) -> Option<Self> {
        value
            .iter()
            .all(|component| component.is_finite())
            .then_some(Self(value))
    }

    /// Return the coordinates.
    pub const fn get(self) -> [f64; N] {
        self.0
    }

    /// Borrow the coordinates.
    pub const fn as_raw(&self) -> &[f64; N] {
        &self.0
    }

    /// Replace one coordinate with an admitted finite scalar.
    ///
    /// Only an out-of-range index can refuse; the resulting vector remains finite.
    #[must_use]
    pub fn with_component(
        mut self,
        index: usize,
        value: crate::scalar::FiniteReal,
    ) -> Option<Self> {
        *self.0.get_mut(index)? = value.get();
        Some(self)
    }

    /// Return three consecutive admitted coordinates. Only the index range
    /// can refuse; the selected values retain their finite admission.
    pub fn three_at(self, start: usize) -> Option<FiniteVector<3>> {
        let end = start.checked_add(3)?;
        let [first, second, third] = self.0.get(start..end)? else {
            return None;
        };
        Some(FiniteVector([*first, *second, *third]))
    }
}

impl FiniteVector<4> {
    /// Replace the fourth admitted coordinate with an admitted scalar.
    #[must_use]
    pub fn with_fourth(mut self, value: crate::scalar::FiniteReal) -> Self {
        self.0[3] = value.get();
        self
    }
}

impl<const N: usize> PartialEq<[f64; N]> for FiniteVector<N> {
    fn eq(&self, other: &[f64; N]) -> bool {
        self.0 == *other
    }
}

impl<const N: usize> From<[crate::scalar::FiniteReal; N]> for FiniteVector<N> {
    /// Carry finite scalars as coordinates. Every scalar is finite, so
    /// nothing is checked.
    fn from(value: [crate::scalar::FiniteReal; N]) -> Self {
        Self(value.map(crate::scalar::FiniteReal::get))
    }
}

impl<const N: usize> std::ops::Deref for FiniteVector<N> {
    type Target = [f64; N];
    fn deref(&self) -> &[f64; N] {
        &self.0
    }
}

impl<const N: usize> IntoIterator for FiniteVector<N> {
    type Item = f64;
    type IntoIter = std::array::IntoIter<f64, N>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl From<crate::topology::ParameterInterval> for FiniteVector<2> {
    /// Carry an interval's endpoints. The interval admits only finite
    /// endpoints, so nothing is checked.
    fn from(value: crate::topology::ParameterInterval) -> Self {
        Self(value.endpoints())
    }
}

impl From<crate::topology::IncreasingParameterInterval> for FiniteVector<2> {
    /// Carry an increasing interval's endpoints. The interval admits only
    /// finite endpoints, so nothing is checked.
    fn from(value: crate::topology::IncreasingParameterInterval) -> Self {
        Self(value.endpoints())
    }
}

/// Finite coordinates whose squared norm exceeds machine epsilon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NonzeroVector<const N: usize>([f64; N]);

impl<const N: usize> NonzeroVector<N> {
    /// Borrow the finite, nonzero coordinates.
    pub const fn as_raw(&self) -> &[f64; N] {
        &self.0
    }

    /// Construct finite coordinates with a nonzero accepted norm.
    pub fn new(value: [f64; N]) -> Option<Self> {
        FiniteVector::new(value).and_then(Self::from_finite)
    }

    /// Admit finite coordinates whose squared norm exceeds machine epsilon.
    #[must_use]
    pub fn from_finite(value: FiniteVector<N>) -> Option<Self> {
        (value
            .as_raw()
            .iter()
            .map(|component| component * component)
            .sum::<f64>()
            > f64::EPSILON)
            .then_some(Self(value.get()))
    }
}

macro_rules! vector_wire {
    ($name:ident, $schema_name:literal, $error:literal) => {
        impl<const N: usize> Serialize for $name<N>
        where
            [f64; N]: Serialize,
        {
            /// Writes negative zero as zero (§2.5).
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0
                    .map(|component| component + 0.0)
                    .serialize(serializer)
            }
        }
        impl<'de, const N: usize> Deserialize<'de> for $name<N>
        where
            [f64; N]: Deserialize<'de>,
        {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::new(<[f64; N]>::deserialize(deserializer)?.map(|component| component + 0.0))
                    .ok_or_else(|| serde::de::Error::custom($error))
            }
        }
        #[cfg(feature = "schema")]
        impl<const N: usize> JsonSchema for $name<N>
        where
            [f64; N]: JsonSchema,
        {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                format!("{}{}", $schema_name, N).into()
            }
            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                <[f64; N]>::json_schema(generator)
            }
        }
    };
}

// `FiniteVector3` names the finite displacement of three coordinates.
vector_wire!(
    FiniteVector,
    "FiniteCoordinates",
    "coordinates must be finite"
);
vector_wire!(
    NonzeroVector,
    "NonzeroVector",
    "coordinates must be finite with squared norm greater than epsilon"
);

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
// Admission runs during constant evaluation. An invalid policy literal fails
// compilation; these branches are not runtime panic paths.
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
}

const EPS_UNIT_FRAME: f64 = 1.0e-9;
const EPS_SUM_SQUARES_UNIT: f64 = 1.0e-9;

/// A direction admitted by the square-sum length calculation used by a source.
/// Its length differs from one by at most `EPS_SUM_SQUARES_UNIT` under that
/// calculation. A hypot length can round across this admission boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SumSquaresUnitVector3(Vector3);

impl SumSquaresUnitVector3 {
    /// Admit the source's finite components and square-sum unit measure.
    pub fn new(value: Vector3) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let norm = (value.x * value.x + value.y * value.y + value.z * value.z).sqrt();
        ((norm - 1.0).abs() <= EPS_SUM_SQUARES_UNIT).then_some(Self(value))
    }

    /// Borrow the direction without changing its components.
    pub const fn as_raw(&self) -> &Vector3 {
        &self.0
    }

    /// Divide the admitted components by their square-sum length. Admission
    /// bounds that length within `1e-9` of one, excluding zero and overflow.
    /// Every finite component, including a subnormal one, divided by that
    /// length remains finite. The quotient length differs from one only by
    /// rounding, below the unit admission tolerance.
    #[must_use]
    pub fn normalized(self) -> UnitVector3 {
        let value = self.0;
        let length = (value.x * value.x + value.y * value.y + value.z * value.z).sqrt();
        UnitVector3(Vector3::new(
            value.x / length,
            value.y / length,
            value.z / length,
        ))
    }
}

/// A direction with unit length within the analytic frame tolerance.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "Vector3", into = "Vector3")]
pub struct UnitVector3(Vector3);

impl UnitVector3 {
    /// The unit +x direction.
    pub const X_AXIS: Self = Self(Vector3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    });
    /// The unit +y direction.
    pub const Y_AXIS: Self = Self(Vector3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    });
    /// The unit +z direction.
    pub const Z_AXIS: Self = Self(Vector3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    });
    /// The stable in-plane reference of this admitted axis.
    ///
    /// The least-aligned basis has a projection of length at least about
    /// `sqrt(2/3)`. Normalizing it produces finite components with unit
    /// length to rounding. The returned bits are those of
    /// [`crate::geometry::derive_reference_direction`].
    #[must_use]
    pub fn derived_reference(self) -> Self {
        Self(crate::geometry::derive_reference_direction(self.0))
    }
    /// Admit a unit direction.
    pub fn new(value: Vector3) -> Option<Self> {
        ((value.norm() - 1.0).abs() <= EPS_UNIT_FRAME).then_some(Self(value))
    }
    /// The unit direction of `value`, as [`Vector3::unit`] computes it.
    ///
    /// [`Vector3::unit`] divides finite components, charted so the largest
    /// magnitude is in `[0.5, 1)`, by their finite nonzero norm. Each quotient
    /// is finite and within a few rounding errors of the exact unit
    /// direction, so the norm is within rounding of one and the result keeps
    /// the admission of [`Self::new`].
    #[must_use]
    pub fn normalized(value: Vector3) -> Option<Self> {
        value.unit().map(Self)
    }
    /// Reverse an admitted unit direction. Negation preserves its length.
    #[must_use]
    pub fn negated(self) -> Self {
        Self(Vector3::new(-self.0.x, -self.0.y, -self.0.z))
    }
    /// Divide each component by the finite nonzero `hypot` length and return
    /// that length. This keeps the arithmetic of callers that need both the
    /// unit direction and the original magnitude.
    #[must_use]
    pub fn normalized_with_length(value: Vector3) -> Option<(Self, PositiveReal)> {
        let length = PositiveReal::new(value.norm())?;
        let direction = Self::normalized_with_admitted_length(value, length)?;
        Some((direction, length))
    }

    /// Normalize with a finite positive length already measured from `value`.
    /// Component division and unit admission use the same arithmetic as
    /// [`Self::normalized_with_length`].
    #[must_use]
    pub fn normalized_with_admitted_length(value: Vector3, length: PositiveReal) -> Option<Self> {
        Self::new(Vector3::new(
            value.x / length.get(),
            value.y / length.get(),
            value.z / length.get(),
        ))
    }
    /// Normalize by multiplying each component by the reciprocal of the
    /// Euclidean length. The length must be finite and nonzero, and the
    /// rounded result must remain a unit vector.
    #[must_use]
    pub fn normalized_by_reciprocal(value: Vector3) -> Option<Self> {
        let length = value.norm();
        if !length.is_finite() || length <= 0.0 {
            return None;
        }
        Self::new(value.scale(1.0 / length))
    }
    /// Normalize with the square-sum length and component divisions used by
    /// a constructed feature axis. A square that underflows makes the length
    /// short, so the quotient is admitted only when it is a unit vector.
    #[must_use]
    pub fn normalized_by_square_sum_division(value: Vector3) -> Option<Self> {
        let length = (value.x * value.x + value.y * value.y + value.z * value.z).sqrt();
        if !length.is_finite() || length <= 0.0 {
            return None;
        }
        Self::new(Vector3::new(
            value.x / length,
            value.y / length,
            value.z / length,
        ))
    }

    /// The unit direction of `value`: each component divided by the largest
    /// component magnitude, then by the `hypot` length of the quotients. The
    /// direction is absent when a component is not finite or every component
    /// is zero.
    ///
    /// The largest quotient has magnitude one and the others at most one, so
    /// the `hypot` length is in `[1, √3]`, finite and nonzero. The final
    /// quotients have a norm within rounding of one, which keeps the
    /// admission of [`Self::new`].
    #[must_use]
    pub fn normalized_by_largest_component(value: Vector3) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let largest = value.x.abs().max(value.y.abs()).max(value.z.abs());
        (largest != 0.0).then(|| Self(divided_by_largest_component(value, largest)))
    }
    /// Apply the largest-component chart again to an admitted unit direction.
    /// This preserves the chart's component-division order without another admission.
    #[must_use]
    pub fn recharted_by_largest_component(self) -> Self {
        let value = self.0;
        let largest = value.x.abs().max(value.y.abs()).max(value.z.abs());
        Self(divided_by_largest_component(value, largest))
    }
    /// Apply the largest-component chart with reciprocal multiplication to an
    /// admitted unit direction. The chart keeps the unit admission.
    #[must_use]
    pub fn recharted_by_reciprocal(self) -> Self {
        let value = self.0;
        let largest = value.x.abs().max(value.y.abs()).max(value.z.abs());
        let scaled = Vector3::new(value.x / largest, value.y / largest, value.z / largest);
        Self(scaled.scale(1.0 / scaled.norm()))
    }
    /// Normalize a finite nonzero displacement with the binade chart used by
    /// [`crate::units::FiniteVector3::unit_nonzero`].
    #[must_use]
    pub fn normalized_nonzero(value: crate::units::FiniteVector3) -> Option<Self> {
        value.unit_nonzero().map(Self)
    }
    /// Normalize three exact sums, each rescaled into the frame of the largest
    /// exponent, and reverse them when `reversed` is set.
    ///
    /// The largest sum rescales to its mantissa, whose magnitude is in
    /// `[0.5, 1)`, and every other sum to a magnitude below one. The squared
    /// length is therefore in `[0.25, 3)`, its square root is finite and
    /// nonzero, and the three quotients have a norm within rounding of one,
    /// which keeps the admission of [`Self::new`]. The result is absent only
    /// when every sum is zero.
    pub(crate) fn from_exact_sums(
        values: [Option<ScaledValue>; 3],
        reversed: bool,
    ) -> Option<Self> {
        let scale_exponent = values
            .iter()
            .filter_map(|value| value.map(|value| value.exponent))
            .max()?;
        let orientation = if reversed { -1.0 } else { 1.0 };
        let scaled = values
            .map(|value| value.map_or(0.0, |value| orientation * value.scaled_by(scale_exponent)));
        let length = scaled.iter().map(|value| value * value).sum::<f64>().sqrt();
        Some(Self(Vector3::new(
            scaled[0] / length,
            scaled[1] / length,
            scaled[2] / length,
        )))
    }
    /// Borrow the direction.
    pub const fn as_raw(&self) -> &Vector3 {
        &self.0
    }
    /// The direction divided by its length.
    ///
    /// The admission holds the length within `1e-9` of one and does not
    /// rescale the direction. The length is therefore finite and nonzero,
    /// and the quotients have unit length to rounding, which keeps the
    /// admission. A reader that needs unit length to rounding, such as a
    /// rotation about the direction or a matrix read at printed precision,
    /// uses this value.
    #[must_use]
    pub fn to_unit_length(self) -> Self {
        let length = self.0.norm();
        Self(Vector3::new(
            self.0.x / length,
            self.0.y / length,
            self.0.z / length,
        ))
    }
    /// The direction divided by its length with the arithmetic of
    /// [`Vector3::unit_nonzero`], for a reader whose output bits follow that
    /// arithmetic.
    ///
    /// `unit_nonzero` multiplies each component by the power of two that
    /// puts the largest magnitude in `[0.5, 1)` and divides the result by
    /// the `hypot` length of the three results. A component whose result is
    /// below the normal range is divided from its original value instead:
    /// the quotient of the two significands is rounded once, then the power
    /// of two is applied with one more rounding.
    ///
    /// The admission holds the length within `1e-9` of one, so the largest
    /// magnitude is in `[0.5, 2)` and the power of two is one below one and
    /// one half from one. The multiplied components are finite, the length
    /// is in `[0.5, √3)`, and every quotient is finite: no step refuses.
    /// Multiplying a small component by `2^64` is exact and keeps it and its
    /// quotient by the length normal, so that quotient rounds the same
    /// significand quotient. One multiplication by the remaining power of
    /// two then gives the same final rounding. The quotients have unit
    /// length to rounding, which keeps the admission.
    #[must_use]
    pub fn to_unit_length_charted(self) -> Self {
        let value = self.0;
        let largest = value.x.abs().max(value.y.abs()).max(value.z.abs());
        let exponent = i32::from(largest >= 1.0);
        let chart_scale = 2.0_f64.powi(-exponent);
        let chart = Vector3::new(
            value.x * chart_scale,
            value.y * chart_scale,
            value.z * chart_scale,
        );
        let length = chart.norm();
        let component = |original: f64, charted: f64| {
            if original != 0.0 && charted.abs() < f64::MIN_POSITIVE {
                original * 2.0_f64.powi(64) / length * 2.0_f64.powi(-64 - exponent)
            } else {
                charted / length
            }
        };
        Self(Vector3::new(
            component(value.x, chart.x),
            component(value.y, chart.y),
            component(value.z, chart.z),
        ))
    }
    /// Reverse the direction.
    #[must_use]
    pub fn reversed(self) -> Self {
        Self(Vector3::new(-self.0.x, -self.0.y, -self.0.z))
    }
    /// Place a planar direction in the xy plane, as `[first, second, 0]`.
    ///
    /// `hypot(h, 0)` is `|h|`, so the placed direction's norm is the planar
    /// direction's `hypot` length bit for bit and keeps its admission.
    #[must_use]
    fn in_xy_plane(planar: UnitVector2) -> Self {
        let [first, second] = planar.0;
        Self(Vector3::new(first, second, 0.0))
    }
    /// Place a planar direction in the xz plane, as `[first, 0, second]`.
    ///
    /// `hypot(first, 0)` is `|first|`, and `hypot` does not depend on the
    /// sign of an argument, so the placed direction's norm is the planar
    /// direction's `hypot` length bit for bit and keeps its admission.
    #[must_use]
    fn in_xz_plane(planar: UnitVector2) -> Self {
        let [first, second] = planar.0;
        Self(Vector3::new(first, 0.0, second))
    }
}
/// Divide `value` by `largest`, its nonzero largest component magnitude, and
/// then by the `hypot` length of the quotients.
fn divided_by_largest_component(value: Vector3, largest: f64) -> Vector3 {
    let scaled = [value.x / largest, value.y / largest, value.z / largest];
    let length = scaled[0]
        .portable_hypot(scaled[1])
        .portable_hypot(scaled[2]);
    Vector3::new(scaled[0] / length, scaled[1] / length, scaled[2] / length)
}

impl TryFrom<Vector3> for UnitVector3 {
    type Error = &'static str;
    fn try_from(value: Vector3) -> Result<Self, Self::Error> {
        Self::new(value)
            .or_else(|| {
                let unit = Self::normalized(value)?;
                cadmpeg_core::read_session::repair(
                    cadmpeg_core::read_session::Repair::Value,
                    &|| {
                        format!(
                            "direction {:?} is normalized to unit length",
                            [value.x, value.y, value.z]
                        )
                    },
                )
                .then_some(unit)
            })
            .ok_or("direction must have unit length")
    }
}
impl From<UnitVector3> for Vector3 {
    fn from(value: UnitVector3) -> Self {
        value.0
    }
}

/// A finite direction whose Euclidean length exceeds machine epsilon.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
#[serde(transparent)]
pub struct DirectionAboveEpsilon(FiniteVector3);

impl DirectionAboveEpsilon {
    /// Admit a finite direction with length above machine epsilon.
    pub fn new(value: Vector3) -> Option<Self> {
        let value = FiniteVector3::new(value)?;
        (value.as_raw().norm() > f64::EPSILON).then_some(Self(value))
    }

    /// Borrow the finite vector used by length-bearing constructions.
    pub const fn finite(&self) -> &FiniteVector3 {
        &self.0
    }

    /// Return the direction components.
    pub const fn get(self) -> Vector3 {
        self.0.get()
    }

    /// Return the Euclidean length, which can overflow for finite components.
    pub fn norm(self) -> f64 {
        self.0.as_raw().norm()
    }

    /// Divide by the Euclidean length, using the largest component when that length overflows.
    ///
    /// Admission gives finite components and a `hypot` length above machine
    /// epsilon. If that length is finite, division is by a positive finite
    /// value; a subnormal component can round to zero but cannot make a
    /// quotient non-finite. If the length overflows, the largest component is
    /// finite and nonzero. Dividing by it gives one component of magnitude one
    /// and all others at most one, so the chart length is in `[1, sqrt(3)]`.
    /// Dividing either chart by its length produces finite components whose
    /// `hypot` length differs from one by rounding, below the `1e-9` unit
    /// admission tolerance.
    #[must_use]
    pub fn normalized(self) -> UnitVector3 {
        let value = self.get();
        let length = self.norm();
        let unit = if length.is_infinite() {
            let largest = value.x.abs().max(value.y.abs()).max(value.z.abs());
            divided_by_largest_component(value, largest)
        } else {
            Vector3::new(value.x / length, value.y / length, value.z / length)
        };
        UnitVector3(unit)
    }
}

impl From<UnitVector3> for DirectionAboveEpsilon {
    /// Carry an admitted unit direction above machine epsilon.
    fn from(value: UnitVector3) -> Self {
        Self(FiniteVector3::from(value))
    }
}

/// A planar direction whose `hypot` length is one within the analytic frame
/// tolerance. It is written `[x, y]` and read only at unit length.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "[f64; 2]", into = "[f64; 2]")]
pub struct UnitVector2([f64; 2]);
impl UnitVector2 {
    /// Admit a planar unit direction.
    pub fn new(value: [f64; 2]) -> Option<Self> {
        ((value[0].portable_hypot(value[1]) - 1.0).abs() <= EPS_UNIT_FRAME).then_some(Self(value))
    }
    /// Return the direction components.
    pub const fn get(self) -> [f64; 2] {
        self.0
    }
    /// Turn the direction a quarter turn, to `[-second, first]`. `hypot`
    /// does not depend on the order or the sign of its arguments, so the
    /// length stays the same bit for bit.
    #[must_use]
    pub fn quarter_turn(self) -> Self {
        Self([-self.0[1], self.0[0]])
    }
    /// Turn the direction a quarter turn the other way, to
    /// `[second, -first]`. The length stays the same bit for bit.
    #[must_use]
    pub fn reverse_quarter_turn(self) -> Self {
        Self([self.0[1], -self.0[0]])
    }
}

impl TryFrom<[f64; 2]> for UnitVector2 {
    type Error = &'static str;
    fn try_from(value: [f64; 2]) -> Result<Self, Self::Error> {
        Self::new(value)
            .or_else(|| {
                let (direction, _) = HypotDirection2::normalized_with_length(value)?;
                let unit = Self::new(direction.0.get())?;
                cadmpeg_core::read_session::repair(
                    cadmpeg_core::read_session::Repair::Value,
                    &|| format!("planar direction {value:?} is normalized to unit length"),
                )
                .then_some(unit)
            })
            .ok_or("a planar direction has unit length")
    }
}
impl From<UnitVector2> for [f64; 2] {
    fn from(value: UnitVector2) -> Self {
        value.0
    }
}

/// A finite planar quotient by its positive `hypot` length.
///
/// Rounding of a subnormal length can leave this quotient outside the unit
/// tolerance, so it does not claim the [`UnitVector2`] contract.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HypotDirection2(FiniteVector<2>);

impl HypotDirection2 {
    /// Positive first parameter axis.
    pub const X_AXIS: Self = Self(FiniteVector([1.0, 0.0]));
    /// Positive second parameter axis.
    pub const Y_AXIS: Self = Self(FiniteVector([0.0, 1.0]));

    /// Divide by the finite nonzero length, preserving the quotient bits.
    #[must_use]
    pub fn normalized_with_length(value: [f64; 2]) -> Option<(Self, PositiveReal)> {
        let length = PositiveReal::new(value[0].portable_hypot(value[1]))?;
        let direction = FiniteVector::new(value.map(|component| component / length.get()))?;
        Some((Self(direction), length))
    }

    /// Return the stored quotient.
    pub const fn get(self) -> [f64; 2] {
        self.0.get()
    }

    /// Apply the same `hypot` quotient to an admitted direction again.
    /// The quotient is finite and nonzero, so it keeps this admission.
    #[must_use]
    pub fn recharted_by_hypot(self) -> Self {
        let value = self.get();
        let length = value[0].portable_hypot(value[1]);
        Self(FiniteVector([value[0] / length, value[1] / length]))
    }

    /// Rotate the admitted direction by a quarter turn.
    #[must_use]
    pub const fn quarter_turn(self) -> Self {
        let [u, v] = self.get();
        Self(FiniteVector([-v, u]))
    }

    /// Rotate the admitted direction by a reverse quarter turn.
    #[must_use]
    pub const fn reverse_quarter_turn(self) -> Self {
        let [u, v] = self.get();
        Self(FiniteVector([v, -u]))
    }
}

const EPS_RIGHT_HANDED_FRAME: f64 = 1.0e-12;
const EPS_RIGHT_HANDED_FRAME_DISTANCE_SQUARED: f64 = 4.0e-24;
const EPS_RIGHT_HANDED_FRAME_1E12_DISTANCE_SQUARED: f64 = 1.0e-24;

/// Two perpendicular unit directions within the analytic frame tolerance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrthonormalFrame3 {
    axis: UnitVector3,
    reference: UnitVector3,
}
impl OrthonormalFrame3 {
    /// The model coordinate frame: first direction +z, second direction +x.
    pub const IDENTITY: Self = Self {
        axis: UnitVector3::Z_AXIS,
        reference: UnitVector3::X_AXIS,
    };
    /// The frame with first direction +x and second direction +y.
    pub const X_AXIS_Y_REFERENCE: Self = Self {
        axis: UnitVector3::X_AXIS,
        reference: UnitVector3::Y_AXIS,
    };
    /// Build the frame of a planar direction in the xy plane: the first
    /// direction is `[first, second, 0]` and the second is its quarter turn
    /// `[-second, first, 0]`. Each has the planar direction's `hypot` length
    /// bit for bit, so each keeps the planar admission. The two are
    /// perpendicular exactly: the dot product is
    /// `first·(-second) + second·first`, which is zero.
    #[must_use]
    pub fn in_xy_plane(axis: UnitVector2) -> Self {
        Self {
            axis: UnitVector3::in_xy_plane(axis),
            reference: UnitVector3::in_xy_plane(axis.quarter_turn()),
        }
    }
    /// Build the frame with first direction +y and a planar second direction
    /// placed in the xz plane as `[first, 0, second]`. The placed direction has
    /// the planar direction's `hypot` length bit for bit, so it keeps the
    /// planar admission. It has no y component, so the two are perpendicular
    /// exactly.
    #[must_use]
    pub fn about_y_axis(reference: UnitVector2) -> Self {
        Self {
            axis: UnitVector3::Y_AXIS,
            reference: UnitVector3::in_xz_plane(reference),
        }
    }
    /// Admit two perpendicular unit directions.
    pub fn new(axis: Vector3, reference: Vector3) -> Option<Self> {
        Self::from_units(UnitVector3::new(axis)?, UnitVector3::new(reference)?)
    }
    /// Admit two admitted unit directions that are perpendicular. Only the
    /// perpendicularity is checked.
    pub fn from_units(axis: UnitVector3, reference: UnitVector3) -> Option<Self> {
        (axis.0.dot(reference.0).abs() <= EPS_UNIT_FRAME).then_some(Self { axis, reference })
    }
    /// Admit the frame of `axis` and `reference` when the three directions
    /// form a right-handed orthonormal frame to `1e-12`: the plain dot
    /// product of `reference` and `binormal` is at most `1e-12` in
    /// magnitude, and each component of the cross product
    /// `reference × binormal`, a difference of two plain products, is within
    /// `1e-12` of the same component of `axis`.
    ///
    /// The cross-product condition holds the perpendicularity of `axis` and
    /// `reference`, so it is not measured again.
    /// `reference · (reference × binormal)` is zero for the exact cross
    /// product. `|reference · axis|` is therefore at most the
    /// length of `reference`, which is within `1e-9` of one, times the
    /// euclidean deviation, which is at most `√3·1e-12`, plus the rounding of
    /// the computed cross product, which is below `1e-15` for unit
    /// directions. The sum is below `2e-12`, inside the `1e-9` frame
    /// tolerance of [`Self::from_units`].
    pub fn right_handed(
        axis: UnitVector3,
        reference: UnitVector3,
        binormal: UnitVector3,
    ) -> Option<Self> {
        let (first, second) = (reference.0, binormal.0);
        let cross = [
            first.y * second.z - first.z * second.y,
            first.z * second.x - first.x * second.z,
            first.x * second.y - first.y * second.x,
        ];
        ((first.x * second.x + first.y * second.y + first.z * second.z).abs()
            <= EPS_RIGHT_HANDED_FRAME
            && cross
                .iter()
                .zip([axis.0.x, axis.0.y, axis.0.z])
                .all(|(cross, axis)| (cross - axis).abs() <= EPS_RIGHT_HANDED_FRAME))
        .then_some(Self { axis, reference })
    }
    /// Admit the frame of `axis` and `reference` when the three directions
    /// form a right-handed orthonormal frame to a euclidean distance of
    /// `2e-12`: the plain dot product of `reference` and `binormal` is at
    /// most `1e-12` in magnitude, and the squared euclidean distance of the
    /// cross product `reference × binormal`, as [`Vector3::cross`] computes
    /// it, from `axis` is at most `4e-24`.
    ///
    /// The cross-product condition holds the perpendicularity of `axis` and
    /// `reference`, so it is not measured again. `|reference · axis|` is at
    /// most the length of `reference`, which is within `1e-9` of one, times
    /// the distance, which is at most `2e-12`, plus the rounding of the
    /// computed cross product, which is below `1e-15` for unit directions.
    /// The sum is below `3e-12`, inside the `1e-9` frame tolerance of
    /// [`Self::from_units`].
    pub fn right_handed_euclidean(
        axis: UnitVector3,
        reference: UnitVector3,
        binormal: UnitVector3,
    ) -> Option<Self> {
        Self::right_handed_within(
            axis,
            reference,
            binormal,
            EPS_RIGHT_HANDED_FRAME_DISTANCE_SQUARED,
        )
    }
    /// Admit the frame of `axis` and `reference` when the three directions
    /// form a right-handed orthonormal frame to a euclidean distance of
    /// `1e-12`: the plain dot product of `reference` and `binormal` is at
    /// most `1e-12` in magnitude, and the squared euclidean distance of the
    /// cross product `reference × binormal`, as [`Vector3::cross`] computes
    /// it, from `axis` is at most `1e-24`.
    ///
    /// The distance bound is half the bound of
    /// [`Self::right_handed_euclidean`], so the same argument holds
    /// `|reference · axis|` below `2e-12`, inside the `1e-9` frame tolerance
    /// of [`Self::from_units`].
    pub fn right_handed_euclidean_1e12(
        axis: UnitVector3,
        reference: UnitVector3,
        binormal: UnitVector3,
    ) -> Option<Self> {
        Self::right_handed_within(
            axis,
            reference,
            binormal,
            EPS_RIGHT_HANDED_FRAME_1E12_DISTANCE_SQUARED,
        )
    }
    fn right_handed_within(
        axis: UnitVector3,
        reference: UnitVector3,
        binormal: UnitVector3,
        distance_squared: f64,
    ) -> Option<Self> {
        let (first, second) = (reference.0, binormal.0);
        let cross = first.cross(second);
        let deviation = [cross.x - axis.0.x, cross.y - axis.0.y, cross.z - axis.0.z];
        ((first.x * second.x + first.y * second.y + first.z * second.z).abs()
            <= EPS_RIGHT_HANDED_FRAME
            && deviation[0] * deviation[0]
                + deviation[1] * deviation[1]
                + deviation[2] * deviation[2]
                <= distance_squared)
            .then_some(Self { axis, reference })
    }
    /// Admit the frame whose second direction is `reference` and whose first
    /// direction is the cross product `reference × transverse` divided by its
    /// length, when the dot product of `reference` and `transverse` is at most
    /// `1e-12` in magnitude.
    ///
    /// The squared length of the cross product is
    /// `|reference|²·|transverse|² − (reference · transverse)²`. Both lengths
    /// are within `1e-9` of one, so the length is within about `3e-9` of one,
    /// finite and nonzero, and the quotients have a norm within rounding of
    /// one. The exact cross product is perpendicular to `reference`; the
    /// computed one differs from it by rounding, so the first direction is
    /// perpendicular to `reference` within about `1e-15`, inside the `1e-9`
    /// frame tolerance of [`Self::from_units`].
    pub fn completing(reference: UnitVector3, transverse: UnitVector3) -> Option<Self> {
        if reference.0.dot(transverse.0).abs() > EPS_RIGHT_HANDED_FRAME {
            return None;
        }
        let cross = reference.0.cross(transverse.0);
        let length = cross.norm();
        Some(Self {
            axis: UnitVector3(Vector3::new(
                cross.x / length,
                cross.y / length,
                cross.z / length,
            )),
            reference,
        })
    }
    /// Admit the frame whose second direction is `reference` and whose first
    /// direction is the unit direction of the cross product
    /// `reference × transverse`, as
    /// [`UnitVector3::normalized_by_largest_component`] computes it, when the
    /// plain dot product of `reference` and `transverse` is at most `1e-12`
    /// in magnitude.
    ///
    /// The cross product is nonzero and finite by the argument of
    /// [`Self::completing`], so the normalization cannot refuse. The exact
    /// cross product is perpendicular to `reference`; the computed one and
    /// its normalization differ from it by rounding, so the first direction
    /// is perpendicular to `reference` within about `1e-15`, inside the
    /// `1e-9` frame tolerance of [`Self::from_units`].
    pub fn completing_by_largest_component(
        reference: UnitVector3,
        transverse: UnitVector3,
    ) -> Option<Self> {
        let (first, second) = (reference.0, transverse.0);
        ((first.x * second.x + first.y * second.y + first.z * second.z).abs()
            <= EPS_RIGHT_HANDED_FRAME)
            .then(|| {
                let cross = first.cross(second);
                let largest = cross.x.abs().max(cross.y.abs()).max(cross.z.abs());
                Self {
                    axis: UnitVector3(divided_by_largest_component(cross, largest)),
                    reference,
                }
            })
    }
    /// Admit the frame whose second direction is `reference` and whose first
    /// direction is the unit direction of `reference × +z`, as
    /// [`Vector3::unit`] computes it. The computed cross product is exactly
    /// `[reference.y, −reference.x, ±0]`, so the two directions are
    /// perpendicular to the rounding of the unit direction. The frame is
    /// absent when the cross product is not longer than [`f64::EPSILON`],
    /// where `reference` is parallel to +z to rounding.
    pub fn about_horizontal_normal(reference: UnitVector3) -> Option<Self> {
        let normal = reference.0.cross(Vector3::new(0.0, 0.0, 1.0)).unit()?;
        Some(Self {
            axis: UnitVector3(normal),
            reference,
        })
    }
    /// The unit direction of `axis × reference`, which completes the
    /// right-handed frame.
    ///
    /// The squared length of the cross product is
    /// `|axis|²·|reference|² − (axis · reference)²`. Both lengths are within
    /// `1e-9` of one and every route into the type holds
    /// `|axis · reference|` at most `1e-9`, so the length is within about
    /// `3e-9` of one, finite and nonzero, and the quotients have a norm
    /// within rounding of one, which keeps the admission of
    /// [`UnitVector3::new`].
    #[must_use]
    pub fn binormal(&self) -> UnitVector3 {
        let cross = self.axis.0.cross(self.reference.0);
        let length = cross.norm();
        UnitVector3(Vector3::new(
            cross.x / length,
            cross.y / length,
            cross.z / length,
        ))
    }
    /// Borrow the admitted first direction. A caller that moves it into
    /// another model object keeps the unit-length guarantee and performs no
    /// new admission.
    pub const fn axis(&self) -> &UnitVector3 {
        &self.axis
    }
    /// Borrow the admitted second direction. A caller that moves it into
    /// another model object keeps the unit-length guarantee and performs no
    /// new admission.
    pub const fn reference(&self) -> &UnitVector3 {
        &self.reference
    }
    /// Reverse the first direction.
    pub fn reverse_axis(&mut self) {
        self.axis = self.axis.reversed();
    }
    /// Reverse the second direction.
    pub fn reverse_reference(&mut self) {
        self.reference = self.reference.reversed();
    }
}

impl Transform {
    /// Project a proper rigid transform's admitted +Z and +X columns as a frame.
    ///
    /// A proper rigid transform bounds each column's squared-length error and
    /// pairwise dot product by `1e-9`. Its length error is below the unit
    /// tolerance, and the selected columns meet the frame tolerance.
    pub fn proper_rigid_frame(self) -> Option<OrthonormalFrame3> {
        if !self.is_proper_rigid() {
            return None;
        }
        let rows = self.rows();
        Some(OrthonormalFrame3 {
            axis: UnitVector3(Vector3::new(rows[0][2], rows[1][2], rows[2][2])),
            reference: UnitVector3(Vector3::new(rows[0][0], rows[1][0], rows[2][0])),
        })
    }
}

/// A parameter-space point with finite coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "Point2", into = "Point2")]
pub struct FinitePoint2(Point2);
impl FinitePoint2 {
    /// The parameter-space origin.
    pub const ZERO: Self = Self(Point2 { u: 0.0, v: 0.0 });
    /// Admit finite coordinates.
    pub fn new(value: Point2) -> Option<Self> {
        FiniteVector::new([value.u, value.v]).map(|_| Self(value))
    }
    /// Return the point.
    pub const fn get(self) -> Point2 {
        self.0
    }
    /// Borrow the point.
    pub const fn as_raw(&self) -> &Point2 {
        &self.0
    }
    /// The point with two finite coordinates. Every coordinate is finite, so
    /// the point is admitted without a check.
    #[must_use]
    pub const fn from_coordinates(
        u: crate::scalar::FiniteReal,
        v: crate::scalar::FiniteReal,
    ) -> Self {
        Self(Point2 {
            u: u.get(),
            v: v.get(),
        })
    }
    /// Reflect through the parameter-space origin. Negation keeps every
    /// coordinate finite, so the result stays admitted.
    #[must_use]
    pub fn negated(self) -> Self {
        Self(Point2::new(-self.0.u, -self.0.v))
    }
}
impl TryFrom<Point2> for FinitePoint2 {
    type Error = &'static str;
    fn try_from(value: Point2) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("coordinates must be finite")
    }
}
impl From<FinitePoint2> for Point2 {
    fn from(value: FinitePoint2) -> Self {
        value.0
    }
}
impl From<HypotDirection2> for FinitePoint2 {
    /// Keep the finite coordinates of an admitted planar direction.
    fn from(value: HypotDirection2) -> Self {
        let [u, v] = value.get();
        Self(Point2::new(u, v))
    }
}
impl From<FinitePoint2> for FiniteVector<2> {
    /// Carry a finite point's coordinates. Every coordinate is finite, so
    /// nothing is checked.
    fn from(value: FinitePoint2) -> Self {
        Self([value.0.u, value.0.v])
    }
}
impl std::ops::Deref for FinitePoint2 {
    type Target = Point2;
    fn deref(&self) -> &Point2 {
        &self.0
    }
}
impl PartialEq<Point2> for FinitePoint2 {
    fn eq(&self, other: &Point2) -> bool {
        self.0 == *other
    }
}

/// A finite parameter-space direction whose squared norm exceeds machine epsilon.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "Point2", into = "Point2")]
pub struct NonzeroPoint2(Point2);
impl NonzeroPoint2 {
    /// The unit-u direction.
    pub const U_AXIS: Self = Self(Point2 { u: 1.0, v: 0.0 });
    /// Admit the shared nonzero-vector contract.
    pub fn new(value: Point2) -> Option<Self> {
        NonzeroVector::new([value.u, value.v]).map(|_| Self(value))
    }
    /// Borrow the direction.
    pub const fn as_raw(&self) -> &Point2 {
        &self.0
    }
    /// The opposite direction. Negation keeps the coordinates finite and the
    /// squared norm unchanged, so nothing is checked.
    #[must_use]
    pub fn reversed(self) -> Self {
        Self(Point2::new(-self.0.u, -self.0.v))
    }
}
impl TryFrom<Point2> for NonzeroPoint2 {
    type Error = &'static str;
    fn try_from(value: Point2) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("direction must be finite with squared norm greater than epsilon")
    }
}
impl From<NonzeroPoint2> for Point2 {
    fn from(value: NonzeroPoint2) -> Self {
        value.0
    }
}
impl From<NonzeroPoint2> for FinitePoint2 {
    /// Carry an admitted direction as a point. The nonzero admission
    /// requires finite coordinates, so no admission can refuse it.
    fn from(value: NonzeroPoint2) -> Self {
        Self(value.0)
    }
}

impl FiniteVector<2> {
    /// Reverse coordinate order and signs.
    #[must_use]
    pub const fn reversed_negated(self) -> Self {
        Self([-self.0[1], -self.0[0]])
    }
}

const EPS_FEATURE_UNIT_FRAME: f64 = 1.0e-9;

const EPS_FEATURE_PLANE_ORTHOGONAL: f64 = 1.0e-9;

macro_rules! checked_feature_geometry {
    ($(#[$meta:meta])* $name:ident, $raw:ident, $value:ident, $valid:expr, $error:literal $(, $getter:ident)*) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Serialize, cadmpeg_derive::StructuralOrd)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[serde(transparent)]
        pub struct $name($raw);
        rewrite_scalar!($name);
        impl crate::one_zero::OneZero for $name {
            fn one_zero(&mut self) {
                crate::one_zero::OneZero::one_zero(&mut self.0);
            }
        }

        impl $name {
            /// Admit a value that satisfies the feature geometry bounds.
            pub fn new($value: $raw) -> Option<Self> {
                ($valid).then_some(Self($value))
            }

            $(checked_feature_geometry!(@getter $getter, $raw);)*
        }

        impl PartialEq<$raw> for $name {
            fn eq(&self, other: &$raw) -> bool { self.0 == *other }
        }

        impl std::ops::Deref for $name {
            type Target = $raw;
            fn deref(&self) -> &$raw { &self.0 }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = $raw::deserialize(deserializer)?;
                Self::try_from(value).map_err(serde::de::Error::custom)
            }
        }

        impl TryFrom<$raw> for $name {
            type Error = &'static str;
            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                Self::new(value).ok_or($error)
            }
        }

        impl From<$name> for $raw {
            fn from(value: $name) -> Self { value.0 }
        }
    };
    (@getter get, $raw:ident) => {
        /// Return the geometric value.
        pub const fn get(self) -> $raw { self.0 }
    };
    (@getter as_raw, $raw:ident) => {
        /// Borrow the geometric value.
        pub const fn as_raw(&self) -> &$raw { &self.0 }
    };
}

checked_feature_geometry!(
    /// A model-space point with finite coordinates.
    FinitePoint3, Point3, value,
    value.is_finite(),
    "FinitePoint3 coordinates must be finite", get, as_raw
);

impl FinitePoint3 {
    /// The model origin.
    pub const ZERO: Self = Self(Point3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    });

    /// The point with three finite coordinates. Every coordinate is finite, so the point is admitted without a check.
    #[must_use]
    pub const fn from_coordinates(x: FiniteReal, y: FiniteReal, z: FiniteReal) -> Self {
        Self(Point3 {
            x: x.get(),
            y: y.get(),
            z: z.get(),
        })
    }

    /// Reflect through the model origin. Negation keeps every coordinate finite, so the result stays admitted.
    #[must_use]
    pub fn negated(self) -> Self {
        Self(Point3::new(-self.0.x, -self.0.y, -self.0.z))
    }

    /// The point with every coordinate times `scale`. The product is refused
    /// only when a coordinate overflows.
    #[must_use]
    pub fn scaled(self, scale: PositiveReal) -> Option<Self> {
        let scale = scale.get();
        Self::new(Point3::new(
            self.0.x * scale,
            self.0.y * scale,
            self.0.z * scale,
        ))
    }

    /// Admit every point, or none of them.
    pub(crate) fn array<const N: usize>(values: [Point3; N]) -> Option<[Self; N]> {
        values
            .iter()
            .all(Point3::is_finite)
            .then(|| values.map(Self))
    }

    /// The raw points of the array, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_array<const N: usize>(values: [Self; N]) -> [Point3; N] {
        values.map(Self::get)
    }
}

impl From<FiniteVector<3>> for FinitePoint3 {
    /// Carry three admitted finite coordinates into a model-space point.
    fn from(value: FiniteVector<3>) -> Self {
        let [x, y, z] = value.get();
        Self(Point3::new(x, y, z))
    }
}

checked_feature_geometry!(
    /// A displacement with finite components, including zero.
    FiniteVector3, Vector3, value,
    value.is_finite(),
    "FiniteVector3 components must be finite", get, as_raw
);

impl FiniteVector3 {
    /// The zero displacement.
    pub const ZERO: Self = Self(Vector3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    });

    /// The vector with three finite components. Every component is finite, so the vector is admitted without a check.
    #[must_use]
    pub const fn from_components(x: FiniteReal, y: FiniteReal, z: FiniteReal) -> Self {
        Self(Vector3 {
            x: x.get(),
            y: y.get(),
            z: z.get(),
        })
    }

    /// Use admitted vector coordinates as a finite point.
    #[must_use]
    pub const fn as_point(self) -> FinitePoint3 {
        FinitePoint3(Point3 {
            x: self.0.x,
            y: self.0.y,
            z: self.0.z,
        })
    }

    /// Reverse all components.
    #[must_use]
    pub fn negated(self) -> Self {
        Self(Vector3::new(-self.0.x, -self.0.y, -self.0.z))
    }

    /// Admit every vector, or none of them.
    pub(crate) fn array<const N: usize>(values: [Vector3; N]) -> Option<[Self; N]> {
        values
            .iter()
            .all(Vector3::is_finite)
            .then(|| values.map(Self))
    }

    /// The raw vectors of the array, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_array<const N: usize>(values: [Self; N]) -> [Vector3; N] {
        values.map(Self::get)
    }
}

checked_feature_geometry!(
    /// A direction whose squared norm is finite and nonzero, so its length and
    /// every product of two of its components are representable.
    FiniteNonzeroSquaredNormVector3, Vector3, value,
    value.dot(value).is_finite() && value.dot(value) > 0.0,
    "FiniteNonzeroSquaredNormVector3 norm must be finite and nonzero", get
);

impl From<UnitVector3> for FiniteVector3 {
    /// Carry an admitted unit direction as a finite displacement. Its components are finite, so no admission can refuse it.
    fn from(value: UnitVector3) -> Self {
        Self(*value.as_raw())
    }
}

impl UnitVector3 {
    /// The cross product with another unit direction. Each component is a
    /// difference of two products of components within rounding of one, so
    /// it is finite and nothing is checked. The route lives beside
    /// [`FiniteVector3`] because only this module constructs one.
    #[must_use]
    pub fn finite_cross(self, other: UnitVector3) -> FiniteVector3 {
        FiniteVector3(self.as_raw().cross(*other.as_raw()))
    }
}

impl Transform {
    /// The translation column. The transform admits only finite entries, so
    /// nothing is checked. The route lives beside [`FiniteVector3`] because
    /// only this module constructs one.
    #[must_use]
    pub fn translation(self) -> FiniteVector3 {
        let rows = self.affine_rows();
        FiniteVector3(Vector3::new(rows[0][3], rows[1][3], rows[2][3]))
    }

    /// The columns of the linear part. The transform admits only finite
    /// entries, so nothing is checked. The route lives beside
    /// [`FiniteVector3`] because only this module constructs one.
    #[must_use]
    pub fn linear_columns(self) -> [FiniteVector3; 3] {
        let rows = self.affine_rows();
        std::array::from_fn(|column| {
            FiniteVector3(Vector3::new(
                rows[0][column],
                rows[1][column],
                rows[2][column],
            ))
        })
    }
}

impl From<FiniteNonzeroSquaredNormVector3> for FiniteVector3 {
    /// Carry an admitted direction as a finite displacement. A finite squared
    /// norm states finite components, so no admission can refuse it.
    fn from(value: FiniteNonzeroSquaredNormVector3) -> Self {
        Self(value.0)
    }
}

impl From<UnitVector3> for FiniteNonzeroSquaredNormVector3 {
    /// Carry an admitted unit direction. Its components are finite and its
    /// squared norm is within rounding of one, so no admission can refuse it.
    fn from(value: UnitVector3) -> Self {
        Self(*value.as_raw())
    }
}

impl FiniteNonzeroSquaredNormVector3 {
    /// The unit +z direction.
    pub const Z_AXIS: Self = Self(Vector3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    });

    /// Reverse all components. Each product of two components keeps its
    /// value under negation, so the squared norm is unchanged and the result
    /// stays admitted.
    #[must_use]
    pub fn reversed(self) -> Self {
        Self(Vector3::new(-self.0.x, -self.0.y, -self.0.z))
    }

    /// Canonicalize a unit input by replacing components of magnitude at most
    /// `1e-12` with positive zero. A unit vector has a component above one
    /// half in magnitude, so the result keeps a finite nonzero squared norm.
    #[must_use]
    pub fn from_unit_without_small_components(direction: UnitVector3) -> Self {
        const EPS_CANONICAL_COMPONENT: f64 = 1.0e-12;
        let component = |value: f64| {
            if value.abs() <= EPS_CANONICAL_COMPONENT {
                0.0
            } else {
                value
            }
        };
        let value = direction.as_raw();
        Self(Vector3::new(
            component(value.x),
            component(value.y),
            component(value.z),
        ))
    }
}

checked_feature_geometry!(
    /// A finite right-handed rigid feature placement.
    ProperRigidTransform, Transform, value, value.is_proper_rigid(),
    "ProperRigidTransform must be a finite right-handed rigid transform"
);

impl ProperRigidTransform {
    /// Return the identity placement.
    pub fn identity() -> Self {
        Self(Transform::identity())
    }

    /// Replace the translation and keep the linear rows. Rigidity is a
    /// condition on the linear rows alone, so the result keeps the admission
    /// without a check.
    #[must_use]
    pub fn with_translation(self, translation: FiniteVector3) -> Self {
        Self(self.0.with_translation(translation))
    }

    /// Scale the translation while keeping the admitted rigid linear rows.
    #[must_use]
    pub fn scaled_translation(self, scale: PositiveReal) -> Option<Self> {
        Some(Self(self.0.scaled_translation(scale)?))
    }
}

/// A finite origin and two perpendicular unit directions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "PerpendicularUnitPlaneFrameWire")]
pub struct PerpendicularUnitPlaneFrame {
    origin: FinitePoint3,
    u_axis: UnitVector3,
    v_axis: UnitVector3,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct PerpendicularUnitPlaneFrameWire {
    /// Model-space origin.
    origin: Point3,
    /// First unit direction.
    u_axis: Vector3,
    /// Second unit direction.
    v_axis: Vector3,
}

impl PerpendicularUnitPlaneFrame {
    /// Admit a finite origin and perpendicular unit axes within the feature tolerance.
    pub fn new(origin: Point3, u_axis: Vector3, v_axis: Vector3) -> Option<Self> {
        let origin = FinitePoint3::new(origin)?;
        let u_axis = UnitVector3::new(u_axis)?;
        let v_axis = UnitVector3::new(v_axis)?;
        Self::from_parts(origin, u_axis, v_axis)
    }

    /// Build a plane frame from checked parts; only perpendicularity remains to check.
    pub fn from_parts(
        origin: FinitePoint3,
        u_axis: UnitVector3,
        v_axis: UnitVector3,
    ) -> Option<Self> {
        (u_axis.as_raw().dot(*v_axis.as_raw()).abs() <= EPS_FEATURE_UNIT_FRAME).then_some(Self {
            origin,
            u_axis,
            v_axis,
        })
    }

    /// Replace the origin and keep the admitted axes. The axes alone satisfy
    /// the frame contract, so the result needs no new admission.
    #[must_use]
    pub fn with_origin(self, origin: FinitePoint3) -> Self {
        Self { origin, ..self }
    }

    /// Return the model-space origin.
    pub fn origin(self) -> FinitePoint3 {
        self.origin
    }
    /// Return the first unit direction.
    pub fn u_axis(self) -> UnitVector3 {
        self.u_axis
    }
    /// Return the second unit direction.
    pub fn v_axis(self) -> UnitVector3 {
        self.v_axis
    }
}

impl TryFrom<PerpendicularUnitPlaneFrameWire> for PerpendicularUnitPlaneFrame {
    type Error = &'static str;
    fn try_from(wire: PerpendicularUnitPlaneFrameWire) -> Result<Self, Self::Error> {
        Self::new(wire.origin, wire.u_axis, wire.v_axis)
            .ok_or("feature plane requires a finite origin and perpendicular unit axes")
    }
}

/// A finite right-handed coordinate frame with perpendicular unit axes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    try_from = "RightHandedUnitCoordinateFrameWire",
    into = "RightHandedUnitCoordinateFrameWire"
)]
pub struct RightHandedUnitCoordinateFrame {
    plane: PerpendicularUnitPlaneFrame,
    z_axis: UnitVector3,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct RightHandedUnitCoordinateFrameWire {
    /// Model-space origin.
    origin: Point3,
    /// First unit axis of the frame.
    x_axis: Vector3,
    /// Second unit axis, perpendicular to `x_axis`.
    y_axis: Vector3,
    /// Third unit axis, completing a right-handed frame.
    z_axis: Vector3,
}

impl RightHandedUnitCoordinateFrame {
    /// Admit a finite right-handed frame within the feature unit-axis tolerance.
    pub fn new(origin: Point3, x_axis: Vector3, y_axis: Vector3, z_axis: Vector3) -> Option<Self> {
        let plane = PerpendicularUnitPlaneFrame::new(origin, x_axis, y_axis)?;
        let z_axis = UnitVector3::new(z_axis)?;
        Self::from_parts(plane, z_axis)
    }

    /// Build a frame from admitted axes and an admitted plane origin.
    pub fn from_parts(plane: PerpendicularUnitPlaneFrame, z_axis: UnitVector3) -> Option<Self> {
        let x_axis = *plane.u_axis().as_raw();
        let y_axis = *plane.v_axis().as_raw();
        let z = *z_axis.as_raw();
        (x_axis.dot(z).abs() <= EPS_FEATURE_UNIT_FRAME
            && y_axis.dot(z).abs() <= EPS_FEATURE_UNIT_FRAME
            && x_axis.cross(y_axis).dot(z) >= 1.0 - EPS_FEATURE_UNIT_FRAME)
            .then_some(Self { plane, z_axis })
    }
    /// Replace the origin and keep the admitted axes. The axes alone satisfy
    /// the frame contract, so the result needs no new admission.
    #[must_use]
    pub fn with_origin(self, origin: FinitePoint3) -> Self {
        Self {
            plane: self.plane.with_origin(origin),
            ..self
        }
    }
    /// Return the model-space origin.
    pub fn origin(self) -> FinitePoint3 {
        self.plane.origin()
    }
    /// Return the x-axis.
    pub fn x_axis(self) -> UnitVector3 {
        self.plane.u_axis()
    }
    /// Return the y-axis.
    pub fn y_axis(self) -> UnitVector3 {
        self.plane.v_axis()
    }
    /// Return the z-axis.
    pub fn z_axis(self) -> UnitVector3 {
        self.z_axis
    }
}

impl TryFrom<RightHandedUnitCoordinateFrameWire> for RightHandedUnitCoordinateFrame {
    type Error = &'static str;
    fn try_from(wire: RightHandedUnitCoordinateFrameWire) -> Result<Self, Self::Error> {
        Self::new(wire.origin, wire.x_axis, wire.y_axis, wire.z_axis)
            .ok_or("feature coordinate frame requires finite origin and right-handed perpendicular unit axes")
    }
}

impl From<RightHandedUnitCoordinateFrame> for RightHandedUnitCoordinateFrameWire {
    fn from(frame: RightHandedUnitCoordinateFrame) -> Self {
        Self {
            origin: frame.origin().get(),
            x_axis: frame.x_axis().into(),
            y_axis: frame.y_axis().into(),
            z_axis: frame.z_axis().into(),
        }
    }
}

/// Two finite opposite image corners with nonzero extent in both coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "[Point2; 2]", into = "[Point2; 2]")]
pub struct NondegenerateImageBounds([FinitePoint2; 2]);

impl NondegenerateImageBounds {
    /// Admit finite corners with nonzero width and height, in either order.
    pub fn new(corners: [Point2; 2]) -> Option<Self> {
        let [first, second] = corners;
        let (Some(first), Some(second)) = (FinitePoint2::new(first), FinitePoint2::new(second))
        else {
            return None;
        };
        (first.u != second.u && first.v != second.v).then_some(Self([first, second]))
    }
    /// Return the opposite corners.
    pub fn corners(self) -> [FinitePoint2; 2] {
        self.0
    }
}

impl TryFrom<[Point2; 2]> for NondegenerateImageBounds {
    type Error = &'static str;
    fn try_from(corners: [Point2; 2]) -> Result<Self, Self::Error> {
        Self::new(corners).ok_or("image bounds require finite corners and nonzero width and height")
    }
}

impl From<NondegenerateImageBounds> for [Point2; 2] {
    fn from(bounds: NondegenerateImageBounds) -> Self {
        bounds.0.map(FinitePoint2::get)
    }
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct FeaturePlaneFrameWire {
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
}

macro_rules! checked_feature_plane_frame {
    ($(#[$meta:meta])* $name:ident, $normal_length:ident, $u_length:ident, $bound:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[serde(try_from = "FeaturePlaneFrameWire", into = "FeaturePlaneFrameWire")]
        pub struct $name {
            origin: FinitePoint3,
            normal: FiniteNonzeroSquaredNormVector3,
            u_axis: FiniteNonzeroSquaredNormVector3,
        }
        rewrite_scalar!($name);
        one_zero_record!($name; {origin, normal, u_axis});
        impl $name {
            /// Admit finite origin and nonzero perpendicular directions without normalizing them.
            pub fn new(origin: Point3, normal: Vector3, u_axis: Vector3) -> Option<Self> {
                let origin = FinitePoint3::new(origin)?;
                let normal = FiniteNonzeroSquaredNormVector3::new(normal)?;
                let u_axis = FiniteNonzeroSquaredNormVector3::new(u_axis)?;
                Self::from_parts(origin, normal, u_axis)
            }
            /// Build a plane frame from admitted parts; only perpendicularity remains to check.
            pub fn from_parts(origin: FinitePoint3, normal: FiniteNonzeroSquaredNormVector3, u_axis: FiniteNonzeroSquaredNormVector3) -> Option<Self> {
                let $normal_length = normal.norm();
                let $u_length = u_axis.norm();
                if normal.dot(u_axis.get()).abs() > $bound { return None; }
                Some(Self { origin, normal, u_axis })
            }
            /// Replace the origin and keep the admitted directions. The
            /// orthogonality bound depends only on the directions, so the
            /// result needs no new admission.
            #[must_use]
            pub fn with_origin(self, origin: FinitePoint3) -> Self { Self { origin, ..self } }
            /// Return the model-space origin.
            pub fn origin(self) -> FinitePoint3 { self.origin }
            /// Return the plane normal with its original magnitude.
            pub fn normal(self) -> FiniteNonzeroSquaredNormVector3 { self.normal }
            /// Return the in-plane direction with its original magnitude.
            pub fn u_axis(self) -> FiniteNonzeroSquaredNormVector3 { self.u_axis }
        }
        impl TryFrom<FeaturePlaneFrameWire> for $name {
            type Error = &'static str;
            fn try_from(wire: FeaturePlaneFrameWire) -> Result<Self, Self::Error> {
                Self::new(wire.origin, wire.normal, wire.u_axis)
                    .ok_or("plane frame requires finite origin and nonzero perpendicular directions")
            }
        }
        impl From<$name> for FeaturePlaneFrameWire {
            fn from(frame: $name) -> Self {
                Self {
                    origin: frame.origin().get(),
                    normal: frame.normal().get(),
                    u_axis: frame.u_axis().get(),
                }
            }
        }
    };
}

checked_feature_plane_frame!(
    /// A datum-plane frame whose orthogonality bound scales with the product of direction norms.
    ProductScaledOrthogonalPlaneFrame, normal_length, u_length,
    { let scale = normal_length * u_length; if !scale.is_finite() { return None; } EPS_FEATURE_PLANE_ORTHOGONAL * scale }
);

checked_feature_plane_frame!(
    /// A resolved support-plane frame whose relative orthogonality bound scales each norm in order.
    SequentiallyScaledOrthogonalPlaneFrame, normal_length, u_length,
    EPS_FEATURE_PLANE_ORTHOGONAL * normal_length * u_length
);

#[cfg(test)]
mod tests {
    mod feature_geometry;
    mod finite_vectors;

    use super::{
        DirectionAboveEpsilon, FiniteVector, FiniteVector3, NonzeroVector, SumSquaresUnitVector3,
        Tolerances, UnitVector3,
    };
    use crate::math::portable::Portable;
    use crate::math::Vector3;
    use crate::scalar::PositiveReal;
    use crate::scalar::{FiniteReal, NonNegativeReal};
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
    fn direction_above_epsilon_refuses_zero_and_normalizes_overflow() {
        assert!(DirectionAboveEpsilon::new(Vector3::new(0.0, 0.0, 0.0)).is_none());
        assert!(DirectionAboveEpsilon::new(Vector3::new(f64::NAN, 0.0, 1.0)).is_none());
        let large = Vector3::new(1.3e308, 1.3e308, 0.0);
        let admitted = DirectionAboveEpsilon::new(large).expect("finite nonzero vector");
        let largest = large.x.abs().max(large.y.abs()).max(large.z.abs());
        let reduced = Vector3::new(large.x / largest, large.y / largest, 0.0);
        let length = reduced.norm();
        let expected = Vector3::new(reduced.x / length, reduced.y / length, 0.0);
        let actual = *admitted.normalized().as_raw();
        assert_eq!(actual.x.to_bits(), expected.x.to_bits());
        assert_eq!(actual.y.to_bits(), expected.y.to_bits());
        assert_eq!(actual.z.to_bits(), expected.z.to_bits());
        assert_eq!(
            UnitVector3::Z_AXIS.reversed().as_raw().z.to_bits(),
            (-1.0f64).to_bits()
        );
    }

    #[test]
    fn normalized_nonzero_keeps_asm_reader_bits() {
        let source = crate::units::FiniteVector3::new(Vector3::new(
            f64::MIN_POSITIVE,
            f64::MIN_POSITIVE / 2.0,
            0.0,
        ))
        .expect("finite source direction");
        let expected = source.unit_nonzero().expect("nonzero source direction");
        let actual = *UnitVector3::normalized_nonzero(source)
            .expect("nonzero source direction")
            .as_raw();
        assert_eq!(actual.x.to_bits(), expected.x.to_bits());
        assert_eq!(actual.y.to_bits(), expected.y.to_bits());
        assert_eq!(actual.z.to_bits(), expected.z.to_bits());
        let zero = crate::units::FiniteVector3::new(Vector3::new(0.0, 0.0, 0.0))
            .expect("finite zero vector");
        assert!(UnitVector3::normalized_nonzero(zero).is_none());
    }

    #[test]
    fn proper_rigid_transform_projects_checked_frame_columns() {
        use crate::transform::Transform;

        let rotation = Transform::affine([
            [0.0, -1.0, 0.0, 2.0],
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 0.0, 1.0, 4.0],
        ])
        .unwrap();
        let frame = rotation
            .proper_rigid_frame()
            .expect("proper rigid transform");
        assert_eq!(*frame.axis().as_raw(), Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(*frame.reference().as_raw(), Vector3::new(0.0, 1.0, 0.0));
        let shear = Transform::affine([
            [1.0, 0.25, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        assert!(shear.proper_rigid_frame().is_none());
    }

    #[test]
    fn finite_scalars_carry_into_finite_coordinates_unchanged() {
        let scalars =
            [-0.0, f64::MAX, 5.0e-324].map(|value| FiniteReal::new(value).expect("finite scalar"));
        let coordinates = FiniteVector::from(scalars);
        assert_eq!(
            coordinates.get().map(f64::to_bits),
            [-0.0, f64::MAX, 5.0e-324].map(f64::to_bits)
        );
        assert_eq!(
            FiniteVector::new([-0.0, f64::MAX, 5.0e-324]),
            Some(coordinates)
        );
    }

    #[test]
    fn coordinates_write_and_read_one_zero() {
        use crate::math::{Point2, Point3};

        let coordinates = FiniteVector::new([-0.0, 1.0]).expect("finite coordinates");
        assert_eq!(json::to_string(&coordinates).unwrap(), "[0.0,1.0]");
        let read: FiniteVector<2> = serde_json::from_str("[-0.0,-0]").unwrap();
        assert_eq!(read.get().map(f64::to_bits), [0, 0]);
        assert_eq!(
            json::to_string(&Vector3::new(-0.0, 1.0, -0.0)).unwrap(),
            r#"{"x":0.0,"y":1.0,"z":0.0}"#
        );
        assert_eq!(
            json::to_string(&Point3::new(-0.0, -0.0, 2.5)).unwrap(),
            r#"{"x":0.0,"y":0.0,"z":2.5}"#
        );
        assert_eq!(
            json::to_string(&Point2::new(-0.0, -1.0)).unwrap(),
            r#"{"u":0.0,"v":-1.0}"#
        );
    }

    #[test]
    fn nonzero_unit_normalization_keeps_charted_bits_for_subnormals() {
        for raw in [
            Vector3::new(5.0e-324, 0.0, -0.0),
            Vector3::new(f64::MAX, f64::MIN_POSITIVE, 0.0),
            Vector3::new(0.6, 0.8, 0.0),
        ] {
            let expected = FiniteVector3::new(raw)
                .and_then(FiniteVector3::unit_nonzero)
                .expect("finite nonzero direction");
            let actual = FiniteVector3::new(raw)
                .and_then(UnitVector3::normalized_nonzero)
                .expect("unit direction");
            assert_eq!(
                [actual.as_raw().x, actual.as_raw().y, actual.as_raw().z].map(f64::to_bits),
                [expected.x, expected.y, expected.z].map(f64::to_bits)
            );
            assert_eq!(UnitVector3::new(expected), Some(actual));
        }
        assert!(FiniteVector3::new(Vector3::new(0.0, 0.0, 0.0))
            .and_then(UnitVector3::normalized_nonzero)
            .is_none());
        assert!(FiniteVector3::new(Vector3::new(f64::NAN, 0.0, 0.0))
            .and_then(UnitVector3::normalized_nonzero)
            .is_none());
    }

    #[test]
    fn finite_frame_triplet_carries_into_a_finite_point() {
        let frame = FiniteVector::new([1.0, 2.0, 3.0, -4.0]).unwrap();
        let point = crate::units::FinitePoint3::from(frame.three_at(1).unwrap());
        assert_eq!(point.get(), crate::math::Point3::new(2.0, 3.0, -4.0));
        assert_eq!(frame.three_at(2), None);
    }

    #[test]
    fn an_admitted_direction_at_unit_length_is_divided_by_its_length() {
        for (admitted, expected) in [
            (
                Vector3::new(0.0, 0.0, 1.0 + 5.0e-10),
                Vector3::new(0.0, 0.0, 1.0),
            ),
            (
                Vector3::new(-1.0 + 8.0e-10, 0.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0),
            ),
            (Vector3::new(0.6, 0.8, 0.0), Vector3::new(0.6, 0.8, 0.0)),
        ] {
            let direction = UnitVector3::new(admitted).expect("admitted direction");
            let unit = direction.to_unit_length();
            assert!((unit.as_raw().x - expected.x).abs() <= f64::EPSILON);
            assert!((unit.as_raw().y - expected.y).abs() <= f64::EPSILON);
            assert!((unit.as_raw().z - expected.z).abs() <= f64::EPSILON);
            assert!((unit.as_raw().norm() - 1.0).abs() <= 2.0 * f64::EPSILON);
            assert_eq!(UnitVector3::new(*unit.as_raw()), Some(unit));
        }
    }

    #[test]
    fn a_charted_unit_direction_has_the_bits_of_unit_nonzero() {
        for admitted in [
            Vector3::new(
                f64::from_bits(0xbff0_0000_0003_9c52),
                f64::from_bits(0x0000_a645_6bb3_8f02),
                f64::from_bits(0x169e_ea5d_0b4d_3dca),
            ),
            Vector3::new(0.6, 0.8, 0.0),
            Vector3::new(0.0, -1.0 - 8.0e-10, 0.0),
            Vector3::new(1.0 + 5.0e-10, 3.0e-310, -1.5 * f64::MIN_POSITIVE),
            Vector3::new(-0.0, 0.999_999_999_5, 5.0e-324),
            Vector3::new(0.577_350_269_2, -0.577_350_269_2, 0.577_350_269_2),
        ] {
            let direction = UnitVector3::new(admitted).expect("admitted direction");
            let expected = crate::units::FiniteVector3::new(admitted)
                .and_then(crate::units::FiniteVector3::unit_nonzero)
                .expect("finite nonzero direction");
            let charted = *direction.to_unit_length_charted().as_raw();
            assert_eq!(
                [charted.x, charted.y, charted.z].map(f64::to_bits),
                [expected.x, expected.y, expected.z].map(f64::to_bits)
            );
        }
    }

    #[test]
    fn a_normalized_direction_keeps_the_unit_admission() {
        for value in [
            Vector3::new(3.0, 4.0, 0.0),
            Vector3::new(1.0e300, -1.0e300, 1.0e300),
            Vector3::new(1.0e-10, 3.0e-10, -2.0e-310),
            Vector3::new(f64::MAX, f64::MAX, f64::MAX),
            Vector3::new(1.0, 1.0e-310, 0.0),
        ] {
            let unit = UnitVector3::normalized(value).expect("normalizable direction");
            assert_eq!(Some(*unit.as_raw()), value.unit());
            assert_eq!(UnitVector3::new(*unit.as_raw()), Some(unit));
        }
        for value in [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0e-300, 0.0, 0.0),
            Vector3::new(f64::NAN, 1.0, 0.0),
            Vector3::new(f64::INFINITY, 0.0, 0.0),
        ] {
            assert_eq!(UnitVector3::normalized(value), None);
            assert_eq!(value.unit(), None);
        }
    }

    #[test]
    fn hypot_division_keeps_the_reader_quotient_bits() {
        for value in [
            Vector3::new(3.0, 4.0, 0.0),
            Vector3::new(1.0e300, -1.0e300, 1.0e300),
        ] {
            let length = value.norm();
            let expected = Vector3::new(value.x / length, value.y / length, value.z / length);
            let actual = UnitVector3::normalized_with_length(value)
                .map(|(direction, _)| direction)
                .expect("finite nonzero hypot direction");
            assert_eq!(
                [actual.as_raw().x, actual.as_raw().y, actual.as_raw().z].map(f64::to_bits),
                [expected.x, expected.y, expected.z].map(f64::to_bits)
            );
            assert_eq!(UnitVector3::new(*actual.as_raw()), Some(actual));
        }
        for value in [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(f64::MAX, f64::MAX, 0.0),
            Vector3::new(f64::from_bits(1), f64::from_bits(2), 0.0),
        ] {
            assert_eq!(
                UnitVector3::normalized_with_length(value).map(|(direction, _)| direction),
                None
            );
        }
    }

    #[test]
    fn normalized_with_length_keeps_component_division_bits() {
        let input = Vector3::new(3.0, -4.0, 12.0);
        let (direction, length) = UnitVector3::normalized_with_length(input).unwrap();
        assert_eq!(length.get(), input.norm());
        assert_eq!(
            UnitVector3::normalized_with_admitted_length(input, length),
            Some(direction)
        );
        assert_eq!(
            [
                direction.as_raw().x,
                direction.as_raw().y,
                direction.as_raw().z
            ]
            .map(f64::to_bits),
            [
                input.x / input.norm(),
                input.y / input.norm(),
                input.z / input.norm()
            ]
            .map(f64::to_bits)
        );
        assert_eq!(UnitVector3::new(*direction.as_raw()), Some(direction));
        assert!(UnitVector3::normalized_with_length(Vector3::new(
            f64::from_bits(1),
            f64::from_bits(1),
            0.0,
        ))
        .is_none());
    }

    #[test]
    fn planar_hypot_quotient_keeps_the_radius_bits_and_subnormal_admission() {
        let input: [f64; 2] = [3.0, -4.0];
        let (direction, length) = super::HypotDirection2::normalized_with_length(input).unwrap();
        assert_eq!(length.get(), input[0].portable_hypot(input[1]));
        assert_eq!(
            direction.get(),
            [input[0] / length.get(), input[1] / length.get()]
        );
        assert!(super::UnitVector2::new(direction.get()).is_some());
        let tiny = [f64::from_bits(1); 2];
        let (direction, length) = super::HypotDirection2::normalized_with_length(tiny).unwrap();
        assert_eq!(length.get(), f64::from_bits(1));
        assert_eq!(direction.get(), [1.0; 2]);
        assert_eq!(super::UnitVector2::new(direction.get()), None);
    }

    #[test]
    fn scalar_admission_matches_each_numeric_contract() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(FiniteReal::new(value).is_none());
            assert!(PositiveReal::new(value).is_none());
            assert!(NonNegativeReal::new(value).is_none());
        }
        for value in [-1.0, -0.0, 0.0] {
            assert!(PositiveReal::new(value).is_none());
            assert_eq!(
                FiniteReal::new(value).expect("finite").get().to_bits(),
                value.to_bits()
            );
        }
        assert!(NonNegativeReal::new(-1.0).is_none());
        for value in [-0.0, 0.0, f64::MIN_POSITIVE, f64::MAX] {
            let admitted = NonNegativeReal::new(value).expect("nonnegative");
            let wire = json::to_string(&admitted).expect("serialize");
            let decoded: NonNegativeReal = serde_json::from_str(&wire).expect("deserialize");
            assert_eq!(decoded.get().to_bits(), (value + 0.0).to_bits());
        }
        let zero: NonNegativeReal = serde_json::from_str("-0.0").expect("a zero");
        assert_eq!(zero.get().to_bits(), 0);
        assert_eq!(
            json::to_string(&FiniteReal::new(-0.0).expect("finite")).expect("serialize"),
            "0.0"
        );
        assert!(serde_json::from_str::<PositiveReal>("0").is_err());
        assert!(serde_json::from_str::<NonNegativeReal>("-1").is_err());
    }

    #[test]
    fn vectors_preserve_finite_nonunit_coordinates_and_reject_invalid_norms() {
        assert!(FiniteVector::new([f64::NAN, 0.0]).is_none());
        assert!(NonzeroVector::new([0.0, 0.0, 0.0]).is_none());
        assert!(NonzeroVector::new([f64::EPSILON, 0.0, 0.0]).is_none());
        assert!(serde_json::from_str::<NonzeroVector<3>>("[0,0,0]").is_err());
        let coordinates = [2.0, -3.0, 4.0];
        let value = NonzeroVector::new(coordinates).expect("nonzero");
        assert_eq!(
            NonzeroVector::from_finite(FiniteVector::new(coordinates).expect("finite")),
            Some(value)
        );
        assert!(NonzeroVector::from_finite(FiniteVector::new([0.0; 3]).expect("finite")).is_none());
        assert_eq!(value.0, coordinates);
        let wire = json::to_string(&value).expect("serialize");
        assert_eq!(wire, "[2.0,-3.0,4.0]");
        assert_eq!(
            serde_json::from_str::<NonzeroVector<3>>(&wire).expect("deserialize"),
            value
        );
        assert!(NonzeroVector::new([f64::MAX, 0.0, 0.0]).is_some());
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

    #[test]
    fn unit_axis_constants_and_the_identity_frame_are_the_admitted_literals() {
        use super::{OrthonormalFrame3, UnitVector3};
        use crate::math::Vector3;

        for (constant, literal) in [
            (UnitVector3::X_AXIS, Vector3::new(1.0, 0.0, 0.0)),
            (UnitVector3::Y_AXIS, Vector3::new(0.0, 1.0, 0.0)),
            (UnitVector3::Z_AXIS, Vector3::new(0.0, 0.0, 1.0)),
        ] {
            assert_eq!(UnitVector3::new(literal), Some(constant));
            assert_eq!(
                [
                    constant.as_raw().x,
                    constant.as_raw().y,
                    constant.as_raw().z
                ]
                .map(f64::to_bits),
                [literal.x, literal.y, literal.z].map(f64::to_bits)
            );
        }
        assert_eq!(
            OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)),
            Some(OrthonormalFrame3::IDENTITY)
        );
        assert_eq!(*OrthonormalFrame3::IDENTITY.axis(), UnitVector3::Z_AXIS);
        assert_eq!(
            *OrthonormalFrame3::IDENTITY.reference(),
            UnitVector3::X_AXIS
        );
    }

    #[test]
    fn planar_directions_keep_their_admission_when_turned_and_placed() {
        use super::{UnitVector2, UnitVector3};

        let scale = 1.0 + 9.9e-10;
        for value in [[0.6 * scale, -0.8 * scale], [-scale, 0.0], [0.0, scale]] {
            let planar = UnitVector2::new(value).expect("planar direction inside the band");
            for turned in [planar, planar.quarter_turn(), planar.reverse_quarter_turn()] {
                let [first, second] = turned.get();
                let length = first.portable_hypot(second);
                assert_eq!(
                    length.to_bits(),
                    value[0].portable_hypot(value[1]).to_bits()
                );
                for placed in [
                    UnitVector3::in_xy_plane(turned),
                    UnitVector3::in_xz_plane(turned),
                ] {
                    assert_eq!(placed.as_raw().norm().to_bits(), length.to_bits());
                    assert_eq!(UnitVector3::new(*placed.as_raw()), Some(placed));
                }
            }
        }
        let [first, second] = UnitVector2::new([0.6, -0.8])
            .expect("unit planar direction")
            .quarter_turn()
            .get();
        assert_eq!([first, second], [0.8, 0.6]);
        let placed = UnitVector3::in_xz_plane(UnitVector2::new([0.6, 0.8]).expect("unit"));
        assert_eq!(
            [placed.as_raw().x, placed.as_raw().y, placed.as_raw().z].map(f64::to_bits),
            [0.6_f64, 0.0, 0.8].map(f64::to_bits)
        );
        for rejected in [
            [1.0 + 2.0e-9, 0.0],
            [f64::NAN, 0.0],
            [f64::INFINITY, 0.0],
            [0.0, 0.0],
        ] {
            assert!(UnitVector2::new(rejected).is_none());
        }
    }

    #[test]
    fn planar_frames_are_admitted_and_perpendicular_by_construction() {
        use super::{OrthonormalFrame3, UnitVector2, UnitVector3};
        use crate::math::Vector3;

        let bits = |value: &Vector3| [value.x, value.y, value.z].map(f64::to_bits);
        let scale = 1.0 + 9.9e-10;
        for value in [
            [0.6 * scale, -0.8 * scale],
            [-scale, 0.0],
            [0.0, scale],
            [0.28, 0.96],
        ] {
            let planar = UnitVector2::new(value).expect("planar direction inside the band");
            let [first, second] = planar.get();
            let xy = OrthonormalFrame3::in_xy_plane(planar);
            assert_eq!(
                bits(xy.axis().as_raw()),
                [first, second, 0.0].map(f64::to_bits)
            );
            assert_eq!(
                bits(xy.reference().as_raw()),
                [-second, first, 0.0].map(f64::to_bits)
            );
            let about_y = OrthonormalFrame3::about_y_axis(planar);
            assert_eq!(*about_y.axis(), UnitVector3::Y_AXIS);
            assert_eq!(
                bits(about_y.reference().as_raw()),
                [first, 0.0, second].map(f64::to_bits)
            );
            for frame in [xy, about_y] {
                assert_eq!(frame.axis().as_raw().dot(*frame.reference().as_raw()), 0.0);
                assert_eq!(
                    OrthonormalFrame3::new(*frame.axis().as_raw(), *frame.reference().as_raw()),
                    Some(frame)
                );
            }
        }
        assert_eq!(
            OrthonormalFrame3::new(Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)),
            Some(OrthonormalFrame3::X_AXIS_Y_REFERENCE)
        );
    }

    #[test]
    fn derived_reference_keeps_the_existing_bits_and_unit_measure() {
        for axis in [
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
            UnitVector3::Z_AXIS,
            UnitVector3::new(Vector3::new(0.6, 0.8, 0.0)).expect("unit axis"),
        ] {
            let expected = crate::geometry::derive_reference_direction(*axis.as_raw());
            let actual = axis.derived_reference();
            assert_eq!(
                [actual.as_raw().x, actual.as_raw().y, actual.as_raw().z].map(f64::to_bits),
                [expected.x, expected.y, expected.z].map(f64::to_bits)
            );
            assert_eq!(UnitVector3::new(expected), Some(actual));
        }
    }

    #[test]
    fn frames_from_admitted_units_check_only_perpendicularity() {
        use super::{OrthonormalFrame3, UnitVector3};
        use crate::math::Vector3;

        assert_eq!(
            OrthonormalFrame3::from_units(UnitVector3::Z_AXIS, UnitVector3::X_AXIS),
            Some(OrthonormalFrame3::IDENTITY)
        );
        assert!(OrthonormalFrame3::from_units(UnitVector3::X_AXIS, UnitVector3::X_AXIS).is_none());
        for (tilt, admitted) in [(5.0e-10, true), (2.0e-9, false)] {
            let reference = Vector3::new(tilt, 0.0, 1.0).unit().expect("nonzero");
            let reference = UnitVector3::new(reference).expect("unit reference");
            let frame = OrthonormalFrame3::from_units(UnitVector3::X_AXIS, reference);
            assert_eq!(frame.is_some(), admitted);
            assert_eq!(
                frame,
                OrthonormalFrame3::new(Vector3::new(1.0, 0.0, 0.0), *reference.as_raw())
            );
        }
    }

    #[test]
    fn right_handed_frames_admit_the_cross_product_band_and_hold_perpendicular_directions() {
        use super::{OrthonormalFrame3, UnitVector3};
        use crate::math::Vector3;

        let unit = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).expect("unit");
        let frame = OrthonormalFrame3::right_handed(
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        );
        assert_eq!(frame, Some(OrthonormalFrame3::IDENTITY));
        assert!(OrthonormalFrame3::right_handed(
            UnitVector3::Z_AXIS.reversed(),
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .is_none());
        let tilted = unit(1.0, 0.0, 2.0e-12);
        assert!(
            OrthonormalFrame3::right_handed(UnitVector3::Z_AXIS, tilted, UnitVector3::Y_AXIS)
                .is_none()
        );
        // The cross product is +z exactly, but the reference and the binormal
        // are not perpendicular to 1e-12.
        let skewed = unit(2.0e-12, 1.0, 0.0);
        assert_eq!(
            UnitVector3::X_AXIS.as_raw().cross(*skewed.as_raw()),
            Vector3::new(0.0, 0.0, 1.0)
        );
        assert!(
            OrthonormalFrame3::right_handed(UnitVector3::Z_AXIS, UnitVector3::X_AXIS, skewed)
                .is_none()
        );

        for axis in [unit(0.0, 1.0e-12, 1.0), unit(1.0e-12, 1.0e-12, 1.0)] {
            let frame =
                OrthonormalFrame3::right_handed(axis, UnitVector3::X_AXIS, UnitVector3::Y_AXIS)
                    .expect("each cross-product component is within 1e-12 of the axis");
            assert_eq!(
                (*frame.axis(), *frame.reference()),
                (axis, UnitVector3::X_AXIS)
            );
            assert_eq!(
                OrthonormalFrame3::from_units(axis, UnitVector3::X_AXIS),
                Some(frame)
            );
        }
        assert!(OrthonormalFrame3::right_handed(
            unit(2.0e-12, 0.0, 1.0),
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .is_none());

        let long = 1.0 + 4.0e-13;
        let binormal = unit(0.0, long, 0.0);
        let axis = unit(0.0, 1.0e-12, long);
        let frame = OrthonormalFrame3::right_handed(axis, UnitVector3::X_AXIS, binormal)
            .expect("the cross product is within the band");
        assert!(binormal.as_raw().dot(*axis.as_raw()).abs() > 1.0e-12);
        assert!(frame.axis().as_raw().dot(*frame.reference().as_raw()).abs() <= 2.0e-12);
    }

    #[test]
    fn euclidean_right_handed_frames_admit_the_distance_band_and_hold_perpendicular_directions() {
        use super::{OrthonormalFrame3, UnitVector3};
        use crate::math::Vector3;

        let unit = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).expect("unit");
        assert_eq!(
            OrthonormalFrame3::right_handed_euclidean(
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
                UnitVector3::Y_AXIS,
            ),
            Some(OrthonormalFrame3::IDENTITY)
        );
        assert!(OrthonormalFrame3::right_handed_euclidean(
            UnitVector3::Z_AXIS.reversed(),
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .is_none());
        // The cross product is +z exactly, but the reference and the binormal
        // are not perpendicular to 1e-12.
        let skewed = unit(2.0e-12, 1.0, 0.0);
        assert!(OrthonormalFrame3::right_handed_euclidean(
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
            skewed
        )
        .is_none());

        // One component 1.5e-12 from the cross product: the componentwise
        // route refuses it and the euclidean route admits it.
        let axis = unit(0.0, 1.5e-12, 1.0);
        assert!(
            OrthonormalFrame3::right_handed(axis, UnitVector3::X_AXIS, UnitVector3::Y_AXIS)
                .is_none()
        );
        let frame = OrthonormalFrame3::right_handed_euclidean(
            axis,
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .expect("the cross product is within 2e-12 of the axis");
        assert_eq!(
            (*frame.axis(), *frame.reference()),
            (axis, UnitVector3::X_AXIS)
        );
        assert_eq!(
            OrthonormalFrame3::from_units(axis, UnitVector3::X_AXIS),
            Some(frame)
        );
        // Two components 1.5e-12 from the cross product: the distance is
        // about 2.1e-12.
        assert!(OrthonormalFrame3::right_handed_euclidean(
            unit(1.5e-12, 1.5e-12, 1.0),
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .is_none());
    }

    #[test]
    fn completed_frames_take_the_unit_cross_product_of_perpendicular_directions() {
        use super::{OrthonormalFrame3, UnitVector3};
        use crate::math::Vector3;

        let unit = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).expect("unit");
        assert_eq!(
            OrthonormalFrame3::completing(UnitVector3::X_AXIS, UnitVector3::Y_AXIS),
            Some(OrthonormalFrame3::IDENTITY)
        );
        let (cosine, sine) = (0.696_706_709_347_165_3_f64, 0.717_356_090_899_522_8_f64);
        let reference = unit(cosine, -sine, 0.0);
        let transverse = unit(sine, cosine, -0.0);
        let frame = OrthonormalFrame3::completing(reference, transverse)
            .expect("perpendicular unit directions");
        assert_eq!(*frame.reference(), reference);
        let axis = frame.axis().as_raw();
        assert!((axis.norm() - 1.0).abs() <= 4.0 * f64::EPSILON);
        assert!(axis.dot(*reference.as_raw()).abs() <= 4.0 * f64::EPSILON);
        assert!((axis.z - 1.0).abs() <= 4.0 * f64::EPSILON);
        assert_eq!(
            OrthonormalFrame3::from_units(*frame.axis(), reference),
            Some(frame)
        );

        for (skew, admitted) in [(1.0e-12, true), (2.0e-12, false)] {
            let transverse = unit(skew, 1.0, 0.0);
            assert_eq!(
                OrthonormalFrame3::completing(UnitVector3::X_AXIS, transverse).is_some(),
                admitted
            );
        }
    }

    #[test]
    fn a_direction_normalized_by_its_largest_component_keeps_the_unit_admission() {
        let divided = |value: Vector3| {
            let largest = value.x.abs().max(value.y.abs()).max(value.z.abs());
            let scaled = [value.x / largest, value.y / largest, value.z / largest];
            let length = scaled[0]
                .portable_hypot(scaled[1])
                .portable_hypot(scaled[2]);
            Vector3::new(scaled[0] / length, scaled[1] / length, scaled[2] / length)
        };
        for value in [
            Vector3::new(3.0, 4.0, 0.0),
            Vector3::new(-2.0, 0.5, 7.0),
            Vector3::new(1.0e300, -1.0e300, 1.0e300),
            Vector3::new(1.0e-10, 3.0e-10, -2.0e-310),
            Vector3::new(f64::MAX, f64::MAX, f64::MAX),
            Vector3::new(1.0e-300, 0.0, 0.0),
        ] {
            let unit = UnitVector3::normalized_by_largest_component(value)
                .expect("finite nonzero direction");
            assert_eq!(*unit.as_raw(), divided(value));
            assert_eq!(UnitVector3::new(*unit.as_raw()), Some(unit));
            assert_eq!(
                *unit.recharted_by_largest_component().as_raw(),
                divided(*unit.as_raw())
            );
        }
        for value in [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(-0.0, 0.0, -0.0),
            Vector3::new(f64::NAN, 1.0, 0.0),
            Vector3::new(1.0, f64::INFINITY, 0.0),
        ] {
            assert_eq!(UnitVector3::normalized_by_largest_component(value), None);
        }
    }

    #[test]
    fn reciprocal_normalization_keeps_small_finite_directions_and_rejects_overflow() {
        for value in [
            Vector3::new(3.0, 4.0, 0.0),
            Vector3::new(1.0e-16, 0.0, 0.0),
            Vector3::new(1.0e-300, 0.0, 0.0),
        ] {
            let expected = value.scale(1.0 / value.norm());
            let unit = UnitVector3::normalized_by_reciprocal(value).expect("finite unit result");
            assert_eq!(*unit.as_raw(), expected);
        }
        for value in [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(f64::INFINITY, 1.0, 0.0),
            Vector3::new(1.0e-320, 0.0, 0.0),
        ] {
            assert_eq!(UnitVector3::normalized_by_reciprocal(value), None);
        }
    }

    #[test]
    fn reciprocal_rechart_keeps_component_bits_without_new_admission() {
        let source = Vector3::new(3.0, 4.0, 5.0);
        let admitted = UnitVector3::normalized_by_reciprocal(source).unwrap();
        let raw = *admitted.as_raw();
        let largest = raw.x.abs().max(raw.y.abs()).max(raw.z.abs());
        let scaled = Vector3::new(raw.x / largest, raw.y / largest, raw.z / largest);
        let expected = scaled.scale(1.0 / scaled.norm());
        assert_eq!(*admitted.recharted_by_reciprocal().as_raw(), expected);
    }

    #[test]
    fn square_sum_division_normalization_keeps_feature_axis_bits() {
        let value = Vector3::new(3.0, 4.0, 0.0);
        let length = (value.x * value.x + value.y * value.y + value.z * value.z).sqrt();
        assert_eq!(
            UnitVector3::normalized_by_square_sum_division(value)
                .expect("finite axis")
                .as_raw(),
            &Vector3::new(value.x / length, value.y / length, value.z / length)
        );
        assert!(
            UnitVector3::normalized_by_square_sum_division(Vector3::new(0.0, 0.0, 0.0)).is_none()
        );
        // The square of 3e-161 is subnormal and loses precision, so the
        // square-sum length is short and the quotient is not a unit vector.
        assert!(
            UnitVector3::normalized_by_square_sum_division(Vector3::new(3.0e-161, 0.0, 0.0))
                .is_none()
        );
    }

    #[test]
    fn hypot_division_normalization_preserves_subnormal_line_directions() {
        for value in [
            Vector3::new(3.0, 4.0, 0.0),
            Vector3::new(1.0e-320, 0.0, 0.0),
        ] {
            let length = value.norm();
            let expected = Vector3::new(value.x / length, value.y / length, value.z / length);
            let unit = UnitVector3::normalized_with_length(value)
                .map(|(direction, _)| direction)
                .expect("finite nonzero direction");
            assert_eq!(*unit.as_raw(), expected);
        }
        assert_eq!(
            UnitVector3::normalized_with_length(Vector3::new(0.0, 0.0, 0.0))
                .map(|(direction, _)| direction),
            None
        );
    }

    #[test]
    fn square_sum_admission_normalizes_with_the_source_divisions() {
        let value = Vector3::new(0.6, 0.8, 0.0);
        let admitted = SumSquaresUnitVector3::new(value).expect("source unit direction");
        let length = (value.x * value.x + value.y * value.y + value.z * value.z).sqrt();
        let expected = Vector3::new(value.x / length, value.y / length, value.z / length);
        assert_eq!(*admitted.normalized().as_raw(), expected);
        assert!(SumSquaresUnitVector3::new(Vector3::new(2.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn norm_division_normalization_preserves_component_bits_and_refusals() {
        for value in [
            Vector3::new(3.0, 4.0, 0.0),
            Vector3::new(1.0e-300, -2.0e-300, 0.0),
        ] {
            let length = value.norm();
            let expected = Vector3::new(value.x / length, value.y / length, value.z / length);
            let (actual, _) = UnitVector3::normalized_with_length(value).expect("finite direction");
            assert_eq!(actual.as_raw().x.to_bits(), expected.x.to_bits());
            assert_eq!(actual.as_raw().y.to_bits(), expected.y.to_bits());
            assert_eq!(actual.as_raw().z.to_bits(), expected.z.to_bits());
        }
        for value in [
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(f64::INFINITY, 1.0, 0.0),
            Vector3::new(f64::NAN, 1.0, 0.0),
            // The norm of two smallest subnormals rounds to one of them, so the
            // quotients are (1, 1, 0), which is not a unit vector.
            Vector3::new(f64::from_bits(1), f64::from_bits(1), 0.0),
        ] {
            assert_eq!(UnitVector3::normalized_with_length(value), None);
        }
    }

    #[test]
    fn nonzero_finite_vector_normalization_preserves_binade_components() {
        let value = crate::units::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0e-310))
            .expect("finite vector");
        let expected = value.unit_nonzero().expect("nonzero vector");
        let actual = UnitVector3::normalized_nonzero(value).expect("nonzero vector");
        assert_eq!(actual.as_raw().x.to_bits(), expected.x.to_bits());
        assert_eq!(actual.as_raw().y.to_bits(), expected.y.to_bits());
        assert_eq!(actual.as_raw().z.to_bits(), expected.z.to_bits());
        let zero =
            crate::units::FiniteVector3::new(Vector3::new(0.0, 0.0, 0.0)).expect("finite vector");
        assert_eq!(UnitVector3::normalized_nonzero(zero), None);
    }

    #[test]
    fn right_handed_frames_within_1e12_admit_half_the_euclidean_band() {
        use super::OrthonormalFrame3;

        let unit = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).expect("unit");
        assert_eq!(
            OrthonormalFrame3::right_handed_euclidean_1e12(
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS,
                UnitVector3::Y_AXIS,
            ),
            Some(OrthonormalFrame3::IDENTITY)
        );
        assert!(OrthonormalFrame3::right_handed_euclidean_1e12(
            UnitVector3::Z_AXIS.reversed(),
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .is_none());
        let skewed = unit(2.0e-12, 1.0, 0.0);
        assert!(OrthonormalFrame3::right_handed_euclidean_1e12(
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
            skewed
        )
        .is_none());

        // One component 0.9e-12 from the cross product is inside the band.
        let near = unit(0.0, 0.9e-12, 1.0);
        let frame = OrthonormalFrame3::right_handed_euclidean_1e12(
            near,
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS,
        )
        .expect("the cross product is within 1e-12 of the axis");
        assert_eq!(
            (*frame.axis(), *frame.reference()),
            (near, UnitVector3::X_AXIS)
        );
        assert_eq!(
            OrthonormalFrame3::from_units(near, UnitVector3::X_AXIS),
            Some(frame)
        );
        // One component 1.5e-12 from the cross product: the 2e-12 route
        // admits it and this route refuses it.
        let far = unit(0.0, 1.5e-12, 1.0);
        assert!(OrthonormalFrame3::right_handed_euclidean(
            far,
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS
        )
        .is_some());
        assert!(OrthonormalFrame3::right_handed_euclidean_1e12(
            far,
            UnitVector3::X_AXIS,
            UnitVector3::Y_AXIS
        )
        .is_none());
    }

    #[test]
    fn frames_completed_by_the_largest_component_normalize_the_cross_product() {
        use super::OrthonormalFrame3;

        let unit = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).expect("unit");
        assert_eq!(
            OrthonormalFrame3::completing_by_largest_component(
                UnitVector3::X_AXIS,
                UnitVector3::Y_AXIS
            ),
            Some(OrthonormalFrame3::IDENTITY)
        );
        let (cosine, sine) = (0.696_706_709_347_165_3_f64, 0.717_356_090_899_522_8_f64);
        let reference = unit(cosine, -sine, 0.0);
        let transverse = unit(sine * 0.6, cosine * 0.6, 0.8);
        let frame = OrthonormalFrame3::completing_by_largest_component(reference, transverse)
            .expect("perpendicular unit directions");
        assert_eq!(*frame.reference(), reference);
        assert_eq!(
            Some(*frame.axis()),
            UnitVector3::normalized_by_largest_component(
                reference.as_raw().cross(*transverse.as_raw())
            )
        );
        assert!(frame.axis().as_raw().dot(*reference.as_raw()).abs() <= 4.0 * f64::EPSILON);
        assert_eq!(
            OrthonormalFrame3::from_units(*frame.axis(), reference),
            Some(frame)
        );

        for (skew, admitted) in [(1.0e-12, true), (2.0e-12, false)] {
            let transverse = unit(skew, 1.0, 0.0);
            assert_eq!(
                OrthonormalFrame3::completing_by_largest_component(UnitVector3::X_AXIS, transverse)
                    .is_some(),
                admitted
            );
        }
    }

    #[test]
    fn a_frame_binormal_is_the_unit_cross_product_of_its_directions() {
        use super::OrthonormalFrame3;

        assert_eq!(OrthonormalFrame3::IDENTITY.binormal(), UnitVector3::Y_AXIS);
        let (cosine, sine) = (0.696_706_709_347_165_3_f64, 0.717_356_090_899_522_8_f64);
        let axis = UnitVector3::new(Vector3::new(sine * 0.6, cosine * 0.6, 0.8)).expect("unit");
        let reference = UnitVector3::new(Vector3::new(cosine, -sine, 0.0)).expect("unit");
        let frame = OrthonormalFrame3::from_units(axis, reference).expect("perpendicular");
        let binormal = frame.binormal();
        let cross = axis.as_raw().cross(*reference.as_raw());
        assert_eq!(
            *binormal.as_raw(),
            Vector3::new(
                cross.x / cross.norm(),
                cross.y / cross.norm(),
                cross.z / cross.norm()
            )
        );
        assert_eq!(UnitVector3::new(*binormal.as_raw()), Some(binormal));
        assert!(binormal.as_raw().dot(*axis.as_raw()).abs() <= 4.0 * f64::EPSILON);
        assert!(binormal.as_raw().dot(*reference.as_raw()).abs() <= 4.0 * f64::EPSILON);
        // A frame at the 1e-9 perpendicularity limit of from_units.
        let skewed = UnitVector3::new(Vector3::new(1.0e-9, 1.0, 0.0)).expect("unit");
        let binormal = OrthonormalFrame3::from_units(UnitVector3::X_AXIS, skewed)
            .expect("perpendicular to 1e-9")
            .binormal();
        assert_eq!(UnitVector3::new(*binormal.as_raw()), Some(binormal));
    }

    #[test]
    fn increasing_intervals_and_unit_directions_carry_into_finite_vectors() {
        use crate::topology::IncreasingParameterInterval;

        let interval = IncreasingParameterInterval::new([-2.0, 0.5]).expect("increasing");
        assert_eq!(FiniteVector::<2>::from(interval).get(), [-2.0, 0.5]);
        let direction = UnitVector3::new(Vector3::new(0.0, -0.6, 0.8)).expect("unit");
        assert_eq!(
            FiniteVector3::from(direction),
            FiniteVector3::new(Vector3::new(0.0, -0.6, 0.8)).expect("finite")
        );
    }

    #[test]
    fn horizontal_normal_frames_hold_the_reference_and_the_unit_normal_below_it() {
        use super::{OrthonormalFrame3, UnitVector3};
        use crate::math::Vector3;

        let unit = |x: f64, y: f64, z: f64| UnitVector3::new(Vector3::new(x, y, z)).expect("unit");
        let reference = unit(-0.500_000_000_000_000_2, -0.866_025_403_784_438_7, -0.0);
        let frame =
            OrthonormalFrame3::about_horizontal_normal(reference).expect("a horizontal reference");
        assert_eq!(*frame.reference(), reference);
        assert_eq!(
            *frame.axis().as_raw(),
            reference
                .as_raw()
                .cross(Vector3::new(0.0, 0.0, 1.0))
                .unit()
                .expect("nonzero cross product")
        );
        assert_eq!(
            OrthonormalFrame3::from_units(*frame.axis(), reference),
            Some(frame)
        );
        let tilted = unit(1.0, 0.0, 1.0e-9);
        let frame = OrthonormalFrame3::about_horizontal_normal(tilted).expect("nearly horizontal");
        assert_eq!(frame.axis().as_raw(), &Vector3::new(0.0, -1.0, 0.0));
        assert!(OrthonormalFrame3::about_horizontal_normal(UnitVector3::Z_AXIS).is_none());
    }

    #[test]
    fn the_document_tolerance_defaults_are_values_their_own_admission_accepts() {
        use crate::scalar::{PositiveAngle, PositiveLength};

        let Tolerances { linear, angular } = Tolerances::default();
        assert_eq!(linear.get(), 1.0e-6);
        assert_eq!(angular.get(), 1.0e-10);
        assert_eq!(PositiveLength::new(linear.get()), Some(linear));
        assert_eq!(PositiveAngle::new(angular.get()), Some(angular));
    }
}

mod identity_rewrite;
