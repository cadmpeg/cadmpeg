// SPDX-License-Identifier: Apache-2.0
use super::CompleteBodyIndex;

#[test]
fn historical_region_faces_follow_complete_ownership_hierarchy() {
    use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let topology = AsmHistoricalTopology {
        body_regions: vec![AsmHistoricalRelation {
            owner_ref: 1,
            member_refs: vec![2],
        }]
        .into(),
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3, 4],
        }]
        .into(),
        shell_faces: vec![
            AsmHistoricalRelation {
                owner_ref: 3,
                member_refs: vec![7, 5],
            },
            AsmHistoricalRelation {
                owner_ref: 4,
                member_refs: vec![6, 7],
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };

    let bodies = CompleteBodyIndex::new(&topology);
    assert_eq!(
        bodies.relation_faces(AsmHistoricalEntityKind::Body, 1),
        Some(vec![5, 6, 7])
    );
    assert_eq!(
        bodies.relation_faces(AsmHistoricalEntityKind::Region, 2),
        Some(vec![5, 6, 7])
    );
    assert_eq!(
        bodies.relation_faces(AsmHistoricalEntityKind::Shell, 3),
        Some(vec![5, 7])
    );
}

#[test]
fn an_edge_on_a_point_leaves_a_historical_body_closed() {
    use crate::history_records::{
        AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalOptionalCarrierBinding,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_ir::topology::BodyKind;

    let relation = |owner_ref, member_refs: &[i64]| {
        vec![AsmHistoricalRelation {
            owner_ref,
            member_refs: member_refs.to_vec(),
        }]
        .into()
    };
    // One face whose loop is one edge from a vertex to itself.
    let mut topology = AsmHistoricalTopology {
        bodies: vec![1].into(),
        regions: vec![2].into(),
        shells: vec![3].into(),
        faces: vec![4].into(),
        body_regions: relation(1, &[2]),
        region_shells: relation(2, &[3]),
        shell_faces: relation(3, &[4]),
        face_loops: relation(4, &[5]),
        loop_coedges: relation(5, &[6]),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 6,
            owner_loop: 5,
            edge: 7,
            next: 6,
            previous: 6,
            radial_next: 6,
        }]
        .into(),
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 7,
            start_vertex: 8,
            end_vertex: 8,
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    let kind = |topology: &AsmHistoricalTopology, carrier| {
        let mut topology = topology.clone();
        topology.edge_curves =
            vec![AsmHistoricalOptionalCarrierBinding { entity: 7, carrier }].into();
        CompleteBodyIndex::new(&topology).complete_solid_kind(1)
    };
    assert_eq!(kind(&topology, None), Some(BodyKind::Solid));
    assert_eq!(kind(&topology, Some(9)), Some(BodyKind::Sheet));
    topology.edge_vertices = vec![AsmHistoricalEdge {
        edge: 7,
        start_vertex: 8,
        end_vertex: 10,
    }]
    .into();
    assert_eq!(kind(&topology, None), Some(BodyKind::Sheet));
}
