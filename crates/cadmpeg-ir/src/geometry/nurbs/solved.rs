// SPDX-License-Identifier: Apache-2.0
//! The spline of a solved curve over a parameter range.

use crate::geometry::sampled::PolylineCurve;
use crate::geometry::SolvedCurveGeometry;
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::units::OrthonormalFrame3;

use super::arc::RationalArc;
use super::homogeneous::{HomogeneousSpline, RestrictionError, RANGE_ROUNDING};
use super::{linear_knots, NurbsCurve, NurbsError, NurbsPoles3};

/// Why a solved curve has no spline over a range.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SplineFormError {
    /// The curve is not defined by a formula, a spline or points.
    #[error("its curve kind has no NURBS form")]
    Kind,
    /// The range is not finite or does not increase.
    #[error("the parameter range [{}, {}] is empty", .range[0], .range[1])]
    EmptyRange {
        /// The stated range.
        range: [f64; 2],
    },
    /// The conic has more arcs than the caller takes, or an end that is not
    /// finite.
    #[error(
        "the conic range [{}, {}] needs more than {max_arcs} arcs",
        .range[0], .range[1]
    )]
    Arcs {
        /// The stated range.
        range: [f64; 2],
        /// The limit of the caller.
        max_arcs: u32,
    },
    /// The spline has no part over the range.
    #[error(transparent)]
    Restriction(#[from] RestrictionError),
    /// The spline has a pole that is not finite.
    #[error(transparent)]
    Nurbs(#[from] NurbsError),
    /// The placement moves a pole out of the finite numbers.
    #[error("the placed curve leaves the finite range")]
    Placement,
}

impl SolvedCurveGeometry {
    /// The clamped spline that equals this curve over `range`, with `range` as
    /// its knot domain.
    ///
    /// The spline keeps the parameter of a line, a parabola, a polyline and a
    /// spline. A circle, an ellipse and a hyperbola become a [`RationalArc`] of
    /// at most `max_arcs` spans, which keeps the parameter where two spans meet.
    /// A polyline without parameters counts its points from zero.
    ///
    /// # Errors
    ///
    /// Refuses a curve and a range that have no such spline.
    pub fn to_nurbs(&self, range: [f64; 2], max_arcs: u32) -> Result<NurbsCurve, SplineFormError> {
        let [lo, hi] = range;
        if !(lo < hi && lo.is_finite() && hi.is_finite()) {
            return Err(SplineFormError::EmptyRange { range });
        }
        let conic = |arc: Option<RationalArc>, center: Point3, [x, y]: [Vector3; 2]| {
            let arc = arc
                .filter(|arc| arc.spans() <= max_arcs)
                .ok_or(SplineFormError::Arcs { range, max_arcs })?;
            Ok(arc.curve(center, x, y)?)
        };
        match self {
            Self::Line(line) => {
                let direction = *line.direction().as_raw();
                let at = |parameter: f64| line.origin().get() + direction.scale(parameter);
                Ok(HomogeneousSpline::line(at(lo), at(hi), range).into_curve()?)
            }
            Self::Circle(circle) => conic(
                RationalArc::circular(range, range),
                circle.center().get(),
                axes(circle.frame(), [circle.radius().get(); 2]),
            ),
            Self::Ellipse(ellipse) => conic(
                RationalArc::circular(range, range),
                ellipse.center().get(),
                axes(
                    ellipse.frame(),
                    [ellipse.major_radius().get(), ellipse.minor_radius().get()],
                ),
            ),
            Self::Hyperbola(hyperbola) => conic(
                RationalArc::hyperbolic(range, range),
                hyperbola.center().get(),
                axes(
                    hyperbola.frame(),
                    [
                        hyperbola.major_radius().get(),
                        hyperbola.minor_radius().get(),
                    ],
                ),
            ),
            Self::Parabola(parabola) => {
                let [x, y] = axes(parabola.frame(), [parabola.focal_distance().get(); 2]);
                let vertex = parabola.vertex().get();
                Ok(HomogeneousSpline::parabola(vertex, x, y, range).into_curve()?)
            }
            Self::Nurbs(nurbs) => Ok(nurbs.restricted(range, RANGE_ROUNDING)?),
            Self::Polyline(polyline) => {
                Ok(polyline.to_nurbs()?.restricted(range, RANGE_ROUNDING)?)
            }
            Self::Transformed(placed) => {
                let mut nurbs = placed.basis().to_nurbs(range, max_arcs)?;
                nurbs.try_map_control_points(|_, pole| {
                    placed
                        .transform()
                        .apply_point(pole.get())
                        .ok_or(SplineFormError::Placement)
                })?;
                Ok(nurbs)
            }
            Self::Degenerate(_) | Self::Composite { .. } | Self::Unknown { .. } => {
                Err(SplineFormError::Kind)
            }
        }
    }
}

impl PolylineCurve {
    /// The spline of degree one through the points, at the parameters of the
    /// polyline. A polyline without parameters counts its points from zero.
    ///
    /// # Errors
    ///
    /// Refuses parameters that decrease.
    pub fn to_nurbs(&self) -> Result<NurbsCurve, NurbsError> {
        let parameters = (0..self.point_count()).filter_map(|index| self.parameter_at(index));
        let points = NurbsPoles3::Polynomial {
            points: self.points().collect(),
        };
        NurbsCurve::new(
            1,
            linear_knots(parameters.map(FiniteReal::get)),
            points,
            false,
        )
    }
}

/// The first two directions of `frame`, scaled.
fn axes(frame: &OrthonormalFrame3, scales: [f64; 2]) -> [Vector3; 2] {
    [
        frame.reference().as_raw().scale(scales[0]),
        frame.binormal().as_raw().scale(scales[1]),
    ]
}

#[cfg(test)]
mod tests;
