// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalFaceSample,
    AsmHistoricalPoint, AsmHistoricalRelation,
};
use cadmpeg_ir::geometry::analytic::CylinderSurface;

/// A prism along y: the faces between the corners of an outline in the xz
/// plane, in the order that keeps the material on the left of a walk seen
/// against +y, and its two end faces. Side face `i` runs from corner `i` to
/// the next one, and edge `i` stands on corner `i`.
fn prism(outline: &[[f64; 2]]) -> AsmHistoricalTopology {
    const DEPTH: f64 = 30.0;
    let count = outline.len();
    let id = |index: usize| i64::try_from(index).unwrap();
    let next = |index: usize| (index + 1) % count;
    let [upright, near, far] = [0, count, 2 * count].map(|first| move |i: usize| id(first + i));
    let mut points = Vec::new();
    for y in [0.0, DEPTH] {
        points.extend(outline.iter().map(|[x, z]| Point3::new(*x, y, *z)));
    }
    let edge = |edge, start: usize, end: usize| AsmHistoricalEdge {
        edge,
        start_vertex: id(start),
        end_vertex: id(end),
    };
    let mut edges = Vec::new();
    let mut faces = Vec::new();
    let mut surfaces = Vec::new();
    for i in 0..count {
        edges.push(edge(upright(i), i, count + i));
        edges.push(edge(near(i), i, next(i)));
        edges.push(edge(far(i), count + i, count + next(i)));
        faces.push(vec![upright(i), near(i), upright(next(i)), far(i)]);
        let [[x0, z0], [x1, z1]] = [outline[i], outline[next(i)]];
        let normal = Vector3::new(z1 - z0, 0.0, x0 - x1).unit().unwrap();
        surfaces.push((points[i], normal));
    }
    for (first, end, y) in [(0, near(0), -1.0), (count, far(0), 1.0)] {
        faces.push((end..end + id(count)).collect());
        surfaces.push((points[first], Vector3::new(0.0, y, 0.0)));
    }
    let coedges = faces.iter().enumerate().flat_map(|(face, own)| {
        own.iter().map(move |edge| AsmHistoricalCoedge {
            coedge: 0,
            owner_loop: id(face),
            edge: *edge,
            next: 0,
            previous: 0,
            radial_next: 0,
        })
    });
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let held = (0..points.len()).map(id);
    AsmHistoricalTopology {
        coedge_topology: coedges.collect::<Vec<_>>().into(),
        face_loops: (0..faces.len())
            .map(|face| relation(id(face), vec![id(face)]))
            .collect::<Vec<_>>()
            .into(),
        shell_faces: vec![relation(0, (0..faces.len()).map(id).collect())].into(),
        face_samples: surfaces
            .into_iter()
            .enumerate()
            .map(|(face, (origin, outward))| sample(id(face), origin, outward, face % 2 == 1))
            .collect::<Vec<_>>()
            .into(),
        face_surfaces: (0..faces.len())
            .map(|face| AsmHistoricalCarrierBinding {
                entity: id(face),
                carrier: 500 + id(face),
            })
            .collect::<Vec<_>>()
            .into(),
        edge_vertices: edges.into(),
        vertex_points: held
            .map(|entity| AsmHistoricalCarrierBinding {
                entity,
                carrier: entity,
            })
            .collect::<Vec<_>>()
            .into(),
        point_positions: points
            .into_iter()
            .enumerate()
            .map(|(point, position)| AsmHistoricalPoint {
                point: id(point),
                position,
            })
            .collect::<Vec<_>>()
            .into(),
        ..AsmHistoricalTopology::default()
    }
}

/// A plane face whose surface looks against the outward normal where it is
/// `reversed`.
fn sample(face: i64, origin: Point3, outward: Vector3, reversed: bool) -> AsmHistoricalFaceSample {
    let normal = outward.scale(if reversed { -1.0 } else { 1.0 });
    let along = if outward.y.abs() > 0.5 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    AsmHistoricalFaceSample {
        face,
        surface: HistoricalFaceSurface::Plane(
            PlaneSurface::try_new(origin, normal, along).unwrap(),
        ),
        reversed,
    }
}

const BLOCK: [[f64; 2]; 4] = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [0.0, 10.0]];

/// The outline of an L whose inner corner is corner 3.
const ANGLE: [[f64; 2]; 6] = [
    [0.0, 0.0],
    [40.0, 0.0],
    [40.0, 20.0],
    [20.0, 20.0],
    [20.0, 40.0],
    [0.0, 40.0],
];

/// The edges 0 to `count` that are plain in `topology`.
fn plain(topology: &AsmHistoricalTopology, count: i64) -> Vec<i64> {
    let index = PlainEdges::new(topology);
    (0..count).filter(|edge| index.contains(*edge)).collect()
}

#[test]
fn every_edge_of_a_block_is_plain() {
    assert_eq!(plain(&prism(&BLOCK), 12), (0..12).collect::<Vec<_>>());
}

#[test]
fn the_edges_of_a_wedge_are_plain_at_acute_and_obtuse_angles() {
    let wedge = [[0.0, 0.0], [40.0, 0.0], [55.0, 26.0]];
    assert_eq!(plain(&prism(&wedge), 9), (0..9).collect::<Vec<_>>());
}

/// The faces at the inner corner reach in front of each other. The two faces
/// beside them that end at the outer corners 2 and 4 stay behind.
#[test]
fn the_concave_edge_of_an_angle_is_not_plain() {
    let found = plain(&prism(&ANGLE), 6);
    assert!(!found.contains(&3), "{found:?}");
    assert!(found.contains(&0), "{found:?}");
}

/// The parts of a split face share its surface.
#[test]
fn an_edge_of_a_face_that_shares_its_surface_is_not_plain() {
    let mut topology = prism(&BLOCK);
    let mut surfaces = topology.face_surfaces.iter().cloned().collect::<Vec<_>>();
    // Face 2 is the top; the edges 2 and 3 stand on its corners.
    surfaces.push(AsmHistoricalCarrierBinding {
        entity: 99,
        carrier: surfaces[2].carrier,
    });
    topology.face_surfaces = surfaces.into();
    assert_eq!(plain(&topology, 4), [0, 1]);
}

/// The parts of a split face meet at an edge between parallel planes, also
/// where each part has a surface of its own.
#[test]
fn an_edge_of_a_face_that_continues_in_its_plane_is_not_plain() {
    let split = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [20.0, 10.0],
        [0.0, 10.0],
    ];
    assert_eq!(plain(&prism(&split), 5), [0, 1]);
}

/// A boundary edge on a curved face can leave the hull of its ends.
#[test]
fn an_edge_of_a_face_beside_a_curved_face_is_not_plain() {
    let mut topology = prism(&BLOCK);
    let mut samples = topology.face_samples.iter().cloned().collect::<Vec<_>>();
    samples[3].surface = HistoricalFaceSurface::Cylinder(
        CylinderSurface::try_new(
            Point3::new(5.0, 0.0, 5.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        )
        .unwrap(),
    );
    topology.face_samples = samples.into();
    assert!(plain(&topology, 12).is_empty());
}

/// The face sense of an open shell names no outside.
#[test]
fn an_edge_of_an_open_shell_is_not_plain() {
    let mut topology = prism(&BLOCK);
    let near = i64::try_from(BLOCK.len()).unwrap();
    topology.coedge_topology = topology
        .coedge_topology
        .iter()
        .filter(|coedge| coedge.owner_loop != near)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    topology.shell_faces = vec![AsmHistoricalRelation {
        owner_ref: 0,
        member_refs: (0..=near + 1).filter(|face| *face != near).collect(),
    }]
    .into();
    assert!(plain(&topology, 12).is_empty());
    topology = prism(&BLOCK);
    topology.shell_faces = Vec::new().into();
    assert!(plain(&topology, 12).is_empty());
}
