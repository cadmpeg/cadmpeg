// SPDX-License-Identifier: Apache-2.0
//! Checked parameter intervals.

use super::{Angle, ExtendedReal, FiniteReal, FiniteVector, NonZeroReal, PositiveReal};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A finite ordered parameter interval.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "[f64; 2]", into = "[f64; 2]")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct ParameterInterval([f64; 2]);

impl ParameterInterval {
    pub(crate) const UNIT: Self = Self([0.0, 1.0]);

    pub(crate) fn ordered(lower: FiniteReal, upper: FiniteReal) -> Option<Self> {
        (lower <= upper).then_some(Self([lower.get(), upper.get()]))
    }

    /// Admit finite endpoints in increasing or equal order.
    pub fn new(endpoints: [f64; 2]) -> Result<Self, &'static str> {
        let endpoints =
            FiniteVector::new(endpoints).ok_or("parameter_range must be finite and ordered")?;
        Self::from_finite_endpoints(endpoints)
    }

    /// Build from finite endpoints, checking only their order.
    pub fn from_finite_endpoints(endpoints: FiniteVector<2>) -> Result<Self, &'static str> {
        let endpoints = endpoints.get();
        (endpoints[0] <= endpoints[1])
            .then_some(Self(endpoints))
            .ok_or("parameter_range must be finite and ordered")
    }

    /// The interval with both endpoints times `scale`.
    ///
    /// Rounding is monotone, so a positive scale keeps the endpoint order;
    /// the endpoints can round to one value, which the order admits. The
    /// interval is refused only when an endpoint overflows.
    #[must_use]
    pub fn scaled(self, scale: PositiveReal) -> Option<Self> {
        let endpoints = self.0.map(|value| value * scale.get());
        endpoints
            .iter()
            .all(|value| value.is_finite())
            .then_some(Self(endpoints))
    }

    /// Return the interval endpoints.
    pub const fn endpoints(self) -> [f64; 2] {
        self.0
    }

    /// Return the endpoints as finite reals. The interval admits only finite
    /// endpoints, so nothing is checked. The route lives beside
    /// [`FiniteReal`] because only this module constructs one.
    #[must_use]
    pub const fn finite_endpoints(self) -> [FiniteReal; 2] {
        let [start, end] = self.endpoints();
        [FiniteReal(start), FiniteReal(end)]
    }

    /// The parameter of the interval nearest `value`.
    #[must_use]
    pub fn nearest(self, value: FiniteReal) -> FiniteReal {
        self.project(ExtendedReal::from_finite(value))
    }

    #[inline]
    #[must_use]
    pub(crate) fn project(self, value: ExtendedReal) -> FiniteReal {
        let [start, end] = self.endpoints();
        FiniteReal(value.0.clamp(start, end))
    }

    #[inline]
    #[must_use]
    pub(crate) fn project_axis(self, periodic: bool, value: ExtendedReal) -> FiniteReal {
        if periodic {
            let [start, end] = self.endpoints();
            if let Some(wrapped) = crate::scalar::wrap_parameter(value.0, start, end) {
                return wrapped;
            }
        }
        self.project(value)
    }
}

impl TryFrom<[f64; 2]> for ParameterInterval {
    type Error = &'static str;
    fn try_from(value: [f64; 2]) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ParameterInterval> for [f64; 2] {
    /// The endpoints as written, negative zero as zero (§2.5).
    fn from(value: ParameterInterval) -> Self {
        value.0.map(|endpoint| endpoint + 0.0)
    }
}

impl From<IncreasingParameterInterval> for ParameterInterval {
    fn from(value: IncreasingParameterInterval) -> Self {
        Self(value.endpoints())
    }
}

/// A finite parameter interval whose first endpoint is strictly below its
/// second.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "[f64; 2]", into = "[f64; 2]")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct IncreasingParameterInterval([f64; 2]);

impl IncreasingParameterInterval {
    /// One turn, `[0, 2π]`.
    pub const TURN: Self = Self([0.0, std::f64::consts::TAU]);

    /// Order finite endpoints without testing their already admitted finiteness.
    pub fn from_finite_endpoints(endpoints: FiniteVector<2>) -> Option<Self> {
        (endpoints[0] < endpoints[1]).then_some(Self(endpoints.get()))
    }

    /// The interval from `lower` to `upper`, absent unless `lower` is
    /// strictly below `upper`. Finite reals need no finiteness test.
    pub fn between(lower: FiniteReal, upper: FiniteReal) -> Option<Self> {
        (lower < upper).then_some(Self([lower.get(), upper.get()]))
    }

    /// Admit finite endpoints in strictly increasing order.
    pub fn new(endpoints: [f64; 2]) -> Option<Self> {
        (endpoints.iter().all(|value| value.is_finite()) && endpoints[0] < endpoints[1])
            .then_some(Self(endpoints))
    }
    /// Return the interval endpoints.
    pub const fn endpoints(self) -> [f64; 2] {
        self.0
    }
    /// Return the lower endpoint.
    pub const fn lower(self) -> f64 {
        self.0[0]
    }
    /// Return the upper endpoint.
    pub const fn upper(self) -> f64 {
        self.0[1]
    }

    #[must_use]
    pub(crate) fn split_at_midpoint(self) -> Option<(Self, Self)> {
        let [lower, upper] = self.0;
        let middle = lower.midpoint(upper);
        (lower < middle && middle < upper).then_some((Self([lower, middle]), Self([middle, upper])))
    }

    /// The affine scale and offset that map this interval to `target`, when
    /// both coefficients have finite nonzero scale and finite offset. Scaled
    /// spans retain a ratio even when either width exceeds binary64.
    pub fn affine_coefficients_to(self, target: Self) -> Option<(FiniteReal, FiniteReal)> {
        use crate::scalar::sum::ExactSignedSum;
        let scale = target.scaled_span().quotient(self.scaled_span()).ok()?;
        if scale == FiniteReal::ZERO {
            return None;
        }
        let mut offset = ExactSignedSum::default();
        offset.add_product(target.lower(), 1.0);
        offset.add_product(self.lower(), -scale.get());
        Some((scale, offset.finite_sum()?))
    }

    /// The positive width as a finite factor, doubled when the full width
    /// exceeds binary64. Halving both large operands is exact before their
    /// finite subtraction.
    pub(crate) fn span_factors(self) -> (f64, bool) {
        let [lower, upper] = self.endpoints();
        let span = upper - lower;
        if span.is_finite() {
            (span, false)
        } else {
            (upper * 0.5 - lower * 0.5, true)
        }
    }

    #[doc(hidden)]
    pub fn scaled_span(self) -> crate::scalar::sum::ScaledValue {
        use crate::scalar::sum::ScaledValue;
        let (factor, doubled) = self.span_factors();
        let span = ScaledValue::of_nonzero(NonZeroReal(factor));
        if doubled {
            span.doubled()
        } else {
            span
        }
    }

    /// Map a finite parameter from `source` into this interval. The exact
    /// product sum forms the affine numerator before division by the scaled
    /// source width, so neither width needs to fit in binary64. `reversed`
    /// maps the source start to this interval's upper endpoint.
    pub fn map_from(
        self,
        source: Self,
        parameter: FiniteReal,
        reversed: bool,
    ) -> Result<FiniteReal, f64> {
        use crate::scalar::sum::ExactSignedSum;
        let [source_start, source_end] = source.endpoints();
        let [lower, upper] = self.endpoints();
        let (target_start, target_end) = if reversed {
            (upper, lower)
        } else {
            (lower, upper)
        };
        let parameter = parameter.get();
        let mut numerator = ExactSignedSum::default();
        numerator.add_product(parameter, target_end);
        numerator.add_product(source_start, -target_end);
        numerator.add_product(source_end, target_start);
        numerator.add_product(parameter, -target_start);
        match numerator.finish() {
            Some(numerator) => numerator.quotient(source.scaled_span()),
            None => Ok(FiniteReal::ZERO),
        }
    }

    /// Return the endpoints as finite reals. The interval admits only finite
    /// endpoints, so nothing is checked. The route lives beside
    /// [`FiniteReal`] because only this module constructs one.
    #[must_use]
    pub const fn finite_endpoints(self) -> [FiniteReal; 2] {
        let [lower, upper] = self.endpoints();
        [FiniteReal(lower), FiniteReal(upper)]
    }
}

impl TryFrom<[f64; 2]> for IncreasingParameterInterval {
    type Error = &'static str;
    fn try_from(value: [f64; 2]) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("parameter interval must be finite and strictly increasing")
    }
}

impl From<IncreasingParameterInterval> for [f64; 2] {
    /// The endpoints as written, negative zero as zero (§2.5).
    fn from(value: IncreasingParameterInterval) -> Self {
        value.0.map(|endpoint| endpoint + 0.0)
    }
}

/// A finite, non-zero-width directed parameter interval.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "[f64; 2]", into = "[f64; 2]")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
pub struct DirectedParameterRange([f64; 2]);

one_zero_wrapper!(DirectedParameterRange);

/// Error returned when a directed parameter range cannot be admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParameterRangeError;

impl std::fmt::Display for ParameterRangeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("parameter range endpoints must be finite and distinct")
    }
}

impl std::error::Error for ParameterRangeError {}

mod sealed {
    pub trait FiniteEndpoint {}
}

/// A scalar endpoint accepted by [`DirectedParameterRange::from_finite_endpoints`].
pub trait FiniteEndpoint: sealed::FiniteEndpoint + Copy + PartialEq {
    #[doc(hidden)]
    fn get(self) -> f64;
}

impl sealed::FiniteEndpoint for FiniteReal {}
impl FiniteEndpoint for FiniteReal {
    fn get(self) -> f64 {
        Self::get(self)
    }
}

impl sealed::FiniteEndpoint for Angle {}
impl FiniteEndpoint for Angle {
    fn get(self) -> f64 {
        Self::get(self)
    }
}

impl DirectedParameterRange {
    /// Build from finite endpoints (either [`FiniteReal`] or
    /// [`Angle`](Angle)), checking only that they differ.
    pub fn from_finite_endpoints<T: FiniteEndpoint>(
        values: [T; 2],
    ) -> Result<Self, ParameterRangeError> {
        (values[0] != values[1])
            .then_some(Self(values.map(FiniteEndpoint::get)))
            .ok_or(ParameterRangeError)
    }

    /// Construct an interval. Either ascending or descending direction is valid.
    pub fn new(values: [f64; 2]) -> Result<Self, ParameterRangeError> {
        let [first, second] = values.map(FiniteReal::new);
        let [Some(first), Some(second)] = [first, second] else {
            return Err(ParameterRangeError);
        };
        Self::from_finite_endpoints([first, second])
    }

    /// The interval from the end to the start.
    #[must_use]
    pub const fn reversed(self) -> Self {
        let [start, end] = self.0;
        Self([end, start])
    }

    /// Return the directed endpoints.
    #[must_use]
    pub const fn endpoints(self) -> [f64; 2] {
        self.0
    }

    /// Return the directed endpoints as finite reals. The range admits only
    /// finite endpoints, so nothing is checked. The route lives beside
    /// [`FiniteReal`] because only this module constructs one.
    #[must_use]
    pub const fn finite_endpoints(self) -> [FiniteReal; 2] {
        let [start, end] = self.endpoints();
        [FiniteReal(start), FiniteReal(end)]
    }
}

impl TryFrom<[f64; 2]> for DirectedParameterRange {
    type Error = ParameterRangeError;

    fn try_from(values: [f64; 2]) -> Result<Self, Self::Error> {
        Self::new(values)
    }
}

impl From<DirectedParameterRange> for [f64; 2] {
    fn from(value: DirectedParameterRange) -> Self {
        value.0
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn checked_endpoints_build_ordered_and_increasing_intervals() {
        use crate::scalar::FiniteReal;
        use crate::scalar::{IncreasingParameterInterval, ParameterInterval};

        let [low, high] = [-1.0, 3.0].map(|value| FiniteReal::new(value).unwrap());
        assert_eq!(
            ParameterInterval::ordered(low, high).map(ParameterInterval::endpoints),
            Some([-1.0, 3.0])
        );
        assert_eq!(
            ParameterInterval::ordered(low, low).map(ParameterInterval::endpoints),
            Some([-1.0, -1.0])
        );
        assert!(ParameterInterval::ordered(high, low).is_none());
        assert_eq!(ParameterInterval::UNIT.endpoints(), [0.0, 1.0]);
        assert_eq!(
            IncreasingParameterInterval::between(low, high)
                .map(IncreasingParameterInterval::endpoints),
            Some([-1.0, 3.0])
        );
        assert!(IncreasingParameterInterval::between(low, low).is_none());

        let (lower, upper) = IncreasingParameterInterval::between(low, high)
            .and_then(IncreasingParameterInterval::split_at_midpoint)
            .expect("the midpoint lies strictly inside");
        assert_eq!(lower.endpoints(), [-1.0, 1.0]);
        assert_eq!(upper.endpoints(), [1.0, 3.0]);
        let next = f64::from_bits(1.0_f64.to_bits() + 1);
        let narrow = IncreasingParameterInterval::new([1.0, next]).unwrap();
        assert!(narrow.split_at_midpoint().is_none());
    }

    #[test]
    fn finite_vector_endpoints_keep_bits_when_ordered_as_an_interval() {
        use crate::scalar::FiniteVector;
        use crate::scalar::IncreasingParameterInterval;

        let endpoints = FiniteVector::new([-0.0, f64::MAX]).expect("finite endpoints");
        let interval = IncreasingParameterInterval::from_finite_endpoints(endpoints)
            .expect("strictly increasing endpoints");
        assert_eq!(interval.lower().to_bits(), (-0.0_f64).to_bits());
        assert_eq!(interval.upper().to_bits(), f64::MAX.to_bits());
        let wire = json::to_value(interval).expect("an interval serializes");
        assert_eq!(wire[0].as_f64().map(f64::to_bits), Some(0));
        let wire = json::to_value(crate::scalar::ParameterInterval::from(interval))
            .expect("an interval serializes");
        assert_eq!(wire[0].as_f64().map(f64::to_bits), Some(0));
        assert!(IncreasingParameterInterval::from_finite_endpoints(
            FiniteVector::new([1.0, 1.0]).expect("finite endpoints")
        )
        .is_none());
        assert!(IncreasingParameterInterval::from_finite_endpoints(
            FiniteVector::new([2.0, 1.0]).expect("finite endpoints")
        )
        .is_none());
    }

    #[test]
    fn a_scaled_interval_keeps_its_order_and_refuses_only_overflow() {
        use crate::scalar::ParameterInterval;
        use crate::scalar::PositiveReal;

        let scale = |value: f64| PositiveReal::new(value).expect("a positive scale");
        let low = 1.9_f64;
        let high = f64::from_bits(low.to_bits() + 1);
        let interval = ParameterInterval::new([low, high]).expect("an ordered interval");
        assert_eq!(
            interval
                .scaled(scale(25.4))
                .map(ParameterInterval::endpoints),
            Some([48.26, 48.26])
        );
        let wide = ParameterInterval::new([-f64::MAX, 1.0]).expect("an ordered interval");
        assert!(wide.scaled(scale(2.0)).is_none());
        let high_end = ParameterInterval::new([0.0, f64::MAX]).expect("an ordered interval");
        assert!(high_end.scaled(scale(2.0)).is_none());
    }

    #[test]
    fn increasing_intervals_admit_only_finite_strictly_increasing_endpoints() {
        use crate::scalar::IncreasingParameterInterval;

        let interval = IncreasingParameterInterval::new([-1.0, 2.5]).expect("increasing");
        assert_eq!(interval.endpoints(), [-1.0, 2.5]);
        assert_eq!([interval.lower(), interval.upper()], [-1.0, 2.5]);
        let wire = json::to_value(interval).unwrap();
        assert_eq!(wire, cadmpeg_core::json!([-1.0, 2.5]));
        assert_eq!(
            json::from_value::<IncreasingParameterInterval>(wire).unwrap(),
            interval
        );
        for refused in [
            [1.0, 1.0],
            [2.0, 1.0],
            [f64::NAN, 1.0],
            [0.0, f64::INFINITY],
            [f64::NEG_INFINITY, 0.0],
        ] {
            assert!(IncreasingParameterInterval::new(refused).is_none());
            assert_eq!(
                IncreasingParameterInterval::try_from(refused),
                Err("parameter interval must be finite and strictly increasing")
            );
        }
        assert!(
            json::from_value::<IncreasingParameterInterval>(cadmpeg_core::json!([1.0, 1.0]))
                .is_err()
        );
    }
}
