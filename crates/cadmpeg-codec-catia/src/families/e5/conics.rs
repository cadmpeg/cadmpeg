// SPDX-License-Identifier: Apache-2.0
//! Chart functions of class-`0x9b` p-curves, and the rational arcs that state
//! circles, ellipses, and plane sections in the chart of a face.

use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_usize};
use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, PlaneSurface};
use cadmpeg_ir::geometry::pcurve::{
    PcurveGeometry, PcurveNurbs, PolarNurbsPole, PolarPcurveNurbs, SphericalGreatCirclePcurve,
};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

use super::graph::{finite_f64_le, E5Pcurve};
use super::records::E5Surface;

/// Largest relative difference of two scalars that state one quantity.
const SHARED_SCALAR_RELATIVE: f64 = 1.0e-9;
/// Largest relative inner product of the axes of an ellipse, and largest
/// relative difference of the radii of a circle.
const PRINCIPAL_AXIS_RELATIVE: f64 = 1.0e-12;
/// Nesting bound of a chart function.
// resource-cap: MAX_FUNCTION_DEPTH = 2
pub(super) const MAX_FUNCTION_DEPTH: usize = 8;

/// One chart coordinate of a class-`0x9b` p-curve as a function of its
/// parameter `t`.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ChartFunction {
    /// Tag 1: `constant + rate * t`.
    Linear {
        constant: FiniteReal,
        rate: FiniteReal,
    },
    /// Tag 2: `amplitude * cos(rate * t - phase) + offset`.
    Cosine {
        amplitude: FiniteReal,
        phase: FiniteReal,
        rate: FiniteReal,
        offset: FiniteReal,
    },
    /// Tag 3: the first function divided by the second.
    Quotient(Box<[Self; 2]>),
    /// Tag 4: the sum of the scaled functions and `offset`.
    Combination {
        factors: [FiniteReal; 2],
        offset: FiniteReal,
        terms: Box<[Self; 2]>,
    },
    /// Tag 7: `radius * atan(slope * cos(rate * t + phase)) + offset`, the
    /// latitude of a sphere's section by a plane through its center.
    SphereSection {
        radius: FiniteReal,
        slope: FiniteReal,
        rate: FiniteReal,
        phase: FiniteReal,
        offset: FiniteReal,
    },
}

/// A quotient of two combinations of `1`, `cos θ`, and `sin θ`.
struct Harmonic {
    /// Angle for one unit of the parameter; zero for a constant.
    rate: f64,
    numerator: [f64; 3],
    denominator: [f64; 3],
}

const UNIT_DENOMINATOR: [f64; 3] = [1.0, 0.0, 0.0];

fn same_scalar(left: f64, right: f64) -> bool {
    (left - right).abs() <= SHARED_SCALAR_RELATIVE * left.abs().max(right.abs())
}

/// The rate of two functions of one angle, of which either can be constant.
fn shared_rate(left: f64, right: f64) -> Option<f64> {
    if left == 0.0 {
        return Some(right);
    }
    (right == 0.0 || same_scalar(left, right)).then_some(left)
}

fn same_weights(left: [f64; 3], right: [f64; 3]) -> bool {
    let scale = left
        .into_iter()
        .chain(right)
        .map(f64::abs)
        .fold(0.0, f64::max);
    left.into_iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() <= SHARED_SCALAR_RELATIVE * scale)
}

impl ChartFunction {
    pub(super) fn read(view: &mut View<'_>) -> Option<Self> {
        Self::read_nested(view, MAX_FUNCTION_DEPTH)
    }

    fn read_nested(view: &mut View<'_>, depth: usize) -> Option<Self> {
        let depth = depth.checked_sub(1)?;
        match view.u16_le()? {
            1 => {
                read_count(view, 1)?;
                let [constant, rate, zero] = read_scalars(view)?;
                (zero.get() == 0.0).then_some(Self::Linear { constant, rate })
            }
            2 => {
                let [amplitude, phase, rate, offset] = read_scalars(view)?;
                Some(Self::Cosine {
                    amplitude,
                    phase,
                    rate,
                    offset,
                })
            }
            3 => Some(Self::Quotient(Box::new([
                Self::read_nested(view, depth)?,
                Self::read_nested(view, depth)?,
            ]))),
            4 => {
                read_count(view, 2)?;
                let [first, second, offset] = read_scalars(view)?;
                Some(Self::Combination {
                    factors: [first, second],
                    offset,
                    terms: Box::new([
                        Self::read_nested(view, depth)?,
                        Self::read_nested(view, depth)?,
                    ]),
                })
            }
            7 => {
                let [radius, slope, rate, phase, offset] = read_scalars(view)?;
                Some(Self::SphereSection {
                    radius,
                    slope,
                    rate,
                    phase,
                    offset,
                })
            }
            _ => None,
        }
    }

    /// The value at `t`, which can leave the finite range.
    pub(super) fn value(&self, t: f64) -> f64 {
        match self {
            Self::Linear { constant, rate } => constant.get() + rate.get() * t,
            Self::Cosine {
                amplitude,
                phase,
                rate,
                offset,
            } => amplitude.get() * (rate.get() * t - phase.get()).cos() + offset.get(),
            Self::Quotient(terms) => terms[0].value(t) / terms[1].value(t),
            Self::Combination {
                factors,
                offset,
                terms,
            } => {
                factors[0].get() * terms[0].value(t)
                    + factors[1].get() * terms[1].value(t)
                    + offset.get()
            }
            Self::SphereSection {
                radius,
                slope,
                rate,
                phase,
                offset,
            } => {
                radius.get() * (slope.get() * (rate.get() * t + phase.get()).cos()).atan()
                    + offset.get()
            }
        }
    }

    /// The scale, the offset, and the only term of a combination that uses
    /// one of its functions.
    fn single_term(&self) -> Option<(f64, f64, &Self)> {
        let Self::Combination {
            factors,
            offset,
            terms,
        } = self
        else {
            return None;
        };
        match factors.map(FiniteReal::get) {
            [factor, 0.0] => Some((factor, offset.get(), &terms[0])),
            [0.0, factor] => Some((factor, offset.get(), &terms[1])),
            _ => None,
        }
    }

    /// `(constant, rate)` of a linear function.
    fn linear(&self) -> Option<(f64, f64)> {
        if let Self::Linear { constant, rate } = self {
            return Some((constant.get(), rate.get()));
        }
        let (factor, offset, term) = self.single_term()?;
        let (constant, rate) = term.linear()?;
        Some((factor * constant + offset, factor * rate))
    }

    /// `[radius, slope, rate, phase]` of a sphere section on the equator's
    /// latitude origin.
    fn sphere_section(&self) -> Option<[f64; 4]> {
        if let Self::SphereSection {
            radius,
            slope,
            rate,
            phase,
            offset,
        } = self
        {
            return (offset.get() == 0.0)
                .then(|| [radius.get(), slope.get(), rate.get(), phase.get()]);
        }
        let (factor, offset, term) = self.single_term()?;
        let [radius, slope, rate, phase] = term.sphere_section()?;
        (offset == 0.0).then_some([factor * radius, slope, rate, phase])
    }

    fn harmonic(&self) -> Option<Harmonic> {
        match self {
            Self::Linear { constant, rate } => (rate.get() == 0.0).then(|| Harmonic {
                rate: 0.0,
                numerator: [constant.get(), 0.0, 0.0],
                denominator: UNIT_DENOMINATOR,
            }),
            Self::Cosine {
                amplitude,
                phase,
                rate,
                offset,
            } => {
                let rate = rate.get();
                if rate == 0.0 {
                    return None;
                }
                let (amplitude, phase) = (amplitude.get(), phase.get());
                Some(Harmonic {
                    rate: rate.abs(),
                    numerator: [
                        offset.get(),
                        amplitude * phase.cos(),
                        amplitude * phase.sin() * rate.signum(),
                    ],
                    denominator: UNIT_DENOMINATOR,
                })
            }
            Self::Quotient(terms) => {
                let [left, right] = [terms[0].harmonic()?, terms[1].harmonic()?];
                same_weights(left.denominator, right.denominator).then_some(Harmonic {
                    rate: shared_rate(left.rate, right.rate)?,
                    numerator: left.numerator,
                    denominator: right.numerator,
                })
            }
            Self::Combination {
                factors,
                offset,
                terms,
            } => {
                let factors = factors.map(FiniteReal::get);
                let scaled = |factor: f64, term: &Self| {
                    if factor == 0.0 {
                        return Some(None);
                    }
                    term.harmonic().map(Some)
                };
                let [left, right] = [
                    scaled(factors[0], &terms[0])?,
                    scaled(factors[1], &terms[1])?,
                ];
                let denominator = match (&left, &right) {
                    (Some(left), Some(right)) => {
                        if !same_weights(left.denominator, right.denominator) {
                            return None;
                        }
                        left.denominator
                    }
                    (Some(one), None) | (None, Some(one)) => one.denominator,
                    (None, None) => UNIT_DENOMINATOR,
                };
                let rate = shared_rate(
                    left.as_ref().map_or(0.0, |term| term.rate),
                    right.as_ref().map_or(0.0, |term| term.rate),
                )?;
                let coefficient = |term: &Option<Harmonic>, index: usize| {
                    term.as_ref().map_or(0.0, |term| term.numerator[index])
                };
                Some(Harmonic {
                    rate,
                    numerator: std::array::from_fn(|index| {
                        factors[0] * coefficient(&left, index)
                            + factors[1] * coefficient(&right, index)
                            + offset.get() * denominator[index]
                    }),
                    denominator,
                })
            }
            Self::SphereSection { .. } => None,
        }
    }
}

fn read_count(view: &mut View<'_>, count: u8) -> Option<()> {
    let first = view.u8()?;
    if first == 0x80 | count {
        return Some(());
    }
    (first == count && view.array::<3>()? == [0; 3]).then_some(())
}

fn read_scalars<const N: usize>(view: &mut View<'_>) -> Option<[FiniteReal; N]> {
    let mut values = [FiniteReal::ZERO; N];
    for value in &mut values {
        *value = finite_f64_le(view)?;
    }
    Some(values)
}

/// A p-curve over an angle `θ` whose neutral chart coordinates are quotients
/// of combinations of `1`, `cos θ`, and `sin θ` with one denominator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct E5Arc {
    /// Native parameter length of one radian.
    radian: f64,
    chart: ArcChart,
    weight: [f64; 3],
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ArcChart {
    /// The two chart coordinates.
    Planar([[f64; 3]; 2]),
    /// The direction of the azimuth, and the axial coordinate.
    Polar {
        radial: [[f64; 3]; 2],
        axial: [f64; 3],
    },
}

fn combine(row: [f64; 3], basis: [f64; 3]) -> f64 {
    row[0] * basis[0] + row[1] * basis[1] + row[2] * basis[2]
}

/// Chart coordinates of the constant, the cosine, and the sine term.
fn planar_chart(surface: &E5Surface, u: [f64; 3], v: [f64; 3]) -> ArcChart {
    let columns: [Point2; 3] =
        std::array::from_fn(|index| surface.neutral_uv([u[index], v[index]]));
    ArcChart::Planar([
        columns.map(|column| column.u),
        columns.map(|column| column.v),
    ])
}

impl E5Arc {
    /// The arc of `pcurve` on `surface`, for the forms that state one.
    pub(super) fn of(pcurve: &E5Pcurve, surface: &E5Surface) -> Option<Self> {
        match pcurve {
            E5Pcurve::Circle { center, radius, .. } => Some(Self::ellipse(
                surface,
                center.map(FiniteReal::get),
                [radius.get(); 2],
                [1.0, 0.0],
                radius.get(),
            )),
            E5Pcurve::Ellipse {
                center,
                radii,
                rotation,
                ..
            } => {
                let radii = radii.map(PositiveReal::get);
                let rotation = rotation.get();
                Some(Self::ellipse(
                    surface,
                    center.map(FiniteReal::get),
                    radii,
                    [rotation.cos(), rotation.sin()],
                    radii[0].hypot(radii[1]),
                ))
            }
            E5Pcurve::Functions { chart, .. } => Self::of_functions(chart, surface),
            E5Pcurve::Line { .. } | E5Pcurve::Jet { .. } | E5Pcurve::Nurbs { .. } => None,
        }
    }

    fn ellipse(
        surface: &E5Surface,
        center: [f64; 2],
        radii: [f64; 2],
        [cosine, sine]: [f64; 2],
        radian: f64,
    ) -> Self {
        Self {
            radian,
            chart: planar_chart(
                surface,
                [center[0], radii[0] * cosine, -radii[1] * sine],
                [center[1], radii[0] * sine, radii[1] * cosine],
            ),
            weight: UNIT_DENOMINATOR,
        }
    }

    fn of_functions([u, v]: &[ChartFunction; 2], surface: &E5Surface) -> Option<Self> {
        let axial = v.harmonic()?;
        if let Some(azimuth) = u.harmonic() {
            let rate = shared_rate(azimuth.rate, axial.rate).filter(|rate| *rate > 0.0)?;
            return same_weights(azimuth.denominator, axial.denominator).then(|| Self {
                radian: 1.0 / rate,
                chart: planar_chart(surface, azimuth.numerator, axial.numerator),
                weight: axial.denominator,
            });
        }
        let SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_),
        ) = surface.geometry
        else {
            return None;
        };
        let scale = surface.uv_scale.map(FiniteReal::get);
        let (origin, turn) = u.linear()?;
        let (origin, turn) = (scale[0] * origin, scale[0] * turn);
        let rate = axial.rate;
        if rate == 0.0 || !same_scalar(rate, turn.abs()) {
            return None;
        }
        let (sine, cosine) = origin.sin_cos();
        let sense = turn.signum();
        Some(Self {
            radian: 1.0 / rate,
            chart: ArcChart::Polar {
                radial: [[0.0, cosine, -sense * sine], [0.0, sine, sense * cosine]],
                axial: axial.numerator.map(|value| scale[1] * value),
            },
            weight: axial.denominator,
        })
    }

    /// The angle of a native parameter.
    pub(super) fn angle(&self, parameter: f64) -> f64 {
        parameter / self.radian
    }

    /// Neutral chart coordinates at `angle`. The azimuth of a polar arc is
    /// stated in one turn.
    pub(super) fn uv(&self, angle: f64) -> Point2 {
        let basis = [1.0, angle.cos(), angle.sin()];
        let weight = combine(self.weight, basis);
        match self.chart {
            ArcChart::Planar([u, v]) => {
                Point2::new(combine(u, basis) / weight, combine(v, basis) / weight)
            }
            ArcChart::Polar {
                radial: [x, y],
                axial,
            } => Point2::new(
                combine(y, basis).atan2(combine(x, basis)),
                combine(axial, basis) / weight,
            ),
        }
    }

    /// Center, cosine, and sine columns of an ellipse in the neutral chart.
    pub(super) fn ellipse_columns(&self) -> Option<[Point2; 3]> {
        let ArcChart::Planar([u, v]) = self.chart else {
            return None;
        };
        (self.weight == UNIT_DENOMINATOR)
            .then(|| std::array::from_fn(|index| Point2::new(u[index], v[index])))
    }

    /// The degree-2 rational curve through increasing `breaks`, which are
    /// angles. The curve parameter is the angle at each break.
    pub(super) fn geometry(
        &self,
        breaks: &[f64],
        refusal: &mut crate::nurbs::LaneRefusals,
        record: &str,
    ) -> Option<PcurveGeometry> {
        let (first, last) = (*breaks.first()?, *breaks.last()?);
        let middle = (first + last) * 0.5;
        let sign = combine(self.weight, [1.0, middle.cos(), middle.sin()]).signum();
        let mut bases = vec![[1.0, first.cos(), first.sin()]];
        let mut knots = vec![first; 3];
        for pair in breaks.windows(2) {
            let span = pair[1] - pair[0];
            let count = (span / std::f64::consts::FRAC_PI_2).ceil();
            if !span.is_finite() || span <= 0.0 || count > crate::MAX_EXACT_ARC_SPANS {
                return None;
            }
            let count = truncate_f64_to_usize(count).filter(|count| *count > 0)?;
            let step = span / f64_from_index(count)?;
            for index in 0..count {
                let start = pair[0] + f64_from_index(index)? * step;
                let end = if index + 1 == count {
                    pair[1]
                } else {
                    start + step
                };
                let middle = (start + end) * 0.5;
                bases.push([(step * 0.5).cos(), middle.cos(), middle.sin()]);
                bases.push([1.0, end.cos(), end.sin()]);
                knots.extend([end; 2]);
            }
        }
        knots.push(last);
        let weights = bases
            .iter()
            .map(|basis| Some(sign * combine(self.weight, *basis)).filter(|weight| *weight > 0.0))
            .collect::<Option<Vec<_>>>()?;
        let poles = || bases.iter().copied().zip(weights.iter().copied());
        match self.chart {
            ArcChart::Planar([u, v]) => {
                let points = poles()
                    .map(|(basis, weight)| {
                        Point2::new(
                            sign * combine(u, basis) / weight,
                            sign * combine(v, basis) / weight,
                        )
                    })
                    .collect::<Vec<_>>();
                crate::nurbs::note_refusal(
                    PcurveNurbs::from_lanes(2, knots, points, Some(weights), false),
                    refusal,
                    record,
                )
                .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
            }
            ArcChart::Polar {
                radial: [x, y],
                axial,
            } => {
                let rows = poles()
                    .map(|(basis, weight)| PolarNurbsPole {
                        radial: Point2::new(combine(x, basis) / weight, combine(y, basis) / weight),
                        axial: sign * combine(axial, basis) / weight,
                    })
                    .collect::<Vec<_>>();
                crate::nurbs::note_refusal(
                    PolarPcurveNurbs::from_lanes(2, knots, rows, Some(weights), false),
                    refusal,
                    record,
                )
                .map(|nurbs| PcurveGeometry::PolarNurbs { nurbs })
            }
        }
    }
}

/// The model-space conic of the chart curve `c + p cos θ + q sin θ` on a plane,
/// and the angle `δ` of its first principal axis. The curve parameter is
/// `θ − δ`.
pub(super) fn plane_conic(
    plane: &PlaneSurface,
    [center, p, q]: [Point2; 3],
) -> Option<(CurveGeometry, f64)> {
    let u_axis = *plane.frame().reference().as_raw();
    let v_axis = plane.frame().axis().as_raw().cross(u_axis);
    let lift = |chart: Point2| u_axis.scale(chart.u) + v_axis.scale(chart.v);
    let squares = [p.u.powi(2) + p.v.powi(2), q.u.powi(2) + q.v.powi(2)];
    let scale = squares[0].max(squares[1]);
    let inner = p.u * q.u + p.v * q.v;
    let orthogonal = inner.abs() <= PRINCIPAL_AXIS_RELATIVE * scale;
    let axis = if p.u * q.v - p.v * q.u > 0.0 {
        *plane.frame().axis().as_raw()
    } else {
        *plane.frame().axis().reversed().as_raw()
    };
    let center = plane.origin().get().translated(lift(center), 1.0);
    if orthogonal && (squares[0] - squares[1]).abs() <= PRINCIPAL_AXIS_RELATIVE * scale {
        let circle = CircleCurve::try_new(
            center,
            axis,
            lift(p).scale(1.0 / squares[0].sqrt()),
            squares[0].sqrt(),
        )
        .ok()?;
        return Some((
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            0.0,
        ));
    }
    let phase = if !orthogonal {
        0.5 * (2.0 * inner).atan2(squares[0] - squares[1])
    } else if squares[0] >= squares[1] {
        0.0
    } else {
        std::f64::consts::FRAC_PI_2
    };
    let (sine, cosine) = phase.sin_cos();
    let major = lift(Point2::new(
        p.u * cosine + q.u * sine,
        p.v * cosine + q.v * sine,
    ));
    let minor = lift(Point2::new(
        q.u * cosine - p.u * sine,
        q.v * cosine - p.v * sine,
    ));
    let [major_radius, minor_radius] = [major, minor].map(|axis| axis.dot(axis).sqrt());
    let ellipse = EllipseCurve::try_new(
        center,
        axis,
        major.scale(1.0 / major_radius),
        major_radius,
        minor_radius,
    )
    .ok()?;
    Some((
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        phase,
    ))
}

/// The section of a sphere by a plane through its center, in the native
/// parameter.
pub(super) fn great_circle(
    pcurve: &E5Pcurve,
    surface: &E5Surface,
) -> Option<SphericalGreatCirclePcurve> {
    let E5Pcurve::Functions { chart: [u, v], .. } = pcurve else {
        return None;
    };
    if !matches!(
        surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
    ) {
        return None;
    }
    let scale = surface.uv_scale.map(FiniteReal::get);
    let (origin, turn) = u.linear()?;
    let (origin, turn) = (scale[0] * origin, scale[0] * turn);
    let [radius, slope, rate, phase] = v.sphere_section()?;
    let latitude = scale[1] * radius;
    if !same_scalar(latitude.abs(), 1.0) || !same_scalar(rate.abs(), turn.abs()) {
        return None;
    }
    let phase = if rate.signum() == turn.signum() {
        phase
    } else {
        -phase
    };
    SphericalGreatCirclePcurve::try_new(origin, turn, origin - phase, latitude.signum() * slope)
        .ok()
}

#[cfg(test)]
mod tests;
