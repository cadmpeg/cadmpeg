// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Fillet and a Chamfer on known edges of a box. The
//! recipe of each member names its edge as one face-recipe node.

use std::collections::BTreeSet;

use cadmpeg_ir::math::Point3;

use crate::history::body_closures::stable_ref;
use crate::history_records::AsmHistoricalTopology;
use crate::test_support::design_facts::source_histories;
use crate::test_support::native_fixture::{decode_full, f3d_native};

/// Millimetres between the midpoint of an edge and its position in the design.
const POSITION_TOLERANCE: f64 = 1.0e-6;

/// The edges that bound `face`.
fn boundary(topology: &AsmHistoricalTopology, face: i64) -> BTreeSet<i64> {
    let loops = topology
        .face_loops
        .iter()
        .filter(|row| row.owner_ref == face)
        .flat_map(|row| row.member_refs.iter().copied())
        .collect::<BTreeSet<_>>();
    topology
        .coedge_topology
        .iter()
        .filter(|row| loops.contains(&row.owner_loop))
        .map(|row| row.edge)
        .collect()
}

/// The faces with an edge that ends at `vertex`.
fn faces_at(topology: &AsmHistoricalTopology, vertex: i64) -> BTreeSet<i64> {
    let edges = topology
        .edge_vertices
        .iter()
        .filter(|row| row.start_vertex == vertex || row.end_vertex == vertex)
        .map(|row| row.edge)
        .collect::<BTreeSet<_>>();
    topology
        .faces
        .iter()
        .copied()
        .filter(|&face| !boundary(topology, face).is_disjoint(&edges))
        .collect()
}

fn position(topology: &AsmHistoricalTopology, vertex: i64) -> Point3 {
    let point = topology
        .vertex_points
        .iter()
        .find(|row| row.entity == vertex)
        .expect("the point of the vertex")
        .carrier;
    topology
        .point_positions
        .iter()
        .find(|row| row.point == point)
        .expect("the position of the point")
        .position
}

/// Checks that the edges of the treatment in `bytes` have the midpoints
/// `expected`, and that the recipe of each member names its edge: operands
/// zero and one are the faces of the edge, and each clause lists the faces
/// around one end vertex by zero-based ordinals.
fn assert_nodes(bytes: &[u8], expected: &[[f64; 3]]) {
    let result = decode_full(bytes);
    let native = f3d_native(result.ir());
    let histories = source_histories(bytes);
    let mut open = expected.to_vec();
    for operand in &native.design_edge_operands {
        let scope = native
            .design_parameter_scopes
            .iter()
            .find(|scope| scope.record_index == operand.scope_record_index)
            .expect("the scope of the operand");
        let input = scope.previous_history_state_id().expect("the input state");
        let topology = histories
            .iter()
            .find_map(|history| {
                let state = history
                    .states()
                    .iter()
                    .find(|state| state.state_id == input)?;
                history.topology(state)
            })
            .expect("the input topology");
        let edge = operand.resolved_edge_slot.expect("the edge of the member");
        let ends = topology
            .edge_vertices
            .iter()
            .find(|row| row.edge == edge)
            .map(|row| [row.start_vertex, row.end_vertex])
            .expect("the end vertices of the edge");
        let [start, end] = ends.map(|vertex| position(&topology, vertex));
        let middle = [
            f64::midpoint(start.x, end.x),
            f64::midpoint(start.y, end.y),
            f64::midpoint(start.z, end.z),
        ];
        let found = open
            .iter()
            .position(|want| {
                want.iter()
                    .zip(middle)
                    .all(|(want, have)| (want - have).abs() <= POSITION_TOLERANCE)
            })
            .unwrap_or_else(|| panic!("an edge at {middle:?} is not in {open:?}"));
        open.swap_remove(found);

        let named = operand
            .recipe_references
            .iter()
            .map(|reference| match reference.candidate_faces.as_slice() {
                [face] => stable_ref(face.as_str()).expect("the slot of the face"),
                faces => panic!("one face for each operand, found {faces:?}"),
            })
            .collect::<Vec<_>>();
        for &face in &named[..2] {
            assert!(boundary(&topology, face).contains(&edge));
        }
        let structure = operand.recipe_structure.as_ref().expect("the recipe");
        let clauses = structure
            .sides
            .iter()
            .map(|side| {
                std::iter::once(side.header_value)
                    .chain(side.scalars.iter().copied())
                    .map(|ordinal| named[usize::try_from(ordinal).unwrap()])
                    .collect()
            })
            .collect::<BTreeSet<BTreeSet<_>>>();
        let fans = ends
            .into_iter()
            .map(|vertex| faces_at(&topology, vertex))
            .collect::<BTreeSet<_>>();
        assert_eq!(clauses, fans);
    }
    assert!(open.is_empty(), "no member selects {open:?}");
}

#[test]
fn each_member_names_the_faces_of_its_edge_and_around_its_end_vertices() {
    // Three edges in one set that meet at the corner (40, 0, 10).
    assert_nodes(
        include_bytes!("../../../../corpus/f3d/fillet_three_edges_at_corner.f3d"),
        &[[20.0, 0.0, 10.0], [40.0, 15.0, 10.0], [40.0, 0.0, 5.0]],
    );
    // Three vertical edges in three sets.
    assert_nodes(
        include_bytes!("../../../../corpus/f3d/chamfer_three_sets.f3d"),
        &[[0.0, 0.0, 5.0], [40.0, 0.0, 5.0], [40.0, 30.0, 5.0]],
    );
}
