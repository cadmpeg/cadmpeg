// SPDX-License-Identifier: Apache-2.0
//! The ends and the center of a planar curve.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

use super::{DefiningRole, PlanarCurve};
use crate::design::stated_relation::CurvePoint;
use crate::eval::{
    finite_or_refusal, nurbs_pcurve_contains_point, nurbs_pcurve_parameter_domain, nurbs_pcurve_uv,
};
use crate::geometry::pcurve::evaluator::PcurveEvaluatorLanes;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::planar::ellipse;
use crate::math::planar::segment::{angle_in_sweep, counterclockwise_sweep, point_chord_distance};
use crate::math::{portable::Portable, Point2};
use crate::scalar::PositiveLength;
use crate::units::FinitePoint2;

impl PlanarCurve {
    /// The center of a circle, an ellipse, an arc of one, or a hyperbola.
    #[must_use]
    pub const fn center(&self) -> Option<FinitePoint2> {
        match self {
            Self::Circle { center, .. }
            | Self::Arc { center, .. }
            | Self::Ellipse { center, .. }
            | Self::Hyperbola { center, .. } => Some(*center),
            Self::Point(_)
            | Self::Line { .. }
            | Self::InfiniteLine { .. }
            | Self::Parabola { .. }
            | Self::Nurbs(_)
            | Self::Spatial(_) => None,
        }
    }

    /// Whether the curve closes on itself and has no ends: a circle, a full
    /// ellipse, or a periodic spline.
    #[must_use]
    pub fn closes(&self) -> bool {
        match self {
            Self::Circle { .. } | Self::Ellipse { range: None, .. } => true,
            Self::Nurbs(spline) => spline.periodic(),
            _ => false,
        }
    }

    /// The start and the end of a segment, of a bounded conic, or of a spline
    /// that its first and its last pole bound. `None` for every other curve;
    /// [`Self::evaluated_ends`] also has the ends of the other splines.
    #[must_use]
    pub fn ends(&self) -> Option<[FinitePoint2; 2]> {
        Some([self.end(0)?, self.end(1)?])
    }

    /// The start and the end of the curve. `None` for a point, a curve that
    /// closes on itself, a curve without bounds, and a spatial curve.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the session to evaluate a spline.
    pub fn evaluated_ends(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<[FinitePoint2; 2]>, ResourceLimit> {
        if self.closes() {
            return Ok(None);
        }
        let start = self.evaluated_point(ctx, CurvePoint::Start)?;
        let end = self.evaluated_point(ctx, CurvePoint::End)?;
        Ok(start.zip(end).map(Into::into))
    }

    /// The point `point` of the curve, where the curve has it. A periodic
    /// spline starts and ends at its seam.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the session to evaluate a spline.
    pub fn evaluated_point(
        &self,
        ctx: &DecodeContext<'_>,
        point: CurvePoint,
    ) -> Result<Option<FinitePoint2>, ResourceLimit> {
        let index = match point {
            CurvePoint::Start => 0,
            CurvePoint::End => 1,
            CurvePoint::Center => return Ok(self.center()),
        };
        match (self.end(index), self) {
            (None, Self::Nurbs(spline)) => evaluated_end(ctx, spline, index),
            (end, _) => Ok(end),
        }
    }

    /// The point that `role` names on the curve, among its ends as
    /// [`Self::ends`] gives them and its center.
    #[must_use]
    pub fn role_point(&self, role: &DefiningRole) -> Option<FinitePoint2> {
        match role {
            DefiningRole::Start => self.end(0),
            DefiningRole::End => self.end(1),
            DefiningRole::Center => self.center(),
            _ => None,
        }
    }

    /// The point at `parameter` of the whole circle, ellipse, parabola or
    /// hyperbola that the curve is or is a part of. `None` for every other
    /// curve.
    #[must_use]
    pub fn conic_point(&self, parameter: f64) -> Option<FinitePoint2> {
        let (origin, [cos, sin], [x, y]) = match self {
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } => {
                let (sin, cos) = parameter.portable_sin_cos();
                let radius = radius.get();
                (center, [1.0, 0.0], [radius * cos, radius * sin])
            }
            Self::Ellipse {
                center,
                major,
                radii: [along, across],
                ..
            } => {
                let (sin, cos) = parameter.portable_sin_cos();
                (center, major.get(), [along.get() * cos, across.get() * sin])
            }
            Self::Hyperbola {
                center,
                major,
                radii: [along, across],
                ..
            } => {
                let x = along.get() * parameter.portable_cosh();
                let y = across.get() * parameter.portable_sinh();
                (center, major.get(), [x, y])
            }
            Self::Parabola {
                vertex,
                axis,
                focal,
                ..
            } => {
                let x = parameter * parameter / (4.0 * focal.get());
                (vertex, axis.get(), [x, parameter])
            }
            Self::Point(_)
            | Self::Line { .. }
            | Self::InfiniteLine { .. }
            | Self::Nurbs(_)
            | Self::Spatial(_) => return None,
        };
        FinitePoint2::new(Point2 {
            u: origin.u + x * cos - y * sin,
            v: origin.v + x * sin + y * cos,
        })
    }

    /// Whether `point` lies within `tolerance` of the curve and of its bounds.
    /// A curve without an end, a periodic spline, a parabola, a hyperbola and
    /// a spatial curve have no answer here and give `false`.
    #[must_use]
    pub fn passes_through(&self, point: Point2, tolerance: f64) -> bool {
        let gap = |other: Point2| (point.u - other.u).portable_hypot(point.v - other.v);
        let in_range = |parameter: f64, [start, end]: [f64; 2], speed: f64| {
            let end = start + counterclockwise_sweep(start, end);
            angle_in_sweep(parameter, start, end, tolerance / speed)
        };
        match self {
            Self::Point(position) => gap(position.get()) <= tolerance,
            Self::Line { start, end } => {
                point_chord_distance(point, (start.get(), end.get())) <= tolerance
            }
            Self::Circle { center, radius } => {
                (gap(center.get()) - radius.get()).abs() <= tolerance
            }
            Self::Arc {
                center,
                radius,
                start,
                end,
            } => {
                (gap(center.get()) - radius.get()).abs() <= tolerance
                    && in_range(
                        (point.v - center.v).portable_atan2(point.u - center.u),
                        [start.get(), end.get()],
                        radius.get(),
                    )
            }
            Self::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let radii = radii.map(PositiveLength::get);
                ellipse::parameter(point, center.get(), major.get(), radii, tolerance).is_some_and(
                    |parameter| {
                        range.is_none_or(|range| {
                            let speed = ellipse::speed(radii, parameter);
                            in_range(parameter, range.map(|angle| angle.get()), speed)
                        })
                    },
                )
            }
            Self::Nurbs(spline) => spline.passes_through(point, tolerance),
            Self::InfiniteLine { .. }
            | Self::Parabola { .. }
            | Self::Hyperbola { .. }
            | Self::Spatial(_) => false,
        }
    }

    /// The end `index` of [`Self::ends`].
    fn end(&self, index: usize) -> Option<FinitePoint2> {
        let parameter = match self {
            Self::Line { start, end } => return Some([*start, *end][index]),
            Self::Nurbs(spline) => return spline.end_pole(index),
            Self::Arc { start, end, .. } => [start, end][index].get(),
            Self::Ellipse { range, .. } => (*range)?[index].get(),
            Self::Parabola { range, .. } | Self::Hyperbola { range, .. } => (*range)?[index].get(),
            _ => return None,
        };
        self.conic_point(parameter)
    }
}

impl PcurveNurbs {
    /// [`PlanarCurve::passes_through`] for a spline.
    #[must_use]
    pub fn passes_through(&self, point: Point2, tolerance: f64) -> bool {
        if self.periodic() || beyond_poles(self, point, tolerance) {
            return false;
        }
        let lanes = PcurveEvaluatorLanes::new(self.pole_rows());
        nurbs_pcurve_contains_point(
            self.degree(),
            self.knots(),
            lanes.points(),
            lanes.weights(),
            point,
            tolerance,
        ) == Some(true)
    }
}

/// Whether `point` lies farther than `tolerance` from the box of the poles of
/// `spline`, and so off a spline whose weights are positive.
fn beyond_poles(spline: &PcurveNurbs, point: Point2, tolerance: f64) -> bool {
    let poles = spline.pole_rows();
    let mut low = Point2::new(f64::INFINITY, f64::INFINITY);
    let mut high = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for pole in (0..poles.count()).filter_map(|index| poles.point_at(index)) {
        low = Point2::new(low.u.min(pole.u), low.v.min(pole.v));
        high = Point2::new(high.u.max(pole.u), high.v.max(pole.v));
    }
    let scale = [low.u, low.v, high.u, high.v]
        .into_iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    let pad = tolerance + 64.0 * f64::EPSILON * scale;
    point.u < low.u - pad
        || point.v < low.v - pad
        || point.u > high.u + pad
        || point.v > high.v + pad
}

/// The point of `spline` at an end of its knot domain.
fn evaluated_end(
    ctx: &DecodeContext<'_>,
    spline: &PcurveNurbs,
    index: usize,
) -> Result<Option<FinitePoint2>, ResourceLimit> {
    let knots = spline.knots().as_slice();
    let poles = spline.pole_rows();
    let Some(domain) = nurbs_pcurve_parameter_domain(spline.degree(), knots, poles.count()) else {
        return Ok(None);
    };
    finite_or_refusal(nurbs_pcurve_uv(
        ctx,
        spline.degree(),
        knots,
        &poles.raw_points(),
        poles.weights().as_deref(),
        domain.endpoints()[index],
    ))
}

#[cfg(test)]
mod tests;
