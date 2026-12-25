// SPDX-License-Identifier: Apache-2.0
//! What the stored faces of a sweep show of its settings (`alibre.md` §4.6,
//! "Loft and sweep settings that the faces prove").
//!
//! The proof carries points of the profile along the path as a section that
//! keeps its angle to the path, with no twist and no scaling, and finds one
//! stored face for each curve of the profile on each piece of the path. A
//! section that moves in another way leaves these faces.

use std::f64::consts::TAU;

use cadmpeg_ir::design::regions::chains::{chains, turn, Chain, Link};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::planar::ccw_range;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::transform::Turn;
use cadmpeg_ir::units::UnitVector3;

use crate::history::{Curve, Frame, History, Operation, Sketch, SpatialCurve, Vec2};
use crate::stored_body::{height, placed, StoredFace, Unproven};

/// The equal parts of a profile curve, and of a piece of the path, whose ends
/// are compared with a face. A grid of these points lies on one plane,
/// cylinder, cone, sphere or torus only.
const CURVE_PARTS: u32 = 8;
const PATH_PARTS: u32 = 4;
/// The greatest sine of the angle between two pieces of a path that meet
/// without a corner.
const SMOOTH_SINE: f64 = 1.0e-6;

/// What the faces of a sweep show, where a section that keeps its angle to the
/// path, with no twist and no scaling, gives every face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SweepShape {
    /// Whether the path turns. A section that keeps its orientation gives the
    /// same faces on a path that does not turn.
    pub(crate) turns: bool,
    /// Whether a twist of the section would show. The turn of a circle or an
    /// arc about its own axis stays on the same surface.
    pub(crate) twist_shows: bool,
    /// The number of sharp corners of the path. The faces of the two pieces
    /// beside each one meet with no further face.
    pub(crate) corners: usize,
}

/// One piece of a path.
#[derive(Debug, Clone, Copy)]
enum Piece {
    Line {
        start: Point3,
        end: Point3,
    },
    /// The turn of `start` by `angle` about the line through `center` along
    /// `axis`.
    Arc {
        start: Point3,
        end: Point3,
        center: Point3,
        axis: UnitVector3,
        angle: f64,
    },
}

impl Piece {
    fn ends(&self) -> [Point3; 2] {
        match self {
            Self::Line { start, end } | Self::Arc { start, end, .. } => [*start, *end],
        }
    }

    fn reversed(self) -> Self {
        match self {
            Self::Line { start, end } => Self::Line {
                start: end,
                end: start,
            },
            Self::Arc {
                start,
                end,
                center,
                axis,
                angle,
            } => Self::Arc {
                start: end,
                end: start,
                center,
                axis,
                angle: -angle,
            },
        }
    }

    /// The unit tangents at the start and at the end, along the piece.
    fn tangents(&self) -> Option<[Vector3; 2]> {
        match self {
            Self::Line { start, end } => {
                let along = end.vector_from(*start).unit()?;
                Some([along, along])
            }
            Self::Arc {
                start,
                end,
                center,
                axis,
                angle,
            } => {
                let at = |point: &Point3| {
                    axis.as_raw()
                        .cross(point.vector_from(*center))
                        .scale(angle.signum())
                        .unit()
                };
                Some([at(start)?, at(end)?])
            }
        }
    }

    /// `point` of the section at the start of the piece, where the section is
    /// at `share` of the piece.
    fn carry(&self, point: Point3, share: f64) -> Point3 {
        match self {
            Self::Line { start, end } => point + end.vector_from(*start).scale(share),
            Self::Arc {
                center,
                axis,
                angle,
                ..
            } => Turn::new(*axis, angle * share).point(*center, point),
        }
    }
}

/// Compares the stored faces with the sweep of the sketch at `profile` along
/// the sketches at `path`. Two lengths within `resolution` of each other are
/// equal.
pub(crate) fn prove(
    faces: &[StoredFace<'_>],
    history: &History,
    profile: usize,
    path: &[usize],
    resolution: f64,
) -> Result<SweepShape, Unproven> {
    let Some(Operation::Sketch(profile)) = operation(history, profile) else {
        return Err(Unproven::Reason("the profile is no planar sketch"));
    };
    let near = members(profile)?.concat().first().copied();
    let pieces = pieces(history, path, &profile.frame, near)?;
    // One face holds one profile curve on one piece at most, so this bounds
    // the work by the number of faces.
    let curves = profile
        .primitives
        .iter()
        .filter(|primitive| !matches!(primitive.curve, Curve::Point(_)))
        .count();
    let given = curves.checked_mul(pieces.len());
    if given.is_none_or(|given| given > faces.len()) {
        return Err(Unproven::Reason(
            "the body stores fewer faces than the profile gives along the path",
        ));
    }
    let mut last = Unproven::Reason(
        "no free end and no closed loop of the path meets the plane of the profile",
    );
    for route in routes(&pieces, &profile.frame, near, resolution) {
        match along(faces, profile, &route, resolution) {
            Ok(shape) => return Ok(shape),
            Err(reason) => last = reason,
        }
    }
    Err(last)
}

fn operation(history: &History, at: usize) -> Option<&Operation> {
    history.features.get(at).map(|feature| &feature.operation)
}

/// The curves of the path sketches in list order. A full circle starts where
/// it meets the plane of the `profile`, on the side of `near`.
fn pieces(
    history: &History,
    path: &[usize],
    profile: &Frame,
    near: Option<Point3>,
) -> Result<Vec<Piece>, Unproven> {
    let mut pieces = Vec::new();
    for at in path {
        match operation(history, *at) {
            Some(Operation::Sketch(sketch)) => {
                for primitive in &sketch.primitives {
                    match primitive.curve {
                        Curve::Point(_) => {}
                        Curve::Line { start, end } => pieces.push(Piece::Line {
                            start: placed(&sketch.frame, start),
                            end: placed(&sketch.frame, end),
                        }),
                        Curve::Arc {
                            center, start, end, ..
                        } => pieces.push(arc(&sketch.frame, center, start, end)?),
                        Curve::Circle { center, radius } => {
                            pieces.push(ring(&sketch.frame, center, radius, profile, near)?);
                        }
                    }
                }
            }
            Some(Operation::SpatialSketch(sketch)) => {
                pieces.extend(sketch.entities.iter().filter_map(|(_, curve)| match curve {
                    SpatialCurve::Line { start, end } => Some(Piece::Line {
                        start: Point3::from(*start),
                        end: Point3::from(*end),
                    }),
                    SpatialCurve::Point(_) => None,
                }));
            }
            _ => return Err(Unproven::Reason("the path is no sketch")),
        }
    }
    Ok(pieces)
}

fn arc(frame: &Frame, center: Vec2, start: Vec2, end: Vec2) -> Result<Piece, Unproven> {
    let axis = UnitVector3::new(Vector3::from(frame.z))
        .ok_or(Unproven::Reason("a path sketch has no unit normal"))?;
    Ok(Piece::Arc {
        start: placed(frame, start),
        end: placed(frame, end),
        center: placed(frame, center),
        axis,
        angle: turn_of(center, start, end)
            .ok_or(Unproven::Reason("an arc of the path has no finite angle"))?,
    })
}

/// The turn of an arc, counterclockwise about its centre from `start` to
/// `end`. An arc that ends where it starts is a full turn.
fn turn_of(center: Vec2, start: Vec2, end: Vec2) -> Option<f64> {
    let [center, start, end] = [center, start, end].map(|[u, v]| Point2::new(u, v));
    let [start, end] = ccw_range(center, start, end)?;
    Some(end.get() - start.get())
}

/// The full turn of a circle from the point where it meets the plane of the
/// `profile`. Of the two such points, it is the one nearer to `near`.
fn ring(
    frame: &Frame,
    center: Vec2,
    radius: f64,
    profile: &Frame,
    near: Option<Point3>,
) -> Result<Piece, Unproven> {
    let apart =
        Unproven::Reason("a full circle of the path does not meet the plane of the profile");
    let normal = Vector3::from(profile.z);
    let middle = placed(frame, center);
    // The height of the point at an angle is `rise + reach * cos(angle - top)`.
    let rise = height(profile, middle);
    let (along_x, along_y) = (
        radius * Vector3::from(frame.x).dot(normal),
        radius * Vector3::from(frame.y).dot(normal),
    );
    let reach = along_x.portable_hypot(along_y);
    let (Some(near), true) = (near, reach > 0.0 && rise.abs() <= reach) else {
        return Err(apart);
    };
    let top = along_y.portable_atan2(along_x);
    let aside = (-rise / reach).portable_acos();
    let at = |angle: f64| {
        let (sine, cosine) = angle.portable_sin_cos();
        [center[0] + radius * cosine, center[1] + radius * sine]
    };
    let [one, other] = [at(top + aside), at(top - aside)];
    let start = if placed(frame, one).distance(near) <= placed(frame, other).distance(near) {
        one
    } else {
        other
    };
    arc(frame, center, start, start)
}

/// The pieces of a path in the order that a sweep takes them.
struct Route {
    pieces: Vec<Piece>,
    /// Whether the last piece ends where the first one starts.
    closed: bool,
}

/// The path from each of its free ends that lies on the plane of the profile.
/// A closed path starts at its joint on that plane that is nearest to `near`,
/// in both directions. A path that branches or parts has no route. The route
/// whose first piece comes first in the list is the first.
fn routes(pieces: &[Piece], profile: &Frame, near: Option<Point3>, resolution: f64) -> Vec<Route> {
    let mut joints = PointGrid::<Point3, 3>::new(resolution);
    let ends = pieces
        .iter()
        .map(|piece| piece.ends().map(|end| joints.weld(end)))
        .collect::<Vec<_>>();
    let mut found = chains(&ends);
    let (Some(chain), true) = (found.pop(), found.is_empty()) else {
        return Vec::new();
    };
    let on_plane = |end: Point3| height(profile, end).abs() <= resolution;
    let begin = |link: &Link| pieces[link.curve].ends()[usize::from(link.reversed)];
    let (mut links, closed) = match chain {
        Chain::Open(links) => (links, false),
        Chain::Closed(links) => (links, true),
        Chain::Branched(_) => return Vec::new(),
    };
    if closed {
        let Some(near) = near else {
            return Vec::new();
        };
        let nearest = (0..links.len())
            .filter(|at| on_plane(begin(&links[*at])))
            .min_by(|a, b| {
                let away = |at: usize| begin(&links[at]).distance(near);
                away(*a).total_cmp(&away(*b))
            });
        let Some(nearest) = nearest else {
            return Vec::new();
        };
        links.rotate_left(nearest);
    }
    let mut turned = links.clone();
    turn(&mut turned);
    let mut runs = vec![links, turned];
    if closed && pieces.len() == 1 {
        runs.truncate(1);
    }
    runs.sort_by_key(|run| run.first().map(|link| (link.curve, link.reversed)));
    runs.into_iter()
        .filter(|run| closed || run.first().is_some_and(|link| on_plane(begin(link))))
        .map(|run| Route {
            pieces: run
                .into_iter()
                .map(|link| {
                    let piece = pieces[link.curve];
                    if link.reversed {
                        piece.reversed()
                    } else {
                        piece
                    }
                })
                .collect(),
            closed,
        })
        .collect()
}

/// The points of each curve of the profile.
fn members(profile: &Sketch) -> Result<Vec<Vec<Point3>>, Unproven> {
    let shares = || (0..=CURVE_PARTS).map(|part| f64::from(part) / f64::from(CURVE_PARTS));
    let around = |center: Vec2, start: Vec2, turn: f64| {
        let (u, v) = (start[0] - center[0], start[1] - center[1]);
        shares()
            .map(|share| {
                let (sine, cosine) = (turn * share).portable_sin_cos();
                [
                    center[0] + u * cosine - v * sine,
                    center[1] + u * sine + v * cosine,
                ]
            })
            .collect::<Vec<_>>()
    };
    profile
        .primitives
        .iter()
        .filter_map(|primitive| match primitive.curve {
            Curve::Point(_) => None,
            Curve::Line { start, end } => Some(Ok(shares()
                .map(|share| {
                    [
                        start[0] + share * (end[0] - start[0]),
                        start[1] + share * (end[1] - start[1]),
                    ]
                })
                .collect())),
            Curve::Circle { center, radius } => {
                Some(Ok(around(center, [center[0] + radius, center[1]], TAU)))
            }
            Curve::Arc {
                center, start, end, ..
            } => Some(
                turn_of(center, start, end)
                    .map(|turn| around(center, start, turn))
                    .ok_or(Unproven::Reason(
                        "an arc of the profile has no finite angle",
                    )),
            ),
        })
        .map(|points: Result<Vec<Vec2>, Unproven>| {
            Ok(points?
                .into_iter()
                .map(|at| placed(&profile.frame, at))
                .collect())
        })
        .collect()
}

/// The turn of a section from the direction `before` a joint of the path to the
/// one `after` it, about the line normal to both. `None` where the joint is no
/// corner.
fn corner(before: Vector3, after: Vector3) -> Result<Option<Turn>, Unproven> {
    let across = before.cross(after);
    let (sine, cosine) = (across.norm(), before.dot(after));
    if sine > SMOOTH_SINE {
        let axis = across.unit().and_then(UnitVector3::new).ok_or(BENT)?;
        Ok(Some(Turn::new(axis, sine.portable_atan2(cosine))))
    } else if cosine < 0.0 {
        Err(BENT)
    } else {
        Ok(None)
    }
}

const BENT: Unproven =
    Unproven::Reason("a piece of the path has no direction, or turns straight back");

/// Carries the profile along the path and gives each stored face to one curve
/// of the profile on one piece, or to one end. A closed path has no end: the
/// section comes back to its start.
fn along(
    faces: &[StoredFace<'_>],
    profile: &Sketch,
    route: &Route,
    resolution: f64,
) -> Result<SweepShape, Unproven> {
    let mut free = faces.iter().collect::<Vec<_>>();
    let mut take = |points: &[Point3], cap: bool| {
        let found = free.iter().position(|face| {
            let flat = matches!(face.surface, SolvedSurfaceGeometry::Plane(_));
            (flat || !cap)
                && points
                    .iter()
                    .all(|point| face.holds(*point, resolution + face.fit))
        });
        if let Some(at) = found {
            free.swap_remove(at);
        }
        found.is_some()
    };
    let no_cap = Unproven::Reason(
        "no flat stored face closes the body at an end of the path, across the section there",
    );
    let mut members = members(profile)?;
    let (Some(first), false) = (route.pieces.first(), members.is_empty()) else {
        return Err(Unproven::Reason("the profile or the path holds no curve"));
    };
    let start = first.ends()[0];
    let [departs, _] = first.tangents().ok_or(BENT)?;
    let across = departs.dot(Vector3::from(profile.frame.z)).abs();
    // Along the path, a circle at an angle to it is an ellipse, whose half axes
    // are the radius and `across` times the radius.
    let twist_shows = !profile
        .primitives
        .iter()
        .all(|primitive| match primitive.curve {
            Curve::Point(_) => true,
            Curve::Circle { center, radius } | Curve::Arc { center, radius, .. } => {
                placed(&profile.frame, center).distance(start) <= resolution
                    && radius * (1.0 - across) <= resolution
            }
            Curve::Line { .. } => false,
        });
    if across <= SMOOTH_SINE {
        return Err(Unproven::Reason(
            "the path starts along the plane of the profile",
        ));
    }
    let placed_first = members.concat();
    if !route.closed && !take(&placed_first, true) {
        return Err(no_cap);
    }
    let mut turns = false;
    let mut corners = 0;
    let mut before: Option<Vector3> = None;
    for piece in &route.pieces {
        let [leaves, arrives] = piece.tangents().ok_or(BENT)?;
        if let Some(turn) = before.map_or(Ok(None), |before| corner(before, leaves))? {
            for point in members.iter_mut().flatten() {
                *point = turn.point(piece.ends()[0], *point);
            }
            corners += 1;
        }
        for member in &members {
            let grid = (0..=PATH_PARTS)
                .flat_map(|part| {
                    let share = f64::from(part) / f64::from(PATH_PARTS);
                    member.iter().map(move |point| piece.carry(*point, share))
                })
                .collect::<Vec<_>>();
            if !take(&grid, false) {
                return Err(Unproven::Reason(
                    "no stored face holds a curve of the profile that keeps its size and its angle to the path without a twist",
                ));
            }
        }
        for point in members.iter_mut().flatten() {
            *point = piece.carry(*point, 1.0);
        }
        turns |= matches!(piece, Piece::Arc { .. });
        before = Some(arrives);
    }
    if route.closed {
        if let Some(turn) = before.map_or(Ok(None), |before| corner(before, departs))? {
            for point in members.iter_mut().flatten() {
                *point = turn.point(start, *point);
            }
            corners += 1;
        }
        let returns = members
            .iter()
            .flatten()
            .zip(&placed_first)
            .all(|(last, first)| last.distance(*first) <= resolution);
        if !returns {
            return Err(Unproven::Reason(
                "the section does not come back to its start on the closed path",
            ));
        }
    } else if !take(&members.concat(), true) {
        return Err(no_cap);
    }
    if !free.is_empty() {
        return Err(Unproven::Reason(
            "the body stores a face that no curve of the profile gives on a piece of the path",
        ));
    }
    Ok(SweepShape {
        turns: turns || corners > 0,
        twist_shows,
        corners,
    })
}

impl SweepShape {
    /// What the faces show, as the end of the sentence of the loss.
    pub(crate) fn describe(&self) -> String {
        let orientation = if self.turns {
            "the section keeps its angle to the path"
        } else {
            "the path does not turn, so the faces do not show how the section is oriented"
        };
        let twist = if self.twist_shows {
            "it does not twist"
        } else {
            "a twist of circles and arcs about the path does not show"
        };
        let corners = if self.corners == 0 {
            "the path has no sharp corner, so the faces do not show how a corner is made".to_owned()
        } else {
            format!(
                "the pieces beside each of the {} sharp corner(s) extend until they meet",
                self.corners
            )
        };
        format!(
            "the stored faces are those of the whole path with no scaling; {orientation}; {twist}; {corners}"
        )
    }
}

#[cfg(test)]
mod tests;
