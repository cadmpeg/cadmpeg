// SPDX-License-Identifier: Apache-2.0
//! The outline of a planar face, and the way that the walls at its edges run.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::{loop_winding, PlanarSegment};

use super::end_face::regions_of;
use super::{
    edge_is_straight, edge_piece, oriented_loops, parallel_vectors, sides_of_middle,
    HistoricalTopologyIndex, PlaneFrame, PARALLEL_CAP, SIDE_OFFSET,
};
use crate::design::profile_select::transition_check::boundary_segments;
use crate::design::profile_select::ExtrudeProfileResolution;
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::{Sketch, SketchFrame};

/// One edge of a planar face, in the coordinates of a frame parallel to it.
pub(crate) struct OutlineEdge {
    pub(crate) edge: i64,
    pub(crate) piece: PlanarSegment,
}

/// The loops of `face`, each edge as an exact line or arc. `None` where an edge
/// has another curve.
pub(crate) fn outline(
    frame: SketchFrame,
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    tolerance: f64,
) -> Option<Vec<Vec<OutlineEdge>>> {
    let frame = PlaneFrame::of_frame(frame);
    oriented_loops(index, face)?
        .into_iter()
        .map(|steps| {
            steps
                .into_iter()
                .map(|(edge, from, to)| {
                    let (piece, assumed) =
                        edge_piece(&frame, index, face, edge, (from, to), tolerance)?;
                    assumed.is_none().then_some(OutlineEdge { edge, piece })
                })
                .collect()
        })
        .collect()
}

/// The lines and arcs around each region of `sketch` that `profile` selects, in
/// the coordinates of the sketch. `None` where `profile` selects no regions of
/// it, or where one has another curve.
pub(crate) fn around_regions(
    profile: &PlanarProfileRef,
    sketch: &Sketch,
    resolution: ExtrudeProfileResolution<'_>,
) -> Option<Vec<Vec<PlanarSegment>>> {
    let scoped = resolution.scoped(resolution.histories);
    regions_of(profile, sketch)?
        .iter()
        .map(|region| boundary_segments(region, sketch, scoped))
        .collect()
}

/// The point and the unit normal of the plane of `face`.
pub(crate) fn plane(index: &HistoricalTopologyIndex<'_>, face: i64) -> Option<(Point3, Vector3)> {
    let surface = index.face_surface(face).ok()??;
    let plane = index.surface_plane(surface).ok()??;
    Some((plane.origin, plane.normal.unit()?))
}

/// The points beside the middle of `piece`, one on each side of it.
pub(crate) fn beside(piece: &PlanarSegment, tolerance: f64) -> Option<[Point2; 2]> {
    let (left, right) = sides_of_middle(piece, SIDE_OFFSET * tolerance)?;
    Some([left, right])
}

/// Whether `point` lies in the area that `loops` bound.
pub(crate) fn within(point: Point2, loops: &[Vec<PlanarSegment>]) -> bool {
    loops
        .iter()
        .filter(|ring| loop_winding(point, ring.iter().copied()) != 0)
        .fold(false, |inside, _| !inside)
}

/// The other face at `edge` of `face`.
pub(crate) fn face_beside(
    index: &HistoricalTopologyIndex<'_>,
    (face, edge): (i64, i64),
) -> Option<i64> {
    let owners = index.edge_faces(edge).collect::<Option<Vec<_>>>()?;
    match owners[..] {
        [first, second] if first == face && second != face => Some(second),
        [first, second] if second == face && first != face => Some(first),
        _ => None,
    }
}

/// The start, the middle and the end of each edge of `face`, with its slot.
fn traced(index: &HistoricalTopologyIndex<'_>, face: i64) -> Option<Vec<(i64, [Point3; 3])>> {
    oriented_loops(index, face)?
        .iter()
        .flatten()
        .map(|&(at, from, to)| {
            let row = index.edge_samples.at_most_one(at).ok()?;
            let middle = row.map_or_else(
                || from.translated(to.vector_from(from), 0.5),
                |row| row.interior,
            );
            Some((at, [from, middle, to]))
        })
        .collect()
}

/// The least and the greatest height along `direction` that the ends and the
/// middles of the edges of `face` have.
pub(crate) fn heights_along(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    direction: Vector3,
) -> Option<[f64; 2]> {
    traced(index, face)?
        .into_iter()
        .flat_map(|(_, points)| points)
        .map(|point| direction.dot(point.vector_from(Point3::new(0.0, 0.0, 0.0))))
        .map(|height| [height, height])
        .reduce(|held, next| [held[0].min(next[0]), held[1].max(next[1])])
}

/// The greatest height along the unit vector `direction` of a planar face that
/// lies across it or has straight edges alone. `None` for another face.
pub(crate) fn flat_face_top(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    direction: Vector3,
    tolerance: f64,
) -> Option<f64> {
    let (origin, normal) = plane(index, face)?;
    if parallel_vectors(normal, direction) {
        return Some(direction.dot(origin.vector_from(Point3::new(0.0, 0.0, 0.0))));
    }
    oriented_loops(index, face)?
        .into_iter()
        .flatten()
        .all(|(edge, from, to)| edge_is_straight(index, edge, from, to, tolerance))
        .then(|| heights_along(index, face, direction))?
        .map(|[_, high]| high)
}

/// Whether the other face at `edge` of `face` is a wall that runs along
/// `direction` and lies on the side of the edge to which `direction` points.
/// `None` where that face is no such wall, or lies on both sides or on none.
pub(crate) fn wall_runs_along(
    index: &HistoricalTopologyIndex<'_>,
    (face, edge): (i64, i64),
    direction: Vector3,
    tolerance: f64,
) -> Option<bool> {
    let wall = face_beside(index, (face, edge))?;
    let traced = traced(index, wall)?;
    let mut uses = traced.iter().filter(|(at, _)| *at == edge);
    let (Some(&(_, [_, middle, _])), None) = (uses.next(), uses.next()) else {
        return None;
    };
    let across = Across::of(index, wall, direction, middle)?;
    let (mut ahead, mut behind) = (false, false);
    for &(at, points) in &traced {
        if at == edge {
            continue;
        }
        let placed = points.map(|point| {
            let height = point.vector_from(middle).dot(direction);
            (across.place(point), height)
        });
        for height in across.crossings(points, placed, tolerance) {
            if height > tolerance {
                ahead = !ahead;
            } else if height < -tolerance {
                behind = !behind;
            } else {
                return None;
            }
        }
    }
    match (ahead, behind) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// The height along `direction` of `face`, where it lies in one plane across
/// `direction` within `tolerance`. Its own plane can lean a little.
pub(crate) fn level_height(
    index: &HistoricalTopologyIndex<'_>,
    face: i64,
    direction: Vector3,
    tolerance: f64,
) -> Option<f64> {
    let (_, normal) = plane(index, face)?;
    if !parallel_vectors(normal, direction) {
        return None;
    }
    let [low, high] = heights_along(index, face, direction)?;
    (high - low <= tolerance).then_some(f64::midpoint(low, high))
}

/// Whether `face` is a plane or a circular cylinder along `direction`.
pub(crate) fn is_wall(index: &HistoricalTopologyIndex<'_>, face: i64, direction: Vector3) -> bool {
    Across::of(index, face, direction, Point3::new(0.0, 0.0, 0.0)).is_some()
}

/// The coordinate on a wall across its direction, measured from one point. It
/// is an angle on a cylinder.
enum Across {
    Plane {
        origin: Point3,
        along: Vector3,
    },
    Cylinder {
        origin: Point3,
        axes: [Vector3; 2],
        from: f64,
    },
}

impl Across {
    fn of(
        index: &HistoricalTopologyIndex<'_>,
        wall: i64,
        direction: Vector3,
        middle: Point3,
    ) -> Option<Self> {
        let surface = index.face_surface(wall).ok()??;
        if let Some(plane) = index.surface_plane(surface).ok()? {
            let normal = plane.normal.unit()?;
            return (normal.dot(direction).abs() <= PARALLEL_CAP).then_some(Self::Plane {
                origin: middle,
                along: normal.cross(direction).unit()?,
            });
        }
        let cylinder = index.surface_cylinders.sole(surface)?;
        let axis = cylinder.axis.unit()?;
        if !parallel_vectors(axis, direction) {
            return None;
        }
        let frame = PlaneFrame::of_plane(cylinder.origin, direction)?;
        let mut placed = Self::Cylinder {
            origin: cylinder.origin,
            axes: [frame.u, frame.v],
            from: 0.0,
        };
        let start = placed.place(middle);
        if let Self::Cylinder { from, .. } = &mut placed {
            *from = start;
        }
        Some(placed)
    }

    fn place(&self, point: Point3) -> f64 {
        match self {
            Self::Plane { origin, along } => point.vector_from(*origin).dot(*along),
            Self::Cylinder { origin, axes, from } => {
                let radial = point.vector_from(*origin);
                turn(radial.dot(axes[1]).atan2(radial.dot(axes[0])) - from)
            }
        }
    }

    /// The heights at which the edge through `placed` crosses the coordinate
    /// zero. An edge that closes on itself goes once around a cylinder.
    fn crossings(&self, points: [Point3; 3], placed: [(f64, f64); 3], tolerance: f64) -> Vec<f64> {
        let [from, middle, to] = points;
        if matches!(self, Self::Cylinder { .. })
            && from.distance(to) <= tolerance
            && from.distance(middle) > tolerance
        {
            let [(_, end), (_, height), _] = placed;
            return vec![if (end > 0.0) == (height > 0.0) {
                height
            } else {
                0.0
            }];
        }
        placed
            .windows(2)
            .filter_map(|pair| {
                let [(from, low), (to, high)] = [pair[0], pair[1]];
                self.passes_zero(from, to)
                    .then(|| low + (high - low) * (from / (from - to)))
            })
            .collect()
    }

    /// Whether the way from one point to the next goes over the coordinate
    /// zero. The sign of a point is the same in the two ways that it ends, so an
    /// edge with its middle close to zero passes it once.
    fn passes_zero(&self, from: f64, to: f64) -> bool {
        (from < 0.0) != (to < 0.0)
            && match self {
                Self::Plane { .. } => true,
                Self::Cylinder { .. } => (from - to).abs() < PI,
            }
    }
}

/// `angle` in the half-open turn that starts at minus one half turn.
fn turn(angle: f64) -> f64 {
    f64::rem_euclid(angle + PI, TAU) - PI
}

#[cfg(test)]
mod tests;
