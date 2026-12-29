// SPDX-License-Identifier: Apache-2.0
//! Closed-form images of curves in the parameter plane of an analytic surface.
//!
//! An image keeps the parameter of its curve: the surface point at the image of
//! `t` is the point that the curve has at `t`, but for the [`Departure`]. The
//! caller compares the departure with the limits of its format.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{
    CirclePcurve, EllipsePcurve, HyperbolaPcurve, LinePcurve, ParabolaPcurve, PcurveGeometry,
    PcurveNurbs, PolarHarmonicPcurve, PolarNurbsPole, PolarPcurveNurbs,
};
use crate::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve, PlaneSurface};
use crate::geometry::nurbs::{NurbsCurve, NurbsError};
use crate::geometry::revolved::{RevolvedForm, RevolvedProfile};
use crate::geometry::SolvedCurveGeometry;
use crate::math::portable::Portable;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::{NonzeroPoint2, OrthonormalFrame3};

const EPS_FRAME_TILT: f64 = 1.0e-9;
const EPS_POLE: f64 = 1.0e-12;
const EPS_APEX: f64 = 1.0e-6;

/// A pcurve and the distance of its curve from the surface.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveImage {
    /// The image, over the parameter of the curve.
    pub pcurve: PcurveGeometry,
    /// How far the curve lies from the surface points of the image.
    pub departure: Departure,
}

/// How far a curve lies from the surface points of its image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Departure {
    /// The distance at the center of a conic, at one point of a line, or at
    /// the farthest pole of a spline.
    pub offset: f64,
    /// The greatest difference between a semiaxis of a conic and the semiaxis
    /// of its image.
    pub radius: f64,
    /// The sine of the angle between the curve and its image.
    pub tilt: f64,
}

impl Departure {
    /// The greatest distance between a circle of radius `radius` and its
    /// image: a tilt moves a point by at most the chord of its angle.
    #[must_use]
    pub fn of_circle(&self, radius: f64) -> f64 {
        let cosine = (1.0 - self.tilt * self.tilt).max(0.0).sqrt();
        let chord = radius * self.tilt / f64::midpoint(1.0, cosine).sqrt();
        self.offset + self.radius + chord
    }
}

struct Conic {
    center: Point3,
    axis: Vector3,
    x: Vector3,
    y: Vector3,
    semiaxes: [f64; 2],
}

impl Conic {
    fn new(center: Point3, frame: &OrthonormalFrame3, semiaxes: [f64; 2]) -> Self {
        let axis = *frame.axis().as_raw();
        let x = *frame.reference().as_raw();
        Self {
            center,
            axis,
            x,
            y: axis.cross(x),
            semiaxes,
        }
    }

    fn of_circle(circle: &CircleCurve) -> Self {
        let radius = circle.radius().get();
        Self::new(circle.center().get(), circle.frame(), [radius, radius])
    }

    fn of_ellipse(ellipse: &EllipseCurve) -> Self {
        Self::new(
            ellipse.center().get(),
            ellipse.frame(),
            [ellipse.major_radius().get(), ellipse.minor_radius().get()],
        )
    }
}

fn principal_start(start: f64, turn: f64, at: f64) -> f64 {
    let turns = ((turn.mul_add(at, start) - PI) / TAU).ceil();
    start - turns * TAU
}

fn unit(direction: Point2) -> Point2 {
    let length = (direction.u * direction.u + direction.v * direction.v).sqrt();
    Point2::new(direction.u / length, direction.v / length)
}

impl PlaneSurface {
    /// The image of `curve`: its orthogonal projection, with the shape, the
    /// radii and the speed of the curve. `None` for a kind of curve without a
    /// closed form, and for a line along the normal.
    ///
    /// The offset of a spline bounds its distance from the plane where all
    /// weights are positive.
    ///
    /// # Errors
    ///
    /// Refuses a spline with a pole whose projection is not finite.
    pub fn image(&self, curve: &SolvedCurveGeometry) -> Result<Option<CurveImage>, NurbsError> {
        let conic = |center: Point3, frame: &OrthonormalFrame3| self.conic_frame(center, frame);
        let (pcurve, departure) = match curve {
            SolvedCurveGeometry::Line(line) => {
                let normal = *self.frame().axis().as_raw();
                let direction = *line.direction().as_raw();
                let (origin, height) = self.project(line.origin().get());
                let along = self.project_direction(direction);
                let pcurve = NonzeroPoint2::try_from(along)
                    .and_then(|_| LinePcurve::try_new(origin, unit(along)))
                    .map(PcurveGeometry::Line);
                let departure = Departure {
                    offset: height.abs(),
                    radius: 0.0,
                    tilt: direction.dot(normal).abs(),
                };
                (pcurve, departure)
            }
            SolvedCurveGeometry::Circle(circle) => {
                let ([center, x, y], departure) = conic(circle.center().get(), circle.frame());
                let pcurve = CirclePcurve::try_new(center, x, y, circle.radius().get());
                (pcurve.map(PcurveGeometry::Circle), departure)
            }
            SolvedCurveGeometry::Ellipse(ellipse) => {
                let ([center, x, y], departure) = conic(ellipse.center().get(), ellipse.frame());
                let pcurve = EllipsePcurve::try_new(
                    center,
                    x,
                    y,
                    ellipse.major_radius().get(),
                    ellipse.minor_radius().get(),
                );
                (pcurve.map(PcurveGeometry::Ellipse), departure)
            }
            SolvedCurveGeometry::Parabola(parabola) => {
                let ([vertex, x, y], departure) = conic(parabola.vertex().get(), parabola.frame());
                let focal = parabola.focal_distance().get();
                let pcurve = ParabolaPcurve::with_curve_parameter(vertex, x, y, focal);
                (pcurve.map(PcurveGeometry::Parabola), departure)
            }
            SolvedCurveGeometry::Hyperbola(hyperbola) => {
                let ([center, x, y], departure) =
                    conic(hyperbola.center().get(), hyperbola.frame());
                let pcurve = HyperbolaPcurve::try_new(
                    center,
                    x,
                    y,
                    hyperbola.major_radius().get(),
                    hyperbola.minor_radius().get(),
                );
                (pcurve.map(PcurveGeometry::Hyperbola), departure)
            }
            SolvedCurveGeometry::Nurbs(nurbs) => {
                let mut offset = 0.0_f64;
                let nurbs = PcurveNurbs::project(nurbs, |pole| {
                    let (uv, height) = self.project(pole);
                    offset = offset.max(height.abs());
                    uv
                })?;
                let departure = Departure {
                    offset,
                    radius: 0.0,
                    tilt: 0.0,
                };
                (Ok(PcurveGeometry::Nurbs { nurbs }), departure)
            }
            SolvedCurveGeometry::Degenerate(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Polyline(_)
            | SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Unknown { .. } => return Ok(None),
        };
        Ok(pcurve.ok().map(|pcurve| CurveImage { pcurve, departure }))
    }

    fn conic_frame(&self, center: Point3, frame: &OrthonormalFrame3) -> ([Point2; 3], Departure) {
        let normal = *self.frame().axis().as_raw();
        let axis = *frame.axis().as_raw();
        let x = unit(self.project_direction(*frame.reference().as_raw()));
        let y = if axis.dot(normal) < 0.0 {
            Point2::new(x.v, -x.u)
        } else {
            Point2::new(-x.v, x.u)
        };
        let (center, height) = self.project(center);
        let departure = Departure {
            offset: height.abs(),
            radius: 0.0,
            tilt: axis.cross(normal).norm(),
        };
        ([center, x, y], departure)
    }
}

impl RevolvedForm {
    /// The image of `curve`: a line for a circle or an ellipse about the axis,
    /// for a circle in a plane through the axis of a sphere or a torus and for
    /// a generator of a cylinder or a cone, and a polar harmonic for another
    /// ellipse on a circular cylinder. `None` for another kind of curve; an
    /// image that does not fit has a large departure.
    ///
    /// The angle `u` is in `(-π, π]` at the parameter `at` of the curve. The
    /// latitude at `at` is in `(-π, π]` on a torus and within a quarter turn on
    /// a sphere, where the line holds as far as the next pole.
    #[must_use]
    pub fn image(&self, curve: &SolvedCurveGeometry, at: f64) -> Option<CurveImage> {
        match curve {
            SolvedCurveGeometry::Line(line) => self.generator(line, at),
            SolvedCurveGeometry::Circle(circle) => {
                let conic = Conic::of_circle(circle);
                if conic.axis.dot(self.z).abs() > conic.axis.cross(self.z).norm() {
                    self.parallel(&conic, at)
                } else {
                    self.meridian(&conic, at)
                }
            }
            SolvedCurveGeometry::Ellipse(ellipse) => {
                let conic = Conic::of_ellipse(ellipse);
                match self.profile {
                    RevolvedProfile::Ruled {
                        radius,
                        slope: 0.0,
                        ratio: 1.0,
                    } if conic.axis.cross(self.z).norm() > EPS_FRAME_TILT => {
                        self.section(&conic, radius)
                    }
                    RevolvedProfile::Ruled { .. } | RevolvedProfile::Circular { .. } => {
                        self.parallel(&conic, at)
                    }
                }
            }
            SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Nurbs(_)
            | SolvedCurveGeometry::Degenerate(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Polyline(_)
            | SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Unknown { .. } => None,
        }
    }

    /// The line that an ellipse about the axis follows, with the parameters of
    /// [`Self::image`]. On a circular cylinder, where the image of a tilted
    /// ellipse is a polar harmonic, it serves a caller with a tolerance above
    /// the tilt.
    #[must_use]
    pub fn ellipse_parallel(&self, ellipse: &EllipseCurve, at: f64) -> Option<CurveImage> {
        self.parallel(&Conic::of_ellipse(ellipse), at)
    }

    /// The image of a spline on a cylinder or a cone, as a spline in the
    /// Cartesian coordinates that the angle comes from. `None` on a sphere and
    /// a torus. The image follows the poles only: the caller proves that the
    /// curve lies on the surface.
    ///
    /// A pole on the ray of the half turn takes the side of the other poles.
    ///
    /// # Errors
    ///
    /// Refuses a pole whose coordinates in the frame are not finite.
    pub fn spline_image(&self, curve: &NurbsCurve) -> Result<Option<PolarPcurveNurbs>, NurbsError> {
        let RevolvedProfile::Ruled { ratio, .. } = self.profile else {
            return Ok(None);
        };
        let mut poles: Vec<_> = curve
            .control_points()
            .into_iter()
            .map(|pole| {
                let relative = pole.get().vector_from(self.origin);
                PolarNurbsPole {
                    radial: Point2::new(relative.dot(self.x), relative.dot(self.y) / ratio),
                    axial: relative.dot(self.z),
                }
            })
            .collect();
        if poles.iter().all(|pole| self.radius_at(pole.axial) < 0.0) {
            for pole in &mut poles {
                pole.radial = Point2::new(-pole.radial.u, -pole.radial.v);
            }
        }
        let below = poles.iter().any(|pole| pole.radial.v < 0.0);
        let above = poles.iter().any(|pole| pole.radial.v > 0.0);
        let side = if below && !above { -0.0 } else { 0.0 };
        for pole in &mut poles {
            if pole.radial.v == 0.0 && pole.radial.u <= 0.0 {
                pole.radial.v = side;
            }
        }
        PolarPcurveNurbs::from_checked_lanes(
            curve.degree(),
            curve.knots().clone(),
            poles,
            curve.weights(),
            curve.periodic(),
        )
        .map(Some)
    }

    fn parallel(&self, conic: &Conic, at: f64) -> Option<CurveImage> {
        let relative = conic.center.vector_from(self.origin);
        let height = relative.dot(self.z);
        let radial = relative - self.z.scale(height);
        let (v, local, ratio, mismatch) = match self.profile {
            RevolvedProfile::Ruled { ratio, .. } => (height, self.radius_at(height), ratio, 0.0),
            RevolvedProfile::Circular { offset, radius } => {
                let side = 1.0_f64.copysign(radius);
                let station = |local: f64| {
                    let (sine, cosine) = (height * side + 0.0, (local - offset) * side);
                    (
                        sine.portable_atan2(cosine),
                        local,
                        (sine.portable_hypot(cosine) - radius.abs()).abs(),
                    )
                };
                let near = conic.semiaxes[0].copysign(if offset == 0.0 { radius } else { offset });
                let (near, far) = (station(near), station(-near));
                let (v, local, mismatch) = if far.2 < near.2 { far } else { near };
                (v, local, 1.0, mismatch)
            }
        };
        let side = 1.0_f64.copysign(local);
        let u =
            (side * (conic.x.dot(self.y) / ratio) + 0.0).portable_atan2(side * conic.x.dot(self.x));
        let turn = 1.0_f64.copysign(conic.axis.dot(self.z));
        let (sin, cos) = u.portable_sin_cos();
        let level = Point2::new(conic.x.dot(self.x), conic.x.dot(self.y));
        let length = level.u.portable_hypot(level.v);
        let (x, y) = (level.u / length, level.v / length);
        let gap = |semiaxis: f64, [x, y]: [f64; 2], [cos, sin]: [f64; 2]| {
            (semiaxis * x - local * cos).portable_hypot(semiaxis * y - local * ratio * sin)
        };
        let radius = mismatch
            .max(gap(conic.semiaxes[0], [x, y], [cos, sin]))
            .max(gap(conic.semiaxes[1], [-y, x], [-sin, cos]));
        let start = Point2::new(principal_start(u, turn, at), v);
        let pcurve = LinePcurve::try_new(start, Point2::new(turn, 0.0)).ok()?;
        Some(CurveImage {
            pcurve: PcurveGeometry::Line(pcurve),
            departure: Departure {
                offset: radial.norm(),
                radius,
                tilt: conic.axis.cross(self.z).norm(),
            },
        })
    }

    fn meridian(&self, circle: &Conic, at: f64) -> Option<CurveImage> {
        let RevolvedProfile::Circular { offset, radius } = self.profile else {
            return None;
        };
        let side = 1.0_f64.copysign(radius);
        let relative = circle.center.vector_from(self.origin);
        let (outward, gap) = if offset == 0.0 {
            let equator = self.z.cross(circle.axis).unit()?;
            let (sin, cos) = at.portable_sin_cos();
            let (x, y) = (circle.x.dot(equator), circle.y.dot(equator));
            let reach = cos.mul_add(x, sin * y);
            let ahead = if reach.abs() > EPS_POLE {
                reach
            } else {
                cos.mul_add(y, -(sin * x))
            };
            let outward = equator.scale(1.0_f64.copysign(side * ahead));
            (outward, relative.norm())
        } else {
            let height = relative.dot(self.z);
            let radial = relative - self.z.scale(height);
            let gap = height.portable_hypot(radial.norm() - offset.abs());
            (radial.unit()?.scale(1.0_f64.copysign(offset)), gap)
        };
        let u = (outward.dot(self.y) + 0.0).portable_atan2(outward.dot(self.x));
        let start =
            (side * circle.x.dot(self.z) + 0.0).portable_atan2(side * circle.x.dot(outward));
        let turn = 1.0_f64.copysign(outward.cross(self.z).dot(circle.axis));
        let start = Point2::new(u, principal_start(start, turn, at));
        let pcurve = LinePcurve::try_new(start, Point2::new(0.0, turn)).ok()?;
        Some(CurveImage {
            pcurve: PcurveGeometry::Line(pcurve),
            departure: Departure {
                offset: gap,
                radius: (circle.semiaxes[0] - radius.abs()).abs(),
                tilt: circle
                    .axis
                    .dot(self.z)
                    .portable_hypot(circle.axis.dot(outward)),
            },
        })
    }

    fn generator(&self, line: &LineCurve, at: f64) -> Option<CurveImage> {
        let RevolvedProfile::Ruled { slope, ratio, .. } = self.profile else {
            return None;
        };
        let relative = line.origin().get().vector_from(self.origin);
        let direction = *line.direction().as_raw();
        let (start, rate) = (relative.dot(self.z), direction.dot(self.z));
        let height = rate.mul_add(at, start);
        let local = self.radius_at(height);
        let radial = relative + direction.scale(at) - self.z.scale(height);
        let lean = slope * rate;
        let (witness, side) = if local.abs() > EPS_APEX * lean.abs() {
            (radial, 1.0_f64.copysign(local))
        } else {
            (direction - self.z.scale(rate), 1.0_f64.copysign(lean))
        };
        let u =
            (side * (witness.dot(self.y) / ratio) + 0.0).portable_atan2(side * witness.dot(self.x));
        let (sin, cos) = u.portable_sin_cos();
        let section = self.x.scale(cos) + self.y.scale(ratio * sin);
        let pcurve = LinePcurve::try_new(Point2::new(u, start), Point2::new(0.0, rate)).ok()?;
        Some(CurveImage {
            pcurve: PcurveGeometry::Line(pcurve),
            departure: Departure {
                offset: (radial - section.scale(local)).norm(),
                radius: 0.0,
                tilt: (direction - (self.z + section.scale(slope)).scale(rate)).norm(),
            },
        })
    }

    fn section(&self, ellipse: &Conic, radius: f64) -> Option<CurveImage> {
        let relative = ellipse.center.vector_from(self.origin);
        let first = ellipse.x.scale(ellipse.semiaxes[0]);
        let second = ellipse.y.scale(ellipse.semiaxes[1]);
        let radial = |vector: Vector3| Point2::new(vector.dot(self.x), vector.dot(self.y));
        let length = |vector: Point2| vector.u.portable_hypot(vector.v);
        let (center, cosine, sine) = (radial(relative), radial(first), radial(second));
        let skew = cosine.u.mul_add(sine.u, cosine.v * sine.v).abs() / radius;
        let pcurve = PolarHarmonicPcurve::try_new(
            center,
            cosine,
            sine,
            relative.dot(self.z),
            first.dot(self.z),
            second.dot(self.z),
        )
        .ok()?;
        Some(CurveImage {
            pcurve: PcurveGeometry::PolarHarmonic(pcurve),
            departure: Departure {
                offset: length(center),
                radius: (length(cosine) - radius)
                    .abs()
                    .max((length(sine) - radius).abs())
                    .max(skew),
                tilt: 0.0,
            },
        })
    }
}

/// The parameters in `range`, farther than `margin` from its ends, at which a
/// great circle meets the axis. Its latitude is `phase` plus the parameter.
pub fn meridian_poles(
    [start, end]: [f64; 2],
    phase: f64,
    margin: f64,
) -> impl Iterator<Item = f64> {
    let first = ((start + phase - FRAC_PI_2) / PI).ceil();
    std::iter::successors(Some(first), |&step| {
        Some(step + 1.0).filter(|next| *next > step)
    })
    .map(move |step| step * PI + FRAC_PI_2 - phase)
    .take_while(move |pole| *pole < end - margin)
    .filter(move |pole| *pole > start + margin)
}

impl LinePcurve {
    /// The pieces over `range` of a path in the chart of a sphere, each with
    /// the line whose latitude stays within the poles. A path along which the
    /// angle changes has one piece. A pole splits nothing off within the angle
    /// `margin` of an end of the path.
    pub fn pieces_between_poles(
        &self,
        range: [f64; 2],
        margin: f64,
    ) -> impl Iterator<Item = (Self, [f64; 2])> {
        let (line, origin) = (*self, self.origin().get());
        let rate = *self.direction().as_raw();
        let speed = rate.v.abs();
        let turned = range.map(|at| at * speed);
        let poles = (rate.u == 0.0)
            .then(|| meridian_poles(turned, origin.v * rate.v.signum(), margin))
            .into_iter()
            .flatten()
            .map(move |pole| pole / speed);
        poles
            .chain(std::iter::once(range[1]))
            .scan(range[0], |from, to| Some([std::mem::replace(from, to), to]))
            .map(move |piece| {
                let latitude = rate.v.mul_add(piece[0].midpoint(piece[1]), origin.v);
                let half_turns = (latitude / PI).round();
                if rate.u != 0.0 || half_turns == 0.0 {
                    return (line, piece);
                }
                let (origin, rate) = if half_turns.rem_euclid(2.0) == 0.0 {
                    (Point2::new(origin.u, origin.v - half_turns * PI), rate)
                } else {
                    let opposite = if origin.u > 0.0 { -PI } else { PI };
                    (
                        Point2::new(origin.u + opposite, half_turns * PI - origin.v),
                        Point2::new(0.0, -rate.v),
                    )
                };
                (Self::try_new(origin, rate).unwrap_or(line), piece)
            })
    }
}

#[cfg(test)]
mod tests;
