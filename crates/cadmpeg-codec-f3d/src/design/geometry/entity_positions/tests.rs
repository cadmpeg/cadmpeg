// SPDX-License-Identifier: Apache-2.0

use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_ir::math::Point3;

use super::EntityPositions;

const START: Point3 = Point3 {
    x: 1.0,
    y: 2.0,
    z: 3.0,
};
const END: Point3 = Point3 {
    x: 4.0,
    y: 5.0,
    z: 6.0,
};

fn edge_state() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        edges: vec![7].into(),
        vertices: vec![8, 9].into(),
        points: vec![18, 19].into(),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 5,
            owner_loop: 4,
            edge: 7,
            next: 5,
            previous: 5,
            radial_next: 5,
        }]
        .into(),
        edge_curves: vec![AsmHistoricalOptionalCarrierBinding {
            entity: 7,
            carrier: Some(17),
        }]
        .into(),
        coedge_pcurves: vec![AsmHistoricalOptionalCarrierBinding {
            entity: 5,
            carrier: Some(15),
        }]
        .into(),
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 7,
            start_vertex: 8,
            end_vertex: 9,
        }]
        .into(),
        vertex_points: vec![
            AsmHistoricalCarrierBinding {
                entity: 8,
                carrier: 18,
            },
            AsmHistoricalCarrierBinding {
                entity: 9,
                carrier: 19,
            },
        ]
        .into(),
        point_positions: vec![
            AsmHistoricalPoint {
                point: 18,
                position: START,
            },
            AsmHistoricalPoint {
                point: 19,
                position: END,
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

#[test]
fn historical_edge_positions_require_a_complete_state_chain() {
    let mut topology = edge_state();
    assert_eq!(
        EntityPositions::new(&topology).of(AsmHistoricalEntityKind::Edge, 7),
        Some(vec![START, END])
    );
    topology.point_positions.pop();
    assert_eq!(
        EntityPositions::new(&topology).of(AsmHistoricalEntityKind::Edge, 7),
        None
    );
}

#[test]
fn each_entity_on_an_edge_has_the_positions_of_its_ends() {
    let topology = edge_state();
    let positions = EntityPositions::new(&topology);
    for (kind, id, expected) in [
        (AsmHistoricalEntityKind::Coedge, 5, vec![START, END]),
        (AsmHistoricalEntityKind::Loop, 4, vec![START, END]),
        (AsmHistoricalEntityKind::Curve, 17, vec![START, END]),
        (AsmHistoricalEntityKind::Pcurve, 15, vec![START, END]),
        (AsmHistoricalEntityKind::Vertex, 9, vec![END]),
        (AsmHistoricalEntityKind::Point, 18, vec![START]),
    ] {
        assert_eq!(positions.of(kind, id), Some(expected), "{kind:?}");
        assert_eq!(positions.of(kind, 99), None, "{kind:?}");
    }
}
