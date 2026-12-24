// SPDX-License-Identifier: Apache-2.0
//! Whether two splines are one curve.

use super::NurbsCurve;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::{Point2, Point3};
use crate::topology::Sense;

/// How the parameters of one point on two splines of one curve relate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterRelation {
    /// The knots are equal. Against a reversed spline, its knots reflected in
    /// their own range are.
    Equal,
    /// The knots are equal after a shift and a positive scale.
    Affine,
}

/// The lanes of a spline that decide which curve it is.
trait Spline {
    type Pole;

    fn degree(&self) -> u32;
    fn periodic(&self) -> bool;
    fn knots(&self) -> &[f64];
    fn pole_count(&self) -> usize;
    /// The pole `index` and its weight, which is 1 on a polynomial spline.
    fn pole(&self, index: usize) -> Option<(Self::Pole, f64)>;
}

impl Spline for NurbsCurve {
    type Pole = Point3;

    fn degree(&self) -> u32 {
        self.degree()
    }

    fn periodic(&self) -> bool {
        self.periodic()
    }

    fn knots(&self) -> &[f64] {
        self.knots().as_slice()
    }

    fn pole_count(&self) -> usize {
        self.pole_count()
    }

    fn pole(&self, index: usize) -> Option<(Point3, f64)> {
        let poles = self.pole_rows();
        let point = poles.point_at(index)?.get();
        Some((point, poles.weight_at(index).unwrap_or(1.0)))
    }
}

impl Spline for PcurveNurbs {
    type Pole = Point2;

    fn degree(&self) -> u32 {
        self.degree()
    }

    fn periodic(&self) -> bool {
        self.periodic()
    }

    fn knots(&self) -> &[f64] {
        self.knots().as_slice()
    }

    fn pole_count(&self) -> usize {
        self.pole_rows().count()
    }

    fn pole(&self, index: usize) -> Option<(Point2, f64)> {
        let poles = self.pole_rows();
        let point = poles.point_at(index)?.get();
        Some((point, poles.weight_at(index).unwrap_or(1.0)))
    }
}

impl NurbsCurve {
    /// Whether `other`, run in `sense`, has the degree, the knots, the weights
    /// and the poles of this curve.
    ///
    /// Weights agree up to one common factor. `tolerance` bounds the
    /// difference of two knots and of two weights relative to one and to the
    /// larger of the two; `same_point` decides for a pole of this curve and
    /// one of `other`, so it can also map the one onto the other.
    #[must_use]
    pub fn is_same_curve(
        &self,
        other: &Self,
        sense: Sense,
        parameters: ParameterRelation,
        tolerance: f64,
        same_point: impl Fn(Point3, Point3) -> bool,
    ) -> bool {
        is_same_spline(self, other, sense, parameters, tolerance, same_point)
    }
}

impl PcurveNurbs {
    /// The planar form of [`NurbsCurve::is_same_curve`].
    #[must_use]
    pub fn is_same_curve(
        &self,
        other: &Self,
        sense: Sense,
        parameters: ParameterRelation,
        tolerance: f64,
        same_point: impl Fn(Point2, Point2) -> bool,
    ) -> bool {
        is_same_spline(self, other, sense, parameters, tolerance, same_point)
    }
}

fn is_same_spline<S: Spline>(
    first: &S,
    second: &S,
    sense: Sense,
    parameters: ParameterRelation,
    tolerance: f64,
    same_point: impl Fn(S::Pole, S::Pole) -> bool,
) -> bool {
    first.degree() == second.degree()
        && first.periodic() == second.periodic()
        && first.pole_count() == second.pole_count()
        && knots_agree(first.knots(), second.knots(), sense, parameters, tolerance)
        && poles_agree(first, second, sense, tolerance, same_point).is_some()
}

/// `Some` where each pole of `first` has its partner in `second`, a spline of
/// as many poles.
fn poles_agree<S: Spline>(
    first: &S,
    second: &S,
    sense: Sense,
    tolerance: f64,
    same_point: impl Fn(S::Pole, S::Pole) -> bool,
) -> Option<()> {
    let count = first.pole_count();
    let partner = |index| {
        second.pole(match sense {
            Sense::Forward => index,
            Sense::Reversed => count - 1 - index,
        })
    };
    let (_, first_unit) = first.pole(0)?;
    let (_, second_unit) = partner(0)?;
    (0..count).try_for_each(|index| {
        let (first_point, first_weight) = first.pole(index)?;
        let (second_point, second_weight) = partner(index)?;
        let weights_agree = close(
            first_weight / first_unit,
            second_weight / second_unit,
            tolerance,
        );
        (weights_agree && same_point(first_point, second_point)).then_some(())
    })
}

fn knots_agree(
    first: &[f64],
    second: &[f64],
    sense: Sense,
    parameters: ParameterRelation,
    tolerance: f64,
) -> bool {
    let range = |knots: &[f64]| {
        let (&start, &end) = knots.first().zip(knots.last())?;
        let span = end - start;
        (span.is_finite() && span > 0.0).then_some((start, end, span))
    };
    let (Some((first_start, _, first_span)), Some((second_start, second_end, second_span))) =
        (range(first), range(second))
    else {
        return false;
    };
    let agree = |first: f64, from_start: f64| match parameters {
        ParameterRelation::Equal => close(first, second_start + from_start, tolerance),
        ParameterRelation::Affine => close(
            (first - first_start) / first_span,
            from_start / second_span,
            tolerance,
        ),
    };
    first.len() == second.len()
        && match sense {
            Sense::Forward => first
                .iter()
                .zip(second)
                .all(|(first, second)| agree(*first, second - second_start)),
            Sense::Reversed => first
                .iter()
                .zip(second.iter().rev())
                .all(|(first, second)| agree(*first, second_end - second)),
        }
}

fn close(first: f64, second: f64, tolerance: f64) -> bool {
    (first - second).abs() <= tolerance * first.abs().max(second.abs()).max(1.0)
}

#[cfg(test)]
mod tests;
