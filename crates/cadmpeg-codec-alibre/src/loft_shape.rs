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
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::planar::point_segment_distance;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::FinitePoint2;

use crate::history::{Curve, Sketch, Vec2};
use crate::stored_body::{height, placed, plane_distance, StoredFace, Unproven};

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
    /// and the greatest length of the derivative, for a loft parameter from 0
    /// to 1, are given as multiples of the distance from the section to the
    /// plane of the other one.
    Normal { least: f64, greatest: f64 },
    /// In no direction that a condition of the section plane gives.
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
    let mut caps = [0_usize; 2];
    let mut sides = Vec::new();
    for face in faces {
        match face.surface {
            SolvedSurfaceGeometry::Nurbs(nurbs) => {
                let tolerance = face.fit + resolution;
                sides.push(side(ctx, nurbs, sections, tolerance)?);
            }
            SolvedSurfaceGeometry::Plane(plane) => {
                let on = sections.map(|section| is_plane_of(plane, section, resolution));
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
        [normal(&sides, sections, 0), normal(&sides, sections, 1)]
    };
    let tolerance = sides
        .iter()
        .map(|side| side.tolerance)
        .fold(resolution, f64::max);
    let inside = joints
        .iter()
        .flat_map(|joint| joint.iter().zip(sections))
        .filter(|(point, section)| {
            !curve_ends(section)
                .iter()
                .any(|end| end.distance(**point) <= tolerance)
        })
        .count();
    Ok(LoftShape {
        straight,
        ends,
        joints,
        inside,
    })
}

/// Whether `plane` is the plane of `section`.
fn is_plane_of(plane: &PlaneSurface, section: &Sketch, resolution: f64) -> bool {
    // Points one millimetre from the origin bound the angle between the
    // planes.
    [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
        .iter()
        .all(|at| plane_distance(plane, placed(&section.frame, *at)) <= resolution)
}

/// The side face of `nurbs`, where its two borders across the loft are clamped
/// and run along the two sections.
fn side(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsSurface,
    sections: [&Sketch; 2],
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
    let on = |rows: &[Vec<Point3>], last: bool, section: &Sketch| {
        rows.iter().all(|row| {
            let pole = if last { row.last() } else { row.first() };
            pole.is_some_and(|pole| height(&section.frame, *pole).abs() <= tolerance)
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
            if !lies_on(section, point, tolerance) {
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
    let mut chords = sides
        .iter()
        .flat_map(|side| side.rows.iter().map(|row| (chord(row), side.tolerance)));
    let Some((Some(first), _)) = chords.next() else {
        return false;
    };
    first.unit().is_some_and(|direction| {
        chords.all(|(chord, tolerance)| {
            chord.is_some_and(|chord| chord.cross(direction).norm() <= tolerance)
        })
    })
}

/// How sides that are not straight leave the section at `end`.
fn normal(sides: &[Side], sections: [&Sketch; 2], end: usize) -> End {
    let [own, other] = if end == 0 {
        sections
    } else {
        [sections[1], sections[0]]
    };
    let normal = Vector3::from(own.frame.z);
    let span = height(&own.frame, Point3::from(other.frame.origin)).abs();
    let mut bounds: Option<(f64, f64)> = None;
    for side in sides {
        for departure in side.departures(end) {
            let Some(departure) = departure else {
                return End::Other;
            };
            let along = departure.dot(normal);
            let aside = departure - normal.scale(along);
            if aside.norm() > side.tolerance || along.abs() <= side.tolerance {
                return End::Other;
            }
            let length = along.abs() * side.rates[end] / span;
            if !length.is_finite() {
                return End::Other;
            }
            let (least, greatest) = bounds.unwrap_or((length, length));
            bounds = Some((least.min(length), greatest.max(length)));
        }
    }
    bounds.map_or(End::Other, |(least, greatest)| End::Normal {
        least,
        greatest,
    })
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

/// Whether `point` lies within `tolerance` of a curve of `section`.
fn lies_on(section: &Sketch, point: Point3, tolerance: f64) -> bool {
    let offset = point.vector_from(Point3::from(section.frame.origin));
    let at = [
        offset.dot(Vector3::from(section.frame.x)),
        offset.dot(Vector3::from(section.frame.y)),
    ];
    let from = |center: Vec2| [at[0] - center[0], at[1] - center[1]];
    section
        .primitives
        .iter()
        .any(|primitive| match primitive.curve {
            Curve::Point(_) => false,
            Curve::Line { start, end } => {
                let [Some(at), Some(start), Some(end)] =
                    [at, start, end].map(|[u, v]| FinitePoint2::new(Point2::new(u, v)))
                else {
                    return false;
                };
                point_segment_distance(at, start, end) <= tolerance
            }
            Curve::Circle { center, radius } => {
                let [u, v] = from(center);
                (u.portable_hypot(v) - radius).abs() <= tolerance
            }
            Curve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let [u, v] = from(center);
                let turn = |[u, v]: Vec2| {
                    let from_start = v.portable_atan2(u)
                        - (start[1] - center[1]).portable_atan2(start[0] - center[0]);
                    from_start.rem_euclid(TAU)
                };
                let (own, whole) = (turn([u, v]), turn([end[0] - center[0], end[1] - center[1]]));
                let slack = tolerance / radius;
                (u.portable_hypot(v) - radius).abs() <= tolerance
                    && (own <= whole + slack || TAU - own <= slack)
            }
        })
}

impl LoftShape {
    /// What the faces show, as the end of the sentence of the loss.
    pub(crate) fn describe(&self) -> String {
        let end = |end: End, which: &str| {
            match end {
            End::Free => format!("no end condition shapes them at the {which} section"),
            End::OneDirection => format!(
                "they leave the {which} section in one direction, which a straight loft and an end condition along that direction both give"
            ),
            End::Normal { least, greatest } => format!(
                "they leave the {which} section normal to its plane, with a derivative of {least:.4} to {greatest:.4} times the distance to the plane of the other section, and the weight that gives it is not read"
            ),
            End::Other => format!(
                "they leave the {which} section in a direction that no known end condition gives"
            ),
        }
        };
        let straight = if self.straight {
            "are straight between the two sections"
        } else {
            "are not straight between the two sections, so a plain loft is not the shape of the part"
        };
        let matching = if self.inside > 0 {
            format!(
                "; {} end(s) of the {} edges between the side faces are no end of a curve of their section, so the rule that matches the sections is not known, and another rule gives another shape",
                self.inside,
                self.joints.len()
            )
        } else {
            String::new()
        };
        format!(
            "the stored side faces {straight}; {}; {}{matching}",
            end(self.ends[0], "first"),
            end(self.ends[1], "last")
        )
    }
}

#[cfg(test)]
mod tests;
