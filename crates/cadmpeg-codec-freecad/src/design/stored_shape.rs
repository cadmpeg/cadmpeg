// SPDX-License-Identifier: Apache-2.0
//! The vertices and the count of faces of the stored bodies, which a stated
//! operation is compared with.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

/// The distance in millimetres below which two stored positions agree.
pub(super) const POSITION_TOLERANCE: f64 = 1.0e-5;

/// The shape of an object, in the space of its placement.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct StoredShape {
    pub(super) faces: usize,
    pub(super) vertices: Vec<Point3>,
}

/// The shape of each body of a model.
#[derive(Debug)]
pub(super) struct StoredShapes<'a>(HashMap<&'a str, StoredShape>);

impl<'a> StoredShapes<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let mut shapes = geometry
            .bodies
            .iter()
            .map(|body| (body.id.as_str(), StoredShape::default()))
            .collect::<HashMap<_, _>>();
        let regions = geometry
            .regions
            .iter()
            .map(|region| (region.id.as_str(), region.body.as_str()))
            .collect::<HashMap<_, _>>();
        let shells = geometry
            .shells
            .iter()
            .filter_map(|shell| Some((shell.id.as_str(), *regions.get(shell.region.as_str())?)))
            .collect::<HashMap<_, _>>();
        let mut faces = HashMap::new();
        for face in &geometry.faces {
            let Some(body) = shells.get(face.shell.as_str()) else {
                continue;
            };
            faces.insert(face.id.as_str(), *body);
            if let Some(shape) = shapes.get_mut(body) {
                shape.faces += 1;
            }
        }
        let loops = geometry
            .loops
            .iter()
            .filter_map(|ring| Some((ring.id.as_str(), *faces.get(ring.face.as_str())?)))
            .collect::<HashMap<_, _>>();
        let edges = geometry
            .edges
            .iter()
            .map(|edge| (edge.id.as_str(), edge))
            .collect::<HashMap<_, _>>();
        let points = geometry
            .points
            .iter()
            .map(|point| (point.id.as_str(), point.position().get()))
            .collect::<HashMap<_, _>>();
        let positions = geometry
            .vertices
            .iter()
            .filter_map(|vertex| Some((vertex.id.as_str(), *points.get(vertex.point.as_str())?)))
            .collect::<HashMap<_, _>>();
        let placements = geometry
            .bodies
            .iter()
            .filter_map(|body| Some((body.id.as_str(), body.transform?)))
            .collect::<HashMap<_, _>>();

        let of_coedges = geometry.coedges.iter().filter_map(|coedge| {
            let body = *loops.get(coedge.owner_loop.as_str())?;
            Some((body, coedge.edge.as_str()))
        });
        let of_wires = geometry.shells.iter().flat_map(|shell| {
            let body = shells.get(shell.id.as_str()).copied();
            shell
                .wire_edges()
                .filter_map(move |edge| Some((body?, edge.as_str())))
        });
        let of_edges = of_coedges.chain(of_wires).flat_map(|(body, edge)| {
            edges
                .get(edge)
                .into_iter()
                .flat_map(|edge| edge.vertices())
                .map(move |vertex| (body, vertex.as_str()))
        });
        let free = geometry.shells.iter().flat_map(|shell| {
            let body = shells.get(shell.id.as_str()).copied();
            shell
                .free_vertices()
                .filter_map(move |vertex| Some((body?, vertex.as_str())))
        });
        let mut seen = HashSet::new();
        for (body, vertex) in of_edges.chain(free) {
            if !seen.insert((body, vertex)) {
                continue;
            }
            let placement = placements
                .get(body)
                .copied()
                .unwrap_or_else(Transform::identity);
            let position = positions
                .get(vertex)
                .and_then(|position| placement.apply_point(*position));
            if let (Some(position), Some(shape)) = (position, shapes.get_mut(body)) {
                shape.vertices.push(position.get());
            }
        }
        Self(shapes)
    }

    /// The shape of `bodies` together. `None` where the model does not hold
    /// one of them, or where they have no vertex.
    pub(super) fn of(&self, bodies: &[BodyId]) -> Option<StoredShape> {
        let mut all = StoredShape::default();
        for body in bodies {
            let shape = self.0.get(body.as_str())?;
            all.faces += shape.faces;
            all.vertices.extend_from_slice(&shape.vertices);
        }
        (!all.vertices.is_empty()).then_some(all)
    }
}

impl StoredShape {
    /// Whether `other` is this shape moved by `transform`, by the count of
    /// faces and the positions of the vertices.
    pub(super) fn is_moved_to(&self, other: &Self, transform: Transform) -> bool {
        if self.faces != other.faces || self.vertices.len() != other.vertices.len() {
            return false;
        }
        let Some(moved) = self
            .vertices
            .iter()
            .map(|vertex| transform.apply_point(*vertex).map(FinitePoint3::get))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        covers(&moved, &other.vertices) && covers(&other.vertices, &moved)
    }
}

/// Whether each of `points` is at one of `targets`.
fn covers(targets: &[Point3], points: &[Point3]) -> bool {
    let mut targets = targets.to_vec();
    targets.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
    points.iter().all(|point| {
        let start = targets.partition_point(|target| target.x < point.x - POSITION_TOLERANCE);
        targets[start..]
            .iter()
            .take_while(|target| target.x <= point.x + POSITION_TOLERANCE)
            .any(|target| target.vector_from(*point).norm() <= POSITION_TOLERANCE)
    })
}

#[cfg(test)]
mod tests {
    use super::{Point3, StoredShape, Transform};

    fn shape(faces: usize, vertices: &[[f64; 3]]) -> StoredShape {
        StoredShape {
            faces,
            vertices: vertices.iter().copied().map(Point3::from).collect(),
        }
    }

    #[test]
    fn a_moved_shape_has_the_same_faces_and_moved_vertices() {
        let quarter_turn = Transform::affine([
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let source = shape(1, &[[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 2.0, 0.0]]);
        let moved = [[8.0, 4.0, 0.0], [10.0, 0.0, 0.0], [10.0, 4.0, 0.0]];
        assert!(source.is_moved_to(&shape(1, &moved), quarter_turn));
        assert!(!source.is_moved_to(&shape(2, &moved), quarter_turn));
        assert!(!source.is_moved_to(&shape(1, &moved[..2]), quarter_turn));
        assert!(!source.is_moved_to(&shape(1, &moved), Transform::identity()));
        let doubled = [[8.0, 4.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        assert!(!source.is_moved_to(&shape(1, &doubled), quarter_turn));
    }
}
