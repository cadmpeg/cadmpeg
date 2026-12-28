// SPDX-License-Identifier: Apache-2.0
use super::FacePoints;
use cadmpeg_ir::math::Point3;

#[test]
fn historical_face_points_require_complete_boundary_topology() {
    let mut topology = crate::history_records::AsmHistoricalTopology {
        faces: vec![10].into(),
        loops: vec![11].into(),
        coedges: vec![12, 13, 14].into(),
        edges: vec![20, 21, 22].into(),
        vertices: vec![30, 31, 32].into(),
        points: vec![40, 41, 42].into(),
        face_loops: vec![crate::history_records::AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![11],
        }]
        .into(),
        loop_coedges: vec![crate::history_records::AsmHistoricalRelation {
            owner_ref: 11,
            member_refs: vec![12, 13, 14],
        }]
        .into(),
        coedge_topology: vec![
            crate::history_records::AsmHistoricalCoedge {
                coedge: 12,
                owner_loop: 11,
                edge: 20,
                next: 13,
                previous: 14,
                radial_next: 12,
            },
            crate::history_records::AsmHistoricalCoedge {
                coedge: 13,
                owner_loop: 11,
                edge: 21,
                next: 14,
                previous: 12,
                radial_next: 13,
            },
            crate::history_records::AsmHistoricalCoedge {
                coedge: 14,
                owner_loop: 11,
                edge: 22,
                next: 12,
                previous: 13,
                radial_next: 14,
            },
        ]
        .into(),
        edge_vertices: vec![
            crate::history_records::AsmHistoricalEdge {
                edge: 20,
                start_vertex: 30,
                end_vertex: 31,
            },
            crate::history_records::AsmHistoricalEdge {
                edge: 21,
                start_vertex: 31,
                end_vertex: 32,
            },
            crate::history_records::AsmHistoricalEdge {
                edge: 22,
                start_vertex: 32,
                end_vertex: 30,
            },
        ]
        .into(),
        vertex_points: vec![
            crate::history_records::AsmHistoricalCarrierBinding {
                entity: 30,
                carrier: 40,
            },
            crate::history_records::AsmHistoricalCarrierBinding {
                entity: 31,
                carrier: 41,
            },
            crate::history_records::AsmHistoricalCarrierBinding {
                entity: 32,
                carrier: 42,
            },
        ]
        .into(),
        point_positions: vec![
            crate::history_records::AsmHistoricalPoint {
                point: 40,
                position: Point3::new(0.0, 0.0, 0.0),
            },
            crate::history_records::AsmHistoricalPoint {
                point: 41,
                position: Point3::new(2.0, 0.0, 0.0),
            },
            crate::history_records::AsmHistoricalPoint {
                point: 42,
                position: Point3::new(0.0, 1.0, 0.0),
            },
        ]
        .into(),
        ..crate::history_records::AsmHistoricalTopology::default()
    };
    assert_eq!(
        FacePoints::new(&topology).complete(10),
        Some(vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ])
    );

    topology.point_positions.pop();
    assert_eq!(FacePoints::new(&topology).complete(10), None);
}

#[test]
fn historical_face_points_admit_a_boundary_of_closed_edges() {
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
        AsmHistoricalRelation,
    };

    let coedge = |coedge, owner_loop, edge| AsmHistoricalCoedge {
        coedge,
        owner_loop,
        edge,
        next: coedge,
        previous: coedge,
        radial_next: coedge,
    };
    let mut topology = crate::history_records::AsmHistoricalTopology {
        faces: vec![10].into(),
        loops: vec![11, 12].into(),
        coedges: vec![13, 14].into(),
        edges: vec![20, 21].into(),
        vertices: vec![30, 31].into(),
        points: vec![40, 41].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![11, 12],
        }]
        .into(),
        loop_coedges: vec![
            AsmHistoricalRelation {
                owner_ref: 11,
                member_refs: vec![13],
            },
            AsmHistoricalRelation {
                owner_ref: 12,
                member_refs: vec![14],
            },
        ]
        .into(),
        coedge_topology: vec![coedge(13, 11, 20), coedge(14, 12, 21)].into(),
        edge_vertices: vec![
            AsmHistoricalEdge {
                edge: 20,
                start_vertex: 30,
                end_vertex: 30,
            },
            AsmHistoricalEdge {
                edge: 21,
                start_vertex: 31,
                end_vertex: 31,
            },
        ]
        .into(),
        vertex_points: vec![
            AsmHistoricalCarrierBinding {
                entity: 30,
                carrier: 40,
            },
            AsmHistoricalCarrierBinding {
                entity: 31,
                carrier: 41,
            },
        ]
        .into(),
        point_positions: vec![
            AsmHistoricalPoint {
                point: 40,
                position: Point3::new(3.0, 0.0, 0.0),
            },
            AsmHistoricalPoint {
                point: 41,
                position: Point3::new(1.5, 0.0, 0.0),
            },
        ]
        .into(),
        ..crate::history_records::AsmHistoricalTopology::default()
    };
    assert_eq!(
        FacePoints::new(&topology).complete(10),
        Some(vec![Point3::new(3.0, 0.0, 0.0), Point3::new(1.5, 0.0, 0.0)])
    );

    topology.edge_vertices[0].end_vertex = 31;
    assert_eq!(FacePoints::new(&topology).complete(10), None);
}

#[test]
fn the_points_of_a_face_do_not_depend_on_the_order_of_the_tables() {
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
        AsmHistoricalRelation,
    };

    let coedge = |coedge, other, edge| AsmHistoricalCoedge {
        coedge,
        owner_loop: 20,
        edge,
        next: other,
        previous: other,
        radial_next: coedge,
    };
    let closed_edge = |edge, vertex| AsmHistoricalEdge {
        edge,
        start_vertex: vertex,
        end_vertex: vertex,
    };
    let vertex_point = |entity, carrier| AsmHistoricalCarrierBinding { entity, carrier };
    let expected = [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)];
    let mut topology = crate::history_records::AsmHistoricalTopology {
        faces: vec![10].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![20],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 20,
            member_refs: vec![30, 31],
        }]
        .into(),
        coedge_topology: vec![coedge(30, 31, 40), coedge(31, 30, 41)].into(),
        edge_vertices: vec![closed_edge(40, 50), closed_edge(41, 51)].into(),
        vertex_points: vec![vertex_point(50, 60), vertex_point(51, 61)].into(),
        point_positions: vec![
            AsmHistoricalPoint {
                point: 60,
                position: expected[0],
            },
            AsmHistoricalPoint {
                point: 61,
                position: expected[1],
            },
        ]
        .into(),
        ..crate::history_records::AsmHistoricalTopology::default()
    };
    for _ in 0..2 {
        let points = FacePoints::new(&topology);
        assert_eq!(points.stated(10), expected);
        assert_eq!(points.complete(10).as_deref(), Some(expected.as_slice()));
        assert!(points.stated(99).is_empty());
        assert_eq!(points.complete(99), None);
        topology.coedge_topology.reverse();
        topology.edge_vertices.reverse();
        topology.vertex_points.reverse();
        topology.point_positions.reverse();
    }
}

#[test]
fn historical_face_points_complete_rejects_duplicate_keys() {
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };

    let base = AsmHistoricalTopology {
        faces: vec![10].into(),
        loops: vec![11].into(),
        coedges: vec![12].into(),
        edges: vec![20].into(),
        vertices: vec![30].into(),
        points: vec![40].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![11],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 11,
            member_refs: vec![12],
        }]
        .into(),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 12,
            owner_loop: 11,
            edge: 20,
            next: 12,
            previous: 12,
            radial_next: 12,
        }]
        .into(),
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 20,
            start_vertex: 30,
            end_vertex: 30,
        }]
        .into(),
        vertex_points: vec![AsmHistoricalCarrierBinding {
            entity: 30,
            carrier: 40,
        }]
        .into(),
        point_positions: vec![AsmHistoricalPoint {
            point: 40,
            position: Point3::new(1.0, 2.0, 3.0),
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    assert_eq!(
        FacePoints::new(&base).complete(10),
        Some(vec![Point3::new(1.0, 2.0, 3.0)])
    );

    let mut dup_face_loops = base.clone();
    dup_face_loops.face_loops.push(AsmHistoricalRelation {
        owner_ref: 10,
        member_refs: vec![11],
    });
    assert_eq!(FacePoints::new(&dup_face_loops).complete(10), None);
    assert!(FacePoints::new(&dup_face_loops).stated(10).is_empty());
    assert_eq!(
        super::FaceBoundaries::new(&dup_face_loops)
            .stated_edges(10)
            .collect::<Vec<_>>(),
        Vec::<i64>::new()
    );

    let mut dup_loop_coedges = base.clone();
    dup_loop_coedges.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: 11,
        member_refs: vec![12],
    });
    assert_eq!(FacePoints::new(&dup_loop_coedges).complete(10), None);
    assert_eq!(
        super::FaceBoundaries::new(&dup_loop_coedges)
            .stated_edges(10)
            .collect::<Vec<_>>(),
        Vec::<i64>::new()
    );

    let mut dup_coedges = base.clone();
    dup_coedges.coedge_topology.push(AsmHistoricalCoedge {
        coedge: 12,
        owner_loop: 11,
        edge: 21,
        next: 12,
        previous: 12,
        radial_next: 12,
    });
    assert_eq!(FacePoints::new(&dup_coedges).complete(10), None);
    assert_eq!(
        super::FaceBoundaries::new(&dup_coedges)
            .stated_edges(10)
            .collect::<Vec<_>>(),
        Vec::<i64>::new()
    );

    let mut dup_edges = base.clone();
    dup_edges.edge_vertices.push(AsmHistoricalEdge {
        edge: 20,
        start_vertex: 30,
        end_vertex: 30,
    });
    assert_eq!(FacePoints::new(&dup_edges).complete(10), None);
    assert!(FacePoints::new(&dup_edges).stated(10).is_empty());

    let mut dup_vertex_points = base.clone();
    dup_vertex_points
        .vertex_points
        .push(AsmHistoricalCarrierBinding {
            entity: 30,
            carrier: 40,
        });
    assert_eq!(FacePoints::new(&dup_vertex_points).complete(10), None);

    let mut dup_positions = base;
    dup_positions.point_positions.push(AsmHistoricalPoint {
        point: 40,
        position: Point3::new(9.0, 9.0, 9.0),
    });
    assert_eq!(FacePoints::new(&dup_positions).complete(10), None);
    assert!(FacePoints::new(&dup_positions).stated(10).is_empty());
}
