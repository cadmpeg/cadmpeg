// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalFaceSample,
    AsmHistoricalPoint, AsmHistoricalRelation, SharedHistoricalNurbsSurface,
};
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};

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
        faces: (0..faces.len()).map(id).collect(),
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

/// `one` and `other` as two bodies of one state that share no row and no
/// surface.
fn two_bodies(one: &[[f64; 2]], other: &[[f64; 2]]) -> AsmHistoricalTopology {
    const SHIFT: i64 = 1000;
    let (first, second) = (prism(one), prism(other));
    let relations =
        |own: &crate::history_records::SharedVec<AsmHistoricalRelation>,
         more: &crate::history_records::SharedVec<AsmHistoricalRelation>| {
            let more = more.iter().map(|relation| AsmHistoricalRelation {
                owner_ref: relation.owner_ref + SHIFT,
                member_refs: relation.member_refs.iter().map(|id| id + SHIFT).collect(),
            });
            own.iter().cloned().chain(more).collect::<Vec<_>>()
        };
    let bindings =
        |own: &crate::history_records::SharedVec<AsmHistoricalCarrierBinding>,
         more: &crate::history_records::SharedVec<AsmHistoricalCarrierBinding>| {
            let more = more.iter().map(|binding| AsmHistoricalCarrierBinding {
                entity: binding.entity + SHIFT,
                carrier: binding.carrier + SHIFT,
            });
            own.iter().cloned().chain(more).collect::<Vec<_>>()
        };
    let mut coedges = first.coedge_topology.to_vec();
    coedges.extend(second.coedge_topology.iter().cloned().map(|mut coedge| {
        coedge.owner_loop += SHIFT;
        coedge.edge += SHIFT;
        coedge
    }));
    let mut samples = first.face_samples.to_vec();
    samples.extend(second.face_samples.iter().cloned().map(|mut sample| {
        sample.face += SHIFT;
        sample
    }));
    let mut edges = first.edge_vertices.to_vec();
    edges.extend(second.edge_vertices.iter().cloned().map(|mut edge| {
        edge.edge += SHIFT;
        edge.start_vertex += SHIFT;
        edge.end_vertex += SHIFT;
        edge
    }));
    let mut points = first.point_positions.to_vec();
    points.extend(second.point_positions.iter().cloned().map(|mut held| {
        held.point += SHIFT;
        held
    }));
    let more_faces = second.faces.iter().map(|face| face + SHIFT);
    AsmHistoricalTopology {
        faces: first.faces.iter().copied().chain(more_faces).collect(),
        coedge_topology: coedges.into(),
        face_loops: relations(&first.face_loops, &second.face_loops).into(),
        shell_faces: relations(&first.shell_faces, &second.shell_faces).into(),
        face_samples: samples.into(),
        face_surfaces: bindings(&first.face_surfaces, &second.face_surfaces).into(),
        edge_vertices: edges.into(),
        vertex_points: bindings(&first.vertex_points, &second.vertex_points).into(),
        point_positions: points.into(),
        ..AsmHistoricalTopology::default()
    }
}

/// The outline of a block from `left` to `right` between the heights `low` and
/// `high`.
fn block(left: f64, right: f64, low: f64, high: f64) -> [[f64; 2]; 4] {
    [[left, low], [right, low], [right, high], [left, high]]
}

/// A slot through a block of 40 mm x 30 mm x 10 mm leaves two bodies. The top,
/// the bottom, the front and the back of each lie in the planes of the other
/// body, on surfaces of their own, and do not touch it. Every edge of a block
/// has one of these four faces.
#[test]
fn an_edge_of_a_block_that_a_slot_cuts_in_two_is_not_plain() {
    let cut = two_bodies(&block(0.0, 15.0, 0.0, 10.0), &block(25.0, 40.0, 0.0, 10.0));
    assert!(plain(&cut, 12).is_empty());
}

/// The edges 0 and 1 are at the bottom of the first block, 2 and 3 at its top.
#[test]
fn a_face_in_the_plane_of_another_body_makes_its_own_edges_not_plain() {
    let first = block(0.0, 15.0, 0.0, 10.0);
    let beside = |low, high| two_bodies(&first, &block(25.0, 40.0, low, high));
    assert_eq!(plain(&beside(0.0, 12.0), 4), [2, 3]);
    assert_eq!(plain(&beside(-5.0, 10.0), 4), [0, 1]);
    assert_eq!(plain(&beside(-5.0, 12.0), 4), [0, 1, 2, 3]);
    // The bottom of the second block looks against the top of the first.
    assert_eq!(plain(&beside(10.0, 20.0), 4), [0, 1]);
}

/// The top of the far block rises by 4e-5 of its width: its normal is parallel
/// to the top of the first block within the tolerance, and its first corner is
/// in that plane. The distance of the two planes from a point near the first
/// block differs by 0.04 mm.
#[test]
fn a_far_face_with_a_normal_in_tolerance_shares_the_plane() {
    let far = [
        [1000.0, 5.0],
        [1040.0, 5.0],
        [1040.0, 10.0],
        [1000.0, 10.0016],
    ];
    let state = two_bodies(&block(0.0, 15.0, 0.0, 10.0), &far);
    assert_eq!(plain(&state, 4), [0, 1]);
}

/// A face of another body whose surface is not read can lie in the plane of any
/// face.
#[test]
fn no_edge_is_plain_beside_a_face_of_an_unread_surface() {
    let first = block(0.0, 15.0, 0.0, 10.0);
    let mut state = two_bodies(&first, &block(25.0, 40.0, -5.0, 12.0));
    assert_eq!(plain(&state, 4), [0, 1, 2, 3]);
    // Face 1002 is the top of the second block.
    state.face_samples = state
        .face_samples
        .iter()
        .filter(|sample| sample.face != 1002)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    assert!(plain(&state, 4).is_empty());
}

/// A spline surface of degree one in both directions with the pole pairs `rows`
/// and the knots `knots` across them.
fn spline(rows: &[[[f64; 3]; 2]], knots: &[f64]) -> HistoricalFaceSurface {
    let rows = rows
        .iter()
        .map(|pair| pair.map(Point3::from).to_vec())
        .collect();
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, knots.to_vec(), false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .unwrap();
    HistoricalFaceSurface::Nurbs(SharedHistoricalNurbsSurface(std::sync::Arc::new(surface)))
}

const ONE_SPAN: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// A block with the spline face 99 of another body.
fn block_beside(surface: HistoricalFaceSurface) -> AsmHistoricalTopology {
    let mut topology = prism(&BLOCK);
    topology.faces.push(99);
    let mut samples = topology.face_samples.to_vec();
    samples.push(AsmHistoricalFaceSample {
        face: 99,
        surface,
        reversed: false,
    });
    topology.face_samples = samples.into();
    topology
}

/// The top of the block is at z = 10. The second surface leaves that plane in
/// its second span.
#[test]
fn an_edge_of_a_face_in_the_plane_of_a_flat_spline_face_is_not_plain() {
    let low = [[60.0, 0.0, 10.0], [60.0, 30.0, 10.0]];
    let far = [[80.0, 0.0, 10.0], [80.0, 30.0, 10.0]];
    let risen = [[90.0, 0.0, 15.0], [90.0, 30.0, 15.0]];
    let flat = block_beside(spline(&[low, far], &ONE_SPAN));
    assert_eq!(plain(&flat, 4), [0, 1]);
    let flat_part = block_beside(spline(&[low, far, risen], &[0.0, 0.0, 1.0, 2.0, 2.0]));
    assert_eq!(plain(&flat_part, 4), [0, 1]);
}

#[test]
fn a_spline_face_with_one_pole_off_the_plane_leaves_the_edges_plain() {
    let low = [[60.0, 0.0, 10.0], [60.0, 30.0, 10.0]];
    let bent = [[80.0, 0.0, 10.0], [80.0, 30.0, 11.0]];
    let state = block_beside(spline(&[low, bent], &ONE_SPAN));
    assert_eq!(plain(&state, 4), [0, 1, 2, 3]);
}

/// Each other face of the block has an edge on its top.
#[test]
fn an_edge_of_a_support_face_that_is_a_flat_spline_is_not_plain() {
    let mut topology = prism(&BLOCK);
    let mut samples = topology.face_samples.to_vec();
    samples[2].surface = spline(
        &[
            [[40.0, 0.0, 10.0], [40.0, 30.0, 10.0]],
            [[0.0, 0.0, 10.0], [0.0, 30.0, 10.0]],
        ],
        &ONE_SPAN,
    );
    topology.face_samples = samples.into();
    assert!(plain(&topology, 4).is_empty());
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
