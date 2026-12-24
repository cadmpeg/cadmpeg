// SPDX-License-Identifier: Apache-2.0
//! Quadratic forms of circular, hyperbolic and parabolic arcs.
//!
//! An arc that a source states by its angle, or by its hyperbolic parameter,
//! is exactly a rational quadratic B-spline of equal spans. The parameter of
//! that spline is not the stated parameter: the two agree only where a span
//! starts or ends. [`RationalArc`] holds the spline and the map between them.
//!
//! A parabola is a polynomial of its parameter, so [`parabola_poles`] keep it.

use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use crate::math::portable::Portable;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::{FiniteReal, NonZeroReal};
use cadmpeg_core::convert::truncate_f64_to_u32;

use super::{NurbsCurve, NurbsError, NurbsPoles3, WeightedPole3};

/// The widest circular span, in radians.
const CIRCULAR_SPAN: f64 = std::f64::consts::FRAC_PI_2;
/// The widest hyperbolic span. It bounds the weight of a middle pole by
/// `cosh(1/2)`.
const HYPERBOLIC_SPAN: f64 = 1.0;
/// The relative excess of a width over a whole number of spans that is
/// rounding of the stated range and adds no span.
const SPAN_COUNT_ROUNDING: f64 = 1.0e-9;
/// The relative distance from one turn within which an arc closes on its
/// first pole.
const TURN_ROUNDING: f64 = 1.0e-12;

/// The most joints that one stretch of a parameter-space curve reports: a
/// curve of more turns has no use for them.
const JOINTS: u32 = 64;

/// The Bezier poles of the parabola `vertex + x t² + 2 y t` over `range`, at the
/// same parameter.
#[must_use]
pub fn parabola_poles<const N: usize>(
    vertex: [f64; N],
    x: [f64; N],
    y: [f64; N],
    [first, last]: [f64; 2],
) -> [[f64; N]; 3] {
    // Each vector takes one parameter at a time, so a product of a small vector
    // and large parameters stays finite.
    let pole = |a: f64, b: f64| {
        std::array::from_fn(|axis| vertex[axis] + (x[axis] * a * b + (y[axis] * a + y[axis] * b)))
    };
    [pole(first, first), pole(first, last), pole(last, last)]
}

/// The conic that an arc follows, and the parameter that states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArcKind {
    /// `(cos t, sin t)`.
    Circular,
    /// `(cosh t, sinh t)`.
    Hyperbolic,
}

/// One pole of an arc in the coordinates of its conic: the pole of
/// `center + x·X + y·Y` for the axis vectors `X` and `Y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcPole {
    /// The factor of the first axis vector: `cos t` or `cosh t` at a joint.
    pub x: f64,
    /// The factor of the second axis vector: `sin t` or `sinh t` at a joint.
    pub y: f64,
    /// The rational weight: one at a joint.
    pub weight: NonZeroReal,
}

impl ArcPole {
    /// This pole on the conic with the given center and axis vectors.
    #[inline]
    #[must_use]
    pub fn on<const N: usize>(self, center: [f64; N], x: [f64; N], y: [f64; N]) -> [f64; N] {
        std::array::from_fn(|axis| center[axis] + (self.x * x[axis] + self.y * y[axis]))
    }
}

/// A circular or hyperbolic arc as a clamped rational quadratic B-spline.
///
/// The spans have equal width in the stated parameter and in the spline
/// parameter. The stated parameter can decrease along the arc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RationalArc {
    kind: ArcKind,
    /// The stated parameter at both ends.
    stated: [f64; 2],
    /// The spline parameter at both ends.
    domain: [f64; 2],
    spans: u32,
    /// The weight of the middle pole of every span.
    middle_weight: NonZeroReal,
    /// Whether the arc is one turn and closes on its first pole.
    closed: bool,
}

impl RationalArc {
    /// The arc `(cos t, sin t)` from `angles[0]` to `angles[1]`, on spans of
    /// at most a quarter turn over the knot `domain`.
    ///
    /// Returns `None` for an empty or non-finite range, a domain that does not
    /// increase, and a range of more spans than `u32` counts. A caller that
    /// limits the turns or the spans of its source tests them.
    #[must_use]
    pub fn circular(angles: [f64; 2], domain: [f64; 2]) -> Option<Self> {
        let turn = ((angles[1] - angles[0]).abs() / std::f64::consts::TAU - 1.0).abs();
        Self::new(ArcKind::Circular, angles, domain, turn <= TURN_ROUNDING)
    }

    /// The arc `(cosh t, sinh t)` from `parameters[0]` to `parameters[1]` over
    /// the knot `domain`. It refuses what [`Self::circular`] refuses, and an
    /// end whose hyperbolic functions overflow.
    #[must_use]
    pub fn hyperbolic(parameters: [f64; 2], domain: [f64; 2]) -> Option<Self> {
        parameters
            .iter()
            .all(|parameter| parameter.portable_cosh().is_finite())
            .then(|| Self::new(ArcKind::Hyperbolic, parameters, domain, false))
            .flatten()
    }

    fn new(kind: ArcKind, stated: [f64; 2], domain: [f64; 2], closed: bool) -> Option<Self> {
        let width = stated[1] - stated[0];
        if !width.is_finite() || width == 0.0 {
            return None;
        }
        let widest = match kind {
            ArcKind::Circular => CIRCULAR_SPAN,
            ArcKind::Hyperbolic => HYPERBOLIC_SPAN,
        };
        let spans = truncate_f64_to_u32(
            (width.abs() / widest * (1.0 - SPAN_COUNT_ROUNDING))
                .ceil()
                .max(1.0),
        )?;
        let half = width / f64::from(spans) / 2.0;
        let middle_weight = if closed {
            NonZeroReal::FRAC_1_SQRT_2
        } else {
            NonZeroReal::new(match kind {
                ArcKind::Circular => half.portable_cos(),
                ArcKind::Hyperbolic => half.portable_cosh(),
            })?
        };
        Self {
            kind,
            stated,
            domain,
            spans,
            middle_weight,
            closed,
        }
        .over(domain)
    }

    /// The same arc over another knot `domain`, or `None` when the domain is
    /// not finite or does not increase.
    #[must_use]
    pub fn over(self, domain: [f64; 2]) -> Option<Self> {
        (domain.into_iter().all(f64::is_finite) && domain[0] < domain[1])
            .then_some(Self { domain, ..self })
    }

    /// Number of polynomial spans.
    #[must_use]
    pub const fn spans(&self) -> u32 {
        self.spans
    }

    /// The stated parameter at both ends.
    #[must_use]
    pub const fn range(&self) -> [f64; 2] {
        self.stated
    }

    /// The spline parameter at both ends.
    #[must_use]
    pub const fn domain(&self) -> [f64; 2] {
        self.domain
    }

    /// The stated parameter where the spans meet, with both ends of the arc.
    pub fn joints(self) -> impl Iterator<Item = f64> {
        (0..=self.spans).map(move |joint| self.at_joint(self.stated, joint))
    }

    /// The stated parameters at the ends of the span that holds `stated`.
    /// Outside the range it is the first or the last span.
    #[must_use]
    pub fn span_at(&self, stated: f64) -> [f64; 2] {
        self.span_ends(self.stated, self.span(stated))
    }

    /// The index of the span that holds the stated parameter `stated`.
    fn span(&self, stated: f64) -> u32 {
        let [start, end] = self.stated;
        let position = (stated - start) / (end - start) * f64::from(self.spans);
        truncate_f64_to_u32(position.max(0.0))
            .unwrap_or(self.spans)
            .min(self.spans - 1)
    }

    fn span_ends(&self, range: [f64; 2], span: u32) -> [f64; 2] {
        [span, span + 1].map(|joint| self.at_joint(range, joint))
    }

    /// The value at a joint of a parameter that runs evenly over `range`.
    fn at_joint(&self, range: [f64; 2], joint: u32) -> f64 {
        let [start, end] = range;
        if joint == self.spans {
            return end;
        }
        let fraction = f64::from(joint) / f64::from(self.spans);
        let width = end - start;
        if width.is_finite() {
            start + width * fraction
        } else {
            crate::math::interpolate(start, end, fraction).map_or(end, FiniteReal::get)
        }
    }

    /// The conic point of a joint.
    fn joint(&self, joint: u32) -> [f64; 2] {
        let stated = self.at_joint(self.stated, if self.closed { 0 } else { joint });
        let (y, x) = match self.kind {
            ArcKind::Circular => stated.portable_sin_cos(),
            ArcKind::Hyperbolic => (stated.portable_sinh(), stated.portable_cosh()),
        };
        if !self.closed {
            return [x, y];
        }
        // The joints of a closed arc are quarter turns of the first joint.
        let sense = (self.stated[1] - self.stated[0]).signum();
        match joint % 4 {
            0 => [x, y],
            1 => [-sense * y, sense * x],
            2 => [-x, -y],
            _ => [sense * y, -sense * x],
        }
    }

    /// The poles in parameter order: a joint, then the middle pole and the end
    /// joint of every span.
    pub fn poles(self) -> impl Iterator<Item = ArcPole> {
        // The end tangents of a span meet at the sum of its end points over
        // `1 + cos` or `1 + cosh` of its width.
        let width = (self.stated[1] - self.stated[0]) / f64::from(self.spans);
        let divisor = 1.0
            + match self.kind {
                ArcKind::Circular if self.closed => 0.0,
                ArcKind::Circular => width.portable_cos(),
                ArcKind::Hyperbolic => width.portable_cosh(),
            };
        let mut last = self.joint(0);
        let joint_pole = |[x, y]: [f64; 2]| ArcPole {
            x,
            y,
            weight: NonZeroReal::ONE,
        };
        std::iter::once(joint_pole(last)).chain((1..=self.spans).flat_map(move |joint| {
            let next = self.joint(joint);
            let middle = ArcPole {
                x: (last[0] + next[0]) / divisor,
                y: (last[1] + next[1]) / divisor,
                weight: self.middle_weight,
            };
            last = next;
            [middle, joint_pole(next)]
        }))
    }

    /// The knots of the clamped quadratic B-spline.
    #[must_use]
    pub fn knots(&self) -> Vec<f64> {
        std::iter::repeat_n(self.domain[0], 3)
            .chain((1..self.spans).flat_map(|joint| [self.at_joint(self.domain, joint); 2]))
            .chain(std::iter::repeat_n(self.domain[1], 3))
            .collect()
    }

    /// The spline parameter at which the arc reaches the stated parameter
    /// `stated`. Outside the range, the first or the last span continues.
    #[must_use]
    pub fn parameter(&self, stated: f64) -> f64 {
        let span = self.span(stated);
        let [ends, knots] = [self.stated, self.domain].map(|range| self.span_ends(range, span));
        if stated == ends[0] {
            return knots[0];
        }
        if stated == ends[1] {
            return knots[1];
        }
        let quarter = (ends[1] - ends[0]) / 4.0;
        let offset = (stated - f64::midpoint(ends[0], ends[1])) / 2.0;
        let ratio = match self.kind {
            ArcKind::Circular => offset.portable_tan() / quarter.portable_tan(),
            ArcKind::Hyperbolic => offset.portable_tanh() / quarter.portable_tanh(),
        };
        let half = knots[1] / 2.0 - knots[0] / 2.0;
        let parameter = knots[0] + half * (1.0 + ratio);
        if ratio.abs() <= 1.0 {
            parameter.clamp(knots[0], knots[1])
        } else {
            parameter
        }
    }

    /// The spline parameter that belongs to `even`, the value of a parameter
    /// that runs over the knot domain in proportion to the stated parameter.
    ///
    /// A closed arc repeats outside its domain. An open arc continues over the
    /// width of one span, and farther outside the two parameters are the same.
    #[must_use]
    pub fn parameter_from_even(&self, even: f64) -> f64 {
        let [start, end] = self.domain;
        if even == start || even == end {
            return even;
        }
        // Half values keep the width of the widest domain finite.
        let fraction = (even / 2.0 - start / 2.0) / (end / 2.0 - start / 2.0);
        let turns = if self.closed { fraction.floor() } else { 0.0 };
        let fraction = fraction - turns;
        let margin = 1.0 / f64::from(self.spans);
        if !(-margin..=1.0 + margin).contains(&fraction) {
            return even;
        }
        let [first, last] = self.stated;
        let parameter = self.parameter(first + (last - first) * fraction);
        if turns == 0.0 {
            parameter
        } else {
            parameter + turns * (end - start)
        }
    }

    /// The values strictly between the ends of `within` at which a parameter as
    /// in [`Self::parameter_from_even`] passes from span to span, at most
    /// [`JOINTS`] of them.
    pub(crate) fn even_joints(self, within: [f64; 2]) -> impl Iterator<Item = f64> {
        let [start, end] = self.domain;
        let spans = f64::from(self.spans);
        let width = (end - start) / spans;
        let [mut low, mut high] = within.map(|value| (value - start) / width);
        if !self.closed {
            low = low.max(-1.0);
            high = high.min(spans + 1.0);
        }
        let first = low.floor() + 1.0;
        (0..JOINTS)
            .map(move |index| first + f64::from(index))
            .take_while(move |joint| *joint < high)
            .map(move |joint| {
                if joint == spans {
                    end
                } else {
                    start + width * joint
                }
            })
    }

    /// The curve `center + x·X + y·Y` over this arc.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite.
    pub fn curve(self, center: Point3, x: Vector3, y: Vector3) -> Result<NurbsCurve, NurbsError> {
        let points = self
            .poles()
            .map(|pole| WeightedPole3 {
                point: Point3::from(pole.on([center.x, center.y, center.z], x.into(), y.into())),
                weight: pole.weight,
            })
            .collect();
        NurbsCurve::new(2, self.knots(), NurbsPoles3::Rational { points }, false)
    }

    /// The parameter-space curve `center + x·X + y·Y` over this arc.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite.
    pub fn pcurve(self, center: Point2, x: Point2, y: Point2) -> Result<PcurveNurbs, NurbsError> {
        let points = self
            .poles()
            .map(|pole| {
                let [u, v] = pole.on([center.u, center.v], [x.u, x.v], [y.u, y.v]);
                WeightedPole2 {
                    point: Point2::new(u, v),
                    weight: pole.weight,
                }
            })
            .collect();
        PcurveNurbs::new(
            2,
            self.knots(),
            PcurveNurbsPoles::Rational { points },
            false,
        )
    }
}

#[cfg(test)]
mod tests;
