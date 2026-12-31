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
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use crate::design::ids::{SketchEntityId, SketchId};
use crate::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchEntity, SpatialCurve,
};
use crate::design::selection::{BoundaryUse, Fragment, SketchRegion};
use crate::geometry::nurbs::crossings::{PlanarSpans, MAX_PAIR_EVALS};
use crate::math::period::whole_periods;
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::numeric::planar::segment::{
    self, arc_doubled_area, counterclockwise_sweep, line_doubled_area,
};
use crate::numeric::planar::{
    boxes_overlap, circle_intersections, circle_touch, ellipse, line_circle_intersections,
    line_circle_touch, line_crossing,
};
use crate::scalar::DirectedParameterRange;
use crate::scalar::FinitePoint2;
use crate::scalar::PositiveLength;

pub mod chains;
mod faces;
pub mod linear_form;
pub mod nesting;

pub use faces::{Face, FaceUse, Faces, WholeLoop};

type Projected<T> = Result<T, &'static str>;

/// The least distance in millimetres at which a point is off a curve: one
/// kernel linear tolerance.
pub const EPS_CUT_MM: f64 = 1.0e-5;
const EPS_PARALLEL_SINE: f64 = 1.0e-12;
const EPS_RING_AREA_MM2: f64 = 1.0e-10;
// resource-cap: MAX_SKETCH_CURVES = 4
const MAX_SKETCH_CURVES: usize = 2048;
// resource-cap: MAX_CROSSING_WORK = 4
const MAX_CROSSING_WORK: usize = 1 << 25;
const UNREAD_CURVE: &str = "the sketch holds a curve whose crossings are not read";

#[derive(Debug, Clone, Copy)]
struct Nearness {
    cut: f64,
    end: f64,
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

/// The role of a sketch entity when checking whether it can bound a region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityRole {
    /// A construction entity that bounds no region.
    Construction,
    /// A point or unsolved frame entity that bounds no region.
    Point,
    /// A text or block-instance entity that is not a curve.
    NonCurve,
    /// A curve entity (solved or unread).
    Curve,
}

/// A sketch entity as the arrangement reads it.
#[derive(Debug, Clone, cadmpeg_derive::New)]
pub struct ArrangedEntity<'a> {
    /// The entity's id.
    pub id: &'a SketchEntityId,
    /// The sketch that holds the entity.
    pub sketch: &'a SketchId,
    /// Whether the entity bounds no region.
    pub construction: bool,
    /// Whether the entity is an unsolved frame (a point that bounds no region).
    pub point: bool,
    /// Whether the entity is a non-curve form (`Text` or `BlockInstance`).
    pub non_curve: bool,
    /// The solved curve. `None` where it is not read.
    pub curve: Option<Cow<'a, PlanarCurve>>,
}

impl ArrangedEntity<'_> {
    /// Whether this entity is a construction entity, a point, a non-curve
    /// form, or a curve.
    #[must_use]
    pub fn role(&self) -> EntityRole {
        if self.construction {
            EntityRole::Construction
        } else if self.point
            || matches!(
                self.curve.as_deref(),
                Some(PlanarCurve::Point(_) | PlanarCurve::Spatial(SpatialCurve::Point(_)))
            )
        {
            EntityRole::Point
        } else if self.non_curve {
            EntityRole::NonCurve
        } else {
            EntityRole::Curve
        }
    }
}

impl<'a> From<&'a SketchEntity<Planar>> for ArrangedEntity<'a> {
    fn from(entity: &'a SketchEntity<Planar>) -> Self {
        let point = matches!(
            &entity.definition,
            EntityDefinition::Defined { form, solved: None }
                if matches!(**form, EntityForm::Frame)
        );
        let non_curve = matches!(
            &entity.definition,
            EntityDefinition::Defined { form, .. }
                if matches!(**form, EntityForm::Text(_) | EntityForm::BlockInstance(_))
        );
        Self {
            id: &entity.id,
            sketch: &entity.sketch,
            construction: entity.construction == Some(true),
            point,
            non_curve,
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

/// An owned [`TrimmedUse`] that a codec reads for a profile ring.
#[derive(Debug, Clone, PartialEq)]
pub struct TrimmedBoundaryUse {
    /// The entity.
    pub entity: SketchEntityId,
    /// The piece of the entity, descending along an arc that runs clockwise.
    pub parameter_range: DirectedParameterRange,
    /// Whether the ring runs against the direction of the range.
    pub reversed: bool,
}

// DirectedParameterRange admits only finite endpoints; signed zeros compare equal.
impl Eq for TrimmedBoundaryUse {}

impl TrimmedBoundaryUse {
    /// The use of the piece `range` of `entity`. `None` for a range that
    /// [`DirectedParameterRange`] refuses.
    #[must_use]
    pub fn try_new(entity: SketchEntityId, range: [f64; 2], reversed: bool) -> Option<Self> {
        Some(Self {
            entity,
            parameter_range: DirectedParameterRange::new(range).ok()?,
            reversed,
        })
    }

    /// The entity and the bits of the range.
    #[must_use]
    pub fn interval_key(&self) -> (&SketchEntityId, [u64; 2]) {
        (
            &self.entity,
            self.parameter_range
                .endpoints()
                .map(|x| if x == 0.0 { 0 } else { x.to_bits() }),
        )
    }

    /// The piece of the curve, the same for both directions of a use.
    #[must_use]
    pub fn sorted_interval_key(&self) -> (&SketchEntityId, [u64; 2]) {
        let (entity, [start, end]) = self.interval_key();
        let descends = self.descends();
        (entity, if descends { [end, start] } else { [start, end] })
    }

    /// Whether the range descends.
    #[must_use]
    pub fn descends(&self) -> bool {
        let [start, end] = self.parameter_range.endpoints();
        end < start
    }

    /// Whether the use runs against the ascending parameter.
    #[must_use]
    pub fn runs_backward(&self) -> bool {
        self.reversed != self.descends()
    }
}

impl Hash for TrimmedBoundaryUse {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.interval_key().hash(state);
        self.reversed.hash(state);
    }
}

impl<'a> From<&'a TrimmedBoundaryUse> for TrimmedUse<'a> {
    fn from(usage: &'a TrimmedBoundaryUse) -> Self {
        Self {
            entity: &usage.entity,
            interval: usage.parameter_range.endpoints(),
            reversed: usage.runs_backward(),
        }
    }
}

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
    Ellipse {
        center: Point2,
        major: [f64; 2],
        radii: [f64; 2],
    },
    Spline(Arc<PlanarSpans>),
}

enum Kind {
    Curve(Curve, [Point2; 2]),
    Point,
    Short([Point2; 2]),
    Unread(Option<[Point2; 2]>),
}

#[derive(Debug, Clone, Copy)]
struct Touch {
    at: Point2,
    crossings: [Point2; 2],
}

impl Touch {
    fn holds(&self, point: Point2, near: Nearness) -> bool {
        let [first, second] = self.crossings.map(|crossing| distance(self.at, crossing));
        distance(self.at, point) <= first.max(second) + near.end
    }
}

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

    fn touching(at: Point2, crossings: [Point2; 2]) -> Self {
        Self {
            points: [Some(at), None],
            touch: Some(Touch { at, crossings }),
        }
    }

    fn from_crossings(crossings: [Option<Point2>; 2], touch: Option<Point2>) -> Self {
        match touch {
            Some(at) => Self::touching(at, crossings.map(|crossing| crossing.unwrap_or(at))),
            None => Self::at(crossings),
        }
    }
}

#[derive(Debug, Default)]
struct Nodes {
    points: Vec<Point2>,
    touches: Vec<Touch>,
}

impl Curve {
    fn of(curve: Option<&PlanarCurve>, near: Nearness) -> Kind {
        let Some(source) = curve else {
            return Kind::Unread(None);
        };
        match source {
            PlanarCurve::Point(_) => Kind::Point,
            PlanarCurve::Line { start, end } => {
                let (start, end) = (start.get(), end.get());
                if distance(start, end) > near.cut {
                    Self::Line { start, end }.boxed(source)
                } else {
                    Kind::Short([start, end])
                }
            }
            PlanarCurve::Circle { center, radius } => Self::Circle {
                center: center.get(),
                radius: radius.get(),
            }
            .boxed(source),
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let sweep = counterclockwise_sweep(start.get(), end.get());
                if sweep > 0.0 {
                    Self::Arc {
                        center: center.get(),
                        radius: radius.get(),
                        start: start.get(),
                        sweep,
                    }
                    .boxed(source)
                } else {
                    Kind::Unread(None)
                }
            }
            PlanarCurve::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let radii = radii.map(PositiveLength::get);
                let major = major.get();
                match range {
                    None => Self::Ellipse {
                        center: center.get(),
                        major,
                        radii,
                    }
                    .boxed(source),
                    Some([start, end]) => {
                        let sweep = counterclockwise_sweep(start.get(), end.get());
                        if sweep > 0.0 {
                            Self::EllipticalArc {
                                center: center.get(),
                                major,
                                radii,
                                start: start.get(),
                                sweep,
                            }
                            .boxed(source)
                        } else {
                            Kind::Unread(None)
                        }
                    }
                }
            }
            PlanarCurve::Nurbs(curve) => match PlanarSpans::build(curve) {
                Some(spans) => Self::Spline(Arc::new(spans)).boxed(source),
                None => Kind::Unread(source.bounds()),
            },
            PlanarCurve::InfiniteLine { .. }
            | PlanarCurve::Parabola { .. }
            | PlanarCurve::Hyperbola { .. }
            | PlanarCurve::Spatial(_) => Kind::Unread(None),
        }
    }

    /// The curve as it reads `source`, with a box that holds it.
    fn boxed(self, source: &PlanarCurve) -> Kind {
        let bounds = match &self {
            Self::Spline(spans) => Some(spans.bounds()),
            _ => source.bounds(),
        };
        bounds.map_or(Kind::Unread(None), |bounds| Kind::Curve(self, bounds))
    }

    fn closed(&self) -> bool {
        matches!(self, Self::Circle { .. } | Self::Ellipse { .. })
    }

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

    fn arc_gap(&self, first: f64, second: f64) -> f64 {
        let delta = (second - first).abs();
        match self {
            Self::Line { start, end } => delta * distance(*start, *end),
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => delta * radius,
            Self::EllipticalArc { radii, .. } | Self::Ellipse { radii, .. } => {
                if delta < PI {
                    delta * ellipse::speed(*radii, 0.5 * (first + second))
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

    /// Whether two parameters of the curve are at most `reach` apart along it,
    /// also across the seam of a closed curve.
    fn one_cut(&self, first: f64, second: f64, reach: f64) -> bool {
        let (low, high) = (first.min(second), first.max(second));
        self.arc_gap(low, high) <= reach
            || (self.closed() && self.arc_gap(high, low + TAU) <= reach)
    }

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
                segment::on_circle(center, radius, parameter)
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

    fn ends(&self) -> Option<[Point2; 2]> {
        let [low, high] = self.domain();
        (!self.closed()).then(|| [self.point_at(low), self.point_at(high)])
    }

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
                let angle = ellipse::parameter(point, center, major, radii, near.cut)?;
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
                let angle = ellipse::parameter(point, center, major, radii, near.cut)?;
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

    fn meet(&self, other: &Self, near: Nearness, work: &mut usize, found: &mut Nodes) -> bool {
        let met = match (self, other) {
            (
                Self::Line { start, end },
                Self::Line {
                    start: other_start,
                    end: other_end,
                },
            ) => Met::at([
                line_crossing(*start, *end, *other_start, *other_end, EPS_PARALLEL_SINE)
                    .map(FinitePoint2::get),
                None,
            ]),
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

    fn doubled_area(&self, from: f64, to: f64, about: Point2) -> f64 {
        let offset = |at: Point2| Point2::new(at.u - about.u, at.v - about.v);
        match *self {
            Self::Line { .. } => line_doubled_area(self.point_at(from), self.point_at(to), about),
            Self::Arc { center, radius, .. } | Self::Circle { center, radius } => {
                arc_doubled_area(center, radius, [from, to], about)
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

fn ellipse_point(center: Point2, [ux, uy]: [f64; 2], [a, b]: [f64; 2], parameter: f64) -> Point2 {
    let (sin, cos) = parameter.portable_sin_cos();
    let along = a * cos;
    let across = b * sin;
    Point2::new(
        along.mul_add(ux, (-across).mul_add(uy, center.u)),
        along.mul_add(uy, across.mul_add(ux, center.v)),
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

fn line_circle(start: Point2, end: Point2, center: Point2, radius: f64, near: Nearness) -> Met {
    let crossings = line_circle_intersections(start, end, center, radius)
        .map_or([None; 2], |crossings| {
            crossings.map(|(_, crossing)| Some(crossing.get()))
        });
    let touch = line_circle_touch(start, end, center, radius, near.cut).map(|(_, at)| at.get());
    Met::from_crossings(crossings, touch)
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
    let (crossings, touch) = if gap <= near.cut {
        let crossings = [foot - half, foot + half].map(at_line);
        let at = if norm == 0.0 {
            at_line(foot)
        } else {
            let px = major_r * (fx / norm);
            let py = minor_r * (fy / norm);
            let tangent_point = Point2::new(
                px.mul_add(ux, (-py).mul_add(uy, center.u)),
                px.mul_add(uy, py.mul_add(ux, center.v)),
            );
            let (du, dv) = (end.u - start.u, end.v - start.v);
            let proj = ((tangent_point.u - start.u) * du + (tangent_point.v - start.v) * dv)
                / (du * du + dv * dv);
            at_line(proj)
        };
        (crossings.map(Some), Some(at))
    } else {
        let crossings = [foot - half, foot + half].map(|mut param| {
            let norm_x = param.mul_add(dx, x0);
            let norm_y = param.mul_add(dy, y0);
            let deriv = 2.0 * (norm_x * dx + norm_y * dy);
            if deriv.abs() > 0.0 {
                param -= (norm_x * norm_x + norm_y * norm_y - 1.0) / deriv;
            }
            at_line(param)
        });
        (crossings.map(Some), None)
    };
    Met::from_crossings(crossings, touch)
}

fn circle_circle(first: Point2, radius: f64, second: Point2, other: f64, near: Nearness) -> Met {
    if distance(first, second) <= near.cut {
        return Met::NOWHERE;
    }
    let crossings = circle_intersections(first, radius, second, other)
        .map_or([None; 2], |crossings| {
            crossings.map(|crossing| crossing.map(FinitePoint2::get))
        });
    let touch = circle_touch(first, radius, second, other, near.cut).map(FinitePoint2::get);
    Met::from_crossings(crossings, touch)
}

#[derive(Debug)]
enum Slot {
    Curve(usize),
    Construction,
    Point,
    Short,
    Unread,
}

#[derive(Debug)]
struct Cuts {
    read: Vec<f64>,
    near_unread: bool,
    lost: bool,
    touches: Vec<Touch>,
}

impl Cuts {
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
    /// A box that holds each curve.
    boxes: Vec<[Point2; 2]>,
    unread: Vec<Option<[Point2; 2]>>,
    short: Vec<[Point2; 2]>,
    extra_cuts: Vec<Point2>,
    entities: Vec<SketchEntityId>,
    slots: BTreeMap<SketchEntityId, Slot>,
    cuts: Vec<OnceLock<Cuts>>,
    /// The curves by the low end of their boxes along the first axis, each
    /// with the highest end up to it.
    intervals: Vec<(usize, f64)>,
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

#[derive(Debug, Clone, PartialEq)]
struct Covered {
    fragment: Option<Fragment>,
    from: f64,
    to: f64,
}

struct Run {
    curve: usize,
    interval: [f64; 2],
    reversed: bool,
}

impl Run {
    fn run_on(&mut self, after: &Self, turns: f64) {
        if self.reversed {
            self.interval[0] = after.interval[0] + turns;
        } else {
            self.interval[1] = after.interval[1] + turns;
        }
    }
}

struct Step {
    curve: usize,
    fragment: Option<Fragment>,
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
        Self::with_cuts(entities, sketch, tolerance, &[])
    }

    /// As [`Self::within`], cutting curves at `points` in addition to curve
    /// ends and crossings.
    ///
    /// # Errors
    ///
    /// The sketch holds more curves than a region is cut against.
    pub fn with_cuts<'a, E>(
        entities: &'a [E],
        sketch: &SketchId,
        tolerance: f64,
        points: &[Point2],
    ) -> Projected<Self>
    where
        &'a E: Into<ArrangedEntity<'a>>,
    {
        let near = Nearness::new(tolerance);
        let mut curves = Vec::new();
        let mut boxes = Vec::new();
        let mut named = Vec::new();
        let mut unread = Vec::new();
        let mut short = Vec::new();
        let mut slots = BTreeMap::new();
        for entity in entities
            .iter()
            .map(Into::<ArrangedEntity<'a>>::into)
            .filter(|entity| entity.sketch == sketch)
        {
            let slot = match entity.role() {
                EntityRole::Construction => Slot::Construction,
                EntityRole::Point => Slot::Point,
                EntityRole::NonCurve => {
                    admit(curves.len() + unread.len() + short.len())?;
                    unread.push(None);
                    Slot::Unread
                }
                EntityRole::Curve => match Curve::of(entity.curve.as_deref(), near) {
                    Kind::Point => Slot::Point,
                    Kind::Curve(curve, bounds) => {
                        admit(curves.len() + unread.len() + short.len())?;
                        curves.push(curve);
                        boxes.push(bounds);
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
                },
            };
            slots.insert(entity.id.clone(), slot);
        }
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_unstable_by(|&a, &b| boxes[a][0].u.total_cmp(&boxes[b][0].u));
        let intervals = order
            .into_iter()
            .scan(f64::NEG_INFINITY, |high, at| {
                *high = high.max(boxes[at][1].u);
                Some((at, *high))
            })
            .collect();
        let cuts = curves.iter().map(|_| OnceLock::new()).collect();
        Ok(Self {
            sketch: sketch.clone(),
            near,
            curves,
            boxes,
            unread,
            short,
            extra_cuts: points.to_vec(),
            entities: named,
            slots,
            intervals,
            cuts,
            faces: OnceLock::new(),
        })
    }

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
        let around = self.boxes[index];
        let mut nodes = Nodes::default();
        let mut ends = self.short.iter().flatten().copied().collect::<Vec<_>>();
        let mut lost = false;
        let mut left = MAX_CROSSING_WORK / self.curves.len();
        let last = self
            .intervals
            .partition_point(|(at, _)| self.boxes[*at][0].u - end <= around[1].u + end);
        let first =
            self.intervals[..last].partition_point(|(_, high)| *high + end < around[0].u - end);
        for &(at, _) in &self.intervals[first..last] {
            if at == index || !boxes_overlap(around, self.boxes[at], 2.0 * end) {
                continue;
            }
            let other = &self.curves[at];
            let allowed = left.min(MAX_PAIR_EVALS);
            let mut work = allowed;
            lost |= !curve.meet(other, self.near, &mut work, &mut nodes);
            left -= allowed - work;
            ends.extend(other.ends().into_iter().flatten());
        }
        let Nodes {
            points: mut crossings,
            touches,
        } = nodes;
        crossings.extend(&self.extra_cuts);
        let mut parameters_of = |mut nodes: Vec<Point2>| {
            if let Some(own) = curve.ends() {
                nodes.retain(|node| own.iter().all(|own| distance(*own, *node) > end));
            }
            curve.parameters_of(&nodes, self.near).unwrap_or_else(|| {
                lost = true;
                Vec::new()
            })
        };
        let ends = parameters_of(ends);
        let mut found = parameters_of(crossings);
        found.retain(|crossing| ends.iter().all(|at| !curve.one_cut(*crossing, *at, end)));
        found.extend(ends);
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
                .any(|unread| unread.is_none_or(|bounds| boxes_overlap(bounds, around, 2.0 * end))),
            lost,
            touches,
        }
    }

    /// The start and the end of each piece of `entity`, in the entity's
    /// direction. The one piece of an uncut closed curve ends where it starts.
    ///
    /// # Errors
    ///
    /// The entity is no curve of this arrangement that is read, or its cuts are
    /// not all read.
    pub fn piece_ends(&self, entity: &SketchEntityId) -> Projected<Vec<[Point2; 2]>> {
        let index = self.slot(entity)?;
        self.cuts(index)?;
        let curve = &self.curves[index];
        Ok(self
            .pieces(index)?
            .iter()
            .map(|piece| [piece.from, piece.to].map(|parameter| curve.point_at(parameter)))
            .collect())
    }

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
            let shift = whole_periods(mid_domain - mid_interval, TAU);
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
                whole_periods(from - to, TAU)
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
                    fragment: step.fragment.map(|fragment| Fragment { ends, ..fragment }),
                    reversed: Some(step.to < step.from),
                    ..BoundaryUse::new(self.entities[step.curve].clone())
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
            ..SketchRegion::new()
        })
    }
}

fn admit(held: usize) -> Projected<()> {
    if held >= MAX_SKETCH_CURVES {
        return Err("the sketch holds more curves than a trimmed profile is cut against");
    }
    Ok(())
}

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
    let cuts = found.read.as_slice();
    let from_cut_to_itself = |at: f64| {
        (span <= TAU && found.touch_holds(curve, [low, high], near))
            .then(|| (span > PI).then(|| turn(at)).into_iter().collect())
    };
    let unmatched = "a trimmed boundary use does not start and end at cut points";
    let count = cuts.len();
    if let [] | [_] = cuts {
        return from_cut_to_itself(cuts.first().copied().unwrap_or(low)).ok_or(unmatched);
    }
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
    let unrolled = |at: usize| cuts[at % count] + if at >= count { TAU } else { 0.0 };
    let covered_span = unrolled(first + pieces) - unrolled(first);
    let slack = near.end.max(first_gap + last_gap);
    let span_ok = match curve {
        Curve::Circle { radius, .. } => (covered_span - span).abs() * radius <= slack,
        Curve::Ellipse { radii, .. } => {
            let tol = (slack / ellipse::speed(*radii, low) + slack / ellipse::speed(*radii, high))
                .min(PI);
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
