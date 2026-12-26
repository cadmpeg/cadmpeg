// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalFaceSample,
    AsmHistoricalPoint, AsmHistoricalRelation, SharedHistoricalNurbsSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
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
const ANGLE: [[f64; 2]; 6] = [
    [0.0, 0.0],
    [40.0, 0.0],
    [40.0, 20.0],
    [20.0, 20.0],
    [20.0, 40.0],
    [0.0, 40.0],
];
fn plain(topology: &AsmHistoricalTopology, count: i64) -> Vec<i64> {
    let index = PlainEdges::new(topology);
    (0..count).filter(|edge| index.contains(*edge)).collect()
}
#[test]
fn the_concave_edge_of_an_angle_is_not_plain() {
    let found = plain(&prism(&ANGLE), 6);
    assert!(!found.contains(&3), "{found:?}");
    assert!(found.contains(&0), "{found:?}");
}
fn two_bodies(one: &[[f64; 2]], other: &[[f64; 2]]) -> AsmHistoricalTopology {
    const SHIFT: i64 = 1000;
    let (first, second) = (prism(one), prism(other));
    let relations =
        |own: &cadmpeg_f3d_native::history_records::SharedVec<AsmHistoricalRelation>,
         more: &cadmpeg_f3d_native::history_records::SharedVec<AsmHistoricalRelation>| {
            let more = more.iter().map(|relation| AsmHistoricalRelation {
                owner_ref: relation.owner_ref + SHIFT,
                member_refs: relation.member_refs.iter().map(|id| id + SHIFT).collect(),
            });
            own.iter().cloned().chain(more).collect::<Vec<_>>()
        };
    let bindings = |own: &cadmpeg_f3d_native::history_records::SharedVec<
        AsmHistoricalCarrierBinding,
    >,
                    more: &cadmpeg_f3d_native::history_records::SharedVec<
        AsmHistoricalCarrierBinding,
    >| {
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
fn block(left: f64, right: f64, low: f64, high: f64) -> [[f64; 2]; 4] {
    [[left, low], [right, low], [right, high], [left, high]]
}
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

#[test]
fn sorted_duplicate_vertex_points_with_missing_last_carrier_matches_unsorted() {
    let mut sorted = prism(&BLOCK);
    let mut vp = sorted.vertex_points.to_vec();
    let first_vertex = vp[0].entity;
    vp.push(AsmHistoricalCarrierBinding {
        entity: first_vertex,
        carrier: 999_999,
    });
    vp.sort_by_key(|row| row.entity);
    sorted.vertex_points = vp.into();
    assert!(sorted.vertex_points.in_key_order());

    let mut unsorted = sorted.clone();
    let mut uvp = unsorted.vertex_points.to_vec();
    let last_idx = uvp.len() - 1;
    uvp.swap(0, last_idx);
    // Keep same relative order for duplicate `first_vertex` rows while breaking key order.
    let dup_indices: Vec<usize> = uvp
        .iter()
        .enumerate()
        .filter_map(|(i, row)| (row.entity == first_vertex).then_some(i))
        .collect();
    if dup_indices.len() == 2 && uvp[dup_indices[0]].carrier == 999_999 {
        uvp.swap(dup_indices[0], dup_indices[1]);
    }
    unsorted.vertex_points = uvp.into();
    assert!(!unsorted.vertex_points.in_key_order());

    assert_eq!(plain(&sorted, 12), plain(&unsorted, 12));
    assert!(!plain(&sorted, 12).is_empty());
}
