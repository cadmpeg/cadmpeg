// SPDX-License-Identifier: Apache-2.0
//! What the stored faces of a loft of two sections show of its settings
//! (`alibre.md` §4.6, "Loft and sweep settings that the faces prove").
//!
//! A side face is a B-spline surface whose rows of poles run from one section
//! to the other. Its derivative across the border on a section is a B-spline
//! along that section whose coefficients are the differences of the first two
//! poles of the rows. A direction that every coefficient has is thus the
//! direction of the derivative along the whole section, and not only at the
//! points of a sample.

use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::eval::nurbs_surface_partials;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::planar::ccw_range;
use cadmpeg_ir::math::planar::segment::PlanarSegment;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

use crate::history::{Curve, Sketch, Vec2};
use crate::stored_body::{height, placed, StoredFace, Unproven};

/// The number of equal parts of the border of a side face whose ends are
/// compared with the curves of the section.
const BORDER_PARTS: u32 = 16;

/// How the side faces leave one section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum End {
    /// Straight to the other section, in directions that differ along the
    /// section: no end condition shapes the faces.
    Free,
    /// Straight to the other section in one direction, which an end condition
    /// along that direction gives too.
    OneDirection,
    /// Normal to the plane of the section along the whole section. The least
    /// and the greatest length of the derivative are millimetres, for a loft
    /// parameter from 0 to 1.
    Normal { least: f64, greatest: f64 },
    /// In one direction that is not normal to the plane of the section. An end
    /// condition along that direction gives it, and so do two equal sections
    /// with no condition at this end.
    Slanted,
    /// In directions that differ along the section.
    Other,
}

/// The shape of the side faces of a loft of two sections.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoftShape {
    /// Whether every side face is straight from one section to the other.
    pub(crate) straight: bool,
    /// How the faces leave the first and the last section.
    pub(crate) ends: [End; 2],
    /// The two ends of each edge between two side faces, on the first and on
    /// the last section.
    pub(crate) joints: Vec<[Point3; 2]>,
    /// The number of joint ends that are no end of a curve of their section.
    pub(crate) inside: usize,
    /// The number of joints between two curve ends where another curve end of
    /// the last section is nearer, with the two sections centred on each other.
    pub(crate) shifted: usize,
    /// The distance between the planes of the sections, where they are parallel
    /// and apart.
    pub(crate) distance: Option<f64>,
    /// The total length of the curves of each section.
    pub(crate) outlines: [f64; 2],
}

/// One section, with its curves in the plane of its sketch.
struct Section<'a> {
    sketch: &'a Sketch,
    curves: Vec<PlanarSegment>,
}

impl<'a> Section<'a> {
    /// `None` where a curve has no finite angle or no positive radius.
    fn new(sketch: &'a Sketch) -> Option<Self> {
        let point = |[u, v]: Vec2| Point2::new(u, v);
        let curves = sketch
            .primitives
            .iter()
            .filter_map(|primitive| match primitive.curve {
                Curve::Point(_) => None,
                Curve::Line { start, end } => Some(Some(PlanarSegment::Line {
                    start: point(start),
                    end: point(end),
                })),
                Curve::Circle { center, radius } => Some(PositiveLength::new(radius).map(
                    |radius| PlanarSegment::Arc {
                        center: point(center),
                        radius,
                        start_angle: 0.0,
                        end_angle: TAU,
                    },
                )),
                Curve::Arc {
                    center,
                    radius,
                    start,
                    end,
                } => Some(
                    PositiveLength::new(radius)
                        .zip(ccw_range(point(center), point(start), point(end)))
                        .map(|(radius, [start, end])| PlanarSegment::Arc {
                            center: point(center),
                            radius,
                            start_angle: start.get(),
                            end_angle: end.get(),
                        }),
                ),
            })
            .collect::<Option<_>>()?;
        Some(Self { sketch, curves })
    }

    /// The total length of the curves.
    fn outline(&self) -> f64 {
        self.curves
            .iter()
            .map(|curve| match curve {
                PlanarSegment::Line { start, end } => {
                    (end.u - start.u).portable_hypot(end.v - start.v)
                }
                PlanarSegment::Arc {
                    radius,
                    start_angle,
                    end_angle,
                    ..
                } => radius.get() * (end_angle - start_angle),
            })
            .sum()
    }

    /// Whether `point` lies within `tolerance` of a curve.
    fn holds(&self, point: Point3, tolerance: f64) -> bool {
        let frame = &self.sketch.frame;
        let offset = point.vector_from(Point3::from(frame.origin));
        let at = Point2::new(
            offset.dot(Vector3::from(frame.x)),
            offset.dot(Vector3::from(frame.y)),
        );
        self.curves
            .iter()
            .any(|curve| curve.distance(at) <= tolerance)
    }
}

/// One side face: the rows of its poles from the first section to the last
/// one.
struct Side {
    rows: Vec<Vec<Point3>>,
    /// The position of each pole of a row between the sections, for a surface
    /// that is linear between them.
    stations: Vec<f64>,
    /// The derivative across the two borders for a unit difference of the
    /// first two poles, with the loft parameter from 0 to 1.
    rates: [f64; 2],
    tolerance: f64,
}

/// Compares the stored faces with the two `sections`. Two lengths within
/// `resolution` of each other are equal, and the fit tolerance of a face adds to
/// that for its own lengths.
pub(crate) fn prove(
    ctx: &DecodeContext<'_>,
    faces: &[StoredFace<'_>],
    sections: [&Sketch; 2],
    resolution: f64,
) -> Result<LoftShape, Unproven> {
    let [Some(first), Some(last)] = sections.map(Section::new) else {
        return Err(Unproven::Reason(
            "a curve of a section has no finite angle or no positive radius",
        ));
    };
    let drawn = [first, last];
    let mut caps = [0_usize; 2];
    let mut sides = Vec::new();
    for face in faces {
        match face.surface {
            SolvedSurfaceGeometry::Nurbs(nurbs) => {
                let tolerance = face.fit + resolution;
                sides.push(side(ctx, nurbs, &drawn, tolerance)?);
            }
            SolvedSurfaceGeometry::Plane(_) => {
                let on = sections.map(|section| is_plane_of(face, section, resolution));
                match on {
                    [true, false] => caps[0] += 1,
                    [false, true] => caps[1] += 1,
                    _ => {
                        return Err(Unproven::Reason(
                            "a flat stored face lies on the plane of neither section",
                        ))
                    }
                }
            }
            _ => {
                return Err(Unproven::Reason(
                    "a stored face is neither flat nor a spline surface",
                ))
            }
        }
    }
    if caps != [1, 1] || sides.is_empty() {
        return Err(Unproven::Reason(
            "the body does not store one flat face on each section and spline faces between them",
        ));
    }
    let joints = joints(&sides)?;
    let straight = sides.iter().all(Side::is_straight);
    let ends = if straight {
        [if one_direction(&sides) {
            End::OneDirection
        } else {
            End::Free
        }; 2]
    } else {
        [
            departure(&sides, sections[0], 0),
            departure(&sides, sections[1], 1),
        ]
    };
    let tolerance = sides
        .iter()
        .map(|side| side.tolerance)
        .fold(resolution, f64::max);
    let ends_of = sections.map(curve_ends);
    let is_end = |section: usize, point: Point3| {
        ends_of[section]
            .iter()
            .any(|end| end.distance(point) <= tolerance)
    };
    let inside = joints
        .iter()
        .flat_map(|joint| [(0, joint[0]), (1, joint[1])])
        .filter(|(section, point)| !is_end(*section, *point))
        .count();
    let centres = middle(&ends_of[0]).zip(middle(&ends_of[1]));
    let shifted = joints
        .iter()
        .filter(|[first, last]| {
            centres.is_some_and(|(from, to)| {
                let first_centred = *first + to.vector_from(from);
                let reach = first_centred.distance(*last);
                is_end(0, *first)
                    && is_end(1, *last)
                    && ends_of[1]
                        .iter()
                        .any(|end| first_centred.distance(*end) + tolerance < reach)
            })
        })
        .count();
    Ok(LoftShape {
        straight,
        ends,
        joints,
        inside,
        shifted,
        distance: distance_between(sections, resolution),
        outlines: drawn.map(|section| section.outline()),
    })
}

/// The mean of `points`.
fn middle(points: &[Point3]) -> Option<Point3> {
    let first = points.first()?;
    let count = f64::from(u32::try_from(points.len()).ok()?);
    let sum = points
        .iter()
        .fold(Vector3::new(0.0, 0.0, 0.0), |sum, point| {
            sum + point.vector_from(*first)
        });
    Some(*first + sum.scale(1.0 / count))
}

/// The distance between the planes of `sections`, where they are parallel and
/// apart.
fn distance_between([first, last]: [&Sketch; 2], resolution: f64) -> Option<f64> {
    let [origin, x, y] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
        .map(|at| height(&first.frame, placed(&last.frame, at)));
    let parallel = (x - origin).abs() <= resolution && (y - origin).abs() <= resolution;
    (parallel && origin.abs() > resolution).then_some(origin.abs())
}

/// Whether the flat `face` lies on the plane of `section`.
fn is_plane_of(face: &StoredFace<'_>, section: &Sketch, resolution: f64) -> bool {
    // Points one millimetre from the origin bound the angle between the
    // planes.
    [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
        .iter()
        .all(|at| face.holds(placed(&section.frame, *at), resolution))
}

/// The side face of `nurbs`, where its two borders across the loft are clamped
/// and run along the two sections.
fn side(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsSurface,
    sections: &[Section<'_>; 2],
    tolerance: f64,
) -> Result<Side, Unproven> {
    let unread = Unproven::Reason("a spline face has no form that the comparison reads");
    if nurbs.weights().is_some() {
        return Err(unread);
    }
    let along = clamped(nurbs.u_knots().as_slice(), nurbs.u_degree());
    let across = clamped(nurbs.v_knots().as_slice(), nurbs.v_degree());
    let (Some(along), Some(across)) = (along, across) else {
        return Err(unread);
    };
    let mut rows = nurbs.pole_grid().raw_points();
    let on = |rows: &[Vec<Point3>], last: bool, section: &Section<'_>| {
        rows.iter().all(|row| {
            let pole = if last { row.last() } else { row.first() };
            pole.is_some_and(|pole| height(&section.sketch.frame, *pole).abs() <= tolerance)
        })
    };
    let [first, last] = sections;
    let reversed = if on(&rows, false, first) && on(&rows, true, last) {
        false
    } else if on(&rows, true, first) && on(&rows, false, last) {
        true
    } else {
        return Err(Unproven::Reason(
            "a spline face does not run from the plane of one section to the plane of the other",
        ));
    };
    let borders = if reversed {
        [(across.end, first), (across.start, last)]
    } else {
        [(across.start, first), (across.end, last)]
    };
    for (v, section) in borders {
        for part in 0..=BORDER_PARTS {
            let share = f64::from(part) / f64::from(BORDER_PARTS);
            let u = if part == BORDER_PARTS {
                along.end
            } else {
                along.start + share * (along.end - along.start)
            };
            let point = match nurbs_surface_partials(ctx, nurbs, u, v) {
                Ok(partials) => partials.point.get(),
                Err(failure) => {
                    failure.non_finite()?;
                    return Err(unread);
                }
            };
            if !section.holds(point, tolerance) {
                return Err(Unproven::Reason(
                    "the border of a spline face does not lie on the curves of its section",
                ));
            }
        }
    }
    let mut stations = across.stations;
    let mut rates = across.rates;
    if reversed {
        for row in &mut rows {
            row.reverse();
        }
        stations.reverse();
        for station in &mut stations {
            *station = 1.0 - *station;
        }
        rates.reverse();
    }
    Ok(Side {
        rows,
        stations,
        rates,
        tolerance,
    })
}

/// The domain of a clamped knot vector.
struct Clamped {
    start: f64,
    end: f64,
    /// The mean of the knots of each pole, from 0 to 1 over the domain: the
    /// value of the coordinate itself as a spline of the degree.
    stations: Vec<f64>,
    /// The derivative at the start and at the end for a unit difference of the
    /// two poles there, over a domain of length 1.
    rates: [f64; 2],
}

/// The domain of `knots`, where the first and the last knot each repeat so
/// that the first and the last pole lie on the curve.
fn clamped(knots: &[f64], degree: u32) -> Option<Clamped> {
    let order = usize::try_from(degree).ok()?.checked_add(1)?;
    let poles = knots.len().checked_sub(order)?;
    if degree == 0 || poles < order {
        return None;
    }
    let (start, end) = (*knots.first()?, *knots.last()?);
    let width = end - start;
    let repeats =
        |knots: &[f64], value: f64| knots.iter().all(|knot| knot.total_cmp(&value).is_eq());
    if width <= 0.0 || !repeats(knots.get(..order)?, start) || !repeats(knots.get(poles..)?, end) {
        return None;
    }
    let degree = f64::from(degree);
    let stations = (0..poles)
        .map(|pole| {
            let sum: f64 = knots.get(pole + 1..pole + order)?.iter().sum();
            Some((sum / degree - start) / width)
        })
        .collect::<Option<_>>()?;
    // The first knot after the start and the last one before the end that a
    // pole beside the border sees.
    let first = knots.get(order)? - start;
    let last = end - knots.get(poles.checked_sub(1)?)?;
    (first > 0.0 && last > 0.0).then(|| Clamped {
        start,
        end,
        stations,
        rates: [degree * width / first, degree * width / last],
    })
}

impl Side {
    /// Whether every row of poles is the straight line between its two ends,
    /// so that the face is straight between the sections at each parameter
    /// along them.
    fn is_straight(&self) -> bool {
        self.rows.iter().all(|row| {
            let Some(chord) = chord(row) else {
                return false;
            };
            row.iter().zip(&self.stations).all(|(pole, station)| {
                row.first().is_some_and(|start| {
                    start.translated(chord, *station).distance(*pole) <= self.tolerance
                })
            })
        })
    }

    /// The differences of the two poles beside the border on the first section
    /// (`end` 0) or the last one (`end` 1), directed to the last section.
    fn departures(&self, end: usize) -> impl Iterator<Item = Option<Vector3>> + '_ {
        self.rows
            .iter()
            .map(move |row| match (end, row.as_slice()) {
                (0, [first, second, ..]) => Some(second.vector_from(*first)),
                (_, [.., second, last]) => Some(last.vector_from(*second)),
                _ => None,
            })
    }
}

/// The vector from the first pole of `row` to the last.
fn chord(row: &[Point3]) -> Option<Vector3> {
    Some(row.last()?.vector_from(*row.first()?))
}

/// Whether the straight lines of every side have one direction.
fn one_direction(sides: &[Side]) -> bool {
    let mut chords = sides.iter().flat_map(|side| {
        side.rows
            .iter()
            .map(move |row| (chord(row), side.tolerance))
    });
    let Some((Some(first), _)) = chords.next() else {
        return false;
    };
    first.unit().is_some_and(|direction| {
        chords.all(|(chord, tolerance)| {
            chord.is_some_and(|chord| chord.cross(direction).norm() <= tolerance)
        })
    })
}

/// How sides that are not straight leave `section`, which is the first one
/// (`end` 0) or the last one (`end` 1).
fn departure(sides: &[Side], section: &Sketch, end: usize) -> End {
    let normal = Vector3::from(section.frame.z);
    let mut first: Option<Vector3> = None;
    let mut upright = true;
    let mut parallel = true;
    let (mut least, mut greatest) = (f64::INFINITY, 0.0_f64);
    for side in sides {
        for departure in side.departures(end) {
            let Some(departure) = departure.filter(|across| across.norm() > side.tolerance) else {
                return End::Other;
            };
            let Some(direction) = first.or_else(|| departure.unit()) else {
                return End::Other;
            };
            first = Some(direction);
            if departure.dot(direction) <= 0.0 {
                return End::Other;
            }
            let aside = departure - normal.scale(departure.dot(normal));
            upright &= aside.norm() <= side.tolerance;
            parallel &= departure.cross(direction).norm() <= side.tolerance;
            let length = departure.norm() * side.rates[end];
            least = least.min(length);
            greatest = greatest.max(length);
        }
    }
    if first.is_none() || !greatest.is_finite() {
        End::Other
    } else if upright {
        End::Normal { least, greatest }
    } else if parallel {
        End::Slanted
    } else {
        End::Other
    }
}

/// The edges between the side faces, where the faces close round the sections:
/// each edge is the border of two faces, or the two borders of one face that
/// closes on itself.
fn joints(sides: &[Side]) -> Result<Vec<[Point3; 2]>, Unproven> {
    let open = Unproven::Reason("the side faces do not close round the sections");
    let mut joints: Vec<([Point3; 2], usize)> = Vec::new();
    for side in sides {
        for row in [side.rows.first(), side.rows.last()] {
            let Some([first, .., last]) = row.map(Vec::as_slice) else {
                return Err(open);
            };
            let known = joints.iter_mut().find(|(joint, _)| {
                joint[0].distance(*first) <= side.tolerance
                    && joint[1].distance(*last) <= side.tolerance
            });
            match known {
                Some((_, uses)) => *uses += 1,
                None => joints.push(([*first, *last], 1)),
            }
        }
    }
    if joints.iter().any(|(_, uses)| *uses != 2) {
        return Err(open);
    }
    Ok(joints.into_iter().map(|(joint, _)| joint).collect())
}

/// The ends of the curves of `section`. A circle has one, where its angle is
/// zero.
fn curve_ends(section: &Sketch) -> Vec<Point3> {
    section
        .primitives
        .iter()
        .flat_map(|primitive| match primitive.curve {
            Curve::Point(_) => Vec::new(),
            Curve::Line { start, end } | Curve::Arc { start, end, .. } => vec![start, end],
            Curve::Circle { center, radius } => vec![[center[0] + radius, center[1]]],
        })
        .map(|at| placed(&section.frame, at))
        .collect()
}

impl LoftShape {
    /// Whether the joints do not follow from the curves of the sections, so
    /// that another rule that matches them gives another shape.
    pub(crate) fn is_unmatched(&self) -> bool {
        self.inside > 0 || self.shifted > 0
    }

    /// What the faces show, as the end of the sentence of the loss.
    pub(crate) fn describe(&self) -> String {
        let straight = if self.straight {
            "are straight between the two sections"
        } else {
            "are not straight between the two sections, so a plain loft is not the shape of the part"
        };
        let mut parts = vec![
            format!("the stored side faces {straight}"),
            self.describe_end(0, "first"),
            self.describe_end(1, "last"),
        ];
        if self.inside > 0 {
            parts.push(format!(
                "{} end(s) of the {} edges between the side faces are no end of a curve of their section",
                self.inside,
                self.joints.len()
            ));
        }
        if self.shifted > 0 {
            parts.push(format!(
                "{} of the {} edges between the side faces do not go to the nearest curve end of the last section",
                self.shifted,
                self.joints.len()
            ));
        }
        if self.is_unmatched() {
            parts.push(
                "the rule that matches the sections is not known, and another rule gives another shape"
                    .to_owned(),
            );
        }
        parts.join("; ")
    }

    fn describe_end(&self, end: usize, which: &str) -> String {
        match self.ends[end] {
            End::Free => format!("no end condition shapes them at the {which} section"),
            End::OneDirection => format!(
                "they leave the {which} section in one direction, which a straight loft and an end condition along that direction both give"
            ),
            End::Normal { least, greatest } => {
                let times = |size: f64| format!("{:.4} to {:.4} times", least / size, greatest / size);
                let distance = self.distance.map_or_else(String::new, |distance| {
                    format!("{} the distance between the planes of the sections and ", times(distance))
                });
                format!(
                    "they leave the {which} section normal to its plane, with a derivative of {least:.4} to {greatest:.4} mm, which is {distance}{} the length of the curves of the section, and the weight that gives it is not read",
                    times(self.outlines[end])
                )
            }
            End::Slanted => format!(
                "they leave the {which} section in one direction that is not normal to its plane, which an end condition along that direction and two equal sections with no condition there both give"
            ),
            End::Other => format!(
                "they leave the {which} section in directions that differ along it, so its end condition is not known"
            ),
        }
    }
}

#[cfg(test)]
mod tests;
