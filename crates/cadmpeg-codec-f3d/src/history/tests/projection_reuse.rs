// SPDX-License-Identifier: Apache-2.0
//! Projection indexes retain ambiguity and reuse immutable snapshots.
use crate::history::face_boundaries::{collect_reference_edge_sets, face_boundary_edges};
use crate::history::topology_cache::TopologyQueryCache;
use crate::history::vertex_recipes::common_vertex;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalRelation, AsmHistoricalTopology,
};

fn boundary(vertex: i64, edge: i64) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![10].into(),
        vertices: vec![vertex].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![20],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 20,
            member_refs: vec![30],
        }]
        .into(),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 30,
            owner_loop: 20,
            edge,
            next: 30,
            previous: 30,
            radial_next: 30,
        }]
        .into(),
        edge_vertices: vec![AsmHistoricalEdge {
            edge,
            start_vertex: vertex,
            end_vertex: vertex,
        }]
        .into(),
        ..Default::default()
    }
}
#[test]
fn a_reference_face_with_a_missing_row_has_no_edge_set() {
    let face = cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#10").unwrap();
    let faces = [vec![face]];
    let complete = boundary(40, 50);
    let mut cache = TopologyQueryCache::default();
    assert_eq!(
        collect_reference_edge_sets(&faces, &complete, &mut cache),
        [vec![50]]
    );
    // A second loop of the face has no row of coedges.
    let mut partial = boundary(40, 50);
    partial.face_loops = vec![AsmHistoricalRelation {
        owner_ref: 10,
        member_refs: vec![20, 21],
    }]
    .into();
    let mut cache = TopologyQueryCache::default();
    assert_eq!(
        collect_reference_edge_sets(&faces, &partial, &mut cache),
        [Vec::<i64>::new()]
    );
}

#[test]
fn duplicate_boundary_incidence_keeps_aggregate_and_unique_query_semantics() {
    let mut topology = boundary(40, 50);
    let first_face_loop = topology.face_loops[0].clone();
    topology.face_loops.push(first_face_loop);
    let face = cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#10").unwrap();
    let mut cache = TopologyQueryCache::default();
    assert_eq!(face_boundary_edges(&[face], &topology, &mut cache), [50]);
    assert_eq!(common_vertex([[10]], &topology, &mut cache), None);
}
