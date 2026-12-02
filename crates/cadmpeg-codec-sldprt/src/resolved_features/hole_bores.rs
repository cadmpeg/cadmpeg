// SPDX-License-Identifier: Apache-2.0
//! Cylindrical bore spans witnessed by the current topology.

use std::collections::HashMap;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;

const EPS_GEOMETRY: f64 = 1.0e-9;
const EPS_AXIS_DISTANCE_SQUARED: f64 = 1.0e-12;

/// A reversed cylindrical face and the span of its boundary along its axis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BoreSpan {
    origin: Point3,
    axis: Vector3,
    radius: f64,
    depth: f64,
}

/// Read the spans once for a topology, without associating them with features.
pub(crate) fn spans(topology: &Topology) -> Vec<BoreSpan> {
    let surfaces = topology
        .surfaces
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let loops = topology
        .loops
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let coedges = topology
        .coedges
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let edges = topology
        .edges
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let vertices = topology
        .vertices
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let points = topology
        .points
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let mut result = Vec::new();
    for face in &topology.faces {
        if face.sense != Sense::Reversed {
            continue;
        }
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder)) = surfaces
            .get(&face.surface)
            .and_then(|surface| surface.geometry.solved())
        else {
            continue;
        };
        let origin = cylinder.origin().get();
        let axis = Vector3::from(*cylinder.frame().axis());
        let Some(boundary) = face.loops.boundary() else {
            continue;
        };
        let station = |id| {
            let vertex = vertices.get(id)?;
            let point = points.get(&vertex.point)?;
            let p = point.position().get();
            Some(Vector3::new(p.x - origin.x, p.y - origin.y, p.z - origin.z).dot(axis))
        };
        let mut limits: Option<(f64, f64)> = None;
        let mut include = |id| {
            let value = station(id)?;
            limits = Some(match limits {
                Some((minimum, maximum)) => (minimum.min(value), maximum.max(value)),
                None => (value, value),
            });
            Some(())
        };
        let complete = boundary.iter().try_for_each(|id| {
            let ring = loops.get(id)?;
            for coedge_id in ring.coedges() {
                let coedge = coedges.get(coedge_id)?;
                let edge = edges.get(&coedge.edge)?;
                include(edge.start()?)?;
                include(edge.end()?)?;
            }
            for vertex in ring.vertices() {
                include(vertex)?;
            }
            Some(())
        });
        if complete.is_none() {
            continue;
        }
        let Some((minimum, maximum)) = limits else {
            continue;
        };
        let depth = maximum - minimum;
        if depth.is_finite() && depth > 0.0 {
            result.push(BoreSpan {
                origin,
                axis,
                radius: cylinder.radius().get(),
                depth,
            });
        }
    }
    result
}

/// The unique diameter and depth common to all supplied placement axes.
pub(crate) fn common(spans: &[BoreSpan], axes: &[(Point3, Vector3)]) -> Option<(f64, f64)> {
    let mut axes = axes.iter();
    let first = axes.next()?;
    let candidates = |(origin, axis): &(Point3, Vector3)| {
        let mut values = spans
            .iter()
            .filter_map(|span| {
                let delta = Vector3::new(
                    origin.x - span.origin.x,
                    origin.y - span.origin.y,
                    origin.z - span.origin.z,
                );
                let cross = delta.cross(span.axis);
                let distance = cross.dot(cross);
                (span.axis.dot(*axis).abs() >= 1.0 - EPS_GEOMETRY
                    && distance <= EPS_AXIS_DISTANCE_SQUARED)
                    .then_some((span.radius, span.depth))
            })
            .collect::<Vec<_>>();
        values.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        values.dedup_by(|a, b| {
            (a.0 - b.0).abs() <= EPS_GEOMETRY && (a.1 - b.1).abs() <= EPS_GEOMETRY
        });
        values
    };
    let mut shared = candidates(first);
    for axis in axes {
        let values = candidates(axis);
        shared.retain(|candidate| {
            values.iter().any(|other| {
                (candidate.0 - other.0).abs() <= EPS_GEOMETRY
                    && (candidate.1 - other.1).abs() <= EPS_GEOMETRY
            })
        });
    }
    let [(radius, depth)] = shared.as_slice() else {
        return None;
    };
    Some((2.0 * radius, *depth))
}

#[cfg(test)]
mod tests {
    use super::{common, BoreSpan};
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn common_bore_requires_one_shared_size_on_every_axis() {
        let bore = |x, radius, depth| BoreSpan {
            origin: Point3::new(x, 0.0, 3.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            radius,
            depth,
        };
        let axes = [
            (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)),
            (Point3::new(10.0, 0.0, 0.0), Vector3::new(0.0, 0.0, -1.0)),
        ];
        let spans = [
            bore(0.0, 2.0, 8.0),
            bore(10.0, 2.0, 8.0),
            bore(10.0, 3.0, 4.0),
        ];
        assert_eq!(common(&spans, &axes), Some((4.0, 8.0)));
        assert_eq!(common(&spans[..1], &axes), None);
        assert_eq!(common(&spans, &axes[1..]), None);
        assert_eq!(common(&spans, &[]), None);
    }
    #[test]
    fn spans_require_complete_cylindrical_face_boundaries() {
        use super::spans;
        use cadmpeg_ir::document::Topology;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
        use cadmpeg_ir::ids::{
            CoedgeId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
        };
        use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Sense, Vertex};
        let surface = Surface {
            id: SurfaceId::mint("test:model:entity#surface").expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .unwrap(),
            )),
            source_object: None,
        };
        let face = Face {
            id: FaceId::mint("test:model:entity#face").expect("identity grammar"),
            shell: ShellId::mint("test:model:entity#shell").expect("identity grammar"),
            surface: surface.id.clone(),
            sense: Sense::Reversed,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![LoopId::mint(
                "test:model:entity#loop",
            )
            .expect("identity grammar")]),
            name: None,
            color: None,
            tolerance: None,
        };
        let loop_ = Loop {
            id: LoopId::mint("test:model:entity#loop").expect("identity grammar"),
            face: face.id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![CoedgeId::mint("test:model:entity#coedge").expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        };
        let coedge = Coedge {
            id: CoedgeId::mint("test:model:entity#coedge").expect("identity grammar"),
            owner_loop: loop_.id.clone(),
            edge: EdgeId::mint("test:model:entity#edge").expect("identity grammar"),
            radial_next: CoedgeId::mint("test:model:entity#coedge").expect("identity grammar"),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        };
        let edge = Edge {
            id: EdgeId::mint("test:model:entity#edge").expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:entity#start").expect("identity grammar"),
                VertexId::mint("test:model:entity#end").expect("identity grammar"),
            )),
            tolerance: None,
        };
        let vertices = [
            Vertex {
                id: VertexId::mint("test:model:entity#start").expect("identity grammar"),
                point: PointId::mint("test:model:entity#start-point").expect("identity grammar"),
                tolerance: None,
            },
            Vertex {
                id: VertexId::mint("test:model:entity#end").expect("identity grammar"),
                point: PointId::mint("test:model:entity#end-point").expect("identity grammar"),
                tolerance: None,
            },
        ];
        let points = [
            Point::new(
                PointId::mint("test:model:entity#start-point").expect("identity grammar"),
                cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                PointId::mint("test:model:entity#end-point").expect("identity grammar"),
                cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(2.0, 0.0, -10.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ];

        let mut topology = Topology {
            surfaces: vec![surface],
            faces: vec![face],
            loops: vec![loop_],
            coedges: vec![coedge],
            edges: vec![edge],
            vertices: vertices.into(),
            points: points.into(),
            ..Topology::default()
        };
        let axis = [(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0))];
        assert_eq!(common(&spans(&topology), &axis), Some((4.0, 10.0)));
        let ends = topology.edges[0].ends.take();
        assert!(spans(&topology).is_empty());
        topology.edges[0].ends = ends;
        topology.faces[0].sense = Sense::Forward;
        assert!(spans(&topology).is_empty());
    }
}
