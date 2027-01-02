// SPDX-License-Identifier: Apache-2.0
//! Whether the stored geometry of a sketch has a relation between its own entities.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_ir::design::ops::sketch::{
    Operand, Planar, PlanarCurve, SketchRelation, SketchSpace, SpatialCurve,
};
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};
use cadmpeg_ir::design::stated_relation::Statement;
use cadmpeg_ir::eval::SpanBasis;
use cadmpeg_ir::geometry::nurbs::NurbsPoles;
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, OrthonormalFrame3, PositiveLength};
use cadmpeg_ir::units::Tolerances;
use std::f64::consts::{PI, TAU};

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

/// How the geometry of the sketch has `statement`, whose operands are all entities of the sketch
/// where `own`. An operand outside the sketch has no stored geometry, and leaves what its relation
/// states undecided. `None` where the geometry does not have it.
pub(super) fn agrees(
    context: &Context<'_>,
    statement: &Statement<Planar>,
    own: bool,
) -> Option<Reach> {
    let stored = |operand: &Operand<Planar>| match operand {
        Operand::Entity(entity) => curve(context, entity),
        Operand::Frame(_) | Operand::Model(_) => None,
    };
    let shape = |operand: &Operand<Planar>| Shape::of_planar(stored(operand)?);
    let track = |operand: &Operand<Planar>| Track::of_planar(stored(operand)?);
    holds(statement, own, shape, track)
}

/// Where the curves of a relation have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reach {
    /// On the curves. A line and a circle run on past their ends.
    Within,
    /// On the ellipse of an elliptical arc, past the ends of the arc, as stored rows of a point and
    /// of a tangent line can stand.
    Past,
}

/// How the relations of `statement` hold between the geometry that `shape` and `track` give.
pub(super) fn holds<S: SketchSpace>(
    statement: &Statement<S>,
    own: bool,
    shape: impl Fn(&Operand<S>) -> Option<Shape>,
    track: impl Fn(&Operand<S>) -> Option<Track>,
) -> Option<Reach> {
    let Statement::Relations(first, further) = statement else {
        return Some(Reach::Within);
    };
    let further = further.iter().map(|(_, relation)| relation);
    let reaches = std::iter::once(first).chain(further).map(|relation| {
        let tracks = |a, b| Some((track(a)?, track(b)?));
        let within = |holds: bool| holds.then_some(Reach::Within);
        let measured = relation.residual(&shape, None, &Tolerances::default());
        // The measure of a tangency knows no ends, and one past the arc of an ellipse is assumed.
        let tangent = match relation {
            SketchRelation::Tangent { a, b, .. } => tracks(a, b),
            _ => None,
        };
        if let Some((a, b)) = tangent.filter(|(a, b)| a.is_ellipse() || b.is_ellipse()) {
            if measured.is_some_and(Residual::holds) {
                let within = a.faces(&b) && b.faces(&a);
                return Some(if within { Reach::Within } else { Reach::Past });
            }
            return within(a.touches(&b, false)).or_else(|| {
                let past = !a.is_spline() && !b.is_spline();
                let past = past && a.whole().touches(&b.whole(), false);
                past.then_some(Reach::Past)
            });
        }
        if let Some(residual) = measured {
            return within(residual.holds());
        }
        match relation {
            _ if !own => Some(Reach::Within),
            SketchRelation::Fixed { .. } => Some(Reach::Within),
            SketchRelation::Tangent { a, b, .. } => {
                tracks(a, b).and_then(|(a, b)| within(a.touches(&b, false)))
            }
            SketchRelation::Curvature { a, b, .. } => {
                tracks(a, b).and_then(|(a, b)| within(a.touches(&b, true)))
            }
            SketchRelation::Coincident { a, b } => tracks(a, b).and_then(|(a, b)| a.meets(&b)),
            SketchRelation::Concentric { a, b } => {
                tracks(a, b).and_then(|(a, b)| within(a.shares_center(&b)))
            }
            SketchRelation::Equal { members } => {
                let radii = members.iter().map(|member| track(member)?.radius());
                let radii = radii.collect::<Option<Vec<_>>>().unwrap_or_default();
                let gap = Tolerances::default().linear.get();
                let equal = |radius: &f64| (radius - radii[0]).abs() <= gap;
                within(!radii.is_empty() && radii.iter().all(equal))
            }
            // No rule decides whether the geometry has the relation.
            _ => None,
        }
    });
    let reaches = reaches.collect::<Option<Vec<_>>>()?;
    reaches.into_iter().max()
}

/// The geometry of a sketch entity: a point, or a curve with the parameters of its ends. A line and
/// a circle run on past their ends.
#[derive(Debug, Clone)]
pub(in crate::design_v11) struct Track {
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
    fn degree(&self) -> Option<usize> {
        self.poles
            .len()
            .checked_add(1_usize)
            .and_then(|n| self.knots.len().checked_sub(n))
    }

    fn at(&self, parameter: f64) -> Option<Vector> {
        let basis = SpanBasis::at(&self.knots, self.poles.len(), parameter)?;
        basis.blend(|index| self.poles.get(index).copied())
    }

    /// The derivative of the spline. That of steps is zero.
    fn derivative(&self) -> Option<Self> {
        let degree = self.degree()?;
        if degree == 0 {
            let poles = self.poles.iter().map(|_| [0.0; 3]).collect();
            return Some(Self {
                knots: self.knots.clone(),
                poles,
            });
        }
        let factor = f64::from(u32::try_from(degree).ok()?);
        let legs = self
            .poles
            .windows(2)
            .enumerate()
            .map(|(index, leg)| {
                let i1 = index.checked_add(1_usize)?;
                let i2 = i1.checked_add(degree)?;
                let span = *self.knots.get(i2)? - *self.knots.get(i1)?;
                let leg = combine(leg[1], -1.0, leg[0]);
                Some(if span > 0.0 {
                    leg.map(|value| value * factor / span)
                } else {
                    [0.0; 3]
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let end = self.knots.len().checked_sub(1_usize)?;
        Some(Self {
            poles: legs,
            knots: self.knots.get(1_usize..end)?.to_vec(),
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
        let degree = poles
            .len()
            .checked_add(1_usize)
            .and_then(|n| knots.len().checked_sub(n))?;
        let ends = [*knots.get(degree)?, *knots.get(poles.len())?];
        let place = Net { knots, poles };
        let first = place.derivative()?;
        let second = first.derivative()?;
        (degree > 0 && ends[0] < ends[1]).then_some(Self {
            form: Form::Spline([place, first, second]),
            ends: Some(ends),
        })
    }

    pub(in crate::design_v11) fn of_planar(curve: &PlanarCurve) -> Option<Self> {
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

    pub(super) fn of_spatial(curve: &SpatialCurve) -> Option<Self> {
        let flat = |point: FinitePoint3| {
            let point = point.get();
            [point.x, point.y, point.z]
        };
        let curve = match curve {
            SpatialCurve::Point(point) => return Some(Self::point(flat(*point))),
            SpatialCurve::Bounded(curve) => curve,
        };
        let ends = curve.range.map(|range| [range.lower(), range.upper()]);
        let round = |center, frame: &OrthonormalFrame3, radii: [f64; 2]| {
            let reference = Vector3::from(*frame.reference());
            let axes = [reference, Vector3::from(*frame.axis()).cross(reference)];
            let axes = std::array::from_fn(|axis| {
                let direction = axes[axis].scale(radii[axis]);
                [direction.x, direction.y, direction.z]
            });
            Self::ellipse(flat(center), axes, ends)
        };
        Some(match &curve.carrier {
            InlineCurve::Line(line) => {
                let along = Vector3::from(line.direction());
                let along = [along.x, along.y, along.z];
                let origin = flat(line.origin());
                let [start, stop] = ends?;
                Self::line(combine(origin, start, along), combine(origin, stop, along))?
            }
            InlineCurve::Circle(circle) => {
                round(circle.center(), circle.frame(), [circle.radius().get(); 2])
            }
            InlineCurve::Ellipse(ellipse) => {
                let radii = [ellipse.major_radius().get(), ellipse.minor_radius().get()];
                round(ellipse.center(), ellipse.frame(), radii)
            }
            InlineCurve::Nurbs(curve) => {
                let NurbsPoles::Polynomial { points } = curve.pole_rows() else {
                    return None;
                };
                let poles = points.iter().copied().map(flat);
                let whole = Self::spline(curve.knots().to_vec(), poles.collect())?;
                // The piece can end inside the domain of its carrier.
                Self {
                    ends: ends.or(whole.ends),
                    ..whole
                }
            }
            _ => return None,
        })
    }

    /// Whether the curve is a line along `axis`, a unit vector.
    pub(super) fn runs_along(&self, axis: Vector) -> bool {
        let Form::Line { along, .. } = self.form else {
            return false;
        };
        length(combine(along, -dot(along, axis), axis)) <= WIDEST_TANGENT_SINE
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

    /// Whether the two are circles or ellipses about one center, or one of them the center of the
    /// other.
    fn shares_center(&self, other: &Self) -> bool {
        let center = |track: &Self| match track.form {
            Form::Point(center) | Form::Ellipse { center, .. } => Some(center),
            Form::Line { .. } | Form::Spline(_) => None,
        };
        let gap = Tolerances::default().linear.get();
        let centers = center(self).zip(center(other));
        centers.is_some_and(|(one, other)| apart(one, other) <= gap)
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

    /// The parameters of the ends, or of one turn of a closed ellipse.
    fn domain(&self) -> Option<[f64; 2]> {
        let closed = matches!(self.form, Form::Ellipse { .. });
        self.ends.or(closed.then_some([0.0, std::f64::consts::TAU]))
    }

    /// The curve without the ends of its arc. A spline has none past its ends.
    pub(in crate::design_v11) fn whole(&self) -> Self {
        let closed = matches!(self.form, Form::Ellipse { .. });
        Self {
            form: self.form.clone(),
            ends: self.ends.filter(|_| !closed),
        }
    }

    /// The parameter of the place of the curve that is nearest to `point`. A line and a circle run
    /// on past their ends; an ellipse and a spline do not.
    pub(in crate::design_v11) fn nearest(&self, point: Vector) -> Option<f64> {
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

    fn is_spline(&self) -> bool {
        matches!(self.form, Form::Spline(_))
    }

    fn is_ellipse(&self) -> bool {
        matches!(self.form, Form::Ellipse { .. }) && self.radius().is_none()
    }

    /// Whether one of the two is a point that lies on the other, or on the ellipse of the other past
    /// the ends of its arc.
    fn meets(&self, other: &Self) -> Option<Reach> {
        let gap = Tolerances::default().linear.get();
        let on = |point: &Self, curve: &Self| {
            let Form::Point(point) = point.form else {
                return false;
            };
            let nearest = curve.nearest(point);
            let place = nearest.and_then(|parameter| curve.place(parameter));
            place.is_some_and(|place| apart(place, point) <= gap)
        };
        if on(self, other) || on(other, self) {
            Some(Reach::Within)
        } else {
            let past = on(self, &other.whole()) || on(other, &self.whole());
            past.then_some(Reach::Past)
        }
    }

    /// The least and the greatest coordinate along `direction` between the parameters `ends`.
    pub(in crate::design_v11) fn extent(
        &self,
        ends: [f64; 2],
        direction: Vector,
    ) -> Option<[f64; 2]> {
        let along = |parameter: f64| Some(dot(self.place(parameter)?, direction));
        let turns = match &self.form {
            Form::Point(_) => return None,
            Form::Line { .. } => Vec::new(),
            Form::Ellipse { axes, .. } => {
                let [x, y] = axes.map(|axis| dot(axis, direction));
                let peak = y.atan2(x);
                let held = |angle: &f64| f64::rem_euclid(angle - ends[0], TAU) <= ends[1] - ends[0];
                [peak, peak + PI].into_iter().filter(held).collect()
            }
            Form::Spline(_) => extrema(along, ends)?,
        };
        let values = turns.into_iter().chain(ends).map(along);
        let values = values.collect::<Option<Vec<_>>>()?.into_iter();
        let pairs = values.map(|value| [value, value]);
        pairs.reduce(|[low, high], [a, b]| [low.min(a), high.max(b)])
    }

    /// The parameters of a piece of the curve from `start` to `end`. Where a closed spline meets
    /// itself, a piece starts at the low end of the domain and ends at the high end.
    pub(in crate::design_v11) fn piece(&self, [start, end]: [Vector; 2]) -> Option<[f64; 2]> {
        let [low, high] = self.domain()?;
        let gap = Tolerances::default().linear.get();
        let at = |point: Vector, bound: f64| {
            if apart(self.place(bound)?, point) <= gap {
                return Some(bound);
            }
            self.nearest(point)
        };
        Some([at(start, low)?, at(end, high)?])
    }

    fn place(&self, parameter: f64) -> Option<Vector> {
        match &self.form {
            Form::Spline([place, ..]) => place.at(parameter),
            _ => self.frame(parameter).map(|frame| frame.at),
        }
    }

    /// Whether the place where the whole ellipse is nearest to a tangent `line` is on the arc. A
    /// curve that is no arc of an ellipse, and one beside another curve than a line, has it.
    fn faces(&self, line: &Self) -> bool {
        let (Form::Ellipse { center, axes }, Form::Line { through, along }) =
            (&self.form, &line.form)
        else {
            return true;
        };
        let Some([from, to]) = self.ends else {
            return true;
        };
        let across = |vector: Vector| combine(vector, -dot(vector, *along), *along);
        let legs = axes.map(across);
        let normal = if length(legs[0]) >= length(legs[1]) {
            legs[0]
        } else {
            legs[1]
        };
        let far = dot(across(combine(*through, -1.0, *center)), normal);
        let away = dot(legs[1], normal).atan2(dot(legs[0], normal));
        let place = if far < 0.0 { away + PI } else { away };
        let past = f64::rem_euclid(place - from + WIDEST_TANGENT_SINE, TAU);
        past <= to - from + 2.0 * WIDEST_TANGENT_SINE
    }

    /// Whether the two curves have one tangent, and where `bent` one curvature, at an end of one of
    /// them that lies on the other, or whether a spline or an
    /// ellipse touches a line or a circle between its ends.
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
        let inside = |curve: &Self, beside: &Self| {
            let bends = matches!(curve.form, Form::Spline(_)) || curve.is_ellipse();
            let Some(ends) = curve.domain().filter(|_| bends) else {
                return false;
            };
            if !matches!(beside.form, Form::Line { .. }) && beside.radius().is_none() {
                return false;
            }
            let off = |parameter: f64| {
                let place = curve.place(parameter)?;
                Some(apart(beside.place(beside.nearest(place)?)?, place))
            };
            let Some(turns) = extrema(off, ends) else {
                return false;
            };
            turns.into_iter().any(|parameter| {
                let frame = curve.frame(parameter);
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
    const PREV_SAMPLE: u32 = SAMPLES - 1;
    let parameter = |step: u32| low + (high - low) * f64::from(step) / f64::from(SAMPLES);
    let values = (0..=SAMPLES).map(|step| value(parameter(step)));
    let values = values.collect::<Option<Vec<_>>>()?;
    let mut turns = Vec::new();
    for cell in [[0, 1], [PREV_SAMPLE, SAMPLES]] {
        for peak in [false, true] {
            turns.push(narrow(&value, cell.map(parameter), peak)?);
        }
    }
    for (step, sides) in (1_u32..).zip(values.windows(3)) {
        if (sides[1] - sides[0]) * (sides[2] - sides[1]) > 0.0 {
            continue;
        }
        let peak = sides[1] >= sides[0];
        let prev = step.checked_sub(1_u32)?;
        let next = step.checked_add(1_u32)?;
        let cell = [prev, next].map(parameter);
        turns.push(narrow(&value, cell, peak)?);
    }
    Some(turns)
}

/// The parameter of the maximum of `value` in a cell where `peak`, or else of its minimum.
fn narrow(value: impl Fn(f64) -> Option<f64>, cell: [f64; 2], peak: bool) -> Option<f64> {
    let signed = |parameter| {
        let value = value(parameter)?;
        Some(if peak { -value } else { value })
    };
    let middle = f64::midpoint(cell[0], cell[1]);
    let start = Minimum {
        parameter: middle,
        value: signed(middle)?,
    };
    narrowed(cell, start, STEPS, f64::NEG_INFINITY, |parameter| {
        signed(parameter).ok_or(())
    })
    .ok()
    .map(|extremum| extremum.parameter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point2;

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
    fn an_extent_holds_the_turns_between_the_ends() {
        let near = |[a, b]: [f64; 2], [c, d]: [f64; 2]| {
            assert!((a - c).abs() < 1e-9 && (b - d).abs() < 1e-9, "{a} {b}");
        };
        let round = Track::ellipse([1.0, 0.0, 0.0], [[4.0, 0.0, 0.0], [0.0, 2.0, 0.0]], None);
        let level = [1.0, 0.0, 0.0];
        near(round.extent([0.0, TAU], level).unwrap(), [-3.0, 5.0]);
        near(round.extent([QUARTER, PI], level).unwrap(), [-3.0, 1.0]);
        let upright = [0.0, 1.0, 0.0];
        near(round.extent([0.0, PI], upright).unwrap(), [0.0, 2.0]);
        let bent = parabola();
        // 10 t^2 - 10 t has its least value, -2.5, at t = 1 / 2.
        let slope = [-0.5, 1.0, 0.0];
        near(bent.extent([0.0, 1.0], slope).unwrap(), [-2.5, 0.0]);
        near(bent.extent([0.0, 0.25], slope).unwrap(), [-1.875, 0.0]);
        let ends = [[5.0, 0.625, 0.0], [20.0, 10.0, 0.0]];
        near(bent.piece(ends).unwrap(), [0.25, 1.0]);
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

    /// `docs/formats/sldprt.md`, "relation rows": the measure of a line and an ellipse knows no ends.
    #[test]
    fn a_statement_on_an_elliptical_arc_reads_the_ends_of_the_arc() {
        use cadmpeg_ir::design::ids::SketchEntityId;
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::scalar::{Angle, UnitVector2};
        use cadmpeg_test_support::ids::mint;

        let at = |u, v| FinitePoint2::new(Point2::new(u, v)).expect("a point");
        let arc = PlanarCurve::Ellipse {
            center: at(0.0, 0.0),
            major: UnitVector2::new([1.0, 0.0]).expect("a direction"),
            radii: [4.0, 2.0].map(|radius| PositiveLength::new(radius).expect("a radius")),
            range: Some([0.0, QUARTER].map(|angle| Angle::new(angle).expect("an angle"))),
        };
        let upright = |u| PlanarCurve::Line {
            start: at(u, -5.0),
            end: at(u, 5.0),
        };
        let own = |name: &str| {
            let id = format!("sldprt:model:sketch-entity#test:{name}");
            Operand::<Planar>::Entity(mint::<SketchEntityId>(&id))
        };
        let (one, two) = (own("one"), own("two"));
        let held = |relation, other: &PlanarCurve| {
            let stored = |operand: &Operand<Planar>| if *operand == two { &arc } else { other };
            let statement = Statement::Relations(relation, Vec::new());
            let shape = |operand: &Operand<Planar>| Shape::of_planar(stored(operand));
            let track = |operand: &Operand<Planar>| Track::of_planar(stored(operand));
            holds(&statement, true, shape, track)
        };
        let tangent = || SketchRelation::Tangent {
            a: one.clone(),
            b: two.clone(),
            contact: None,
        };
        let coincident = || SketchRelation::Coincident {
            a: one.clone(),
            b: two.clone(),
        };
        assert_eq!(held(tangent(), &upright(4.0)), Some(Reach::Within));
        assert_eq!(held(tangent(), &upright(-4.0)), Some(Reach::Past));
        // The tolerance of a tangency grows as the ellipse does beside a short line.
        let short = |u| PlanarCurve::Line {
            start: at(u, -0.5),
            end: at(u, 0.5),
        };
        assert_eq!(held(tangent(), &short(4.0 + 3e-6)), Some(Reach::Within));
        assert_eq!(held(tangent(), &short(-4.0 - 3e-6)), Some(Reach::Past));
        assert_eq!(held(tangent(), &upright(-3.0)), None);
        // A spline that ends on the ellipse past the arc, along its tangent there.
        let points = [[-4.0, 0.0], [-4.0, 1.0], [-6.0, 2.0]];
        let points = points.map(|[u, v]| Point2::new(u, v)).to_vec();
        let poles = PcurveNurbsPoles::Polynomial { points };
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let spline = PcurveNurbs::new(2, knots, poles, false).expect("a spline");
        assert_eq!(held(tangent(), &PlanarCurve::Nurbs(spline)), None);
        for (point, reach) in [
            (at(4.0, 0.0), Some(Reach::Within)),
            (at(-4.0, 0.0), Some(Reach::Past)),
            (at(-3.0, 0.0), None),
        ] {
            assert_eq!(held(coincident(), &PlanarCurve::Point(point)), reach);
        }
    }

    #[test]
    fn a_point_is_on_an_ellipse_past_its_ends_where_no_tangency_is() {
        let axes = [[4.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let part = Track::ellipse([0.0; 3], axes, Some([0.0, QUARTER]));
        let point = |u, v| Track::point([u, v, 0.0]);
        let within = Some(Reach::Within);
        assert_eq!(part.meets(&point(0.0, 2.0)), within);
        assert_eq!(part.meets(&point(8.0_f64.sqrt(), 2.0_f64.sqrt())), within);
        assert_eq!(part.meets(&point(0.0, -2.0)), Some(Reach::Past));
        assert_eq!(part.meets(&point(0.0, -1.0)), None);
        let arc = circle([0.0; 2], 4.0, Some([0.0, QUARTER]));
        assert_eq!(arc.meets(&point(-4.0, 0.0)), within);
        // The line is tangent to the whole ellipse at (-4, 0).
        let upright = line([-4.0, 0.0], [-4.0, 5.0]);
        let whole = Track::ellipse([0.0; 3], axes, None);
        assert!(whole.touches(&upright, false) && !part.touches(&upright, false));
        // The line touches the ellipse at (0, 2), an end of the arc, or at (0, -2), past it.
        let level = |height: f64| line([-5.0, height], [5.0, height]);
        assert!(whole.touches(&level(2.0), false) && part.touches(&level(2.0), false));
        assert!(whole.touches(&level(-2.0), false) && !part.touches(&level(-2.0), false));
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
        assert_eq!(slender.meets(&near), within);
    }

    #[test]
    fn a_spline_in_space_ends_where_its_piece_does() {
        use cadmpeg_ir::design::ops::sketch::BoundedCurve;
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::IncreasingParameterInterval;

        // (20 t, 0, 10 t^2), of which the piece ends at t = 1 / 2.
        let points = [[0.0, 0.0], [10.0, 0.0], [20.0, 10.0]];
        let points = points.map(|[x, z]| FinitePoint3::new(Point3::new(x, 0.0, z)));
        let points = points.map(|point| point.expect("a point")).to_vec();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let poles = NurbsPoles::Polynomial { points };
        let carrier = NurbsCurve::new(2, knots, poles, false).expect("a spline");
        let piece = SpatialCurve::Bounded(BoundedCurve {
            range: IncreasingParameterInterval::new([0.0, 0.5]),
            ..BoundedCurve::new(InlineCurve::Nurbs(carrier))
        });
        let piece = Track::of_spatial(&piece).expect("a track");
        let on = piece.meets(&Track::point([10.0, 0.0, 2.5]));
        assert_eq!(on, Some(Reach::Within));
        assert_eq!(piece.meets(&Track::point([20.0, 0.0, 10.0])), None);
        // Between its ends the piece touches the line through (5, 0, 0.625) with the slope 1 / 4.
        let line = Track::line([2.5, 0.0, 0.0], [12.5, 0.0, 2.5]).expect("a line");
        assert!(piece.touches(&line, false));
    }

    #[test]
    fn a_line_runs_along_an_axis_in_either_direction() {
        let line = Track::line([1.0, 2.0, 9.0], [1.0, 2.0, 3.0]).expect("a line");
        assert!(line.runs_along([0.0, 0.0, 1.0]) && !line.runs_along([1.0, 0.0, 0.0]));
        assert!(!circle([0.0; 2], 1.0, None).runs_along([0.0, 0.0, 1.0]));
    }

    #[test]
    fn circles_in_space_share_a_center_or_a_radius() {
        let upright = |center, radius: f64| {
            Track::ellipse(center, [[radius, 0.0, 0.0], [0.0, 0.0, radius]], None)
        };
        let flat = circle([1.0, 2.0], 3.0, None);
        assert!(flat.shares_center(&upright([1.0, 2.0, 0.0], 5.0)));
        assert!(flat.shares_center(&Track::point([1.0, 2.0, 0.0])));
        assert!(!flat.shares_center(&upright([1.0, 2.0, 1.0], 3.0)));
        assert_eq!(upright([0.0; 3], 5.0).radius(), Some(5.0));
        let ellipse = Track::ellipse([0.0; 3], [[4.0, 0.0, 0.0], [0.0, 2.0, 0.0]], None);
        assert_eq!(ellipse.radius(), None);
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
            assert_eq!(
                [on.meets(&curve), curve.meets(&on)],
                [Some(Reach::Within); 2]
            );
            assert_eq!(off.meets(&curve), None);
        }
    }
}
