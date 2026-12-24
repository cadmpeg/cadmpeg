// SPDX-License-Identifier: Apache-2.0
//! A bend of a stored sheet, read from the line where a planar face meets the
//! cylinder of the bend.

use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};

use super::bend_wall::{StoredShapes, EPS_PERPENDICULAR, EPS_VERTEX_MM};

/// The angle, in radians, below which two directions about the axis of a bend
/// are one.
const EPS_TURN: f64 = 1.0e-7;

/// A bend, seen from the line where it starts.
pub(super) struct Bend<'a> {
    /// The cylindrical face at the line.
    pub(super) face: &'a str,
    /// The ends of the line.
    pub(super) line: [Point3; 2],
    /// The direction out of the planar face, across the line.
    pub(super) outward: Vector3,
    /// The offset through the sheet to the other face, as long as the sheet is
    /// thick.
    pub(super) through: Vector3,
    /// The length of the bend in the flat state.
    pub(super) developed: f64,
    /// The offsets, from the line to the end of the bend on the face of the
    /// line, and from the line moved by `through` to that end on the other
    /// face.
    pub(super) across: [Vector3; 2],
    /// The direction out of the end of the bend.
    pub(super) beyond: Vector3,
}

/// The part of `vector` across the unit direction `along`.
fn across(vector: Vector3, along: Vector3) -> Vector3 {
    vector - along.scale(vector.dot(along))
}

impl<'a> StoredShapes<'a> {
    fn cylinder(&self, face: &str) -> Option<CylinderSurface> {
        match self.surface(face)?.as_ref() {
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(*cylinder),
            _ => None,
        }
    }

    /// The normal of planar face `face`, with no regard to its side.
    pub(super) fn plane_normal(&self, face: &str) -> Option<Vector3> {
        match self.surface(face)?.as_ref() {
            SolvedSurfaceGeometry::Plane(plane) => Some(*plane.frame().axis().as_raw()),
            _ => None,
        }
    }

    /// The vertices of face `face`.
    pub(super) fn face_vertices(&self, face: &str) -> Vec<Point3> {
        self.face_edges
            .get(face)
            .into_iter()
            .flatten()
            .filter_map(|edge| self.ends(edge))
            .flatten()
            .collect()
    }

    /// The bend that starts at edge `edge` of the shape in property `shape`,
    /// with its neutral arc `k_factor` of the thickness out of its inside face.
    /// `None` where the edge is no line between a plane and a cylinder tangent
    /// to it, or where the shape has no second cylinder on the axis.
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
        let axis = *cylinder.frame().axis().as_raw();
        let origin = cylinder.origin().get();
        let radius = cylinder.radius().get();
        let line = self.ends(edge)?;
        let along = line[1].vector_from(line[0]).unit()?;
        let start = across(line[0].vector_from(origin), axis).unit()?;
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
            let offset = across(candidate.origin().get().vector_from(origin), axis);
            let found = candidate.radius().get();
            if candidate.frame().axis().as_raw().cross(axis).norm() > EPS_PERPENDICULAR
                || offset.norm() > EPS_VERTEX_MM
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
            let radial = across(vertex.vector_from(origin), axis);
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
