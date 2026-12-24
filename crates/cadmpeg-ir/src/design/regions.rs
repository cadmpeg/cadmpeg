// SPDX-License-Identifier: Apache-2.0
//! The planar arrangement of a sketch (cadir-v11.md §6.1, "Profiles and
//! regions").
//!
//! A region names a whole entity or the `index`-th of the `count` pieces into
//! which the other non-construction curves of the sketch cut it. This module
//! cuts each curve. [`Arrangement::region`] maps the parameter intervals of a
//! trimmed region onto whole pieces and orients the rings, and
//! [`Arrangement::faces`] gives the faces that the pieces bound.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use crate::design::ids::{SketchEntityId, SketchId};
use crate::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use crate::design::selection::{BoundaryUse, Fragment, SketchRegion};
use crate::geometry::nurbs::crossings::{PlanarSpans, MAX_PAIR_EVALS};
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::scalar::PositiveLength;
use crate::units::FinitePoint2;

pub mod chains;
mod faces;
pub mod linear_form;
pub mod nesting;

pub use faces::{Face, FaceUse, Faces, WholeLoop};

/// A mapping, or the reason it is refused.
type Projected<T> = Result<T, &'static str>;

/// The least distance in millimetres at which a point is off a curve: one
/// kernel linear tolerance.
pub const EPS_CUT_MM: f64 = 1.0e-5;
/// Sine of the angle between two lines below which they have no single
/// crossing. Their overlap is found by the ends of the lines.
const EPS_PARALLEL_SINE: f64 = 1.0e-12;
/// Smallest area, in square millimetres, of a ring with an orientation.
const EPS_RING_AREA_MM2: f64 = 1.0e-10;
/// Most non-construction curves of one sketch that a trimmed region is cut
/// against. The cut work of one sketch, built once per decode, is at most the
/// square of this number.
// resource-cap: MAX_SKETCH_CURVES = 4
const MAX_SKETCH_CURVES: usize = 2048;
/// Most Bezier pieces that the crossings of the splines and ellipses of one
/// sketch are searched through. Each curve has an equal part of them, so that
/// its cuts do not depend on which curves are cut before it.
// resource-cap: MAX_CROSSING_WORK = 4
const MAX_CROSSING_WORK: usize = 1 << 25;
const UNREAD_CURVE: &str = "the sketch holds a curve whose crossings are not read";

/// Which distances in a sketch, in millimetres, count as none.
#[derive(Debug, Clone, Copy)]
struct Nearness {
    /// Between a point and a curve for the point to lie on it.
    cut: f64,
    /// Between two points on one curve for them to be the same point: a cut
    /// point and an end of the curve, two cut points, and the end of a stored
    /// interval and the cut point or curve end it is matched to. A stored end
    /// is a wire vertex within one tolerance of the curve, and a cut point is
    /// within one tolerance of the same crossing.
    end: f64,
    /// Between the end of one boundary use and the start of the next in a
    /// ring: two matched ends and one cut point.
    gap: f64,
}

impl Nearness {
    fn new(tolerance: f64) -> Self {
        let cut = tolerance.max(EPS_CUT_MM);
        Self {
            cut,
            end: 2.0 * cut,
            gap: 4.0 * cut,
        }
    }
}

/// A sketch entity as the arrangement reads it.
#[derive(Debug, Clone)]
pub struct ArrangedEntity<'a> {
    /// The entity's id.
    pub id: &'a SketchEntityId,
    /// The sketch that holds the entity.
    pub sketch: &'a SketchId,
    /// Whether the entity bounds no region.
    pub construction: bool,
    /// The solved curve. `None` where it is not read.
    pub curve: Option<Cow<'a, PlanarCurve>>,
}

impl<'a> From<&'a SketchEntity<Planar>> for ArrangedEntity<'a> {
    fn from(entity: &'a SketchEntity<Planar>) -> Self {
        Self {
            id: &entity.id,
            sketch: &entity.sketch,
            construction: entity.construction == Some(true),
            curve: match &entity.definition {
                EntityDefinition::Free(curve) => Some(curve),
                EntityDefinition::Defined { solved, .. } => solved.as_ref(),
            }
            .map(Cow::Borrowed),
        }
    }
}

/// One use of a trimmed ring: the interval of the entity's parameter that the
/// ring runs, and whether it runs it downwards. A line is parameterized from
/// 0 to 1, an arc, a circle, and an ellipse by angle, and a spline by its
/// knots.
#[derive(Debug, Clone, Copy)]
pub struct TrimmedUse<'a> {
    /// The entity.
    pub entity: &'a SketchEntityId,
    /// The ends of the interval.
    pub interval: [f64; 2],
    /// Whether the ring runs the interval against the entity's direction.
    pub reversed: bool,
}

/// One non-construction curve in sketch millimetres.
#[derive(Debug, Clone)]
enum Curve {
    Line {
        start: Point2,
        end: Point2,
    },
    /// Counterclockwise from `start` through `sweep`, in radians.
    Arc {
        center: Point2,
        radius: f64,
        start: f64,
        sweep: f64,
    },
    Circle {
        center: Point2,
        radius: f64,
    },
    /// Counterclockwise from `start` through `sweep`, in radians, on an ellipse
    /// `center + radii[0] * cos(t) * major + radii[1] * sin(t) * perp(major)`.
    EllipticalArc {
        center: Point2,
        major: [f64; 2],
        radii: [f64; 2],
        start: f64,
        sweep: f64,
    },
    /// Full ellipse.
    Ellipse {
        center: Point2,
        major: [f64; 2],
        radii: [f64; 2],
    },
    Spline(Arc<PlanarSpans>),
}

/// An axis-aligned box in sketch millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    low: Point2,
    high: Point2,
}

impl Bounds {
    fn of_points(points: impl IntoIterator<Item = Point2>) -> Option<Self> {
        points.into_iter().fold(None, |found, point| {
            Some(match found {
                None => Self {
                    low: point,
                    high: point,
                },
                Some(Self { low, high }) => Self {
                    low: Point2::new(low.u.min(point.u), low.v.min(point.v)),
                    high: Point2::new(high.u.max(point.u), high.v.max(point.v)),
                },
            })
        })
    }

    fn about(center: Point2, along_u: f64, along_v: f64) -> Self {
        Self {
            low: Point2::new(center.u - along_u, center.v - along_v),
            high: Point2::new(center.u + along_u, center.v + along_v),
        }
    }

    /// Whether the boxes share a point once each is grown by `grow`.
    fn meets(self, other: Self, grow: f64) -> bool {
        self.low.u - grow <= other.high.u + grow
            && other.low.u - grow <= self.high.u + grow
            && self.low.v - grow <= other.high.v + grow
            && other.low.v - grow <= self.high.v + grow
    }
}

enum Kind {
    Curve(Curve),
    /// An isolated point bounds no region and cuts no curve.
    Point,
    /// A line no longer than the tolerance, by its ends. It bounds no region.
    /// Its ends cut a curve and join in an outline as the ends of any other
    /// curve do.
    Short([Point2; 2]),
    /// A curve that is not read as a [`Curve`], by a box that holds it where
    /// one is known.
    Unread(Option<Bounds>),
}

/// The box of the poles of a spline. A spline of positive weight lies in their
/// hull.
fn spline_bounds(curve: &PcurveNurbs) -> Option<Bounds> {
    let weights = curve.pole_rows();
    (0..weights.count())
        .all(|index| weights.weight_at(index).unwrap_or(1.0) > 0.0)
        .then(|| Bounds::of_points(curve.control_points().iter().map(|pole| pole.get())))
        .flatten()
}

/// Two curves that cross twice and stay within the tolerance of each other
/// between the crossings. They make one cut, and a stored interval that ends
/// at a crossing ends at that cut.
#[derive(Debug, Clone, Copy)]
struct Touch {
    /// The cut.
    at: Point2,
    crossings: [Point2; 2],
}

impl Touch {
    /// Whether `point` of one of the curves lies between the crossings.
    fn holds(&self, point: Point2, near: Nearness) -> bool {
        let [first, second] = self.crossings.map(|crossing| distance(self.at, crossing));
        distance(self.at, point) <= first.max(second) + near.end
    }
}

/// The points where the carriers of two curves meet.
#[derive(Debug, Clone, Copy)]
struct Met {
    points: [Option<Point2>; 2],
    touch: Option<Touch>,
}

impl Met {
    const NOWHERE: Self = Self::at([None, None]);

    const fn at(points: [Option<Point2>; 2]) -> Self {
        Self {
            points,
            touch: None,
        }
    }

    /// One cut at `at` for curves within the tolerance of each other between
    /// `crossings`.
    fn touching(at: Point2, crossings: [Point2; 2]) -> Self {
        Self {
            points: [Some(at), None],
            touch: Some(Touch { at, crossings }),
        }
    }
}

/// Where the other curves of a sketch meet one curve.
#[derive(Debug, Default)]
struct Nodes {
    points: Vec<Point2>,
    touches: Vec<Touch>,
}

impl Curve {
    fn of(curve: Option<&PlanarCurve>, near: Nearness) -> Kind {
        match curve {
            Some(PlanarCurve::Point(_)) => Kind::Point,
            Some(PlanarCurve::Line { start, end }) => {
                let (start, end) = (start.get(), end.get());
                if distance(start, end) > near.cut {
                    Kind::Curve(Self::Line { start, end })
                } else {
                    Kind::Short([start, end])
                }
            }
            Some(PlanarCurve::Circle { center, radius }) => Kind::Curve(Self::Circle {
                center: center.get(),
                radius: radius.get(),
            }),
            Some(PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            }) => {
                let sweep = end.get() - start.get();
                let sweep = if sweep > 0.0 && sweep < TAU {
                    sweep
                } else {
                    sweep.rem_euclid(TAU)
                };
                if sweep > 0.0 {
                    Kind::Curve(Self::Arc {
                        center: center.get(),
                        radius: radius.get(),
                        start: start.get(),
                        sweep,
                    })
                } else {
                    Kind::Unread(None)
                }
            }
            Some(PlanarCurve::Ellipse {
                center,
                major,
                radii,
                range,
            }) => {
                let radii = radii.map(PositiveLength::get);
                let major = major.get();
                match range {
                    None => Kind::Curve(Self::Ellipse {
                        center: center.get(),
                        major,
                        radii,
                    }),
                    Some([start, end]) => {
                        let sweep = end.get() - start.get();
                        let sweep = if sweep > 0.0 && sweep < TAU {
                            sweep
                        } else {
                            sweep.rem_euclid(TAU)
                        };
                        if sweep > 0.0 {
                            Kind::Curve(Self::EllipticalArc {
                                center: center.get(),
                                major,
                                radii,
                                start: start.get(),
                                sweep,
                            })
                        } else {
                            Kind::Unread(None)
                        }
                    }
                }
            }
            Some(PlanarCurve::Nurbs(curve)) => match PlanarSpans::build(curve) {
                Some(spans) => Kind::Curve(Self::Spline(Arc::new(spans))),
                None => Kind::Unread(spline_bounds(curve)),
            },
            Some(
                PlanarCurve::InfiniteLine { .. }
                | PlanarCurve::Parabola { .. }
                | PlanarCurve::Hyperbola { .. }
                | PlanarCurve::Spatial(_),
            )
            | None => Kind::Unread(None),
        }
    }

    /// A box that holds the curve.
    fn bounds(&self) -> Bounds {
        match *self {
            Self::Line { start, end } => Bounds {
                low: Point2::new(start.u.min(end.u), start.v.min(end.v)),
                high: Point2::new(start.u.max(end.u), start.v.max(end.v)),
            },
            // The box of the whole circle holds every arc of it.
            Self::Arc { center, radius, .. } | Self::Circle { center, radius } => {
                Bounds::about(center, radius, radius)
            }
            // The box of the whole ellipse holds every bounded part of it.
            Self::EllipticalArc {
                center,
                major: [cos, sin],
                radii: [along, across],
                ..
            }
            | Self::Ellipse {
                center,
                major: [cos, sin],
                radii: [along, across],
            } => Bounds::about(
                center,
                (along * cos).portable_hypot(across * sin),
                (along * sin).portable_hypot(across * cos),
            ),
            Self::Spline(ref spans) => {
                let [low, high] = spans.bounds();
                Bounds { low, high }
            }
        }
    }

    fn closed(&self) -> bool {
        matches!(self, Self::Circle { .. } | Self::Ellipse { .. })
    }

    /// Whether an interval of `span` radians is one whole turn of a conic.
    fn full_turn(&self, span: f64, near: Nearness) -> bool {
        match self {
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => {
                (TAU - span).abs() * radius <= near.end
            }
            Self::EllipticalArc { radii: [a, b], .. } | Self::Ellipse { radii: [a, b], .. } => {
                (TAU - span).abs() * a.max(*b) <= near.end
            }
            Self::Line { .. } | Self::Spline(_) => false,
        }
    }

    /// Linear separation in millimetres between two parameters.
    fn arc_gap(&self, first: f64, second: f64) -> f64 {
        let delta = (second - first).abs();
        match self {
            Self::Line { start, end } => delta * distance(*start, *end),
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => delta * radius,
            Self::EllipticalArc { radii, .. } | Self::Ellipse { radii, .. } => {
                if delta < PI {
                    delta * ellipse_speed(*radii, 0.5 * (first + second))
                } else {
                    delta * radii[0].min(radii[1])
                }
            }
            Self::Spline(spans) => {
                let step = 0.25 * (second - first);
                let at = [0.0, 1.0, 2.0, 3.0, 4.0].map(|k| spans.point_at(first + k * step));
                at.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
            }
        }
    }

    /// The parameter interval of the whole curve in its stored direction: a
    /// line from 0 to 1, an arc, circle, or ellipse by angle, and a spline by
    /// its knots.
    fn domain(&self) -> [f64; 2] {
        match self {
            Self::Line { .. } => [0.0, 1.0],
            Self::Arc { start, sweep, .. } | Self::EllipticalArc { start, sweep, .. } => {
                [*start, start + sweep]
            }
            Self::Circle { .. } | Self::Ellipse { .. } => [0.0, TAU],
            Self::Spline(spans) => spans.domain(),
        }
    }

    fn point_at(&self, parameter: f64) -> Point2 {
        match *self {
            Self::Line { start, end } => Point2::new(
                parameter.mul_add(end.u - start.u, start.u),
                parameter.mul_add(end.v - start.v, start.v),
            ),
            Self::Arc { center, radius, .. } | Self::Circle { center, radius } => {
                polar(center, radius, parameter)
            }
            Self::EllipticalArc {
                center,
                major: [ux, uy],
                radii: [a, b],
                ..
            }
            | Self::Ellipse {
                center,
                major: [ux, uy],
                radii: [a, b],
            } => ellipse_point(center, [ux, uy], [a, b], parameter),
            Self::Spline(ref spans) => spans.point_at(parameter),
        }
    }

    /// The ends of an open curve.
    fn ends(&self) -> Option<[Point2; 2]> {
        let [low, high] = self.domain();
        (!self.closed()).then(|| [self.point_at(low), self.point_at(high)])
    }

    /// The parameter of a point on the curve, or none where the point is off
    /// it. A spline has none here: it can pass one point at several
    /// parameters.
    fn parameter(&self, point: Point2, near: Nearness) -> Option<f64> {
        match *self {
            Self::Line { start, end } => {
                let length = distance(start, end);
                let along = (point.u - start.u)
                    .mul_add(end.u - start.u, (point.v - start.v) * (end.v - start.v))
                    / (length * length);
                let off = ((point.u - start.u) * (end.v - start.v)
                    - (point.v - start.v) * (end.u - start.u))
                    .abs()
                    / length;
                let slack = near.cut / length;
                (off <= near.cut && (-slack..=1.0 + slack).contains(&along))
                    .then(|| along.clamp(0.0, 1.0))
            }
            Self::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                on_circle(point, center, radius, near)?;
                let slack = near.cut / radius;
                let offset = angle_about(point, center, start);
                // A point a hair below the start angle wraps to just under a
                // full turn.
                let offset = if offset > TAU - slack { 0.0 } else { offset };
                (offset <= sweep + slack).then(|| start + offset.min(sweep))
            }
            Self::Circle { center, radius } => {
                on_circle(point, center, radius, near)?;
                let angle = angle_about(point, center, 0.0);
                Some(if angle > TAU - near.end / radius {
                    0.0
                } else {
                    angle
                })
            }
            Self::EllipticalArc {
                center,
                major,
                radii,
                start,
                sweep,
            } => {
                let angle = ellipse_parameter(point, center, major, radii, near)?;
                let offset = (angle - start).rem_euclid(TAU);
                if offset <= sweep {
                    return Some(start + offset);
                }
                let d_start = distance(point, self.point_at(start));
                let d_end = distance(point, self.point_at(start + sweep));
                if d_start <= near.cut || d_end <= near.cut {
                    Some(if d_start <= d_end {
                        start
                    } else {
                        start + sweep
                    })
                } else {
                    None
                }
            }
            Self::Ellipse {
                center,
                major,
                radii,
            } => {
                let angle = ellipse_parameter(point, center, major, radii, near)?;
                Some(
                    if angle > PI && distance(point, self.point_at(0.0)) <= near.end {
                        0.0
                    } else {
                        angle
                    },
                )
            }
            Self::Spline(_) => None,
        }
    }

    /// Adds to `found` the points of `other` where it meets the carrier of
    /// the curve, and returns whether they are all known. Curves that run
    /// along each other meet at no point.
    fn meet(&self, other: &Self, near: Nearness, work: &mut usize, found: &mut Nodes) -> bool {
        let met = match (self, other) {
            (Self::Line { .. }, Self::Line { .. }) => line_line(self, other),
            (
                Self::Line { start, end },
                Self::Arc { center, radius, .. } | Self::Circle { center, radius },
            )
            | (
                Self::Arc { center, radius, .. } | Self::Circle { center, radius },
                Self::Line { start, end },
            ) => line_circle(*start, *end, *center, *radius, near),
            (
                Self::Line { start, end },
                Self::EllipticalArc {
                    center,
                    major,
                    radii,
                    ..
                }
                | Self::Ellipse {
                    center,
                    major,
                    radii,
                },
            )
            | (
                Self::EllipticalArc {
                    center,
                    major,
                    radii,
                    ..
                }
                | Self::Ellipse {
                    center,
                    major,
                    radii,
                },
                Self::Line { start, end },
            ) => line_ellipse(*start, *end, *center, *major, *radii, near),
            (
                Self::Arc { center, radius, .. } | Self::Circle { center, radius },
                Self::Arc {
                    center: other_center,
                    radius: other_radius,
                    ..
                }
                | Self::Circle {
                    center: other_center,
                    radius: other_radius,
                },
            ) => circle_circle(*center, *radius, *other_center, *other_radius, near),
            (
                Self::EllipticalArc {
                    center,
                    major,
                    radii,
                    ..
                }
                | Self::Ellipse {
                    center,
                    major,
                    radii,
                },
                Self::EllipticalArc {
                    center: other_center,
                    major: other_major,
                    radii: other_radii,
                    ..
                }
                | Self::Ellipse {
                    center: other_center,
                    major: other_major,
                    radii: other_radii,
                },
            ) if distance(*center, *other_center) <= near.cut
                && (radii[0] - other_radii[0]).abs() <= near.cut
                && (radii[1] - other_radii[1]).abs() <= near.cut
                && (major[0] * other_major[1] - major[1] * other_major[0]).abs()
                    * (radii[0] - radii[1]).abs()
                    <= near.cut =>
            {
                Met::NOWHERE
            }
            (Self::Spline(_) | Self::EllipticalArc { .. } | Self::Ellipse { .. }, _)
            | (_, Self::Spline(_) | Self::EllipticalArc { .. } | Self::Ellipse { .. }) => {
                let met = self.meet_along_spans(other, near, work);
                found.points.extend(met.iter().flatten());
                return met.is_some();
            }
        };
        let on_other = |point: &Point2| other.parameter(*point, near).is_some();
        found
            .points
            .extend(met.points.into_iter().flatten().filter(on_other));
        found.touches.extend(met.touch.filter(|touch| {
            std::iter::once(touch.at)
                .chain(touch.crossings)
                .any(|point| on_other(&point) && self.parameter(point, near).is_some())
        }));
        true
    }

    /// The points where the curve meets `other`, by their Bezier pieces. `None`
    /// where they are not all found.
    fn meet_along_spans(
        &self,
        other: &Self,
        near: Nearness,
        work: &mut usize,
    ) -> Option<Vec<Point2>> {
        let (first, second) = (self.spans()?, other.spans()?);
        let same = first
            .bounds()
            .iter()
            .zip(second.bounds())
            .all(|(left, right)| distance(*left, right) <= near.gap)
            && first.runs_along(first.domain(), &second, second.domain(), near.cut);
        if same {
            return Some(Vec::new());
        }
        first.crossings(None, &second, None, near.cut, work)
    }

    fn spans(&self) -> Option<Cow<'_, PlanarSpans>> {
        match self {
            Self::Spline(spans) => Some(Cow::Borrowed(spans)),
            Self::Line { start, end } => PlanarSpans::of_line(*start, *end).map(Cow::Owned),
            Self::Arc { center, .. }
            | Self::Circle { center, .. }
            | Self::EllipticalArc { center, .. }
            | Self::Ellipse { center, .. } => {
                PlanarSpans::of_ellipse(*center, self.domain(), |angle| self.point_at(angle))
                    .map(Cow::Owned)
            }
        }
    }

    /// The parameters at which `nodes` that lie on the curve divide it.
    /// `None` where they are not all found.
    fn parameters_of(&self, nodes: &[Point2], near: Nearness) -> Option<Vec<f64>> {
        if let Self::Spline(spans) = self {
            let mut parameters = spans.split_parameters(spans.domain(), nodes, near.cut)?;
            parameters.pop();
            parameters.remove(0);
            return Some(parameters);
        }
        Some(
            nodes
                .iter()
                .filter_map(|point| self.parameter(*point, near))
                .collect(),
        )
    }

    /// Twice the signed area under the traversal from `from` to `to`, as the
    /// integral of `u dv - v du` with `u` and `v` measured from `about`. In
    /// the sum over a ring that closes within a tolerance, a point of the ring
    /// keeps the gaps from counting by their distance from the origin.
    fn doubled_area(&self, from: f64, to: f64, about: Point2) -> f64 {
        let offset = |at: Point2| Point2::new(at.u - about.u, at.v - about.v);
        match *self {
            Self::Line { .. } => {
                let (a, b) = (offset(self.point_at(from)), offset(self.point_at(to)));
                a.u * b.v - b.u * a.v
            }
            Self::Arc { center, radius, .. } | Self::Circle { center, radius } => {
                let center = offset(center);
                radius * radius * (to - from)
                    + radius
                        * (center.u * (to.portable_sin() - from.portable_sin())
                            - center.v * (to.portable_cos() - from.portable_cos()))
            }
            Self::EllipticalArc {
                center,
                major,
                radii: [a, b],
                ..
            }
            | Self::Ellipse {
                center,
                major,
                radii: [a, b],
            } => {
                let center = offset(center);
                let origin = Point2::new(0.0, 0.0);
                let start = ellipse_point(origin, major, [a, b], from);
                let end = ellipse_point(origin, major, [a, b], to);
                let du = end.u - start.u;
                let dv = end.v - start.v;
                a * b * (to - from) + (center.u * dv - center.v * du)
            }
            Self::Spline(ref spans) => spans.doubled_area(from, to, about),
        }
    }
}

/// Millimetres along an ellipse for one radian of its parameter.
fn ellipse_speed([a, b]: [f64; 2], parameter: f64) -> f64 {
    let (sin, cos) = parameter.portable_sin_cos();
    (a * sin).portable_hypot(b * cos)
}

fn ellipse_point(center: Point2, [ux, uy]: [f64; 2], [a, b]: [f64; 2], parameter: f64) -> Point2 {
    let (sin, cos) = parameter.portable_sin_cos();
    let along = a * cos;
    let across = b * sin;
    Point2::new(
        along.mul_add(ux, (-across).mul_add(uy, center.u)),
        along.mul_add(uy, across.mul_add(ux, center.v)),
    )
}

fn ellipse_parameter(
    point: Point2,
    center: Point2,
    [ux, uy]: [f64; 2],
    [major_r, minor_r]: [f64; 2],
    near: Nearness,
) -> Option<f64> {
    let du = point.u - center.u;
    let dv = point.v - center.v;
    let local_x = du * ux + dv * uy;
    let local_y = -du * uy + dv * ux;
    let mut angle = if local_x == 0.0 && local_y == 0.0 {
        0.0
    } else {
        (local_y / minor_r).portable_atan2(local_x / major_r)
    };
    let dist2 = |theta: f64| {
        let (sin, cos) = theta.portable_sin_cos();
        let ex = major_r * cos - local_x;
        let ey = minor_r * sin - local_y;
        ex * ex + ey * ey
    };
    let mut best_d2 = dist2(angle);
    for _ in 0..4 {
        let (sin, cos) = angle.portable_sin_cos();
        let rx = major_r * cos - local_x;
        let ry = minor_r * sin - local_y;
        let tx = -major_r * sin;
        let ty = minor_r * cos;
        let grad = rx * tx + ry * ty;
        let hess = tx * tx + ty * ty - rx * (major_r * cos) - ry * (minor_r * sin);
        let denom = if hess > 0.0 { hess } else { tx * tx + ty * ty };
        if denom <= 0.0 {
            break;
        }
        let next = angle - grad / denom;
        let next_d2 = dist2(next);
        if next_d2 <= best_d2 {
            angle = next;
            best_d2 = next_d2;
        } else {
            break;
        }
    }
    (best_d2.sqrt() <= near.cut).then(|| angle.rem_euclid(TAU))
}

fn polar(center: Point2, radius: f64, angle: f64) -> Point2 {
    Point2::new(
        radius.mul_add(angle.portable_cos(), center.u),
        radius.mul_add(angle.portable_sin(), center.v),
    )
}

fn distance(left: Point2, right: Point2) -> f64 {
    (left.u - right.u).portable_hypot(left.v - right.v)
}

fn on_circle(point: Point2, center: Point2, radius: f64, near: Nearness) -> Option<()> {
    ((distance(point, center) - radius).abs() <= near.cut).then_some(())
}

/// The counterclockwise angle in `[0, TAU)` from `base` to the direction of
/// `point` about `center`.
fn angle_about(point: Point2, center: Point2, base: f64) -> f64 {
    ((point.v - center.v).portable_atan2(point.u - center.u) - base).rem_euclid(TAU)
}

fn line_line(first: &Curve, second: &Curve) -> Met {
    let (
        Curve::Line {
            start: a,
            end: a_end,
        },
        Curve::Line {
            start: b,
            end: b_end,
        },
    ) = (first, second)
    else {
        return Met::NOWHERE;
    };
    let (d1, d2) = (
        (a_end.u - a.u, a_end.v - a.v),
        (b_end.u - b.u, b_end.v - b.v),
    );
    let cross = d1.0 * d2.1 - d1.1 * d2.0;
    if cross.abs() <= EPS_PARALLEL_SINE * d1.0.portable_hypot(d1.1) * d2.0.portable_hypot(d2.1) {
        return Met::NOWHERE;
    }
    let along = ((b.u - a.u) * d2.1 - (b.v - a.v) * d2.0) / cross;
    let at = Point2::new(along.mul_add(d1.0, a.u), along.mul_add(d1.1, a.v));
    Met::at([Some(at), None])
}

fn line_circle(start: Point2, end: Point2, center: Point2, radius: f64, near: Nearness) -> Met {
    let (du, dv) = (end.u - start.u, end.v - start.v);
    let length_squared = du * du + dv * dv;
    let foot = ((center.u - start.u) * du + (center.v - start.v) * dv) / length_squared;
    let at_line = |at: f64| Point2::new(at.mul_add(du, start.u), at.mul_add(dv, start.v));
    let nearest = at_line(foot);
    let gap = distance(nearest, center);
    if gap > radius + near.cut {
        return Met::NOWHERE;
    }
    let half = (radius * radius - gap * gap).max(0.0).sqrt() / length_squared.sqrt();
    let crossings = [foot - half, foot + half].map(at_line);
    if (gap - radius).abs() <= near.cut {
        return Met::touching(nearest, crossings);
    }
    Met::at(crossings.map(Some))
}

fn line_ellipse(
    start: Point2,
    end: Point2,
    center: Point2,
    [ux, uy]: [f64; 2],
    [major_r, minor_r]: [f64; 2],
    near: Nearness,
) -> Met {
    let local = |du: f64, dv: f64| {
        (
            (du * ux + dv * uy) / major_r,
            (-du * uy + dv * ux) / minor_r,
        )
    };
    let (x0, y0) = local(start.u - center.u, start.v - center.v);
    let (dx, dy) = local(end.u - start.u, end.v - start.v);
    let len2 = dx * dx + dy * dy;
    let tangent_norm = (major_r * dx).portable_hypot(minor_r * dy);
    if len2 == 0.0 || tangent_norm == 0.0 {
        return Met::NOWHERE;
    }
    let foot = -(x0 * dx + y0 * dy) / len2;
    let fx = foot.mul_add(dx, x0);
    let fy = foot.mul_add(dy, y0);
    let norm2 = fx * fx + fy * fy;
    let norm = norm2.sqrt();
    let local_scale = (major_r * minor_r * dx.portable_hypot(dy)) / tangent_norm;
    let gap = (norm - 1.0).abs() * local_scale;
    if norm > 1.0 && gap > near.cut {
        return Met::NOWHERE;
    }
    let at_line = |param: f64| {
        Point2::new(
            param.mul_add(end.u - start.u, start.u),
            param.mul_add(end.v - start.v, start.v),
        )
    };
    let half = ((1.0 - norm2).max(0.0) / len2).sqrt();
    if gap <= near.cut {
        let crossings = [foot - half, foot + half].map(at_line);
        if norm == 0.0 {
            return Met::touching(at_line(foot), crossings);
        }
        // Project the parallel-tangent point on the ellipse onto the line in
        // sketch millimetres so both curves keep the same contact tolerance.
        let px = major_r * (fx / norm);
        let py = minor_r * (fy / norm);
        let tangent_point = Point2::new(
            px.mul_add(ux, (-py).mul_add(uy, center.u)),
            px.mul_add(uy, py.mul_add(ux, center.v)),
        );
        let (du, dv) = (end.u - start.u, end.v - start.v);
        let proj = ((tangent_point.u - start.u) * du + (tangent_point.v - start.v) * dv)
            / (du * du + dv * dv);
        return Met::touching(at_line(proj), crossings);
    }
    let crossings = [foot - half, foot + half].map(|mut param| {
        let norm_x = param.mul_add(dx, x0);
        let norm_y = param.mul_add(dy, y0);
        let deriv = 2.0 * (norm_x * dx + norm_y * dy);
        if deriv.abs() > 0.0 {
            param -= (norm_x * norm_x + norm_y * norm_y - 1.0) / deriv;
        }
        at_line(param)
    });
    Met::at(crossings.map(Some))
}

fn circle_circle(first: Point2, radius: f64, second: Point2, other: f64, near: Nearness) -> Met {
    let between = distance(first, second);
    if between <= near.cut || between > radius + other + near.cut {
        return Met::NOWHERE;
    }
    let inside = (radius - other).abs();
    if between < inside - near.cut {
        return Met::NOWHERE;
    }
    let (du, dv) = (
        (second.u - first.u) / between,
        (second.v - first.v) / between,
    );
    let along = (radius * radius - other * other + between * between) / (2.0 * between);
    let half = (radius * radius - along * along).max(0.0).sqrt();
    let base = Point2::new(along.mul_add(du, first.u), along.mul_add(dv, first.v));
    let crossings = [
        Point2::new(base.u - half * dv, base.v + half * du),
        Point2::new(base.u + half * dv, base.v - half * du),
    ];
    let outside = (between - (radius + other)).abs() <= near.cut;
    if outside || (between - inside).abs() <= near.cut {
        let reach = if outside || radius > other {
            radius
        } else {
            -radius
        };
        let at = Point2::new(reach.mul_add(du, first.u), reach.mul_add(dv, first.v));
        return Met::touching(at, crossings);
    }
    Met::at(crossings.map(Some))
}

/// What the entities of a sketch are for cutting.
#[derive(Debug)]
enum Slot {
    /// A non-construction curve, by position in the curve list.
    Curve(usize),
    Construction,
    Point,
    /// A non-construction line no longer than the tolerance.
    Short,
    /// A non-construction curve that is not read.
    Unread,
}

/// Where the curves of a sketch cut one of them.
#[derive(Debug)]
struct Cuts {
    /// The parameters at which the curves that are read cut it, in ascending
    /// order, without duplicates and without its own ends.
    read: Vec<f64>,
    /// Whether a curve that is not read may cut it too: its box is not clear
    /// of the curve's box.
    near_unread: bool,
    /// Whether the crossings with a curve that is read are not all found.
    lost: bool,
    /// Where the curve and another make one cut of two crossings.
    touches: Vec<Touch>,
}

impl Cuts {
    /// Whether one touch of `curve` holds the points at both parameters.
    fn touch_holds(&self, curve: &Curve, parameters: [f64; 2], near: Nearness) -> bool {
        let points = parameters.map(|parameter| curve.point_at(parameter));
        self.touches
            .iter()
            .any(|touch| points.iter().all(|point| touch.holds(*point, near)))
    }
}

/// The non-construction curves of one sketch and the cut points found on
/// them so far.
#[derive(Debug)]
pub struct Arrangement {
    sketch: SketchId,
    near: Nearness,
    curves: Vec<Curve>,
    /// The boxes of the non-construction curves that are not read.
    unread: Vec<Option<Bounds>>,
    /// The ends of the non-construction lines no longer than the tolerance.
    short: Vec<[Point2; 2]>,
    /// The entity of each curve.
    entities: Vec<SketchEntityId>,
    slots: BTreeMap<SketchEntityId, Slot>,
    /// The cuts of each curve, found when the curve is first used.
    cuts: Vec<OnceLock<Cuts>>,
    intervals: Vec<(usize, Bounds, f64)>,
    /// The faces, found when they are first asked for.
    faces: OnceLock<Projected<Faces>>,
}

/// The arrangements of the sketches of one document, each built when its
/// sketch is first asked for.
#[derive(Debug)]
pub struct Arrangements {
    near: Nearness,
    by_sketch: RwLock<BTreeMap<SketchId, Projected<Arc<Arrangement>>>>,
}

impl Default for Arrangements {
    fn default() -> Self {
        Self::within(EPS_CUT_MM)
    }
}

impl Arrangements {
    /// Arrangements as [`Arrangement::within`] makes them.
    pub fn within(tolerance: f64) -> Self {
        Self {
            near: Nearness::new(tolerance),
            by_sketch: RwLock::default(),
        }
    }

    /// The distance in millimetres up to which points on curves are one.
    pub fn tolerance(&self) -> f64 {
        self.near.cut
    }

    /// The arrangement of `sketch`, built on its first use.
    ///
    /// # Errors
    ///
    /// The sketch cannot be arranged.
    pub fn get<'a, E>(&self, entities: &'a [E], sketch: &SketchId) -> Projected<Arc<Arrangement>>
    where
        &'a E: Into<ArrangedEntity<'a>>,
    {
        let held = self
            .by_sketch
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(sketch)
            .cloned();
        held.unwrap_or_else(|| {
            let built = Arrangement::within(entities, sketch, self.near.cut).map(Arc::new);
            self.by_sketch
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(sketch.clone())
                .or_insert(built)
                .clone()
        })
    }
}

/// One piece of a curve, or the whole curve, covered by a stored interval.
#[derive(Debug, Clone, PartialEq)]
struct Covered {
    fragment: Option<Fragment>,
    /// Parameters in ascending order; the end of a circle piece may exceed
    /// one turn.
    from: f64,
    to: f64,
}

/// An interval of one curve that a ring runs without a turn or a change of
/// curve.
struct Run {
    curve: usize,
    /// Parameters in ascending order.
    interval: [f64; 2],
    reversed: bool,
}

impl Run {
    /// Extends the run by the one that follows it, whose parameters are
    /// `turns` lower.
    fn run_on(&mut self, after: &Self, turns: f64) {
        if self.reversed {
            self.interval[0] = after.interval[0] + turns;
        } else {
            self.interval[1] = after.interval[1] + turns;
        }
    }
}

/// One boundary use of a ring in traversal order.
struct Step {
    curve: usize,
    fragment: Option<Fragment>,
    /// Parameters of the traversal start and end.
    from: f64,
    to: f64,
}

impl Arrangement {
    /// The arrangement of the non-construction curves of `sketch` among
    /// `entities`.
    ///
    /// # Errors
    ///
    /// The sketch holds more curves than a region is cut against.
    pub fn new<'a, E>(entities: &'a [E], sketch: &SketchId) -> Projected<Self>
    where
        &'a E: Into<ArrangedEntity<'a>>,
    {
        Self::within(entities, sketch, EPS_CUT_MM)
    }

    /// As [`Self::new`], where points on curves up to `tolerance` millimetres
    /// apart are one. A tolerance below that of [`Self::new`] counts as that
    /// one.
    ///
    /// # Errors
    ///
    /// The sketch holds more curves than a region is cut against.
    pub fn within<'a, E>(entities: &'a [E], sketch: &SketchId, tolerance: f64) -> Projected<Self>
    where
        &'a E: Into<ArrangedEntity<'a>>,
    {
        let near = Nearness::new(tolerance);
        let mut curves = Vec::new();
        let mut named = Vec::new();
        let mut unread = Vec::new();
        let mut short = Vec::new();
        let mut slots = BTreeMap::new();
        for entity in entities
            .iter()
            .map(Into::<ArrangedEntity<'a>>::into)
            .filter(|entity| entity.sketch == sketch)
        {
            let slot = match Curve::of(entity.curve.as_deref(), near) {
                _ if entity.construction => Slot::Construction,
                Kind::Point => Slot::Point,
                Kind::Curve(curve) => {
                    admit(curves.len() + unread.len() + short.len())?;
                    curves.push(curve);
                    named.push(entity.id.clone());
                    Slot::Curve(curves.len() - 1)
                }
                Kind::Short(ends) => {
                    admit(curves.len() + unread.len() + short.len())?;
                    short.push(ends);
                    Slot::Short
                }
                Kind::Unread(curve) => {
                    admit(curves.len() + unread.len() + short.len())?;
                    unread.push(curve);
                    Slot::Unread
                }
            };
            slots.insert(entity.id.clone(), slot);
        }
        let mut intervals: Vec<_> = curves
            .iter()
            .enumerate()
            .map(|(i, c)| (i, c.bounds(), 0.0))
            .collect();
        intervals.sort_unstable_by(|a, b| a.1.low.u.total_cmp(&b.1.low.u));
        let mut high = f64::NEG_INFINITY;
        for (_, bounds, prefix) in &mut intervals {
            high = high.max(bounds.high.u);
            *prefix = high;
        }
        let cuts = curves.iter().map(|_| OnceLock::new()).collect();
        Ok(Self {
            sketch: sketch.clone(),
            near,
            curves,
            unread,
            short,
            entities: named,
            slots,
            intervals,
            cuts,
            faces: OnceLock::new(),
        })
    }

    /// The parameters at which the sketch cuts one curve, where every curve
    /// that may cut it is read.
    fn cuts(&self, index: usize) -> Projected<&[f64]> {
        let cuts = self.known_cuts(index);
        if cuts.near_unread || cuts.lost {
            return Err(UNREAD_CURVE);
        }
        Ok(&cuts.read)
    }

    fn known_cuts(&self, index: usize) -> &Cuts {
        self.cuts[index].get_or_init(|| self.find_cuts(index))
    }

    fn find_cuts(&self, index: usize) -> Cuts {
        let Nearness { end, .. } = self.near;
        let curve = &self.curves[index];
        let around = curve.bounds();
        let mut nodes = Nodes::default();
        let mut lost = false;
        let mut left = MAX_CROSSING_WORK / self.curves.len();
        let last = self
            .intervals
            .partition_point(|(_, bounds, _)| bounds.low.u - end <= around.high.u + end);
        let first =
            self.intervals[..last].partition_point(|(_, _, high)| *high + end < around.low.u - end);
        for &(at, bounds, _) in &self.intervals[first..last] {
            if at == index || !around.meets(bounds, end) {
                continue;
            }
            let other = &self.curves[at];
            let allowed = left.min(MAX_PAIR_EVALS);
            let mut work = allowed;
            lost |= !curve.meet(other, self.near, &mut work, &mut nodes);
            left -= allowed - work;
            nodes.points.extend(other.ends().into_iter().flatten());
        }
        let Nodes {
            points: mut nodes,
            touches,
        } = nodes;
        nodes.extend(self.short.iter().flatten());
        if let Some(ends) = curve.ends() {
            nodes.retain(|node| ends.iter().all(|own| distance(*own, *node) > end));
        }
        let mut found = curve.parameters_of(&nodes, self.near).unwrap_or_else(|| {
            lost = true;
            Vec::new()
        });
        found.sort_by(f64::total_cmp);
        let mut cuts: Vec<f64> = Vec::new();
        for parameter in found {
            if cuts
                .last()
                .is_none_or(|last| curve.arc_gap(*last, parameter) > end)
            {
                cuts.push(parameter);
            }
        }
        // A closed curve cut at its parameter 0 may also hold a parameter just
        // below one turn.
        if curve.closed()
            && cuts.len() > 1
            && curve.arc_gap(cuts[cuts.len() - 1], cuts[0] + TAU) <= end
        {
            cuts.pop();
        }
        Cuts {
            read: cuts,
            near_unread: self
                .unread
                .iter()
                .any(|unread| unread.is_none_or(|bounds| bounds.meets(around, end))),
            lost,
            touches,
        }
    }

    /// The pieces into which the curves that are read cut one curve, in the
    /// piece order of the format.
    fn pieces(&self, index: usize) -> Projected<Vec<Covered>> {
        let curve = &self.curves[index];
        let cuts = self.known_cuts(index).read.as_slice();
        let [first, last] = curve.domain();
        let bounds = match cuts {
            [start, ..] if curve.closed() => [cuts, &[start + TAU]].concat(),
            _ => [&[first], cuts, &[last]].concat(),
        };
        let count = u32::try_from(bounds.len() - 1).map_err(|_| "the cut count overflows")?;
        Ok((0..count)
            .zip(bounds.windows(2))
            .map(|(index, bounds)| Covered {
                fragment: (count > 1).then_some(Fragment::of(index, count)),
                from: bounds[0],
                to: bounds[1],
            })
            .collect())
    }

    /// The pieces of one curve that a stored interval covers, in ascending
    /// parameter order. An interval between two crossings that make one cut
    /// covers none.
    fn cover(&self, index: usize, [low, high]: [f64; 2]) -> Projected<Vec<Covered>> {
        let curve = &self.curves[index];
        self.cuts(index)?;
        let cuts = self.known_cuts(index);
        let unmatched = "a trimmed boundary use does not start and end at cut points";
        if curve.closed() {
            return cover_closed(curve, cuts, [low, high], self.near);
        }
        let [first, last] = curve.domain();
        let (low, high) = if matches!(curve, Curve::Arc { .. } | Curve::EllipticalArc { .. }) {
            let mid_domain = 0.5 * (first + last);
            let mid_interval = 0.5 * (low + high);
            let shift = ((mid_domain - mid_interval) / TAU).round() * TAU;
            (low + shift, high + shift)
        } else {
            (low, high)
        };
        let pieces = self.pieces(index)?;
        let nearest = |parameter: f64| {
            (0..=pieces.len())
                .map(|at| pieces.get(at).map_or(last, |piece| piece.from))
                .enumerate()
                .map(|(at, bound)| (at, bound, curve.arc_gap(bound, parameter)))
                .filter(|(_, bound, gap)| {
                    *gap <= self.near.end || cuts.touch_holds(curve, [*bound, parameter], self.near)
                })
                .min_by(|left, right| left.2.total_cmp(&right.2))
                .map(|(at, ..)| at)
        };
        let start = nearest(low).ok_or(unmatched)?;
        let end = nearest(high).ok_or(unmatched)?;
        if end == start && cuts.touch_holds(curve, [low, high], self.near) {
            return Ok(Vec::new());
        }
        if end <= start {
            return Err(unmatched);
        }
        if start == 0 && end == pieces.len() {
            return Ok(vec![Covered {
                fragment: None,
                from: first,
                to: last,
            }]);
        }
        Ok(pieces[start..end].to_vec())
    }

    /// The curve of a boundary entity, by position in the curve list. A curve
    /// with a crossing that is not found has no known pieces, as one that is
    /// not read.
    fn slot(&self, entity: &SketchEntityId) -> Projected<usize> {
        match self.slots.get(entity) {
            Some(Slot::Curve(index)) if !self.known_cuts(*index).lost => Ok(*index),
            Some(Slot::Construction) => Err("a boundary use names a construction entity"),
            Some(Slot::Point) => Err("a boundary use names a point"),
            Some(Slot::Short) => Err("a boundary use names a line no longer than the tolerance"),
            Some(Slot::Curve(_) | Slot::Unread) => Err(UNREAD_CURVE),
            None => Err("a boundary use names an entity outside its sketch"),
        }
    }

    /// The uses of `ring` in its order, where consecutive uses that run on
    /// along one curve are one. A use of a closed curve can pass its
    /// parameter 0, and then ends above one turn.
    fn joined<'a, U>(&self, ring: &'a [U]) -> Projected<Vec<Run>>
    where
        &'a U: Into<TrimmedUse<'a>>,
    {
        let follows = |before: &Run, after: &Run| {
            let curve = &self.curves[before.curve];
            let [from, to] = if before.reversed {
                [before.interval[0], after.interval[1]]
            } else {
                [before.interval[1], after.interval[0]]
            };
            let turns = if curve.closed() {
                ((from - to) / TAU).round() * TAU
            } else {
                0.0
            };
            (before.curve == after.curve
                && before.reversed == after.reversed
                && curve.arc_gap(from, to + turns) <= self.near.end)
                .then_some(turns)
        };
        let mut runs = Vec::<Run>::with_capacity(ring.len());
        for usage in ring.iter().map(Into::<TrimmedUse<'a>>::into) {
            let [first, last] = usage.interval;
            let run = Run {
                curve: self.slot(usage.entity)?,
                interval: [first.min(last), first.max(last)],
                reversed: usage.reversed,
            };
            if let Some(before) = runs.last_mut() {
                if let Some(turns) = follows(before, &run) {
                    before.run_on(&run, turns);
                    continue;
                }
            }
            runs.push(run);
        }
        if let [first, .., last] = runs.as_mut_slice() {
            if let Some(turns) = follows(last, first) {
                last.run_on(first, turns);
                runs.swap_remove(0);
            }
        }
        Ok(runs)
    }

    /// The start and the end of a run in its own direction.
    fn stored_ends(&self, run: &Run) -> [Point2; 2] {
        let [low, high] = run
            .interval
            .map(|parameter| self.curves[run.curve].point_at(parameter));
        if run.reversed {
            [high, low]
        } else {
            [low, high]
        }
    }

    fn ring<'a, U>(&self, ring: &'a [U], hole: bool) -> Projected<Vec<BoundaryUse>>
    where
        &'a U: Into<TrimmedUse<'a>>,
    {
        let mut steps = Vec::new();
        let runs = self.joined(ring)?;
        for run in &runs {
            let mut covered = self.cover(run.curve, run.interval)?;
            if run.reversed {
                covered.reverse();
            }
            for piece in covered {
                let (from, to) = if run.reversed {
                    (piece.to, piece.from)
                } else {
                    (piece.from, piece.to)
                };
                steps.push(Step {
                    curve: run.curve,
                    fragment: piece.fragment,
                    from,
                    to,
                });
            }
        }
        // The stored ends meet before they are matched to cuts, each within one
        // tolerance of its cut.
        for (run, next) in runs.iter().zip(runs.iter().cycle().skip(1)) {
            let [_, end] = self.stored_ends(run);
            let [start, _] = self.stored_ends(next);
            if distance(end, start) > self.near.gap + 2.0 * self.near.end {
                return Err("a trimmed boundary ring does not close");
            }
        }
        if let [Step {
            curve,
            fragment: None,
            ..
        }] = steps.as_slice()
        {
            if self.curves[*curve].closed() {
                return Ok(vec![BoundaryUse::whole(self.entities[*curve].clone())]);
            }
        }
        for (step, next) in steps.iter().zip(steps.iter().cycle().skip(1)) {
            let end = self.curves[step.curve].point_at(step.to);
            let start = self.curves[next.curve].point_at(next.from);
            if distance(end, start) > self.near.gap {
                return Err("a trimmed boundary ring does not close");
            }
        }
        let doubled = steps.first().map_or(0.0, |first| {
            let about = self.curves[first.curve].point_at(first.from);
            steps
                .iter()
                .map(|step| self.curves[step.curve].doubled_area(step.from, step.to, about))
                .sum()
        });
        if doubled.abs() <= 2.0 * EPS_RING_AREA_MM2 {
            return Err("a trimmed boundary ring encloses no area");
        }
        // The topology convention: an outer ring runs counterclockwise about
        // the sketch normal, a hole ring clockwise.
        if (doubled < 0.0) != hole {
            steps.reverse();
            for step in &mut steps {
                std::mem::swap(&mut step.from, &mut step.to);
            }
        }
        Ok(steps
            .into_iter()
            .map(|step| {
                let curve = &self.curves[step.curve];
                let [low, high] = [step.from.min(step.to), step.from.max(step.to)];
                let ends = FinitePoint2::try_from(curve.point_at(low))
                    .ok()
                    .zip(FinitePoint2::try_from(curve.point_at(high)).ok())
                    .map(|(start, end)| [start, end]);
                BoundaryUse {
                    entity: self.entities[step.curve].clone(),
                    fragment: step.fragment.map(|fragment| Fragment { ends, ..fragment }),
                    reversed: Some(step.to < step.from),
                }
            })
            .collect())
    }

    /// The region of a trimmed outer ring and its hole rings. A region that
    /// any of its uses cannot be mapped for is refused whole.
    ///
    /// # Errors
    ///
    /// A use that is not whole pieces of its curve, or a ring that does not
    /// close.
    pub fn region<'a, U, H>(&self, outer: &'a [U], holes: &'a [H]) -> Projected<SketchRegion>
    where
        &'a U: Into<TrimmedUse<'a>>,
        H: std::ops::Deref<Target = [U]>,
    {
        Ok(SketchRegion {
            outer: self.ring(outer, false)?,
            holes: holes
                .iter()
                .map(|hole| self.ring(hole, true))
                .collect::<Projected<_>>()?,
        })
    }
}

/// Whether one more curve may join a sketch that holds `held`.
fn admit(held: usize) -> Projected<()> {
    if held >= MAX_SKETCH_CURVES {
        return Err("the sketch holds more curves than a trimmed profile is cut against");
    }
    Ok(())
}

/// The pieces of a closed curve (circle or ellipse) that a stored interval
/// covers.
fn cover_closed(
    curve: &Curve,
    found: &Cuts,
    [low, high]: [f64; 2],
    near: Nearness,
) -> Projected<Vec<Covered>> {
    let span = high - low;
    let turn = |from: f64| Covered {
        fragment: None,
        from,
        to: from + TAU,
    };
    if curve.full_turn(span, near) {
        return Ok(vec![turn(low)]);
    }
    // The cut angles in `[0, TAU)`, in ascending order.
    let cuts = found.read.as_slice();
    // The pieces of an interval from the cut `at` to itself: the whole curve,
    // or none between two crossings that make the cut.
    let from_cut_to_itself = |at: f64| {
        (span <= TAU && found.touch_holds(curve, [low, high], near))
            .then(|| (span > PI).then(|| turn(at)).into_iter().collect())
    };
    let unmatched = "a trimmed boundary use does not start and end at cut points";
    let count = cuts.len();
    if let [] | [_] = cuts {
        return from_cut_to_itself(cuts.first().copied().unwrap_or(low)).ok_or(unmatched);
    }
    // Millimetres along the curve between two angles, the short way round.
    let around = |left: f64, right: f64| {
        let gap = (left - right).rem_euclid(TAU);
        let gap = gap.min(TAU - gap);
        match curve {
            Curve::Circle { radius, .. } => gap * radius,
            Curve::Ellipse { radii: [a, b], .. } => {
                if gap < PI / 2.0 {
                    distance(curve.point_at(left), curve.point_at(right))
                } else {
                    gap * a.min(*b)
                }
            }
            _ => f64::INFINITY,
        }
    };
    let nearest = |parameter: f64| {
        cuts.iter()
            .enumerate()
            .map(|(at, cut)| (at, *cut, around(*cut, parameter)))
            .filter(|(_, cut, gap)| {
                *gap <= near.end || found.touch_holds(curve, [*cut, parameter], near)
            })
            .min_by(|left, right| left.2.total_cmp(&right.2))
            .map(|(at, _, gap)| (at, gap))
    };
    let (first, first_gap) = nearest(low).ok_or(unmatched)?;
    let (last, last_gap) = nearest(high).ok_or(unmatched)?;
    let pieces = (last + count - first) % count;
    if pieces == 0 {
        return from_cut_to_itself(cuts[first]).ok_or(unmatched);
    }
    // The pieces run at most once past the last cut, so `at` is below twice
    // the cut count.
    let unrolled = |at: usize| cuts[at % count] + if at >= count { TAU } else { 0.0 };
    let covered_span = unrolled(first + pieces) - unrolled(first);
    let slack = near.end.max(first_gap + last_gap);
    let span_ok = match curve {
        Curve::Circle { radius, .. } => (covered_span - span).abs() * radius <= slack,
        Curve::Ellipse { radii, .. } => {
            let tol =
                (slack / ellipse_speed(*radii, low) + slack / ellipse_speed(*radii, high)).min(PI);
            (covered_span - span).abs() <= tol
        }
        _ => false,
    };
    if !span_ok {
        return Err(unmatched);
    }
    let count = u32::try_from(count).map_err(|_| "the cut count overflows")?;
    (first..first + pieces)
        .map(|piece| {
            Ok(Covered {
                fragment: Some(Fragment::of(
                    u32::try_from(piece % cuts.len()).map_err(|_| "the piece index overflows")?,
                    count,
                )),
                from: unrolled(piece),
                to: unrolled(piece + 1),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
