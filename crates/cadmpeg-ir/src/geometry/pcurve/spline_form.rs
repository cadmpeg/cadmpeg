// SPDX-License-Identifier: Apache-2.0
//! The spline of a parameter curve over a parameter range.

use super::{PcurveGeometry, PcurveNurbs};
use crate::geometry::nurbs::arc::RationalArc;
use crate::geometry::nurbs::homogeneous::{HomogeneousSpline, RANGE_ROUNDING};
use crate::geometry::nurbs::solved::SplineFormError;
use crate::math::{Point2, Point3, Vector3};
use crate::units::FinitePoint2;

/// `axis` times `factor`.
fn scaled(axis: &FinitePoint2, factor: f64) -> Point2 {
    let axis = axis.as_raw();
    Point2::new(axis.u * factor, axis.v * factor)
}

impl PcurveGeometry {
    /// The points `[center, a, b]` of a pcurve `center + a cos t + b sin t`:
    /// a circle, an ellipse, a harmonic curve, and one of them below trims and
    /// placements. `a` and `b` are vectors from the center.
    #[must_use]
    pub fn harmonic_axes(&self) -> Option<[Point2; 3]> {
        match self {
            Self::Circle(circle) => {
                let radius = circle.radius().get();
                Some([
                    circle.center().get(),
                    scaled(circle.x_axis(), radius),
                    scaled(circle.y_axis(), radius),
                ])
            }
            Self::Ellipse(ellipse) => Some([
                ellipse.center().get(),
                scaled(ellipse.x_axis(), ellipse.major_radius().get()),
                scaled(ellipse.y_axis(), ellipse.minor_radius().get()),
            ]),
            Self::Harmonic(harmonic) => Some([
                harmonic.center().get(),
                harmonic.cosine().get(),
                harmonic.sine().get(),
            ]),
            Self::Trimmed(trimmed) => trimmed.basis().harmonic_axes(),
            Self::Transformed(placed) => {
                let [center, a, b] = placed.basis().harmonic_axes()?;
                let transform = placed.transform();
                Some([
                    transform.apply_point(center),
                    transform.apply_vector(a),
                    transform.apply_vector(b),
                ])
            }
            Self::Line(_)
            | Self::PolarHarmonic(_)
            | Self::PolarNurbs { .. }
            | Self::SphericalGreatCircle(_)
            | Self::Parabola(_)
            | Self::Hyperbola(_)
            | Self::Hyperbolic(_)
            | Self::Nurbs { .. }
            | Self::Offset(_) => None,
        }
    }

    /// The arc of the spline that [`Self::to_nurbs`] gives over `range`, for a
    /// pcurve whose spline has another parameter than the pcurve between its
    /// joints. The arc maps the one to the other.
    #[must_use]
    pub fn rational_arc(&self, range: [f64; 2]) -> Option<RationalArc> {
        match self {
            Self::Circle(_) | Self::Ellipse(_) | Self::Harmonic(_) => {
                RationalArc::circular(range, range)
            }
            Self::Hyperbola(_) | Self::Hyperbolic(_) => RationalArc::hyperbolic(range, range),
            Self::Trimmed(trimmed) => trimmed.basis().rational_arc(range),
            Self::Transformed(placed) => placed.basis().rational_arc(range),
            Self::Line(_)
            | Self::PolarHarmonic(_)
            | Self::PolarNurbs { .. }
            | Self::SphericalGreatCircle(_)
            | Self::Parabola(_)
            | Self::Nurbs { .. }
            | Self::Offset(_) => None,
        }
    }

    /// The clamped spline that equals this pcurve over `range`, with `range`
    /// as its knot domain.
    ///
    /// The spline keeps the parameter of a line, a parabola and a spline. A
    /// circle, an ellipse, a harmonic curve, a hyperbola and a hyperbolic curve
    /// become a [`Self::rational_arc`] of at most `max_arcs` spans, which keeps
    /// the parameter where two spans meet. A trim keeps the parameter of its
    /// basis and does not bound `range`.
    ///
    /// # Errors
    ///
    /// Refuses a curve and a range that have no such spline.
    pub fn to_nurbs(&self, range: [f64; 2], max_arcs: u32) -> Result<PcurveNurbs, SplineFormError> {
        let [lo, hi] = range;
        if !(lo < hi && lo.is_finite() && hi.is_finite()) {
            return Err(SplineFormError::EmptyRange { range });
        }
        let on_arc = |[center, a, b]: [Point2; 3]| {
            let arc = self
                .rational_arc(range)
                .filter(|arc| arc.spans() <= max_arcs)
                .ok_or(SplineFormError::Arcs { range, max_arcs })?;
            Ok(arc.pcurve(center, a, b)?)
        };
        let raised = |point: Point2| Vector3::new(point.u, point.v, 0.0);
        match self {
            Self::Line(line) => {
                let (origin, direction) = (line.origin().as_raw(), line.direction().as_raw());
                let at = |parameter: f64| {
                    Point3::new(
                        origin.u + parameter * direction.u,
                        origin.v + parameter * direction.v,
                        0.0,
                    )
                };
                Ok(HomogeneousSpline::line(at(lo), at(hi), range).into_pcurve()?)
            }
            Self::Circle(_) | Self::Ellipse(_) | Self::Harmonic(_) => {
                on_arc(self.harmonic_axes().ok_or(SplineFormError::Kind)?)
            }
            Self::Hyperbola(hyperbola) => on_arc([
                hyperbola.center().get(),
                scaled(hyperbola.x_axis(), hyperbola.major_radius().get()),
                scaled(hyperbola.y_axis(), hyperbola.minor_radius().get()),
            ]),
            Self::Hyperbolic(hyperbolic) => on_arc([
                hyperbolic.center().get(),
                hyperbolic.cosine().get(),
                hyperbolic.sine().get(),
            ]),
            Self::Parabola(parabola) => {
                let vertex = parabola.vertex().as_raw();
                let along = 0.25 / parabola.focal_distance().get();
                let spline = HomogeneousSpline::parabola(
                    Point3::new(vertex.u, vertex.v, 0.0),
                    raised(scaled(parabola.x_axis(), along)),
                    raised(scaled(parabola.y_axis(), 0.5)),
                    range,
                );
                Ok(spline.into_pcurve()?)
            }
            Self::Nurbs { nurbs } => Ok(nurbs.restricted(range, RANGE_ROUNDING)?),
            Self::Trimmed(trimmed) => trimmed.basis().to_nurbs(range, max_arcs),
            Self::Transformed(placed) => {
                let mut nurbs = placed.basis().to_nurbs(range, max_arcs)?;
                nurbs.try_map_control_points_in_place(|pole| {
                    FinitePoint2::new(placed.transform().apply_point(pole.get()))
                        .ok_or(SplineFormError::Placement)
                })?;
                Ok(nurbs)
            }
            Self::PolarHarmonic(_)
            | Self::PolarNurbs { .. }
            | Self::SphericalGreatCircle(_)
            | Self::Offset(_) => Err(SplineFormError::Kind),
        }
    }
}

#[cfg(test)]
mod tests;
