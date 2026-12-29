// SPDX-License-Identifier: Apache-2.0
//! Whether the stored geometry of a sketch has a relation between its own entities.

use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve, SketchRelation, SketchSpace};
use cadmpeg_ir::design::sketch_measure::Shape;
use cadmpeg_ir::design::stated_relation::Statement;
use cadmpeg_ir::eval::SpanBasis;
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
use cadmpeg_ir::scalar::{FinitePoint2, PositiveLength};
use cadmpeg_ir::units::Tolerances;

use super::super::swept::Context;
use super::relation_groups::curve;

/// Largest sine of the angle between two tangents that are one.
const WIDEST_TANGENT_SINE: f64 = 1.0e-3;
/// Largest part of a curvature by which two equal curvatures differ, and the largest difference of
/// two curvatures near zero, per millimetre.
const EPS_CURVATURE: f64 = 1.0e-3;
const EPS_FLAT: f64 = 1.0e-6;
/// The parameters at which a distance from a spline is compared, and the steps that narrow an
/// extremum of it.
const SAMPLES: u32 = 256;
const STEPS: u32 = 48;

type Vector = [f64; 3];

/// Whether the geometry of the sketch has `statement`, whose operands are all entities of the
/// sketch where `own`. An operand outside the sketch has no stored geometry, and leaves what its
/// relation states undecided.
pub(super) fn agrees(context: &Context<'_>, statement: &Statement<Planar>, own: bool) -> bool {
    let stored = |operand: &Operand<Planar>| match operand {
        Operand::Entity(entity) => curve(context, entity),
        Operand::Frame(_) | Operand::Model(_) => None,
    };
    let shape = |operand: &Operand<Planar>| Shape::of_planar(stored(operand)?);
    let track = |operand: &Operand<Planar>| Track::of_planar(stored(operand)?);
    holds(statement, own, shape, track)
}

/// Whether the relations of `statement` hold between the geometry that `shape` and `track` give.
pub(super) fn holds<S: SketchSpace>(
    statement: &Statement<S>,
    own: bool,
    shape: impl Fn(&Operand<S>) -> Option<Shape>,
    track: impl Fn(&Operand<S>) -> Option<Track>,
) -> bool {
    let Statement::Relations(first, further) = statement else {
        return true;
    };
    let further = further.iter().map(|(_, relation)| relation);
    std::iter::once(first).chain(further).all(|relation| {
        if let Some(residual) = relation.residual(&shape, None, &Tolerances::default()) {
            return residual.holds();
        }
        let tracks = |a, b| Some((track(a)?, track(b)?));
        match relation {
            _ if !own => true,
            SketchRelation::Fixed { .. } => true,
            SketchRelation::Tangent { a, b, .. } => {
                tracks(a, b).is_some_and(|(a, b)| a.touches(&b, false))
            }
            SketchRelation::Curvature { a, b, .. } => {
                tracks(a, b).is_some_and(|(a, b)| a.touches(&b, true))
            }
            SketchRelation::Coincident { a, b } => tracks(a, b).is_some_and(|(a, b)| a.meets(&b)),
            // No rule decides whether the geometry has the relation.
            _ => false,
        }
    })
}

/// The geometry of a sketch entity: a point, or a curve with the parameters of its ends. A line and
/// a circle run on past their ends.
#[derive(Debug, Clone)]
pub(super) struct Track {
    form: Form,
    ends: Option<[f64; 2]>,
}

#[derive(Debug, Clone)]
enum Form {
    Point(Vector),
    Line {
        through: Vector,
        along: Vector,
    },
    /// `center + cos(t) * axes[0] + sin(t) * axes[1]`.
    Ellipse {
        center: Vector,
        axes: [Vector; 2],
    },
    /// A spline and its first two derivatives.
    Spline([Net; 3]),
}

/// The knots and the control points of a spline.
#[derive(Debug, Clone)]
struct Net {
    knots: Vec<f64>,
    poles: Vec<Vector>,
}

/// A place on a curve, with the unit tangent and the curvature vector there.
#[derive(Debug, Clone, Copy)]
struct Frame {
    at: Vector,
    along: Vector,
    bend: Vector,
}

fn combine(a: Vector, scale: f64, b: Vector) -> Vector {
    std::array::from_fn(|axis| scale.mul_add(b[axis], a[axis]))
}

fn dot(a: Vector, b: Vector) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn length(a: Vector) -> f64 {
    dot(a, a).sqrt()
}

fn apart(a: Vector, b: Vector) -> f64 {
    length(combine(a, -1.0, b))
}

impl Net {
    fn degree(&self) -> usize {
        self.knots.len() - self.poles.len() - 1
    }

    fn at(&self, parameter: f64) -> Option<Vector> {
        let basis = SpanBasis::at(&self.knots, self.poles.len(), parameter)?;
        basis.blend(|index| self.poles.get(index).copied())
    }

    /// The derivative of the spline. That of steps is zero.
    fn derivative(&self) -> Option<Self> {
        let degree = self.degree();
        if degree == 0 {
            let poles = vec![[0.0; 3]; self.poles.len()];
            return Some(Self {
                knots: self.knots.clone(),
                poles,
            });
        }
        let factor = f64::from(u32::try_from(degree).ok()?);
        let legs = self.poles.windows(2).enumerate().map(|(index, leg)| {
            let span = self.knots[index + degree + 1] - self.knots[index + 1];
            let leg = combine(leg[1], -1.0, leg[0]);
            if span > 0.0 {
                leg.map(|value| value * factor / span)
            } else {
                [0.0; 3]
            }
        });
        Some(Self {
            poles: legs.collect(),
            knots: self.knots[1..self.knots.len() - 1].to_vec(),
        })
    }
}

impl Track {
    pub(super) fn point(at: Vector) -> Self {
        Self {
            form: Form::Point(at),
            ends: None,
        }
    }

    /// The line through `start` and `end`.
    pub(super) fn line(start: Vector, end: Vector) -> Option<Self> {
        let along = combine(end, -1.0, start);
        let span = length(along);
        (span > 0.0).then(|| Self {
            form: Form::Line {
                through: start,
                along: along.map(|value| value / span),
            },
            ends: Some([0.0, span]),
        })
    }

    pub(super) fn ellipse(center: Vector, axes: [Vector; 2], ends: Option<[f64; 2]>) -> Self {
        Self {
            form: Form::Ellipse { center, axes },
            ends,
        }
    }

    /// The polynomial spline of `knots` and `poles` over its domain.
    pub(super) fn spline(knots: Vec<f64>, poles: Vec<Vector>) -> Option<Self> {
        let degree = knots.len().checked_sub(poles.len() + 1)?;
        let ends = [*knots.get(degree)?, *knots.get(poles.len())?];
        let place = Net { knots, poles };
        let first = place.derivative()?;
        let second = first.derivative()?;
        (degree > 0 && ends[0] < ends[1]).then_some(Self {
            form: Form::Spline([place, first, second]),
            ends: Some(ends),
        })
    }

    fn of_planar(curve: &PlanarCurve) -> Option<Self> {
        let flat = |point: &FinitePoint2| {
            let point = point.get();
            [point.u, point.v, 0.0]
        };
        let round = |center, radius: &PositiveLength, ends| {
            let radius = radius.get();
            Self::ellipse(center, [[radius, 0.0, 0.0], [0.0, radius, 0.0]], ends)
        };
        Some(match curve {
            PlanarCurve::Point(point) => Self::point(flat(point)),
            PlanarCurve::Line { start, end } => Self::line(flat(start), flat(end))?,
            PlanarCurve::Circle { center, radius } => round(flat(center), radius, None),
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => round(flat(center), radius, Some([start.get(), end.get()])),
            PlanarCurve::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let [long, short] = radii.map(PositiveLength::get);
                let major = major.get();
                let axes = [
                    [long * major[0], long * major[1], 0.0],
                    [-short * major[1], short * major[0], 0.0],
                ];
                let ends = range.map(|range| range.map(cadmpeg_ir::scalar::Angle::get));
                Self::ellipse(flat(center), axes, ends)
            }
            PlanarCurve::Nurbs(curve) => {
                let PcurveNurbsPoles::Polynomial { points } = curve.pole_rows() else {
                    return None;
                };
                Self::spline(curve.knots().to_vec(), points.iter().map(flat).collect())?
            }
            _ => return None,
        })
    }

    /// The place of the curve at `parameter`. `None` where its tangent has no direction.
    fn frame(&self, parameter: f64) -> Option<Frame> {
        let (at, first, second) = match &self.form {
            Form::Point(_) => return None,
            Form::Line { through, along } => {
                (combine(*through, parameter, *along), *along, [0.0; 3])
            }
            Form::Ellipse { center, axes } => {
                let (sin, cos) = parameter.sin_cos();
                let turned = |x: f64, y: f64| combine(axes[0].map(|value| x * value), y, axes[1]);
                let out = turned(cos, sin);
                (
                    combine(*center, 1.0, out),
                    turned(-sin, cos),
                    out.map(|value| -value),
                )
            }
            Form::Spline([place, first, second]) => (
                place.at(parameter)?,
                first.at(parameter)?,
                second.at(parameter)?,
            ),
        };
        let speed = length(first);
        (speed > 0.0).then(|| {
            let along = first.map(|value| value / speed);
            let across = combine(second, -dot(second, along), along);
            Frame {
                at,
                along,
                bend: across.map(|value| value / (speed * speed)),
            }
        })
    }

    fn end_frames(&self) -> impl Iterator<Item = Frame> + '_ {
        let ends = self.ends.into_iter().flatten();
        ends.filter_map(|parameter| self.frame(parameter))
    }

    /// The radius of a circle.
    fn radius(&self) -> Option<f64> {
        let Form::Ellipse { axes, .. } = &self.form else {
            return None;
        };
        let radii = axes.map(length);
        let round = (radii[0] - radii[1]).abs() <= f64::EPSILON * radii[0];
        round.then_some(radii[0])
    }

    /// The parameters of the ends, or of one turn of a closed ellipse.
    fn domain(&self) -> Option<[f64; 2]> {
        let closed = matches!(self.form, Form::Ellipse { .. });
        self.ends.or(closed.then_some([0.0, std::f64::consts::TAU]))
    }

    /// The curve without the ends of its arc. A spline has none past its ends.
    fn whole(&self) -> Self {
        let closed = matches!(self.form, Form::Ellipse { .. });
        Self {
            form: self.form.clone(),
            ends: self.ends.filter(|_| !closed),
        }
    }

    /// The parameter of the place of the curve that is nearest to `point`. A line and a circle run
    /// on past their ends; an ellipse and a spline do not.
    fn nearest(&self, point: Vector) -> Option<f64> {
        match &self.form {
            Form::Point(_) => None,
            Form::Line { through, along } => Some(dot(combine(point, -1.0, *through), *along)),
            Form::Ellipse { center, axes } if self.radius().is_some() => {
                let from = combine(point, -1.0, *center);
                let [x, y] = axes.map(|axis| dot(from, axis));
                Some(y.atan2(x))
            }
            Form::Ellipse { .. } | Form::Spline(_) => {
                let off = |parameter: f64| Some(apart(self.place(parameter)?, point));
                let [low, high] = self.domain()?;
                let inside = extrema(off, [low, high])?;
                let near = |parameter: f64| Some((off(parameter)?, parameter));
                let near = inside.into_iter().chain([low, high]).filter_map(near);
                let near = near.min_by(|(one, _), (other, _)| one.total_cmp(other));
                near.map(|(_, parameter)| parameter)
            }
        }
    }

    /// Whether one of the two is a point that lies on the other. A stored relation can hold a point
    /// on an ellipse past the ends of its arc, as on a circle.
    fn meets(&self, other: &Self) -> bool {
        let gap = Tolerances::default().linear.get();
        let on = |point: &Self, curve: &Self| {
            let Form::Point(point) = point.form else {
                return false;
            };
            let nearest = curve.nearest(point);
            let place = nearest.and_then(|parameter| curve.place(parameter));
            place.is_some_and(|place| apart(place, point) <= gap)
        };
        on(self, &other.whole()) || on(other, &self.whole())
    }

    fn place(&self, parameter: f64) -> Option<Vector> {
        match &self.form {
            Form::Spline([place, ..]) => place.at(parameter),
            _ => self.frame(parameter).map(|frame| frame.at),
        }
    }

    /// Whether the two curves have one tangent, and where `bent` one curvature, at an end of one of
    /// them that lies on the other, or whether a spline touches a line or a circle between its ends.
    fn touches(&self, other: &Self, bent: bool) -> bool {
        let gap = Tolerances::default().linear.get();
        let one = |a: Frame, b: Frame| {
            let sine = length(combine(a.along, -dot(a.along, b.along), b.along));
            let curved = length(a.bend).max(length(b.bend));
            sine <= WIDEST_TANGENT_SINE
                && (!bent || apart(a.bend, b.bend) <= (EPS_CURVATURE * curved).max(EPS_FLAT))
        };
        let at_ends = |curve: &Self, beside: &Self| {
            curve.end_frames().any(|end| {
                let nearest = beside.nearest(end.at);
                let place = nearest.and_then(|parameter| beside.frame(parameter));
                place.is_some_and(|place| apart(place.at, end.at) <= gap && one(end, place))
            })
        };
        let inside = |spline: &Self, beside: &Self| {
            let (Form::Spline(_), Some(ends)) = (&spline.form, spline.ends) else {
                return false;
            };
            if !matches!(beside.form, Form::Line { .. }) && beside.radius().is_none() {
                return false;
            }
            let off = |parameter: f64| {
                let place = spline.place(parameter)?;
                Some(apart(beside.place(beside.nearest(place)?)?, place))
            };
            let Some(turns) = extrema(off, ends) else {
                return false;
            };
            turns.into_iter().any(|parameter| {
                let frame = spline.frame(parameter);
                let near = frame.and_then(|frame| beside.frame(beside.nearest(frame.at)?));
                let pair = frame.zip(near);
                pair.is_some_and(|(a, b)| apart(a.at, b.at) <= gap && one(a, b))
            })
        };
        at_ends(self, other) || at_ends(other, self) || inside(self, other) || inside(other, self)
    }
}

/// The parameters inside `ends` at which `value` can have a minimum or a maximum. A turn between
/// an end and the sample beside it shows in no three samples, so those cells give both.
fn extrema(value: impl Fn(f64) -> Option<f64>, [low, high]: [f64; 2]) -> Option<Vec<f64>> {
    let parameter = |step: u32| low + (high - low) * f64::from(step) / f64::from(SAMPLES);
    let values = (0..=SAMPLES).map(|step| value(parameter(step)));
    let values = values.collect::<Option<Vec<_>>>()?;
    let mut turns = Vec::new();
    for cell in [[0, 1], [SAMPLES - 1, SAMPLES]] {
        for peak in [false, true] {
            turns.push(narrow(&value, cell.map(parameter), peak)?);
        }
    }
    for (step, sides) in (1..).zip(values.windows(3)) {
        if (sides[1] - sides[0]) * (sides[2] - sides[1]) > 0.0 {
            continue;
        }
        let peak = sides[1] >= sides[0];
        let cell = [step - 1, step + 1].map(parameter);
        turns.push(narrow(&value, cell, peak)?);
    }
    Some(turns)
}

/// The parameter of the maximum of `value` in a cell where `peak`, or else of its minimum.
fn narrow(
    value: impl Fn(f64) -> Option<f64>,
    [mut from, mut to]: [f64; 2],
    peak: bool,
) -> Option<f64> {
    for _ in 0..STEPS {
        let third = (to - from) / 3.0;
        let (near, far) = (value(from + third)?, value(to - third)?);
        if (near > far) == peak {
            to -= third;
        } else {
            from += third;
        }
    }
    Some(f64::midpoint(from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

    fn line([u, v]: [f64; 2], [x, y]: [f64; 2]) -> Track {
        Track::line([u, v, 0.0], [x, y, 0.0]).expect("a line")
    }

    fn circle([u, v]: [f64; 2], radius: f64, ends: Option<[f64; 2]>) -> Track {
        let axes = [[radius, 0.0, 0.0], [0.0, radius, 0.0]];
        Track::ellipse([u, v, 0.0], axes, ends)
    }

    /// (20 t, 10 t^2) for t from 0 to 1. Its curvature at t = 0 is 20 / 20^2 = 1 / 20.
    fn parabola() -> Track {
        let poles = vec![[0.0; 3], [10.0, 0.0, 0.0], [20.0, 10.0, 0.0]];
        Track::spline(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], poles).expect("a spline")
    }

    #[test]
    fn a_spline_is_tangent_to_a_curve_that_it_meets_with_one_direction() {
        let spline = parabola();
        for (other, touching) in [
            (line([-5.0, 0.0], [0.0, 0.0]), true),
            (line([30.0, 20.0], [20.0, 10.0]), true),
            // The carrier of the line reaches the end of the spline.
            (line([-9.0, 0.0], [-5.0, 0.0]), true),
            // The slope at t = 1 / 2 is 1 / 2.
            (line([0.0, -2.5], [40.0, 17.5]), true),
            (line([0.0, -3.0], [40.0, 17.0]), false),
            (line([0.0, -5.0], [0.0, 0.0]), false),
            (line([-5.0, 1.0], [-1.0, 1.0]), false),
            (circle([0.0, 5.0], 5.0, Some([-QUARTER, 0.0])), true),
        ] {
            assert_eq!(spline.touches(&other, false), touching, "{other:?}");
            assert_eq!(other.touches(&spline, false), touching, "{other:?}");
        }
    }

    #[test]
    fn two_curves_have_one_curvature_where_their_bends_are_one() {
        let spline = parabola();
        let arc = |radius: f64| circle([0.0, radius], radius, Some([-QUARTER, 0.0]));
        assert!(spline.touches(&arc(20.0), true));
        assert!(!spline.touches(&arc(5.0), true));
        // The bend of the arc below the spline has the other side.
        let below = circle([0.0, -20.0], 20.0, Some([0.0, QUARTER]));
        assert!(below.touches(&spline, false) && !below.touches(&spline, true));
        assert!(!arc(2.0).touches(&arc(3.0), true));
        assert!(!line([-5.0, 0.0], [0.0, 0.0]).touches(&spline, true));
    }

    #[test]
    fn a_point_is_on_an_ellipse_past_its_ends_where_no_tangency_is() {
        let axes = [[4.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let part = Track::ellipse([0.0; 3], axes, Some([0.0, QUARTER]));
        let point = |u, v| Track::point([u, v, 0.0]);
        assert!(part.meets(&point(0.0, 2.0)) && part.meets(&point(8.0_f64.sqrt(), 2.0_f64.sqrt())));
        assert!(part.meets(&point(0.0, -2.0)) && !part.meets(&point(0.0, -1.0)));
        assert!(circle([0.0; 2], 4.0, Some([0.0, QUARTER])).meets(&point(-4.0, 0.0)));
        // The line is tangent to the whole ellipse at (-4, 0).
        let upright = line([-4.0, 0.0], [-4.0, 5.0]);
        let whole = Track::ellipse([0.0; 3], axes, None);
        assert!(whole.touches(&upright, false) && !part.touches(&upright, false));
        let rest = Track::ellipse([0.0; 3], axes, Some([2.0, 3.0]));
        assert!(!part.touches(&rest, false));
        // Along the normal at the angle pi / 4 of a slender ellipse, half the tolerance away.
        let slender = Track::ellipse([0.0; 3], [[100.0, 0.0, 0.0], [0.0, 1.0, 0.0]], None);
        let half = 0.5 * Tolerances::default().linear.get();
        let on = 0.5_f64.sqrt();
        let normal = [on / 100.0, on].map(|value| value / (on * on / 1.0e4 + on * on).sqrt());
        let near = point(
            100.0f64.mul_add(on, -half * normal[0]),
            half.mul_add(-normal[1], on),
        );
        assert!(slender.meets(&near));
    }

    #[test]
    fn a_point_is_on_an_ellipse_or_a_spline_or_beside_it() {
        let ellipse = Track::ellipse([1.0, 0.0, 0.0], [[4.0, 0.0, 0.0], [0.0, 2.0, 0.0]], None);
        let point = |u, v| Track::point([u, v, 0.0]);
        for (curve, on, off) in [
            (
                ellipse,
                point(1.0 + 2.0 * 2.0_f64.sqrt(), 2.0_f64.sqrt()),
                point(4.0, 2.0),
            ),
            (parabola(), point(10.0, 2.5), point(10.0, 3.0)),
            // The first sample beside the end is at 20 / 256.
            (parabola(), point(0.02, 0.000_01), point(-0.02, 0.0)),
        ] {
            assert!(on.meets(&curve) && curve.meets(&on));
            assert!(!off.meets(&curve));
        }
    }
}
