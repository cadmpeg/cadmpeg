// SPDX-License-Identifier: Apache-2.0
//! The edge that a blend replaced, from the faces that bounded it.

#[cfg(test)]
mod tests;

use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::ResourceLimit;

use super::edge::{Circle, Section};
use super::{middle, BlendEdge, BlendRails, Unproven};
use crate::geometry::analytic::PlaneSurface;
use crate::geometry::SolvedSurfaceGeometry;
use crate::ids::FaceId;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};

/// The least determinant of the unit normals of three planes that meet in one
/// point, and the least cosine of a line and the normal of a plane it meets.
const LEAST_DETERMINANT: f64 = 1.0e-8;

/// The cosine of a plane's normal and a cylinder's axis that parts a plane
/// along the axis from a plane across it. The proof then checks the face
/// against the edge to its resolution.
const ALONG_AXIS: f64 = 0.5;

/// How the section of two faces moves along the edge between them.
enum Motion {
    /// Along a unit direction.
    Sweep(Point3, Vector3),
    /// About a unit axis.
    Turn(Point3, Vector3),
}

impl BlendRails<'_> {
    /// The edge between the faces `sides` that `blend` replaced, from the
    /// planar face `ends[0]` to the planar face `ends[1]`.
    ///
    /// # Errors
    ///
    /// Returns the resource limit that the evaluation of a border of the blend
    /// reaches.
    pub fn replaced_edge(
        &self,
        blend: &FaceId,
        sides: [&FaceId; 2],
        ends: [&FaceId; 2],
        resolution: f64,
    ) -> Result<Result<BlendEdge, Unproven>, ResourceLimit> {
        let [Some(from), Some(to)] = ends.map(|end| self.plane(end)) else {
            return Ok(Err(Unproven::EndUnread));
        };
        if let [Some(one), Some(other)] = sides.map(|side| self.plane(side)) {
            let corner = |end| meeting_point([one, other, end]);
            let edge = corner(from)
                .zip(corner(to))
                .and_then(|(start, end)| BlendEdge::line(start, end));
            return Ok(edge.ok_or(Unproven::EdgeUnread));
        }
        let mut borders = [None; 4];
        let faces = [sides[0], sides[1], ends[0], ends[1]];
        for (border, face) in borders.iter_mut().zip(faces) {
            *border = self.border_point(blend, face)?;
        }
        let [Some(one), Some(other), Some(first), Some(last)] = borders else {
            return Ok(Err(Unproven::NoRails));
        };
        let [Some(own), Some(across)] = sides.map(|side| self.surfaces.get(side).copied()) else {
            return Ok(Err(Unproven::EdgeUnread));
        };
        let edge = edge_near(
            [own, across],
            [one, other],
            [from, to],
            [first, last],
            resolution,
        );
        Ok(edge.unwrap_or(Err(Unproven::EdgeUnread)))
    }

    fn plane(&self, face: &FaceId) -> Option<&PlaneSurface> {
        match self.surfaces.get(face)? {
            SolvedSurfaceGeometry::Plane(plane) => Some(plane),
            _ => None,
        }
    }

    /// The middle of the border between `blend` and `face`.
    fn border_point(&self, blend: &FaceId, face: &FaceId) -> Result<Option<Point3>, ResourceLimit> {
        let edges = self.edges.get(blend).into_iter().flatten();
        let shared = edges.copied().find(|edge| {
            let beside = self.beside.get(edge);
            beside.is_some_and(|faces| faces.contains(face))
        });
        let Some(shared) = shared else {
            return Ok(None);
        };
        Ok(self.samples(shared)?.and_then(|points| middle(&points)))
    }
}

/// The edge where the two `sides` meet near their `borders` with the blend,
/// from the plane `ends[0]` to the plane `ends[1]`. Two faces can meet in two
/// edges, and a circle meets a plane in two points, so the borders with the
/// blend select one.
fn edge_near(
    sides: [&SolvedSurfaceGeometry; 2],
    borders: [Point3; 2],
    ends: [&PlaneSurface; 2],
    end_borders: [Point3; 2],
    resolution: f64,
) -> Option<Result<BlendEdge, Unproven>> {
    let motion = motion(sides)?;
    let section = match motion {
        Motion::Sweep(origin, along) => {
            let length = end_borders[1].vector_from(end_borders[0]).dot(along).abs();
            Section::straight(origin, along, length)?
        }
        Motion::Turn(center, axis) => {
            let arm = borders[0].vector_from(center);
            let radius = (arm - axis.scale(arm.dot(axis))).norm();
            let circle = Circle {
                center,
                axis,
                radius,
            };
            Section::turned(circle, borders[0], 0.0)?
        }
    };
    let near = borders.map(|point| section.sample(point).point);
    let one = section.profile(sides[0], near[0], resolution)?;
    let other = section.profile(sides[1], near[1], resolution)?;
    let between = [
        f64::midpoint(near[0][0], near[1][0]),
        f64::midpoint(near[0][1], near[1][1]),
    ];
    let place = one.meeting(other, between)?;
    match motion {
        Motion::Sweep(_, along) => {
            let foot = section.point(place, 0.0);
            let corner = |end: &PlaneSurface| {
                let normal = *end.frame().axis().as_raw();
                let climb = along.dot(normal);
                let gap = end.origin().get().vector_from(foot).dot(normal);
                (climb.abs() >= LEAST_DETERMINANT).then(|| section.point(place, gap / climb))
            };
            BlendEdge::line(corner(ends[0])?, corner(ends[1])?).map(Ok)
        }
        Motion::Turn(center, axis) => {
            let circle = Circle {
                center: center.translated(axis, place[1]),
                axis,
                radius: place[0],
            };
            let [first, second] = section.axes();
            // The point of the circle at the angle `t` lies in the plane where
            // `x cos t + y sin t = gap`.
            let corner = |end: &PlaneSurface, border: Point3| {
                let normal = *end.frame().axis().as_raw();
                let x = circle.radius * first.dot(normal);
                let y = circle.radius * second.dot(normal);
                let gap = end.origin().get().vector_from(circle.center).dot(normal);
                let size = x.portable_hypot(y);
                if gap.abs() >= size {
                    return None;
                }
                let (middle, half) = (y.portable_atan2(x), (gap / size).portable_acos());
                let wanted = section.angle(border);
                let turn = |angle: f64| {
                    let off = (angle - wanted).rem_euclid(TAU);
                    if off > PI {
                        TAU - off
                    } else {
                        off
                    }
                };
                let (one, other) = (middle - half, middle + half);
                let angle = if turn(one) <= turn(other) { one } else { other };
                Some(section.point(place, angle))
            };
            let start = corner(ends[0], end_borders[0])?;
            let end = corner(ends[1], end_borders[1])?;
            Some(BlendEdge::on_circle(circle, start, end, resolution))
        }
    }
}

/// How the common section of two faces that are not both planar moves. `None`
/// where they share no motion that their kinds tell.
fn motion([one, other]: [&SolvedSurfaceGeometry; 2]) -> Option<Motion> {
    use SolvedSurfaceGeometry::{Cylinder, Plane, Sphere};
    match (one, other) {
        (Plane(plane), Cylinder(cylinder)) | (Cylinder(cylinder), Plane(plane)) => {
            let axis = *cylinder.frame().axis().as_raw();
            let origin = cylinder.origin().get();
            let along = plane.frame().axis().as_raw().dot(axis).abs() < ALONG_AXIS;
            Some(if along {
                Motion::Sweep(origin, axis)
            } else {
                Motion::Turn(origin, axis)
            })
        }
        (Cylinder(cylinder), Cylinder(_)) => Some(Motion::Sweep(
            cylinder.origin().get(),
            *cylinder.frame().axis().as_raw(),
        )),
        (Sphere(sphere), Plane(plane)) | (Plane(plane), Sphere(sphere)) => Some(Motion::Turn(
            sphere.center().get(),
            *plane.frame().axis().as_raw(),
        )),
        (Sphere(sphere), Sphere(second)) => {
            let center = sphere.center().get();
            let axis = second.center().get().vector_from(center).unit()?;
            Some(Motion::Turn(center, axis))
        }
        _ => {
            let (origin, axis) = axis_of(one).or_else(|| axis_of(other))?;
            Some(Motion::Turn(origin, axis))
        }
    }
}

/// The axis of a surface of revolution that has one.
fn axis_of(surface: &SolvedSurfaceGeometry) -> Option<(Point3, Vector3)> {
    match surface {
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            Some((cylinder.origin().get(), *cylinder.frame().axis().as_raw()))
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            Some((cone.origin().get(), *cone.frame().axis().as_raw()))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            Some((torus.center().get(), *torus.frame().axis().as_raw()))
        }
        _ => None,
    }
}

/// The one point that three planes share.
fn meeting_point(planes: [&PlaneSurface; 3]) -> Option<Point3> {
    let [a, b, c] = planes.map(|plane| *plane.frame().axis().as_raw());
    let origin = Point3::new(0.0, 0.0, 0.0);
    let [at_a, at_b, at_c] = planes.map(|plane| {
        let normal = *plane.frame().axis().as_raw();
        plane.origin().get().vector_from(origin).dot(normal)
    });
    let determinant = a.dot(b.cross(c));
    if determinant.abs() < LEAST_DETERMINANT {
        return None;
    }
    let sum: Vector3 = b.cross(c).scale(at_a) + c.cross(a).scale(at_b) + a.cross(b).scale(at_c);
    let point = origin.translated(sum, determinant.recip());
    point.is_finite().then_some(point)
}
