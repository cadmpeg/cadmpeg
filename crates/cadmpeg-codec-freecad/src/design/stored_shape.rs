// SPDX-License-Identifier: Apache-2.0
//! The vertices and the count of faces of the stored bodies, which a stated
//! operation is compared with.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{Face, Sense};
use cadmpeg_ir::transform::Transform;

use crate::native::POSITION_TOLERANCE_MM as POSITION_TOLERANCE;

/// The position of vertex `id` in the coordinates of its body.
pub(super) fn vertex_position(records: &TopologyRecords<'_>, id: &str) -> Option<Point3> {
    let vertex = records.vertices(id)?;
    let point = records.points(vertex.point.as_str())?;
    Some(point.position().get())
}

/// The origin and outward unit normal of planar `face` in its body's coordinates.
pub(super) fn outward_plane(
    records: &TopologyRecords<'_>,
    face: &Face,
) -> Option<(Point3, UnitVector3)> {
    let surface = records.surfaces(face.surface.as_str())?;
    let shown = surface
        .geometry
        .solved()
        .and_then(SolvedSurfaceGeometry::flattened)?;
    let SolvedSurfaceGeometry::Plane(plane) = shown.as_ref() else {
        return None;
    };
    let normal = match face.sense {
        Sense::Forward => *plane.frame().axis(),
        Sense::Reversed => plane.frame().axis().negated(),
    };
    Some((plane.origin().get(), normal))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct StoredShape {
    faces: usize,
    vertices: Vec<Point3>,
}

#[derive(Debug)]
pub(super) struct StoredShapes<'a>(HashMap<&'a str, StoredShape>);

impl<'a> StoredShapes<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let mut shapes = geometry
            .bodies
            .iter()
            .map(|body| (body.id.as_str(), StoredShape::default()))
            .collect::<HashMap<_, _>>();
        let owners = geometry.body_owners();
        let faces = owners.of_faces(&geometry.faces);
        for body in faces.values() {
            if let Some(shape) = shapes.get_mut(body.as_str()) {
                shape.faces += 1;
            }
        }
        let records = TopologyRecords::new(geometry);
        let positions = geometry
            .vertices
            .iter()
            .filter_map(|vertex| {
                Some((
                    vertex.id.as_str(),
                    vertex_position(&records, vertex.id.as_str())?,
                ))
            })
            .collect::<HashMap<_, _>>();
        let placements = geometry
            .bodies
            .iter()
            .filter_map(|body| Some((body.id.as_str(), body.transform?)))
            .collect::<HashMap<_, _>>();

        let of_edges = geometry.body_edges().flat_map(|(body, edge)| {
            records
                .edges(edge.as_str())
                .into_iter()
                .flat_map(cadmpeg_ir::topology::Edge::vertices)
                .map(move |vertex| (body.as_str(), vertex.as_str()))
        });
        let free = geometry.shells.iter().flat_map(|shell| {
            let body = owners.of_shell(&shell.id).map(BodyId::as_str);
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
