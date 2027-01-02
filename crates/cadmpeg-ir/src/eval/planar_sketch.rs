// SPDX-License-Identifier: Apache-2.0
//! The ends and the center of a planar curve.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

use crate::design::ops::sketch::{DefiningRole, PlanarCurve};
use crate::design::stated_relation::CurvePoint;
use crate::eval::sketch_offset::EndFrames;
use crate::eval::{finite_or_refusal, nurbs_pcurve_contains_point, nurbs_pcurve_uv};
use crate::geometry::nurbs::{nurbs_pcurve_parameter_domain, NurbsPoles};
use crate::geometry::pcurve::evaluator::PcurveEvaluatorLanes;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::{portable::Portable, Point2};
use crate::numeric::planar::segment::{
    angle_in_sweep, counterclockwise_sweep, point_chord_distance, PlanarSegment,
};
use crate::numeric::planar::{ellipse, points_bounds};
use crate::scalar::FinitePoint2;
use crate::scalar::{Angle, PositiveLength};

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

    /// The low and the high corner of a box that holds a bounded curve: a tight
    /// one for a line, a circle and an arc, that of the whole ellipse for a part
    /// of it, and that of the poles for a spline of positive weights.
    #[must_use]
    pub fn bounds(&self) -> Option<[Point2; 2]> {
        let around = |center: FinitePoint2, [half_u, half_v]: [f64; 2]| {
            Some([
                Point2::new(center.u - half_u, center.v - half_v),
                Point2::new(center.u + half_u, center.v + half_v),
            ])
        };
        match self {
            Self::Point(point) => around(*point, [0.0; 2]),
            Self::Line { start, end } => Some(
                PlanarSegment::Line {
                    start: start.get(),
                    end: end.get(),
                }
                .bounds(),
            ),
            Self::Circle { center, radius } => around(*center, [radius.get(); 2]),
            Self::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let start = start.get();
                Some(
                    PlanarSegment::Arc {
                        center: center.get(),
                        radius: *radius,
                        start_angle: start,
                        end_angle: start + counterclockwise_sweep(start, end.get()),
                    }
                    .bounds(),
                )
            }
            Self::Ellipse {
                center,
                major,
                radii,
                ..
            } => {
                let [along, across] = radii.map(PositiveLength::get);
                let [u, v] = major.get();
                around(
                    *center,
                    [
                        (along * u).portable_hypot(across * v),
                        (along * v).portable_hypot(across * u),
                    ],
                )
            }
            Self::Nurbs(curve) => {
                let poles = curve.pole_rows();
                (0..poles.count())
                    .all(|index| poles.weight_at(index).is_none_or(|weight| weight > 0.0))
                    .then(|| points_bounds(poles.raw_points().iter().copied()))
                    .flatten()
            }
            Self::InfiniteLine { .. }
            | Self::Parabola { .. }
            | Self::Hyperbola { .. }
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

    /// The quadratic spline that a bounded parabola is, over the same parameter range. `None` for
    /// every other curve.
    #[must_use]
    pub fn parabola_spline(&self) -> Option<PcurveNurbs> {
        let Self::Parabola {
            vertex,
            axis,
            focal,
            range: Some([start, end]),
        } = self
        else {
            return None;
        };
        let (start, end) = (start.get(), end.get());
        if start >= end {
            return None;
        }
        let [cos, sin] = axis.get();
        let pole = |first: f64, second: f64| {
            let (x, y) = (
                first * second / (4.0 * focal.get()),
                f64::midpoint(first, second),
            );
            FinitePoint2::new(Point2 {
                u: vertex.u + x * cos - y * sin,
                v: vertex.v + x * sin + y * cos,
            })
        };
        let poles = vec![pole(start, start)?, pole(start, end)?, pole(end, end)?];
        let knots = vec![start, start, start, end, end, end];
        PcurveNurbs::new(2, knots, NurbsPoles::Polynomial { points: poles }, false).ok()
    }

    /// The end frames of a clamped spline or of a part of an ellipse. `None`
    /// for every other curve.
    #[must_use]
    pub fn end_frames(&self) -> Option<EndFrames> {
        match self {
            Self::Nurbs(spline) => EndFrames::of_clamped(spline),
            Self::Ellipse {
                center,
                range: Some([start, end]),
                ..
            } => {
                let frame = |angle: &Angle| {
                    let point = self.conic_point(angle.get())?.get();
                    let conjugate = self.conic_point(angle.get() + FRAC_PI_2)?.get();
                    let tangent = Point2::new(conjugate.u - center.u, conjugate.v - center.v);
                    Some([point, tangent])
                };
                EndFrames::new([frame(start)?, frame(end)?])
            }
            _ => None,
        }
    }

    /// Whether `point` lies within `tolerance` of the curve and of its bounds.
    /// A curve without an end, a hyperbola and a spatial curve have no answer
    /// here and give `false`.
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
                            in_range(parameter, range.map(Angle::get), speed)
                        })
                    },
                )
            }
            Self::Nurbs(spline) => spline.passes_through(point, tolerance),
            Self::Parabola { .. } => self
                .parabola_spline()
                .is_some_and(|spline| spline.passes_through(point, tolerance)),
            Self::InfiniteLine { .. } | Self::Hyperbola { .. } | Self::Spatial(_) => false,
        }
    }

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
