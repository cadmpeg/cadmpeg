// SPDX-License-Identifier: Apache-2.0
//! Curve carriers that are traversed in the opposite direction.

use super::pcurve::{
    CirclePcurve, HarmonicPcurve, HyperbolicPcurve, LinePcurve, OffsetPcurve, ParabolaPcurve,
    PcurveGeometry, PcurveNurbs, PlacedPcurve, PolarHarmonicPcurve, TrimmedPcurve,
};
use super::{InlineCurve, SolvedCurveGeometry};
use crate::math::portable::Portable;
use crate::math::{product_quotient, reflect_parameter, scaled_sinh_cosh, sum, Point2};
use crate::scalar::FiniteReal;
use crate::units::FinitePoint2;

impl SolvedCurveGeometry {
    /// Replaces the parameter `t` by `-t`: the interval `[a, b]` of the curve
    /// becomes `[-b, -a]`.
    ///
    /// `None`, with the curve unchanged, for a composite curve, whose
    /// parameters its segments give, and for a curve that is not decoded.
    pub fn reverse_parameterization(&mut self) -> Option<()> {
        match self {
            Self::Line(line) => line.reverse_parameterization(),
            Self::Circle(circle) => circle.reverse_parameterization(),
            Self::Ellipse(ellipse) => ellipse.reverse_parameterization(),
            Self::Parabola(parabola) => parabola.reverse_parameterization(),
            Self::Hyperbola(hyperbola) => hyperbola.reverse_parameterization(),
            Self::Nurbs(nurbs) => nurbs.reverse_parameterization(),
            Self::Polyline(polyline) => return polyline.reverse_parameterization(),
            Self::Transformed(placed) => return placed.basis.reverse_parameterization(),
            Self::Degenerate(_) => {}
            Self::Composite { .. } | Self::Unknown { .. } => return None,
        }
        Some(())
    }
}

impl InlineCurve {
    /// Replaces the parameter `t` by `-t`, by the rules of
    /// [`SolvedCurveGeometry::reverse_parameterization`].
    pub fn reverse_parameterization(&mut self) -> Option<()> {
        match self {
            Self::Line(line) => line.reverse_parameterization(),
            Self::Circle(circle) => circle.reverse_parameterization(),
            Self::Ellipse(ellipse) => ellipse.reverse_parameterization(),
            Self::Parabola(parabola) => parabola.reverse_parameterization(),
            Self::Hyperbola(hyperbola) => hyperbola.reverse_parameterization(),
            Self::Nurbs(nurbs) => nurbs.reverse_parameterization(),
            Self::Polyline(polyline) => return polyline.reverse_parameterization(),
            Self::Transformed { basis, .. } => return basis.reverse_parameterization(),
        }
        Some(())
    }
}

impl PcurveGeometry {
    /// The curve traversed as `start + end - t`, so that it has on
    /// `[start, end]` the points of this curve in the opposite order. The
    /// range `[0, 0]` gives the curve traversed as `-t`.
    ///
    /// An ellipse or a hyperbola that is not reflected about zero becomes its
    /// harmonic or hyperbolic form, and a parabola a quadratic on the range.
    ///
    /// `None` when a value of the reversed curve is not finite.
    #[must_use]
    pub fn reversed_in_range(&self, [start, end]: [FiniteReal; 2]) -> Option<Self> {
        let reflection = || FiniteReal::new(start.get() + end.get());
        Some(match self {
            Self::Line(line) => {
                let (origin, direction) = (line.origin().as_raw(), line.direction());
                let at = |origin, direction| {
                    sum::finite_dot(
                        [direction, direction, origin],
                        [start.get(), end.get(), 1.0],
                    )
                    .ok()
                    .map(FiniteReal::get)
                };
                let slope = direction.as_raw();
                let origin = Point2::new(at(origin.u, slope.u)?, at(origin.v, slope.v)?);
                Self::Line(LinePcurve::new(
                    FinitePoint2::new(origin)?,
                    direction.reversed(),
                ))
            }
            Self::Nurbs { nurbs } => {
                let mut nurbs = nurbs.clone();
                nurbs.reverse_parameterization_in_range(start, end)?;
                Self::Nurbs { nurbs }
            }
            Self::PolarNurbs { nurbs } => {
                let mut nurbs = nurbs.clone();
                nurbs.reverse_parameterization_in_range(start, end)?;
                Self::PolarNurbs { nurbs }
            }
            Self::SphericalGreatCircle(circle) => {
                Self::SphericalGreatCircle(circle.reflected(reflection()?.get())?)
            }
            Self::Circle(circle) => match Turn::new(reflection()?) {
                None => Self::Circle(circle.reversed_about_zero()),
                Some(turn) => {
                    let (x_axis, y_axis) =
                        turn.points(circle.x_axis().get(), circle.y_axis().get());
                    let (center, radius) = (circle.center().get(), circle.radius().get());
                    Self::Circle(CirclePcurve::try_new(center, x_axis, y_axis, radius).ok()?)
                }
            },
            Self::Ellipse(ellipse) => match Turn::new(reflection()?) {
                None => Self::Ellipse(ellipse.reversed_about_zero()),
                Some(turn) => {
                    let (cosine, sine) = turn.points(
                        scaled(ellipse.x_axis().get(), ellipse.major_radius().get()),
                        scaled(ellipse.y_axis().get(), ellipse.minor_radius().get()),
                    );
                    Self::Harmonic(
                        HarmonicPcurve::try_new(ellipse.center().get(), cosine, sine).ok()?,
                    )
                }
            },
            Self::Harmonic(harmonic) => match Turn::new(reflection()?) {
                None => Self::Harmonic(harmonic.reversed_about_zero()),
                Some(turn) => {
                    let (cosine, sine) =
                        turn.points(harmonic.cosine().get(), harmonic.sine().get());
                    Self::Harmonic(
                        HarmonicPcurve::try_new(harmonic.center().get(), cosine, sine).ok()?,
                    )
                }
            },
            Self::PolarHarmonic(polar) => {
                let turn = Turn::new(reflection()?).unwrap_or(Turn { cos: 1.0, sin: 0.0 });
                let (radial_cos, radial_sin) =
                    turn.points(polar.radial_cos().get(), polar.radial_sin().get());
                let (axial_cos, axial_sin) =
                    turn.values(polar.axial_cos().get(), polar.axial_sin().get());
                Self::PolarHarmonic(
                    PolarHarmonicPcurve::try_new(
                        polar.radial_center().get(),
                        radial_cos,
                        radial_sin,
                        polar.axial_origin().get(),
                        axial_cos,
                        axial_sin,
                    )
                    .ok()?,
                )
            }
            Self::Parabola(parabola) if reflection().map(FiniteReal::get) == Some(0.0) => {
                Self::Parabola(parabola.reversed_about_zero())
            }
            Self::Parabola(parabola) => Self::Nurbs {
                nurbs: reversed_parabola(parabola, start, end)?,
            },
            Self::Hyperbola(hyperbola) => {
                let reflection = reflection()?;
                if reflection.get() == 0.0 {
                    return Some(Self::Hyperbola(hyperbola.reversed_about_zero()));
                }
                let (cosine, sine) = reflected_hyperbolic(
                    FinitePoint2::new(scaled(
                        hyperbola.x_axis().get(),
                        hyperbola.major_radius().get(),
                    ))?,
                    FinitePoint2::new(scaled(
                        hyperbola.y_axis().get(),
                        hyperbola.minor_radius().get(),
                    ))?,
                    reflection,
                )?;
                Self::Hyperbolic(
                    HyperbolicPcurve::try_new(hyperbola.center().get(), cosine, sine).ok()?,
                )
            }
            Self::Hyperbolic(hyperbolic) => {
                let (cosine, sine) =
                    reflected_hyperbolic(*hyperbolic.cosine(), *hyperbolic.sine(), reflection()?)?;
                Self::Hyperbolic(
                    HyperbolicPcurve::try_new(hyperbolic.center().get(), cosine, sine).ok()?,
                )
            }
            Self::Transformed(placed) => Self::Transformed(
                PlacedPcurve::try_new(
                    Box::new(placed.basis().reversed_in_range([start, end])?),
                    *placed.transform(),
                )
                .ok()?,
            ),
            Self::Trimmed(trimmed) => {
                let [first, last] = trimmed.parameter_range().finite_endpoints();
                Self::Trimmed(
                    TrimmedPcurve::from_finite_parts(
                        [
                            reflect_parameter(last, start, end)?,
                            reflect_parameter(first, start, end)?,
                        ],
                        trimmed.same_sense(),
                        Box::new(trimmed.basis().reversed_in_range([start, end])?),
                    )
                    .ok()?,
                )
            }
            Self::Offset(offset) => Self::Offset(
                OffsetPcurve::try_new(
                    -offset.distance().get(),
                    Box::new(offset.basis().reversed_in_range([start, end])?),
                )
                .ok()?,
            ),
        })
    }
}

fn scaled(axis: Point2, radius: f64) -> Point2 {
    Point2::new(axis.u * radius, axis.v * radius)
}

/// The angle `c` of the reflection `c - t` of an angular parameter.
struct Turn {
    cos: f64,
    sin: f64,
}

impl Turn {
    /// `None` for the reflection about zero, which changes only the sign of
    /// the sine terms.
    fn new(reflection: FiniteReal) -> Option<Self> {
        let (sin, cos) = reflection.get().portable_sin_cos();
        (reflection.get() != 0.0).then_some(Self { cos, sin })
    }

    /// The terms of `cos t` and `sin t` that give `a cos(c - t) + b sin(c - t)`.
    fn values(&self, a: f64, b: f64) -> (f64, f64) {
        (self.cos * a + self.sin * b, self.sin * a - self.cos * b)
    }

    fn points(&self, a: Point2, b: Point2) -> (Point2, Point2) {
        let (cosine_u, sine_u) = self.values(a.u, b.u);
        let (cosine_v, sine_v) = self.values(a.v, b.v);
        (Point2::new(cosine_u, cosine_v), Point2::new(sine_u, sine_v))
    }
}

/// The terms of `cosh t` and `sinh t` that give
/// `cosine cosh(c - t) + sine sinh(c - t)`, where `c` is the reflection.
fn reflected_hyperbolic(
    cosine: FinitePoint2,
    sine: FinitePoint2,
    reflection: FiniteReal,
) -> Option<(Point2, Point2)> {
    let component = |cosine, sine| {
        let (cosine_sinh, cosine_cosh) = scaled_sinh_cosh(cosine, reflection).ok()?;
        let (sine_sinh, sine_cosh) = scaled_sinh_cosh(sine, reflection).ok()?;
        Some((
            cosine_cosh.get() + sine_sinh.get(),
            -cosine_sinh.get() - sine_cosh.get(),
        ))
    };
    let [cosine_u, cosine_v] = cosine.coordinates();
    let [sine_u, sine_v] = sine.coordinates();
    let (cosine_u, sine_u) = component(cosine_u, sine_u)?;
    let (cosine_v, sine_v) = component(cosine_v, sine_v)?;
    Some((Point2::new(cosine_u, cosine_v), Point2::new(sine_u, sine_v)))
}

/// The parabola on `[start, end]` in the opposite order, as its Bezier form.
fn reversed_parabola(
    parabola: &ParabolaPcurve,
    start: FiniteReal,
    end: FiniteReal,
) -> Option<PcurveNurbs> {
    let (vertex, x, y) = (
        parabola.vertex().as_raw(),
        parabola.x_axis().as_raw(),
        parabola.y_axis().as_raw(),
    );
    if start.get() >= end.get() {
        return None;
    }
    // The polar form of the parabola: its value at two parameters.
    let pole = |a: FiniteReal, b: FiniteReal| {
        let axial = product_quotient([a.get(), b.get()], [4.0, parabola.focal_distance().get()])?;
        let across = a.get() * 0.5 + b.get() * 0.5;
        let at = |vertex, x, y| {
            sum::finite_dot([vertex, x, y], [1.0, axial.get(), across])
                .ok()
                .map(FiniteReal::get)
        };
        FinitePoint2::new(Point2::new(
            at(vertex.u, x.u, y.u)?,
            at(vertex.v, x.v, y.v)?,
        ))
    };
    PcurveNurbs::from_lanes(
        2,
        vec![start, start, start, end, end, end],
        vec![pole(end, end)?, pole(end, start)?, pole(start, start)?],
        None,
        false,
    )
    .ok()
}

#[cfg(test)]
mod tests;
