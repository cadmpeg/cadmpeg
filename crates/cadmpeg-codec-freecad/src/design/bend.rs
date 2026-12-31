// SPDX-License-Identifier: Apache-2.0
//! A bend of a stored sheet, read from the line where a planar face meets the
//! cylinder of the bend.

use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::parallel;

use super::bend_wall::StoredShapes;
use crate::native::{COINCIDENT_MM as EPS_VERTEX_MM, PERPENDICULAR_TOLERANCE as EPS_PERPENDICULAR};

const EPS_TURN: f64 = 1.0e-7;

pub(super) struct Bend<'a> {
    pub(super) face: &'a str,
    pub(super) line: [Point3; 2],
    pub(super) outward: Vector3,
    pub(super) through: Vector3,
    pub(super) developed: f64,
    pub(super) across: [Vector3; 2],
    pub(super) beyond: Vector3,
}

impl<'a> StoredShapes<'a> {
    fn cylinder(&self, face: &str) -> Option<CylinderSurface> {
        match self.surface(face)?.as_ref() {
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(*cylinder),
            _ => None,
        }
    }

    pub(super) fn plane_normal(&self, face: &str) -> Option<Vector3> {
        match self.surface(face)?.as_ref() {
            SolvedSurfaceGeometry::Plane(plane) => Some(*plane.frame().axis().as_raw()),
            _ => None,
        }
    }

    pub(super) fn face_vertices(&self, face: &str) -> Vec<Point3> {
        self.face_edges
            .get(face)
            .into_iter()
            .flatten()
            .filter_map(|edge| self.ends(edge))
            .flatten()
            .collect()
    }

    pub(super) fn bend(&self, shape: &str, edge: &str, k_factor: f64) -> Option<Bend<'a>> {
        let [first, second] = self.edge_faces.get(edge)?.as_slice() else {
            return None;
        };
        let (plane, face) = match (self.cylinder(first), self.cylinder(second)) {
            (None, Some(_)) => (*first, *second),
            (Some(_), None) => (*second, *first),
            _ => return None,
        };
        let normal = self.plane_normal(plane)?;
        let cylinder = self.cylinder(face)?;
        let direction = *cylinder.frame().axis();
        let axis = *direction.as_raw();
        let origin = cylinder.origin().get();
        let radius = cylinder.radius().get();
        let line = self.ends(edge)?;
        let along = line[1].vector_from(line[0]).unit()?;
        let start = direction
            .perpendicular_part(line[0].vector_from(origin))
            .unit()?;
        if along.cross(axis).norm() > EPS_PERPENDICULAR
            || start.cross(normal).norm() > EPS_PERPENDICULAR
        {
            return None;
        }

        let mut other = None;
        for candidate in self.shape_faces.get(shape)? {
            let Some(candidate) = self.cylinder(candidate) else {
                continue;
            };
            let found = candidate.radius().get();
            if !parallel::lines(
                (origin, direction),
                (candidate.origin().get(), *candidate.frame().axis()),
                EPS_PERPENDICULAR,
            )
            .is_some_and(|(_, distance)| distance <= EPS_VERTEX_MM)
                || (found - radius).abs() <= EPS_VERTEX_MM
            {
                continue;
            }
            if other.is_some_and(|other: f64| (other - found).abs() > EPS_VERTEX_MM) {
                return None;
            }
            other = Some(found);
        }
        let other = other?;

        let side = axis.cross(start);
        let mut turn = None;
        for vertex in self.face_vertices(face) {
            let radial = direction.perpendicular_part(vertex.vector_from(origin));
            let angle = radial.dot(side).atan2(radial.dot(start));
            if angle.abs() <= EPS_TURN {
                continue;
            }
            if turn.is_some_and(|turn: f64| (turn - angle).abs() > EPS_TURN) {
                return None;
            }
            turn = Some(angle);
        }
        let turn = turn?;
        let outward = side.scale(turn.signum());
        let (sin, cos) = turn.abs().sin_cos();
        let end = start.scale(cos) + outward.scale(sin);
        let thickness = (other - radius).abs();
        Some(Bend {
            face,
            line,
            outward,
            through: start.scale(other - radius),
            developed: turn.abs() * k_factor.mul_add(thickness, radius.min(other)),
            across: [(end - start).scale(radius), (end - start).scale(other)],
            beyond: outward.scale(cos) - start.scale(sin),
        })
    }
}
