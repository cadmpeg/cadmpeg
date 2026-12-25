// SPDX-License-Identifier: Apache-2.0
//! The flat state of a wall whose object stores its unfolded shape, and where
//! a fold about the bend of the wall puts a point of that state.

use std::f64::consts::TAU;

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{
    edge_numbers, holds, section, PlateEdge, ReadWall, StoredShapes, EPS_PERPENDICULAR,
    EPS_VERTEX_MM, NO_PLATE_EDGE, NO_SHAPE,
};

const NO_FLAT_MATCH: &str = "it is stored in its unfolded state, and its stored shape is not the flat length that its properties give";

/// A wall in its flat state. A point is a distance out of the plate from the
/// line the bend starts at, and one towards the side the wall turns to from the
/// face of the plate on that side.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::design) struct FlatState {
    /// A point on the line the bend starts at, on the face the wall turns to.
    pub(in crate::design) start: Point3,
    pub(in crate::design) along: Vector3,
    pub(in crate::design) outward: Vector3,
    pub(in crate::design) towards: Vector3,
    pub(in crate::design) thickness: f64,
    /// The inside radius of the bend.
    pub(in crate::design) radius: f64,
    /// The angle of the bend in radians.
    pub(in crate::design) angle: f64,
    /// The length of the bend in the flat state.
    pub(in crate::design) developed: f64,
    /// The length of the wall beyond the bend.
    pub(in crate::design) wall: f64,
    /// The number of the plate face on the side the wall turns to.
    pub(in crate::design) fixed: usize,
}

impl FlatState {
    fn of(wall: &ReadWall, edge: &PlateEdge, k_factor: f64, fixed: usize) -> Option<Self> {
        let section = section(wall, edge.thickness)?;
        let (radius, angle) = (wall.radius.get(), wall.angle.get());
        let developed = angle * k_factor.mul_add(edge.thickness, radius);
        (developed > EPS_VERTEX_MM).then(|| Self {
            start: edge.at(0.0, [-section.setback, 0.0]),
            along: edge.along,
            outward: edge.outward,
            towards: edge.towards,
            thickness: edge.thickness,
            radius,
            angle,
            developed,
            wall: section.wall,
            fixed,
        })
    }

    /// The distances of `point` out of the plate and towards the turn.
    pub(in crate::design) fn section_of(&self, point: Point3) -> [f64; 2] {
        let offset = point.vector_from(self.start);
        [offset.dot(self.outward), offset.dot(self.towards)]
    }

    /// Where the fold puts `point` of the flat state. The bend turns about an
    /// axis one inside radius from the face it turns to, and a point in it turns
    /// by its share of the developed length.
    pub(in crate::design) fn folded(&self, point: Point3) -> Point3 {
        let [out, side] = self.section_of(point);
        if out <= 0.0 {
            return point;
        }
        let (sin, cos) = (self.angle * (out / self.developed).min(1.0)).sin_cos();
        let beyond = (out - self.developed).max(0.0);
        let radius = self.radius - side;
        let folded = [
            beyond.mul_add(cos, radius * sin),
            beyond.mul_add(sin, radius.mul_add(-cos, self.radius)),
        ];
        point
            .translated(self.outward, folded[0] - out)
            .translated(self.towards, folded[1] - side)
    }

    /// The points between `start` and `end` where a straight edge meets a line
    /// that limits the bend.
    pub(in crate::design) fn crossings(&self, [start, end]: [Point3; 2]) -> Vec<Point3> {
        let [from, to] = [start, end].map(|point| self.section_of(point)[0]);
        [0.0, self.developed]
            .into_iter()
            .filter(|limit| {
                (from - limit).abs() > EPS_VERTEX_MM
                    && (to - limit).abs() > EPS_VERTEX_MM
                    && (from < *limit) != (to < *limit)
            })
            .map(|limit| start.translated(end.vector_from(start), (limit - from) / (to - from)))
            .collect()
    }

    /// The points where the arc of `circle` between the angles `range` meets a
    /// line that limits the bend. An arc that only touches a limit has no
    /// point there, and an end of the arc on a limit can be one.
    pub(in crate::design) fn arc_crossings(
        &self,
        circle: &CircleCurve,
        range: [f64; 2],
    ) -> Vec<Point3> {
        let (start, end) = (range[0].min(range[1]), range[0].max(range[1]));
        let center = circle.center().get();
        let radius = circle.radius().get();
        let axes = [
            *circle.frame().reference().as_raw(),
            *circle.frame().binormal().as_raw(),
        ];
        // The arc is `cosine cos(angle) + sine sin(angle)` out of its centre.
        let [cosine, sine] = axes.map(|axis| radius * axis.dot(self.outward));
        let reach = cosine.portable_hypot(sine);
        let nearest = sine.portable_atan2(cosine);
        let out = self.section_of(center)[0];
        let mut found = Vec::new();
        for limit in [0.0, self.developed] {
            let distance = limit - out;
            if reach - distance.abs() <= EPS_VERTEX_MM {
                continue;
            }
            let turn = (distance / reach).portable_acos();
            for angle in [nearest - turn, nearest + turn] {
                let angle = start + (angle - start).rem_euclid(TAU);
                if angle < end {
                    let (sin, cos) = angle.portable_sin_cos();
                    found.push(
                        center
                            .translated(axes[0], radius * cos)
                            .translated(axes[1], radius * sin),
                    );
                }
            }
        }
        found
    }

    /// Whether the vertices of the wall's shape are those that the flat state
    /// gives on `edge` of a plate with `plate` vertices.
    fn agrees(&self, edge: &PlateEdge, plate: &[Point3], vertices: &[Point3]) -> bool {
        let mut expected = Vec::new();
        for along in [0.0, edge.length] {
            for out in [0.0, self.developed, self.developed + self.wall] {
                for side in [0.0, -self.thickness] {
                    expected.push(
                        self.start
                            .translated(self.along, along)
                            .translated(self.outward, out)
                            .translated(self.towards, side),
                    );
                }
            }
        }
        expected.extend(
            plate
                .iter()
                .filter(|vertex| self.section_of(**vertex)[0] < -EPS_VERTEX_MM),
        );
        expected.iter().all(|vertex| holds(vertices, *vertex))
            && vertices.iter().all(|vertex| holds(&expected, *vertex))
    }
}

impl StoredShapes<'_> {
    /// Compares `wall` with the unfolded shape that `object` stores, and gives
    /// its flat state.
    pub(super) fn settle_unfolded(
        &self,
        object: &str,
        wall: &ReadWall,
    ) -> Result<FlatState, &'static str> {
        let (plate, numbers) = edge_numbers(&wall.edges).ok_or(NO_PLATE_EDGE)?;
        let [number] = numbers.as_slice() else {
            return Err("it is stored in its unfolded state and is on more than one edge");
        };
        if !wall.gaps.is_zero() {
            return Err("it is stored in its unfolded state and has a gap at an end");
        }
        let k_factor = wall
            .k_factor
            .ok_or("it is stored in its unfolded state and its K-factor is not a number")?
            .get();
        let (plate_shape, plate_vertices) = self.shape(plate).ok_or(NO_SHAPE)?;
        let (_, vertices) = self.shape(object).ok_or(NO_SHAPE)?;
        let id = self.element(plate_shape, "Edge", *number).ok_or(NO_SHAPE)?;
        let sides = self.plate_edge(id, plate_vertices).ok_or(NO_PLATE_EDGE)?;
        let mut found = None;
        for edge in &sides {
            let fixed = self
                .face_towards(plate_shape, id, edge)
                .ok_or(NO_PLATE_EDGE)?;
            let Some(state) = FlatState::of(wall, edge, k_factor, fixed) else {
                continue;
            };
            if state.agrees(edge, plate_vertices, vertices) && found.replace(state).is_some() {
                return Err(NO_FLAT_MATCH);
            }
        }
        let state = found.ok_or(NO_FLAT_MATCH)?;
        if !self.is_flat(plate_shape, state.towards) {
            return Err("it is stored in its unfolded state, and its plate has a curved face that can be another bend");
        }
        Ok(state)
    }

    /// The number of the face of `shape` that edge `id` bounds on the side the
    /// wall on `edge` turns to.
    fn face_towards(&self, shape: &str, id: &str, edge: &PlateEdge) -> Option<usize> {
        let face = self.edge_faces.get(id)?.iter().find(|face| {
            self.outward_normal(face)
                .is_some_and(|normal| normal.dot(edge.towards) > 0.5)
        })?;
        (1..=self.shape_faces.get(shape)?.len())
            .find(|number| self.element(shape, "Face", *number) == Some(*face))
    }

    /// Whether `shape` has no curved face but the wall of a hole through a sheet
    /// with `normal`.
    fn is_flat(&self, shape: &str, normal: Vector3) -> bool {
        self.shape_faces.get(shape).is_some_and(|faces| {
            faces.iter().all(|face| {
                self.surface(face)
                    .is_some_and(|surface| match surface.as_ref() {
                        SolvedSurfaceGeometry::Plane(_) => true,
                        SolvedSurfaceGeometry::Cylinder(cylinder) => {
                            cylinder.frame().axis().as_raw().cross(normal).norm()
                                <= EPS_PERPENDICULAR
                        }
                        _ => false,
                    })
            })
        })
    }
}

#[cfg(test)]
mod tests;
