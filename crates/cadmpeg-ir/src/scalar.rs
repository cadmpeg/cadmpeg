// SPDX-License-Identifier: Apache-2.0
//! Checked finite scalar domains.
//!
//! Subset conversions preserve values. Restricting a domain requires `TryFrom`:
//!
//! ```
//! use cadmpeg_ir::scalar::{Length, NonNegativeLength, NonZeroLength, PositiveLength};
//! let positive = PositiveLength::new(2.0).unwrap();
//! let nonzero = NonZeroLength::from(positive);
//! let length = Length::from(nonzero);
//! assert_eq!(PositiveLength::try_from(length).unwrap(), positive);
//! assert_eq!(Length::from(length), length);
//! let identity: Result<Length, std::convert::Infallible> = Length::try_from(length);
//! let widening: Result<Length, std::convert::Infallible> = Length::try_from(positive);
//! assert_eq!(identity.unwrap(), widening.unwrap());
//! assert_eq!(NonNegativeLength::from(positive).get(), 2.0);
//! ```
//!
//! A signed nonzero length cannot become positive without a check:
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength};
//! let _: PositiveLength = NonZeroLength::new(-2.0).unwrap().into();
//! ```
//!
//! A finite angle or real cannot become positive without a check either:
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{Angle, PositiveAngle};
//! let _: PositiveAngle = Angle::ZERO.into();
//! ```
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
//! let _: PositiveReal = FiniteReal::new(-1.0).unwrap().into();
//! ```
//!
//! Overlapping domains have no infallible conversion in either direction:
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{NonNegativeLength, NonZeroLength};
//! let _: NonNegativeLength = NonZeroLength::new(-2.0).unwrap().into();
//! ```
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{NonNegativeLength, NonZeroLength};
//! let _: NonZeroLength = NonNegativeLength::new(0.0).unwrap().into();
//! ```
//!
//! Equal numerical restrictions do not permit conversions between quantity families:
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{PositiveAngle, PositiveLength};
//! let _: PositiveAngle = PositiveLength::new(2.0).unwrap().into();
//! ```
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
//! let _: PositiveReal = PositiveLength::new(2.0).unwrap().into();
//! ```
//!
//! A dimensionless value takes a quantity family only through a named assignment
//! that its caller's context justifies:
//!
//! ```compile_fail
//! use cadmpeg_ir::scalar::{FiniteReal, Length};
//! let _: Length = FiniteReal::ZERO.into();
//! ```
//!
//! ```
//! use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
//! let value = FiniteReal::new(-2.5).unwrap();
//! assert_eq!(Length::from_assigned_real(value).get(), -2.5);
//! assert_eq!(Angle::from_assigned_real(value).get(), -2.5);
//! ```

pub mod arithmetic;
mod intervals;
mod products;
#[doc(hidden)]
pub mod sum;
mod vectors;

pub use arithmetic::{
    interpolate, multiply_divide, parameter_fraction, parameter_in_domain, power_of_two_bound,
    product_quotient, reflect_parameter, reflected_knots, scale_power_of_two, scaled_sinh_cosh,
    wrap_parameter,
};
pub use intervals::{
    DirectedParameterRange, IncreasingParameterInterval, ParameterInterval, ParameterRangeError,
};
pub(crate) use vectors::checked_feature_geometry;
pub use vectors::{
    reference, DirectionAboveEpsilon, FinitePoint2, FinitePoint3, FiniteVector, FiniteVector3,
    HypotDirection2, NondegenerateImageBounds, NonzeroPoint2, NonzeroVector, NonzeroVector3,
    OrthogonalPlaneFrame, OrthonormalFrame3, PerpendicularUnitPlaneFrame,
    RightHandedUnitCoordinateFrame, SumSquaresUnitVector3, UnitVector2, UnitVector3,
};

use crate::math::portable::Portable;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A finite IEEE-754 binary32 value in its source precision.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct FiniteBinary32(#[serde(serialize_with = "crate::math::serialize_one_zero")] f32);

impl crate::one_zero::OneZero for FiniteBinary32 {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.0);
    }
}

impl FiniteBinary32 {
    /// Zero in source precision.
    pub const ZERO: Self = Self(0.0);
    /// One in source precision.
    pub const ONE: Self = Self(1.0);

    /// Admit a finite binary32 value.
    #[must_use]
    pub fn new(value: f32) -> Option<Self> {
        value.is_finite().then_some(Self(value))
    }

    /// Return the admitted value in its source precision.
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

impl<'de> Deserialize<'de> for FiniteBinary32 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        cadmpeg_core::absent_key::deserialize_validated(
            deserializer,
            |v: f32| Self::new(v + 0.0),
            "FiniteBinary32 must be finite",
        )
    }
}

impl TryFrom<f32> for FiniteBinary32 {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("FiniteBinary32 must be finite")
    }
}

impl From<FiniteBinary32> for f32 {
    fn from(value: FiniteBinary32) -> Self {
        value.get()
    }
}

impl From<FiniteBinary32> for FiniteReal {
    fn from(value: FiniteBinary32) -> Self {
        Self(f64::from(value.get()))
    }
}

/// A finite binary32 fraction in the closed unit interval.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(transparent)]
pub struct UnitBinary32(#[serde(serialize_with = "crate::math::serialize_one_zero")] f32);

impl crate::one_zero::OneZero for UnitBinary32 {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.0);
    }
}

impl UnitBinary32 {
    /// Admit a binary32 fraction in the closed unit interval.
    #[must_use]
    pub fn new(value: f32) -> Option<Self> {
        (0.0..=1.0).contains(&value).then_some(Self(value))
    }

    /// Return the admitted value in its source precision.
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

impl From<UnitBinary32> for Fraction {
    fn from(value: UnitBinary32) -> Self {
        Self(f64::from(value.get()))
    }
}

impl Fraction {
    /// The fraction of 255 that an eight-bit channel value states.
    #[must_use]
    pub fn from_byte(value: u8) -> Self {
        Self(f64::from(value) / 255.0)
    }

    /// The eight-bit channel value nearest to this fraction of 255.
    #[must_use]
    pub fn to_byte(self) -> u8 {
        cadmpeg_core::convert::unit_f64_to_u8(self.0)
    }

    /// One minus this fraction.
    #[must_use]
    pub fn complement(self) -> Self {
        Self(1.0 - self.0)
    }
}

impl<'de> Deserialize<'de> for UnitBinary32 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        cadmpeg_core::absent_key::deserialize_validated(
            deserializer,
            |v: f32| Self::new(v + 0.0),
            "UnitBinary32 must be in [0, 1]",
        )
    }
}

impl TryFrom<f32> for UnitBinary32 {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("UnitBinary32 must be in [0, 1]")
    }
}

impl From<UnitBinary32> for f32 {
    fn from(value: UnitBinary32) -> Self {
        value.get()
    }
}

/// A positive value in a native signed 64-bit integer lane.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "i64", into = "i64")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct PositiveI64(i64);

one_zero_wrapper!(PositiveI64);

impl PositiveI64 {
    /// Admit a positive signed 64-bit integer.
    pub const fn new(value: i64) -> Option<Self> {
        if value > 0 {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Return the signed 64-bit integer.
    pub const fn get(&self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for PositiveI64 {
    type Error = String;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value).ok_or_else(|| format!("PositiveI64 must be positive, got {value}"))
    }
}

impl From<PositiveI64> for i64 {
    fn from(value: PositiveI64) -> Self {
        value.get()
    }
}

macro_rules! checked_scalar {
    ($(#[$attribute:meta])* $name:ident, $value:ident, $condition:expr, $error:literal) => {
        $(#[$attribute])*
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, cadmpeg_derive::StructuralOrd)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[serde(transparent)]
        pub struct $name(#[serde(serialize_with = "crate::math::serialize_one_zero")] f64);
        rewrite_scalar!($name);
        impl crate::one_zero::OneZero for $name {
            fn one_zero(&mut self) {
                crate::one_zero::OneZero::one_zero(&mut self.0);
            }
        }

        impl $name {
            /// Admits a value within the scalar's domain.
            pub const fn new($value: f64) -> Option<Self> {
                if $value.is_finite() && $condition { Some(Self($value)) } else { None }
            }

            /// Returns the scalar value.
            pub const fn get(self) -> f64 {
                self.0
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where D: serde::Deserializer<'de>,
            {
                cadmpeg_core::absent_key::deserialize_validated(
                    deserializer,
                    |value: f64| Self::new(value + 0.0),
                    $error,
                )
            }
        }

        impl TryFrom<f64> for $name {
            type Error = &'static str;

            fn try_from(value: f64) -> Result<Self, Self::Error> {
                Self::new(value).ok_or($error)
            }
        }

        impl From<$name> for f64 {
            fn from(value: $name) -> Self { value.get() }
        }
    };
}

checked_scalar!(
    /// A finite length in canonical millimeters.
    Length, value, true, "Length must be finite"
);
checked_scalar!(
    /// A finite signed angle in canonical radians.
    #[derive(Default)]
    Angle, value, true, "Angle must be finite"
);
checked_scalar!(
    /// A positive finite length in canonical millimeters.
    PositiveLength, value, value > 0.0, "PositiveLength must be positive and finite"
);
checked_scalar!(
    /// A finite nonzero signed length in canonical millimeters.
    NonZeroLength, value, value != 0.0, "NonZeroLength must be finite and nonzero"
);
checked_scalar!(
    /// A nonnegative finite length in canonical millimeters.
    NonNegativeLength, value, value >= 0.0, "NonNegativeLength must be nonnegative and finite"
);
checked_scalar!(
    /// A finite angle strictly between negative and positive half-pi radians.
    SlopeAngle, value, value.abs() < std::f64::consts::FRAC_PI_2,
    "SlopeAngle must be finite and strictly between -pi/2 and pi/2"
);
checked_scalar!(
    /// A finite angle strictly between zero and pi radians.
    InteriorAngle, value, value > 0.0 && value < std::f64::consts::PI,
    "InteriorAngle must be finite and strictly between zero and pi"
);
checked_scalar!(
    /// A positive finite angle in canonical radians.
    PositiveAngle, value, value > 0.0, "PositiveAngle must be positive and finite"
);
checked_scalar!(
    /// A finite nonzero signed angle in canonical radians.
    NonZeroAngle, value, value != 0.0, "NonZeroAngle must be finite and nonzero"
);
checked_scalar!(
    /// A finite dimensionless scalar.
    FiniteReal, value, true, "FiniteReal must be finite"
);

impl FiniteReal {
    /// Negative one in a finite scalar lane.
    pub const NEG_ONE: Self = Self(-1.0);
}
checked_scalar!(
    /// A positive finite dimensionless scalar.
    PositiveReal, value, value > 0.0, "PositiveReal must be positive and finite"
);
checked_scalar!(
    /// A nonnegative finite dimensionless scalar.
    NonNegativeReal, value, value >= 0.0, "NonNegativeReal must be nonnegative and finite"
);

checked_scalar!(
    /// A finite nonzero signed dimensionless scalar.
    NonZeroReal, value, value != 0.0, "NonZeroReal must be finite and nonzero"
);
checked_scalar!(
    /// A finite fraction in the closed interval from zero to one.
    Fraction, value, value >= 0.0 && value <= 1.0, "Fraction must be between zero and one"
);
checked_scalar!(
    /// A finite dimensionless scale of at least one. The product of a nonzero
    /// value and this scale has a magnitude not below the value's, so it is
    /// not zero.
    Magnification, value, value >= 1.0, "Magnification must be finite and at least one"
);

impl Length {
    /// Zero in canonical units.
    pub const ZERO: Self = Self(0.0);
}

impl Fraction {
    /// The start of a chain or a range.
    pub const ZERO: Self = Self(0.0);
    /// The end of a chain or a range.
    pub const ONE: Self = Self(1.0);
}

impl Angle {
    /// One full turn in radians.
    pub const FULL_TURN: Self = Self(std::f64::consts::TAU);
    /// One quarter turn in radians.
    pub const QUARTER_TURN: Self = Self(std::f64::consts::FRAC_PI_2);
    /// One half turn in radians.
    pub const HALF_TURN: Self = Self(std::f64::consts::PI);
    /// Three quarter turns in radians.
    pub const THREE_QUARTER_TURN: Self = Self(3.0 * std::f64::consts::FRAC_PI_2);
    /// Zero in canonical units.
    pub const ZERO: Self = Self(0.0);
}

impl NonNegativeLength {
    /// Zero in canonical units.
    pub const ZERO: Self = Self(0.0);

    /// Assign a finite scalar to the length family if it is nonnegative.
    #[must_use]
    pub const fn from_finite_assigned_real(value: FiniteReal) -> Option<Self> {
        if value.get() >= 0.0 {
            Some(Self(value.get()))
        } else {
            None
        }
    }

    /// Assign the length family to a dimensionless nonnegative value in
    /// canonical millimeters.
    ///
    /// The caller calls this route only where its own context states that
    /// the value is a length, for example a tolerance that bounds model-space
    /// distances. Both domains admit every finite nonnegative value, so the
    /// assignment keeps the value and cannot refuse.
    #[must_use]
    pub const fn from_assigned_real(value: NonNegativeReal) -> Self {
        Self(value.0)
    }

    /// The length times `scale`.
    ///
    /// A positive scale keeps the sign of a nonnegative value: zero stays
    /// zero, and rounding does not change a sign. The product is refused only
    /// when it overflows.
    #[must_use]
    pub fn scaled(self, scale: PositiveReal) -> Option<Self> {
        let value = self.0 * scale.0;
        value.is_finite().then_some(Self(value))
    }
}

impl PositiveReal {
    /// Unit scalar value.
    pub const ONE: Self = Self(1.0);

    /// Assign a positive length to a dimensionless positive value.
    /// The caller supplies the quantity meaning; both domains admit the same bits.
    #[must_use]
    pub const fn from_assigned_length(value: PositiveLength) -> Self {
        Self(value.0)
    }

    /// Admit a finite scalar as positive. Only its sign remains to check.
    #[must_use]
    pub const fn from_finite(value: FiniteReal) -> Option<Self> {
        if value.get() > 0.0 {
            Some(Self(value.get()))
        } else {
            None
        }
    }
}

impl NonNegativeReal {
    /// Zero dimensionless scalar.
    pub const ZERO: Self = Self(0.0);

    /// Narrow an admitted nonnegative value to a positive value.
    ///
    /// Finiteness is already admitted; only zero can refuse.
    #[must_use]
    pub const fn positive(self) -> Option<PositiveReal> {
        if self.0 > 0.0 {
            Some(PositiveReal(self.0))
        } else {
            None
        }
    }

    /// Admit a finite scalar as nonnegative. Only its sign remains to check.
    #[must_use]
    pub const fn from_finite(value: FiniteReal) -> Option<Self> {
        if value.get() >= 0.0 {
            Some(Self(value.get()))
        } else {
            None
        }
    }

    /// The value times `scale`.
    ///
    /// A positive scale keeps the sign of a nonnegative value: zero stays
    /// zero, and rounding does not change a sign. The product is refused only
    /// when it overflows.
    #[must_use]
    pub fn scaled(self, scale: PositiveReal) -> Option<Self> {
        let value = self.0 * scale.0;
        value.is_finite().then_some(Self(value))
    }
}

impl Magnification {
    /// Millimeters per meter.
    pub const MILLIMETERS_PER_METER: Self = Self(1000.0);
}

impl SlopeAngle {
    /// Zero in canonical radians.
    pub const ZERO: Self = Self(0.0);
}

impl PositiveAngle {
    /// One full turn in radians.
    pub const FULL_TURN: Self = Self(std::f64::consts::TAU);
    /// One quarter turn in radians.
    pub const QUARTER_TURN: Self = Self(std::f64::consts::FRAC_PI_2);
    /// One half turn in radians.
    pub const HALF_TURN: Self = Self(std::f64::consts::PI);
    /// Three quarter turns in radians.
    pub const THREE_QUARTER_TURN: Self = Self(3.0 * std::f64::consts::FRAC_PI_2);

    /// Assign a finite scalar as an angle and require it to be positive.
    /// Only the sign remains to check.
    #[must_use]
    pub const fn from_assigned_real(value: FiniteReal) -> Option<Self> {
        if value.get() > 0.0 {
            Some(Self(value.get()))
        } else {
            None
        }
    }
}

impl NonZeroAngle {
    /// The positive magnitude of a finite nonzero angle.
    #[must_use]
    pub const fn abs(self) -> PositiveAngle {
        PositiveAngle(self.0.abs())
    }
}

/// State one subset edge inside a quantity family.
///
/// `$from` accepts a subset of what `$to` accepts, so the widening carries the
/// stored value without checking it again. The restriction back to `$from`
/// runs `$from`'s own admission, so it is `TryFrom` and `$error` states the
/// condition a refused value failed.
///
/// A pair whose domains only overlap has no subset direction and therefore no
/// declaration here; such a conversion is a check its caller spells out.
macro_rules! scalar_subset {
    ($from:ident => $to:ident, $error:literal) => {
        impl From<$from> for $to {
            fn from(value: $from) -> Self {
                Self(value.get())
            }
        }

        impl TryFrom<$to> for $from {
            type Error = &'static str;

            fn try_from(value: $to) -> Result<Self, Self::Error> {
                Self::new(value.get()).ok_or($error)
            }
        }
    };
}

scalar_subset!(PositiveLength => NonZeroLength, "length must be positive");
scalar_subset!(PositiveLength => NonNegativeLength, "length must be positive");
scalar_subset!(PositiveLength => Length, "length must be positive");
scalar_subset!(NonZeroLength => Length, "length must be nonzero");
scalar_subset!(NonNegativeLength => Length, "length must be nonnegative");

scalar_subset!(InteriorAngle => PositiveAngle, "angle must be strictly less than pi");
scalar_subset!(InteriorAngle => NonZeroAngle, "angle must be strictly between zero and pi");
scalar_subset!(InteriorAngle => Angle, "angle must be strictly between zero and pi");
scalar_subset!(PositiveAngle => NonZeroAngle, "angle must be positive");
scalar_subset!(PositiveAngle => Angle, "angle must be positive");
scalar_subset!(NonZeroAngle => Angle, "angle must be nonzero");
scalar_subset!(SlopeAngle => Angle, "angle must be strictly between -pi/2 and pi/2");

scalar_subset!(PositiveReal => NonZeroReal, "value must be positive");
scalar_subset!(PositiveReal => NonNegativeReal, "value must be positive");
scalar_subset!(PositiveReal => FiniteReal, "value must be positive");
scalar_subset!(NonZeroReal => FiniteReal, "value must be nonzero");
scalar_subset!(NonNegativeReal => FiniteReal, "value must be nonnegative");
scalar_subset!(Fraction => NonNegativeReal, "value must be between zero and one");
scalar_subset!(Fraction => FiniteReal, "value must be between zero and one");
scalar_subset!(Magnification => PositiveReal, "value must be at least one");

impl Length {
    /// Reverse the sign.
    #[must_use]
    pub const fn negated(self) -> Self {
        Self(-self.0)
    }

    /// The length in canonical millimeters as a dimensionless real, for a
    /// product with a dimensionless factor. A length is finite, so nothing is
    /// checked.
    #[must_use]
    pub const fn magnitude(self) -> FiniteReal {
        FiniteReal(self.0)
    }

    /// The magnitude. The magnitude of a finite value is finite.
    #[must_use]
    pub const fn abs(self) -> Self {
        Self(self.0.abs())
    }

    /// Assign the length family to a dimensionless value in canonical
    /// millimeters.
    ///
    /// A `FiniteReal` carries no quantity family, so no conversion gives it
    /// one. The caller calls this route only where its own context states that
    /// the value is a length, for example a parameter definition that declares
    /// a length kind. Both domains admit every finite value, so the assignment
    /// keeps the value and cannot refuse.
    #[must_use]
    pub const fn from_assigned_real(value: FiniteReal) -> Self {
        Self(value.0)
    }
}

impl PositiveLength {
    /// Assign a positive dimensionless value to the length family.
    #[must_use]
    pub const fn from_assigned_positive_real(value: PositiveReal) -> Self {
        Self(value.get())
    }

    /// Assign a finite scalar to the length family if it is positive.
    #[must_use]
    pub const fn from_assigned_real(value: FiniteReal) -> Option<Self> {
        if value.get() > 0.0 {
            Some(Self(value.get()))
        } else {
            None
        }
    }

    /// The length in canonical millimeters as a dimensionless real, for a
    /// quotient of lengths. A positive length is finite, so nothing is
    /// checked.
    #[must_use]
    pub const fn magnitude(self) -> FiniteReal {
        FiniteReal(self.0)
    }

    /// Two values, the first not below the second, each times `scale`, as
    /// positive lengths. The caller establishes that order.
    ///
    /// Rounding is monotone, so the products keep the order; they can round
    /// to one value, which the order admits. The first product is admitted
    /// positive and finite. The second is not above the first, so it is
    /// finite when the first is, and only its sign is tested. A refusal gives
    /// the index of the refused value.
    pub(crate) fn scale_ordered_pair(
        values: [f64; 2],
        scale: PositiveReal,
    ) -> Result<[Self; 2], usize> {
        let [first, second] = values.map(|value| value * scale.0);
        if !first.is_finite() || first <= 0.0 {
            return Err(0);
        }
        if second <= 0.0 {
            return Err(1);
        }
        Ok([Self(first), Self(second)])
    }
}

impl NonZeroLength {
    /// Assign a finite scalar to the length family if it is nonzero.
    #[must_use]
    pub const fn from_assigned_real(value: FiniteReal) -> Option<Self> {
        if value.get() == 0.0 {
            None
        } else {
            Some(Self(value.get()))
        }
    }

    /// The magnitude. The magnitude of a finite nonzero value is finite and
    /// positive.
    #[must_use]
    pub const fn abs(self) -> PositiveLength {
        PositiveLength(self.0.abs())
    }

    /// The length times `factor`.
    ///
    /// The exact product has a magnitude not below the length's, and rounding
    /// is monotone, so the rounded product is not zero. The product is refused
    /// only when it overflows.
    #[must_use]
    pub fn magnified(self, factor: Magnification) -> Option<Self> {
        let value = self.0 * factor.0;
        value.is_finite().then_some(Self(value))
    }
}

impl Angle {
    /// Reverse the sign.
    #[must_use]
    pub const fn negated(self) -> Self {
        Self(-self.0)
    }

    /// The magnitude. The magnitude of a finite value is finite.
    #[must_use]
    pub const fn abs(self) -> Self {
        Self(self.0.abs())
    }

    /// Assign the angle family to a dimensionless value in canonical radians.
    ///
    /// A `FiniteReal` carries no quantity family, so no conversion gives it
    /// one. The caller calls this route only where its own context states that
    /// the value is an angle, for example a parameter definition or a relation
    /// that declares an angle kind. Both domains admit every finite value, so
    /// the assignment keeps the value and cannot refuse.
    #[must_use]
    pub const fn from_assigned_real(value: FiniteReal) -> Self {
        Self(value.0)
    }
}

impl FiniteReal {
    /// Unit scalar value.
    pub const ONE: Self = Self(1.0);
    /// Zero.
    pub const ZERO: Self = Self(0.0);
    /// One half.
    pub const HALF: Self = Self(0.5);
    pub(crate) const TWO: Self = Self(2.0);

    /// Reverse the sign.
    #[must_use]
    pub const fn negated(self) -> Self {
        Self(-self.0)
    }

    /// The magnitude. The magnitude of a finite value is finite.
    #[must_use]
    pub const fn abs(self) -> Self {
        Self(self.0.abs())
    }

    /// The value `units` times the least positive subnormal magnitude,
    /// negated when `negative` is set.
    ///
    /// A `u64` converts to at most `2^64`, and `2^64` times `2^-1074` is
    /// `2^-1010`, so the product is finite for every argument and nothing is
    /// checked. Up to `2^53` units the conversion and the product are exact,
    /// so the value is the one whose bit pattern is the sign bit and `units`.
    #[must_use]
    pub(crate) fn subnormal_units(negative: bool, units: u64) -> Option<Self> {
        let magnitude = cadmpeg_core::convert::f64_from_u64(units)? * f64::from_bits(1);
        Some(Self(if negative { -magnitude } else { magnitude }))
    }

    /// The four-quadrant arctangent of `self / x`, an angle in `[-π, π]`.
    /// The arctangent of two finite values is finite, so nothing is checked.
    #[must_use]
    pub fn atan2(self, x: Self) -> Self {
        Self(self.0.portable_atan2(x.0))
    }

    #[must_use]
    pub(crate) fn from_index(index: usize) -> Option<Self> {
        cadmpeg_core::convert::f64_from_index(index).map(Self)
    }

    #[must_use]
    pub(crate) fn from_integer(value: i64) -> Option<Self> {
        cadmpeg_core::convert::f64_from_i64(value).map(Self)
    }

    pub(crate) fn segment_position(self, start: Self, end: Self) -> SegmentPosition {
        use crate::scalar::sum::ExactSignedSum;
        if !((self >= start && self <= end) || (self <= start && self >= end)) {
            return SegmentPosition::Outside;
        }
        let mut width = ExactSignedSum::default();
        width.add_product(end.0, 1.0);
        width.add_product(start.0, -1.0);
        let Some(width) = width.finish() else {
            return SegmentPosition::Degenerate;
        };
        let mut distance = ExactSignedSum::default();
        distance.add_product(self.0, 1.0);
        distance.add_product(start.0, -1.0);
        SegmentPosition::Within(Self(
            distance
                .finish()
                .map_or(0.0, |distance| distance.quotient_shifted_product(width, 0)),
        ))
    }

    pub(crate) fn hyperbolic_tail(self) -> (f64, NonZeroReal) {
        let tail = (-self.0.abs()).portable_exp();
        (tail, NonZeroReal((1.0 + tail * tail).powi(2)))
    }

    pub(crate) fn hypot_one_nonzero(self) -> NonZeroReal {
        NonZeroReal(self.0.portable_hypot(1.0))
    }

    pub(crate) fn hyperbolic_tail_unit_sum(self) -> (f64, NonZeroReal) {
        let tail = (-self.0.abs()).portable_exp();
        (tail, NonZeroReal(1.0 + tail * tail))
    }

    pub(crate) fn beyond_unit(self) -> Option<BeyondUnit> {
        (self.0.abs() > 1.0).then_some(BeyondUnit(self.0))
    }

    #[inline]
    #[must_use]
    pub(crate) fn halved(self) -> Self {
        Self(self.0 * 0.5)
    }

    #[must_use]
    pub(crate) fn midpoint(self, other: Self) -> Self {
        Self(self.0.midpoint(other.0))
    }

    pub(crate) fn normal_or_zero(value: f64) -> Option<Self> {
        (value.is_normal() || value == 0.0).then_some(Self(value))
    }

    pub(crate) fn admit<T: FiniteContainer>(values: T) -> Option<T::Admitted> {
        values.all_finite().then(|| values.wrap_finite())
    }

    /// The raw values of the array, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_array<const N: usize>(values: [Self; N]) -> [f64; N] {
        values.map(Self::get)
    }

    /// The raw present values, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_optional<const N: usize>(values: [Option<Self>; N]) -> [Option<f64>; N] {
        values.map(|value| value.map(Self::get))
    }

    /// The raw values of the lane, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_lane(values: &[Self]) -> Vec<f64> {
        values.iter().map(|value| value.0).collect()
    }

    /// The raw values of each row, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_rows<const N: usize>(rows: &[[Self; N]]) -> Vec<[f64; N]> {
        rows.iter().map(|row| row.map(Self::get)).collect()
    }

    /// The raw values of the grid, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_grid<const N: usize, const M: usize>(grid: [[Self; M]; N]) -> [[f64; M]; N] {
        grid.map(|row| row.map(Self::get))
    }

    /// The raw present values of the grid, for a reader that writes or edits
    /// them.
    #[must_use]
    pub fn raw_optional_grid<const N: usize, const M: usize>(
        grid: [[Option<Self>; M]; N],
    ) -> [[Option<f64>; M]; N] {
        grid.map(Self::raw_optional)
    }

    /// The raw values of each lane, for a reader that writes or edits them.
    #[must_use]
    pub fn raw_lanes<const N: usize>(lanes: &[Vec<Self>; N]) -> [Vec<f64>; N] {
        std::array::from_fn(|index| lanes[index].iter().map(|value| value.0).collect())
    }
}

pub(crate) trait FiniteContainer: Sized {
    type Admitted;
    fn all_finite(&self) -> bool;
    fn wrap_finite(self) -> Self::Admitted;
}

impl FiniteContainer for f64 {
    type Admitted = FiniteReal;
    fn all_finite(&self) -> bool {
        self.is_finite()
    }
    fn wrap_finite(self) -> Self::Admitted {
        FiniteReal(self)
    }
}

impl<T: FiniteContainer> FiniteContainer for Option<T> {
    type Admitted = Option<T::Admitted>;
    fn all_finite(&self) -> bool {
        self.as_ref().is_none_or(FiniteContainer::all_finite)
    }
    fn wrap_finite(self) -> Self::Admitted {
        self.map(FiniteContainer::wrap_finite)
    }
}

impl<T: FiniteContainer> FiniteContainer for Vec<T> {
    type Admitted = Vec<T::Admitted>;
    fn all_finite(&self) -> bool {
        self.iter().all(FiniteContainer::all_finite)
    }
    fn wrap_finite(self) -> Self::Admitted {
        self.into_iter().map(FiniteContainer::wrap_finite).collect()
    }
}

impl<T: FiniteContainer, const N: usize> FiniteContainer for [T; N] {
    type Admitted = [T::Admitted; N];
    fn all_finite(&self) -> bool {
        self.iter().all(FiniteContainer::all_finite)
    }
    fn wrap_finite(self) -> Self::Admitted {
        self.map(FiniteContainer::wrap_finite)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ExtendedReal(f64);

impl ExtendedReal {
    #[inline]
    pub(crate) const fn from_finite(value: FiniteReal) -> Self {
        Self(value.0)
    }

    pub(crate) fn new(value: f64) -> Option<Self> {
        (!value.is_nan()).then_some(Self(value))
    }

    #[inline]
    pub(crate) fn finite(self) -> Option<FiniteReal> {
        FiniteReal::new(self.0)
    }

    #[inline]
    pub(crate) fn stepped(origin: FiniteReal, scale: FiniteReal, step: FiniteReal) -> Self {
        Self(origin.0 - scale.0 * step.0)
    }

    pub(crate) fn hypot(x: FiniteReal, y: FiniteReal) -> Self {
        Self(x.0.portable_hypot(y.0))
    }

    #[must_use]
    pub(crate) fn negated(self) -> Self {
        Self(-self.0)
    }

    #[must_use]
    pub(crate) fn minus(self, value: Length) -> Self {
        Self(self.0 - value.0)
    }

    #[must_use]
    pub(crate) fn over(self, divisor: NonZeroLength) -> Self {
        Self(self.0 / divisor.0)
    }

    pub(crate) fn atan2(self, x: Self) -> FiniteReal {
        FiniteReal(self.0.portable_atan2(x.0))
    }
}

pub(crate) enum SegmentPosition {
    Outside,
    Degenerate,
    Within(FiniteReal),
}

#[derive(Clone, Copy)]
pub(crate) struct UnitCosine(f64);

impl UnitCosine {
    pub(crate) const fn get(self) -> f64 {
        self.0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BeyondUnit(f64);

impl BeyondUnit {
    pub(crate) fn magnitude(self) -> NonZeroReal {
        NonZeroReal(self.0.abs())
    }

    pub(crate) fn arcsec_factor(self) -> NonZeroReal {
        let magnitude = self.0.abs();
        NonZeroReal((((magnitude - 1.0) / magnitude) * (1.0 + 1.0 / magnitude)).sqrt())
    }

    pub(crate) fn quotient(self, dividend: FiniteReal) -> FiniteReal {
        FiniteReal(dividend.0 / self.0)
    }

    pub(crate) fn square_complement(self) -> NonZeroReal {
        let x = self.0;
        NonZeroReal(((x - 1.0) / x) * ((x + 1.0) / x))
    }

    pub(crate) fn arcoth(self) -> FiniteReal {
        FiniteReal((1.0 / self.0).portable_atanh())
    }
}

impl PositiveReal {
    pub(crate) fn unit_complement_root(self) -> Option<Self> {
        (self.0 < 1.0).then(|| Self(((1.0 - self.0) * (1.0 + self.0)).sqrt()))
    }
}

impl NonZeroReal {
    /// Admit a finite scalar as nonzero. Only zero remains to check.
    #[must_use]
    pub const fn from_finite(value: FiniteReal) -> Option<Self> {
        if value.get() == 0.0 {
            None
        } else {
            Some(Self(value.get()))
        }
    }

    /// Unit scalar value.
    pub const ONE: Self = Self(1.0);
    /// One over the square root of two.
    pub const FRAC_1_SQRT_2: Self = Self(std::f64::consts::FRAC_1_SQRT_2);

    pub(crate) fn magnitude(self) -> Self {
        Self(self.0.abs())
    }

    /// `-expm1(-2|self|)` is positive for every nonzero binary64 input.
    pub(crate) fn hyperbolic_sinh_denominator(self) -> Self {
        Self(-(-2.0 * self.0.abs()).portable_exp_m1())
    }
}

/// Whether `radians`, of either sign, is one full turn to within `tolerance`.
#[must_use]
pub fn is_full_turn(radians: f64, tolerance: f64) -> bool {
    (radians.abs() - std::f64::consts::TAU).abs() <= tolerance
}

/// Whether `radians`, of either sign, covers a full turn: one turn or more, to
/// within `tolerance`.
#[must_use]
pub fn covers_full_turn(radians: f64, tolerance: f64) -> bool {
    radians.abs() >= std::f64::consts::TAU - tolerance
}

/// The part of the larger size by which two equal values may differ.
pub const EPS_SCALAR_CLOSE_E9: f64 = 1.0e-9;

/// Whether two values are one value, to the rounding of a stored number.
pub fn scalar_close(first: f64, second: f64) -> bool {
    scalar_close_at(first, second, EPS_SCALAR_CLOSE_E9)
}

/// Whether two finite values differ by at most `eps` of one more than the
/// larger of their sizes.
pub fn scalar_close_at(first: f64, second: f64, eps: f64) -> bool {
    first.is_finite()
        && second.is_finite()
        && (first - second).abs() <= eps * (1.0 + first.abs().max(second.abs()))
}

#[cfg(test)]
mod tests;
