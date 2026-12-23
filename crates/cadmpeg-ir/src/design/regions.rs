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
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use crate::design::ids::{SketchEntityId, SketchId};
use crate::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use crate::design::selection::{BoundaryUse, Fragment, SketchRegion};
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::scalar::PositiveLength;
use crate::units::FinitePoint2;

mod faces;

pub use faces::{Face, FaceUse, Faces};

/// A mapping, or the reason it is refused.
type Projected<T> = Result<T, &'static str>;

/// Largest distance, in millimetres, between a point and a curve for the
/// point to lie on it: one kernel linear tolerance.
const EPS_CUT_MM: f64 = 1.0e-5;
/// Largest distance, in millimetres, at which two points on one curve are the
/// same point: a cut point and an end of the curve, two cut points, and the
/// end of a stored interval and the cut point or curve end it is matched to.
/// A stored end is a wire vertex within one tolerance of the curve, and a cut
/// point is within one tolerance of the same crossing.
const EPS_USE_END_MM: f64 = 2.0 * EPS_CUT_MM;
/// Largest gap, in millimetres, between the end of one boundary use and the
/// start of the next in a ring: two matched ends and one cut point.
const EPS_RING_GAP_MM: f64 = 4.0 * EPS_CUT_MM;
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
const UNREAD_CURVE: &str = "the sketch holds a curve that is not a line, arc, circle, or ellipse";
const UNSUPPORTED_CURVE_PAIR: &str = "the sketch cuts an ellipse against a curve other than a line";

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
/// 0 to 1, an arc, a circle, and an ellipse by angle.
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
#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// A curve that is not read as a line, arc, or circle.
    Unread(Unread),
}

/// What is known of a curve that is not read as a line, arc, or circle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Unread {
    /// A box that holds the curve, where one is known.
    bounds: Option<Bounds>,
    /// Whether the curve alone bounds no area.
    open: bool,
}

impl Unread {
    const UNBOUNDED: Self = Self {
        bounds: None,
        open: false,
    };

    /// A spline lies in the hull of its poles.
    fn spline(curve: &PcurveNurbs) -> Self {
        let poles = curve.control_points();
        Self {
            bounds: Bounds::of_points(poles.iter().map(|pole| pole.get())),
            open: match poles.as_slice() {
                [first, .., last] => {
                    ends_at_poles(curve) && distance(first.get(), last.get()) > EPS_RING_GAP_MM
                }
                _ => false,
            },
        }
    }
}

/// Whether the curve starts at its first pole and ends at its last.
fn ends_at_poles(curve: &PcurveNurbs) -> bool {
    let knots = curve.knots().as_slice();
    usize::try_from(curve.degree()).is_ok_and(|degree| {
        !curve.periodic()
            && knots.first() == knots.get(degree)
            && knots.last() == knots.len().checked_sub(degree + 1).map(|at| &knots[at])
    })
}

impl Curve {
    fn of(curve: Option<&PlanarCurve>) -> Kind {
        match curve {
            Some(PlanarCurve::Point(_)) => Kind::Point,
            Some(PlanarCurve::Line { start, end }) => {
                let (start, end) = (start.get(), end.get());
                if distance(start, end) > EPS_CUT_MM {
                    Kind::Curve(Self::Line { start, end })
                } else {
                    Kind::Unread(Unread {
                        bounds: Bounds::of_points([start, end]),
                        open: true,
                    })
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
                    Kind::Unread(Unread::UNBOUNDED)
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
                            Kind::Unread(Unread::UNBOUNDED)
                        }
                    }
                }
            }
            Some(PlanarCurve::Nurbs(curve)) => Kind::Unread(Unread::spline(curve)),
            Some(
                PlanarCurve::InfiniteLine { .. }
                | PlanarCurve::Parabola { .. }
                | PlanarCurve::Hyperbola { .. }
                | PlanarCurve::Spatial(_),
            )
            | None => Kind::Unread(Unread::UNBOUNDED),
        }
    }

    /// A box that holds the curve.
    fn bounds(self) -> Bounds {
        match self {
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
        }
    }

    fn closed(self) -> bool {
        matches!(self, Self::Circle { .. } | Self::Ellipse { .. })
    }

    /// Millimetres along the curve for one unit of its parameter, at `parameter`.
    fn scale_at(self, parameter: f64) -> f64 {
        match self {
            Self::Line { start, end } => distance(start, end),
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => radius,
            Self::EllipticalArc { radii: [a, b], .. } | Self::Ellipse { radii: [a, b], .. } => {
                let (sin, cos) = parameter.portable_sin_cos();
                (a * sin).portable_hypot(b * cos)
            }
        }
    }

    /// Upper bound on millimetres along the curve for one unit of its parameter.
    fn max_scale(self) -> f64 {
        match self {
            Self::Line { start, end } => distance(start, end),
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => radius,
            Self::EllipticalArc { radii: [a, b], .. } | Self::Ellipse { radii: [a, b], .. } => {
                a.max(b)
            }
        }
    }

    /// Linear separation in millimetres between two open-domain parameters.
    fn arc_gap(self, first: f64, second: f64) -> f64 {
        let delta = (second - first).abs();
        match self {
            Self::Line { .. } | Self::Arc { .. } | Self::Circle { .. } => {
                delta * self.scale_at(first)
            }
            Self::EllipticalArc { radii: [a, b], .. } | Self::Ellipse { radii: [a, b], .. } => {
                if delta < PI {
                    delta * self.scale_at(0.5 * (first + second))
                } else {
                    delta * a.min(b)
                }
            }
        }
    }

    /// The parameter interval of the whole curve in its stored direction: a
    /// line from 0 to 1, an arc, circle, or ellipse by angle.
    fn domain(self) -> [f64; 2] {
        match self {
            Self::Line { .. } => [0.0, 1.0],
            Self::Arc { start, sweep, .. } | Self::EllipticalArc { start, sweep, .. } => {
                [start, start + sweep]
            }
            Self::Circle { .. } | Self::Ellipse { .. } => [0.0, TAU],
        }
    }

    fn point_at(self, parameter: f64) -> Point2 {
        match self {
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
        }
    }

    /// The ends of an open curve.
    fn ends(self) -> Option<[Point2; 2]> {
        let [low, high] = self.domain();
        (!self.closed()).then(|| [self.point_at(low), self.point_at(high)])
    }

    /// The parameter of a point on the curve, or none where the point is
    /// farther than the tolerance from it.
    fn parameter(self, point: Point2) -> Option<f64> {
        match self {
            Self::Line { start, end } => {
                let length = distance(start, end);
                let along = (point.u - start.u)
                    .mul_add(end.u - start.u, (point.v - start.v) * (end.v - start.v))
                    / (length * length);
                let off = ((point.u - start.u) * (end.v - start.v)
                    - (point.v - start.v) * (end.u - start.u))
                    .abs()
                    / length;
                let slack = EPS_CUT_MM / length;
                (off <= EPS_CUT_MM && (-slack..=1.0 + slack).contains(&along))
                    .then(|| along.clamp(0.0, 1.0))
            }
            Self::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                on_circle(point, center, radius)?;
                let slack = EPS_CUT_MM / radius;
                let offset = angle_about(point, center, start);
                // A point a hair below the start angle wraps to just under a
                // full turn.
                let offset = if offset > TAU - slack { 0.0 } else { offset };
                (offset <= sweep + slack).then(|| start + offset.min(sweep))
            }
            Self::Circle { center, radius } => {
                on_circle(point, center, radius)?;
                let angle = angle_about(point, center, 0.0);
                Some(if angle > TAU - EPS_USE_END_MM / radius {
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
                let angle = ellipse_parameter(point, center, major, radii)?;
                let offset = (angle - start).rem_euclid(TAU);
                if offset <= sweep {
                    return Some(start + offset);
                }
                let d_start = distance(point, self.point_at(start));
                let d_end = distance(point, self.point_at(start + sweep));
                if d_start <= EPS_CUT_MM || d_end <= EPS_CUT_MM {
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
                let angle = ellipse_parameter(point, center, major, radii)?;
                Some(
                    if angle > PI && distance(point, self.point_at(0.0)) <= EPS_USE_END_MM {
                        0.0
                    } else {
                        angle
                    },
                )
            }
        }
    }

    /// The points where the carriers of two supported curves meet. A point may
    /// lie off either curve.
    fn carrier_points(self, other: Self) -> [Option<Point2>; 2] {
        match (self, other) {
            (Self::Line { .. }, Self::Line { .. }) => line_line(self, other),
            (
                Self::Line { start, end },
                Self::Arc { center, radius, .. } | Self::Circle { center, radius },
            )
            | (
                Self::Arc { center, radius, .. } | Self::Circle { center, radius },
                Self::Line { start, end },
            ) => line_circle(start, end, center, radius),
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
            ) => line_ellipse(start, end, center, major, radii),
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
            ) => circle_circle(center, radius, other_center, other_radius),
            (
                Self::EllipticalArc { .. } | Self::Ellipse { .. },
                Self::Arc { .. }
                | Self::Circle { .. }
                | Self::EllipticalArc { .. }
                | Self::Ellipse { .. },
            )
            | (
                Self::Arc { .. } | Self::Circle { .. },
                Self::EllipticalArc { .. } | Self::Ellipse { .. },
            ) => [None, None],
        }
    }

    /// Twice the signed area under the traversal from `from` to `to`, as the
    /// integral of `u dv - v du` with `u` and `v` measured from `about`. In
    /// the sum over a ring that closes within a tolerance, a point of the ring
    /// keeps the gaps from counting by their distance from the origin.
    fn doubled_area(self, from: f64, to: f64, about: Point2) -> f64 {
        let offset = |at: Point2| Point2::new(at.u - about.u, at.v - about.v);
        match self {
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

fn ellipse_parameter(
    point: Point2,
    center: Point2,
    [ux, uy]: [f64; 2],
    [major_r, minor_r]: [f64; 2],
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
    (best_d2.sqrt() <= EPS_CUT_MM).then(|| angle.rem_euclid(TAU))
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

fn on_circle(point: Point2, center: Point2, radius: f64) -> Option<()> {
    ((distance(point, center) - radius).abs() <= EPS_CUT_MM).then_some(())
}

/// The counterclockwise angle in `[0, TAU)` from `base` to the direction of
/// `point` about `center`.
fn angle_about(point: Point2, center: Point2, base: f64) -> f64 {
    ((point.v - center.v).portable_atan2(point.u - center.u) - base).rem_euclid(TAU)
}

fn line_line(first: Curve, second: Curve) -> [Option<Point2>; 2] {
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
        return [None, None];
    };
    let (d1, d2) = (
        (a_end.u - a.u, a_end.v - a.v),
        (b_end.u - b.u, b_end.v - b.v),
    );
    let cross = d1.0 * d2.1 - d1.1 * d2.0;
    if cross.abs() <= EPS_PARALLEL_SINE * d1.0.portable_hypot(d1.1) * d2.0.portable_hypot(d2.1) {
        return [None, None];
    }
    let along = ((b.u - a.u) * d2.1 - (b.v - a.v) * d2.0) / cross;
    [
        Some(Point2::new(
            along.mul_add(d1.0, a.u),
            along.mul_add(d1.1, a.v),
        )),
        None,
    ]
}

fn line_circle(start: Point2, end: Point2, center: Point2, radius: f64) -> [Option<Point2>; 2] {
    let (du, dv) = (end.u - start.u, end.v - start.v);
    let length_squared = du * du + dv * dv;
    let foot = ((center.u - start.u) * du + (center.v - start.v) * dv) / length_squared;
    let nearest = Point2::new(foot.mul_add(du, start.u), foot.mul_add(dv, start.v));
    let gap = distance(nearest, center);
    if gap > radius + EPS_CUT_MM {
        return [None, None];
    }
    if (gap - radius).abs() <= EPS_CUT_MM {
        return [Some(nearest), None];
    }
    let half = (radius * radius - gap * gap).sqrt() / length_squared.sqrt();
    [foot - half, foot + half]
        .map(|at| Point2::new(at.mul_add(du, start.u), at.mul_add(dv, start.v)))
        .map(Some)
}

fn line_ellipse(
    start: Point2,
    end: Point2,
    center: Point2,
    [ux, uy]: [f64; 2],
    [major_r, minor_r]: [f64; 2],
) -> [Option<Point2>; 2] {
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
        return [None, None];
    }
    let foot = -(x0 * dx + y0 * dy) / len2;
    let fx = foot.mul_add(dx, x0);
    let fy = foot.mul_add(dy, y0);
    let norm2 = fx * fx + fy * fy;
    let norm = norm2.sqrt();
    let local_scale = (major_r * minor_r * dx.portable_hypot(dy)) / tangent_norm;
    let gap = (norm - 1.0).abs() * local_scale;
    if norm > 1.0 && gap > EPS_CUT_MM {
        return [None, None];
    }
    let at_line = |param: f64| {
        Point2::new(
            param.mul_add(end.u - start.u, start.u),
            param.mul_add(end.v - start.v, start.v),
        )
    };
    if gap <= EPS_CUT_MM {
        if norm == 0.0 {
            return [Some(at_line(foot)), None];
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
        return [Some(at_line(proj)), None];
    }
    let half = ((1.0 - norm2).max(0.0) / len2).sqrt();
    [foot - half, foot + half]
        .map(|mut param| {
            let norm_x = param.mul_add(dx, x0);
            let norm_y = param.mul_add(dy, y0);
            let deriv = 2.0 * (norm_x * dx + norm_y * dy);
            if deriv.abs() > 0.0 {
                param -= (norm_x * norm_x + norm_y * norm_y - 1.0) / deriv;
            }
            at_line(param)
        })
        .map(Some)
}

fn pair_supported(first: Curve, second: Curve) -> bool {
    matches!(first, Curve::Line { .. })
        || matches!(second, Curve::Line { .. })
        || (!matches!(first, Curve::EllipticalArc { .. } | Curve::Ellipse { .. })
            && !matches!(second, Curve::EllipticalArc { .. } | Curve::Ellipse { .. }))
}

struct ConicFrame {
    center: Point2,
    major: [f64; 2],
    radii: [f64; 2],
    range: [f64; 2],
}

impl ConicFrame {
    fn of(curve: Curve) -> Option<Self> {
        match curve {
            Curve::Circle { center, radius } => Some(Self {
                center,
                major: [1.0, 0.0],
                radii: [radius, radius],
                range: [0.0, TAU],
            }),
            Curve::Arc {
                center,
                radius,
                start,
                sweep,
            } => Some(Self {
                center,
                major: [1.0, 0.0],
                radii: [radius, radius],
                range: [start, start + sweep],
            }),
            Curve::Ellipse {
                center,
                major,
                radii,
            } => Some(Self {
                center,
                major,
                radii,
                range: [0.0, TAU],
            }),
            Curve::EllipticalArc {
                center,
                major,
                radii,
                start,
                sweep,
            } => Some(Self {
                center,
                major,
                radii,
                range: [start, start + sweep],
            }),
            Curve::Line { .. } => None,
        }
    }

    fn vectors(&self) -> ([f64; 2], [f64; 2]) {
        let [a, b] = self.radii;
        let [ux, uy] = self.major;
        ([a * ux, a * uy], [-b * uy, b * ux])
    }

    fn normalize(&self, [dx, dy]: [f64; 2]) -> [f64; 2] {
        let [a, b] = self.radii;
        let [ux, uy] = self.major;
        [(ux * dx + uy * dy) / a, (-uy * dx + ux * dy) / b]
    }
}

fn trig_bounds(c: f64, s: f64, [from, to]: [f64; 2]) -> [f64; 2] {
    let amplitude = c.portable_hypot(s);
    let span = to - from;
    if !(span > 0.0 && span < TAU) {
        return [-amplitude, amplitude];
    }
    let (sf, cf) = from.portable_sin_cos();
    let (st, ct) = to.portable_sin_cos();
    let a = c * cf + s * sf;
    let b = c * ct + s * st;
    let mut low = a.min(b);
    let mut high = a.max(b);
    let tolerance = 64.0 * f64::EPSILON * from.abs().max(to.abs()).max(TAU);
    let phase = s.portable_atan2(c);
    for (angle, maximum) in [(phase, true), (phase + PI, false)] {
        let offset = (angle - from).rem_euclid(TAU);
        if offset <= span + tolerance || TAU - offset <= tolerance {
            if maximum {
                high = amplitude;
            } else {
                low = -amplitude;
            }
        }
    }
    [low, high]
}

fn conic_in_target_separated(source: &ConicFrame, target: &ConicFrame) -> bool {
    let [u0, v0] = target.normalize([
        source.center.u - target.center.u,
        source.center.v - target.center.v,
    ]);
    let (cosine, sine) = source.vectors();
    let [uc, vc] = target.normalize(cosine);
    let [us, vs] = target.normalize(sine);
    let constant = u0 * u0 + v0 * v0 + 0.5 * (uc * uc + vc * vc + us * us + vs * vs);
    let c1 = 2.0 * (u0 * uc + v0 * vc);
    let s1 = 2.0 * (u0 * us + v0 * vs);
    let c2 = 0.5 * (uc * uc + vc * vc - us * us - vs * vs);
    let s2 = uc * us + vc * vs;
    let [from, to] = source.range;
    let [l1, h1] = trig_bounds(c1, s1, [from, to]);
    let [l2, h2] = trig_bounds(c2, s2, [2.0 * from, 2.0 * to]);
    let low = constant + l1 + l2;
    let high = constant + h1 + h2;
    let m = target.radii[0].min(target.radii[1]);
    let delta = EPS_USE_END_MM / m;
    let scale = [
        target.center.u,
        target.center.v,
        source.center.u,
        source.center.v,
        target.radii[0],
        target.radii[1],
        source.radii[0],
        source.radii[1],
    ]
    .into_iter()
    .map(f64::abs)
    .fold(1.0_f64, f64::max);
    let mag = (constant.abs() + c1.portable_hypot(s1) + c2.portable_hypot(s2)).max(1.0);
    let roundoff = 64.0 * f64::EPSILON * mag * (1.0 + scale / m);
    if ![low, high, roundoff].iter().all(|v| v.is_finite()) {
        return false;
    }
    let outer = (1.0 + delta) * (1.0 + delta) + roundoff;
    if low > outer {
        return true;
    }
    if delta < 1.0 {
        let inner = (1.0 - delta) * (1.0 - delta) - roundoff;
        if high < inner {
            return true;
        }
    }
    false
}

fn conics_separated(first: Curve, second: Curve) -> bool {
    let (Some(a), Some(b)) = (ConicFrame::of(first), ConicFrame::of(second)) else {
        return false;
    };
    conic_in_target_separated(&a, &b) || conic_in_target_separated(&b, &a)
}

fn circle_circle(first: Point2, radius: f64, second: Point2, other: f64) -> [Option<Point2>; 2] {
    let between = distance(first, second);
    if between <= EPS_CUT_MM || between > radius + other + EPS_CUT_MM {
        return [None, None];
    }
    let inside = (radius - other).abs();
    if between < inside - EPS_CUT_MM {
        return [None, None];
    }
    let (du, dv) = (
        (second.u - first.u) / between,
        (second.v - first.v) / between,
    );
    if (between - (radius + other)).abs() <= EPS_CUT_MM {
        return [
            Some(Point2::new(
                radius.mul_add(du, first.u),
                radius.mul_add(dv, first.v),
            )),
            None,
        ];
    }
    if (between - inside).abs() <= EPS_CUT_MM {
        let reach = if radius > other { radius } else { -radius };
        return [
            Some(Point2::new(
                reach.mul_add(du, first.u),
                reach.mul_add(dv, first.v),
            )),
            None,
        ];
    }
    let along = (radius * radius - other * other + between * between) / (2.0 * between);
    let half = (radius * radius - along * along).max(0.0).sqrt();
    let base = Point2::new(along.mul_add(du, first.u), along.mul_add(dv, first.v));
    [
        Point2::new(base.u - half * dv, base.v + half * du),
        Point2::new(base.u + half * dv, base.v - half * du),
    ]
    .map(Some)
}

/// What the entities of a sketch are for cutting.
#[derive(Debug)]
enum Slot {
    /// A non-construction curve, by position in the curve list.
    Curve(usize),
    Construction,
    Point,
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
    open: bool,
    /// Whether an unsupported pair of read curves may cut each other.
    unsupported_pair: bool,
}

/// The non-construction curves of one sketch and the cut points found on
/// them so far.
#[derive(Debug)]
pub struct Arrangement {
    sketch: SketchId,
    curves: Vec<Curve>,
    /// The non-construction curves that are not read.
    unread: Vec<Unread>,
    /// The entity of each curve.
    entities: Vec<SketchEntityId>,
    slots: BTreeMap<SketchEntityId, Slot>,
    /// The cuts of each curve, found when the curve is first used.
    cuts: Vec<OnceCell<Cuts>>,
    intervals: Vec<(usize, Bounds, f64)>,
    /// The faces, found when they are first asked for.
    faces: OnceCell<Projected<Faces>>,
}

/// The arrangements of the sketches of one document, each built when its
/// sketch is first asked for.
#[derive(Debug, Default)]
pub struct Arrangements {
    by_sketch: RefCell<BTreeMap<SketchId, Projected<Rc<Arrangement>>>>,
}

impl Arrangements {
    /// The arrangement of `sketch`, built on its first use.
    ///
    /// # Errors
    ///
    /// The sketch cannot be arranged.
    pub fn get<'a, E>(&self, entities: &'a [E], sketch: &SketchId) -> Projected<Rc<Arrangement>>
    where
        &'a E: Into<ArrangedEntity<'a>>,
    {
        if let Some(found) = self.by_sketch.borrow().get(sketch) {
            return found.clone();
        }
        let built = Arrangement::new(entities, sketch).map(Rc::new);
        self.by_sketch
            .borrow_mut()
            .insert(sketch.clone(), built.clone());
        built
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

/// One boundary use of a ring in traversal order.
struct Step {
    entity: SketchEntityId,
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
        let mut curves = Vec::new();
        let mut named = Vec::new();
        let mut unread = Vec::new();
        let mut slots = BTreeMap::new();
        for entity in entities
            .iter()
            .map(Into::<ArrangedEntity<'a>>::into)
            .filter(|entity| entity.sketch == sketch)
        {
            let slot = match Curve::of(entity.curve.as_deref()) {
                _ if entity.construction => Slot::Construction,
                Kind::Point => Slot::Point,
                Kind::Curve(curve) => {
                    admit(curves.len() + unread.len())?;
                    curves.push(curve);
                    named.push(entity.id.clone());
                    Slot::Curve(curves.len() - 1)
                }
                Kind::Unread(curve) => {
                    admit(curves.len() + unread.len())?;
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
        let cuts = curves.iter().map(|_| OnceCell::new()).collect();
        Ok(Self {
            sketch: sketch.clone(),
            curves,
            unread,
            entities: named,
            slots,
            intervals,
            cuts,
            faces: OnceCell::new(),
        })
    }

    /// The parameters at which the sketch cuts one curve, where every curve
    /// that may cut it is read.
    fn cuts(&self, index: usize) -> Projected<&[f64]> {
        let cuts = self.cuts[index].get_or_init(|| self.find_cuts(index));
        if cuts.unsupported_pair {
            return Err(UNSUPPORTED_CURVE_PAIR);
        }
        if cuts.open {
            return Err(UNREAD_CURVE);
        }
        Ok(&cuts.read)
    }

    fn find_cuts(&self, index: usize) -> Cuts {
        let curve = self.curves[index];
        let around = curve.bounds();
        let own_ends = curve.ends();
        let mut found = Vec::new();
        let mut unsupported_pair = false;
        let end = self.intervals.partition_point(|(_, b, _)| {
            b.low.u - EPS_USE_END_MM <= around.high.u + EPS_USE_END_MM
        });
        let start = self.intervals[..end]
            .partition_point(|(_, _, high)| *high + EPS_USE_END_MM < around.low.u - EPS_USE_END_MM);
        for &(at, bounds, _) in &self.intervals[start..end] {
            let other = &self.curves[at];
            if at == index || !around.meets(bounds, EPS_USE_END_MM) {
                continue;
            }
            if !pair_supported(curve, *other) {
                if !conics_separated(curve, *other) {
                    unsupported_pair = true;
                }
                continue;
            }
            let crossings = curve
                .carrier_points(*other)
                .into_iter()
                .flatten()
                .filter(|point| other.parameter(*point).is_some());
            let touches = other.ends().into_iter().flatten();
            for point in crossings.chain(touches) {
                let Some(parameter) = curve.parameter(point) else {
                    continue;
                };
                if own_ends.is_some_and(|ends| {
                    ends.iter()
                        .any(|end| distance(*end, point) <= EPS_USE_END_MM)
                }) {
                    continue;
                }
                found.push(parameter);
            }
        }
        found.sort_by(f64::total_cmp);
        let mut cuts: Vec<f64> = Vec::new();
        for parameter in found {
            if cuts
                .last()
                .is_none_or(|last| curve.arc_gap(*last, parameter) > EPS_USE_END_MM)
            {
                cuts.push(parameter);
            }
        }
        // A closed curve cut at its parameter 0 may also hold a parameter just
        // below one turn.
        if curve.closed()
            && cuts.len() > 1
            && curve.arc_gap(cuts[cuts.len() - 1], cuts[0] + TAU) <= EPS_USE_END_MM
        {
            cuts.pop();
        }
        Cuts {
            read: cuts,
            open: self.unread.iter().any(|unread| {
                unread
                    .bounds
                    .is_none_or(|bounds| bounds.meets(around, EPS_USE_END_MM))
            }),
            unsupported_pair,
        }
    }

    /// The pieces into which the curves that are read cut one curve, in the
    /// piece order of the format.
    fn pieces(&self, index: usize) -> Projected<Vec<Covered>> {
        let curve = self.curves[index];
        let state = self.cuts[index].get_or_init(|| self.find_cuts(index));
        if state.unsupported_pair {
            return Err(UNSUPPORTED_CURVE_PAIR);
        }
        let cuts = state.read.as_slice();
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
    /// parameter order.
    fn cover(&self, index: usize, interval: [f64; 2]) -> Projected<Vec<Covered>> {
        let curve = self.curves[index];
        let [low, high] = [interval[0].min(interval[1]), interval[0].max(interval[1])];
        let cuts = self.cuts(index)?;
        let unmatched = "a trimmed boundary use does not start and end at cut points";
        if curve.closed() {
            return cover_closed(curve, cuts, low, high);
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
                .map(|(at, bound)| (at, curve.arc_gap(bound, parameter)))
                .filter(|(_, gap)| *gap <= EPS_USE_END_MM)
                .min_by(|left, right| left.1.total_cmp(&right.1))
                .map(|(at, _)| at)
        };
        let start = nearest(low).ok_or(unmatched)?;
        let end = nearest(high).ok_or(unmatched)?;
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

    /// The curve of a boundary entity, by position in the curve list.
    fn slot(&self, entity: &SketchEntityId) -> Projected<usize> {
        match self.slots.get(entity) {
            Some(Slot::Curve(index)) => Ok(*index),
            Some(Slot::Construction) => Err("a boundary use names a construction entity"),
            Some(Slot::Point) => Err("a boundary use names a point"),
            Some(Slot::Unread) => Err(UNREAD_CURVE),
            None => Err("a boundary use names an entity outside its sketch"),
        }
    }

    fn ring<'a, U>(&self, ring: &'a [U], hole: bool) -> Projected<Vec<BoundaryUse>>
    where
        &'a U: Into<TrimmedUse<'a>>,
    {
        if let Some(first) = ring.first().map(Into::<TrimmedUse<'a>>::into) {
            if let Some(Slot::Curve(index)) = self.slots.get(first.entity) {
                let curve = self.curves[*index];
                if curve.closed()
                    && ring.iter().map(Into::<TrimmedUse<'a>>::into).all(|usage| {
                        usage.entity == first.entity && usage.reversed == first.reversed
                    })
                {
                    let ends = |usage: TrimmedUse<'_>| {
                        let range = usage.interval;
                        let [low, high] = [range[0].min(range[1]), range[0].max(range[1])];
                        if usage.reversed {
                            [high, low]
                        } else {
                            [low, high]
                        }
                    };
                    let span: f64 = ring
                        .iter()
                        .map(Into::<TrimmedUse<'a>>::into)
                        .map(|usage| {
                            let [start, end] = ends(usage);
                            (end - start).abs()
                        })
                        .sum();
                    let joins = ring.iter().zip(ring.iter().cycle().skip(1)).all(|(a, b)| {
                        distance(
                            curve.point_at(ends(a.into())[1]),
                            curve.point_at(ends(b.into())[0]),
                        ) <= EPS_USE_END_MM
                    });
                    if joins && (span - TAU).abs() * curve.max_scale() <= EPS_USE_END_MM {
                        self.cuts(*index)?;
                        return Ok(vec![BoundaryUse::whole(first.entity.clone())]);
                    }
                }
            }
        }
        let mut steps = Vec::new();
        for usage in ring.iter().map(Into::<TrimmedUse<'a>>::into) {
            let index = self.slot(usage.entity)?;
            let mut covered = self.cover(index, usage.interval)?;
            if usage.reversed {
                covered.reverse();
            }
            for piece in covered {
                let (from, to) = if usage.reversed {
                    (piece.to, piece.from)
                } else {
                    (piece.from, piece.to)
                };
                steps.push(Step {
                    entity: usage.entity.clone(),
                    curve: index,
                    fragment: piece.fragment,
                    from,
                    to,
                });
            }
        }
        for (step, next) in steps.iter().zip(steps.iter().cycle().skip(1)) {
            let end = self.curves[step.curve].point_at(step.to);
            let start = self.curves[next.curve].point_at(next.from);
            if distance(end, start) > EPS_RING_GAP_MM {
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
                let curve = self.curves[step.curve];
                let [low, high] = [step.from.min(step.to), step.from.max(step.to)];
                let ends = FinitePoint2::try_from(curve.point_at(low))
                    .ok()
                    .zip(FinitePoint2::try_from(curve.point_at(high)).ok())
                    .map(|(start, end)| [start, end]);
                BoundaryUse {
                    entity: step.entity,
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
/// covers. `cuts` holds the cut angles in `[0, TAU)` in ascending order.
fn cover_closed(curve: Curve, cuts: &[f64], low: f64, high: f64) -> Projected<Vec<Covered>> {
    let span = high - low;
    if (TAU - span) * curve.max_scale() <= EPS_USE_END_MM {
        return Ok(vec![Covered {
            fragment: None,
            from: 0.0,
            to: TAU,
        }]);
    }
    let unmatched = "a trimmed boundary use does not start and end at cut points";
    let count = cuts.len();
    if count < 2 {
        return Err(unmatched);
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
                    gap * a.min(b)
                }
            }
            _ => f64::INFINITY,
        }
    };
    let nearest = |parameter: f64| {
        cuts.iter()
            .enumerate()
            .map(|(at, cut)| (at, around(*cut, parameter)))
            .filter(|(_, gap)| *gap <= EPS_USE_END_MM)
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(at, _)| at)
    };
    let first = nearest(low).ok_or(unmatched)?;
    let last = nearest(high).ok_or(unmatched)?;
    let pieces = (last + count - first) % count;
    if pieces == 0 {
        return Err(unmatched);
    }
    // The pieces run at most once past the last cut, so `at` is below twice
    // the cut count.
    let unrolled = |at: usize| cuts[at % count] + if at >= count { TAU } else { 0.0 };
    let covered_span = unrolled(first + pieces) - unrolled(first);
    let span_ok = match curve {
        Curve::Circle { radius, .. } => (covered_span - span).abs() * radius <= EPS_USE_END_MM,
        Curve::Ellipse { .. } => {
            let tol = (EPS_USE_END_MM / curve.scale_at(low)
                + EPS_USE_END_MM / curve.scale_at(high))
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
