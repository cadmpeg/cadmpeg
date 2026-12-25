// SPDX-License-Identifier: Apache-2.0
//! The endpoint clauses of Fillet and Chamfer edge recipes, against the faces
//! around the ends of known edges of a box.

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

/// A face at a vertex, with the edge by which its loop arrives there and the
/// edge by which it leaves.
struct Corner {
    face: i64,
    arriving: i64,
    leaving: i64,
}

fn corners(topology: &AsmHistoricalTopology, vertex: i64) -> Vec<Corner> {
    let ends_here = |edge: i64| {
        topology
            .edge_vertices
            .iter()
            .any(|row| row.edge == edge && (row.start_vertex == vertex || row.end_vertex == vertex))
    };
    topology
        .coedge_topology
        .iter()
        .filter_map(|row| {
            let next = topology
                .coedge_topology
                .iter()
                .find(|next| next.coedge == row.next)
                .expect("the next coedge of the loop");
            let face = topology
                .face_loops
                .iter()
                .find(|face| face.member_refs.contains(&row.owner_loop))
                .expect("the face of the loop")
                .owner_ref;
            (ends_here(row.edge) && ends_here(next.edge)).then_some(Corner {
                face,
                arriving: row.edge,
                leaving: next.edge,
            })
        })
        .collect()
}

/// Whether `clause` lists each face around `vertex` once, against the coedges
/// of the loops.
fn lists_fan(topology: &AsmHistoricalTopology, vertex: i64, clause: &[i64]) -> bool {
    let corners = corners(topology, vertex);
    let corner = |face: i64| corners.iter().find(|corner| corner.face == face);
    clause.len() == corners.len()
        && clause.iter().collect::<BTreeSet<_>>().len() == clause.len()
        && clause
            .iter()
            .zip(clause.iter().cycle().skip(1))
            .all(|(&face, &following)| {
                corner(face)
                    .zip(corner(following))
                    .is_some_and(|(face, following)| face.arriving == following.leaving)
            })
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
/// around one end vertex by zero-based ordinals, against their loops.
fn assert_nodes(bytes: &[u8], expected: &[[f64; 3]]) {
    let result = decode_full(bytes);
    for loss in &result.report().losses {
        let code = loss.code.to_string();
        assert!(!code.contains("edge-selection"), "{code}: {}", loss.message);
    }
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
                    .map(|ordinal| named[usize::try_from(ordinal).expect("an ordinal")])
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let [first, second] = clauses.as_slice() else {
            panic!("one clause for each end, found {clauses:?}");
        };
        let lists = |vertices: [i64; 2]| {
            lists_fan(&topology, vertices[0], first) && lists_fan(&topology, vertices[1], second)
        };
        assert!(
            lists(ends) || lists([ends[1], ends[0]]),
            "the clauses {clauses:?} of edge {edge}"
        );
    }
    assert!(open.is_empty(), "no member selects {open:?}");
}

#[test]
fn each_clause_lists_the_faces_around_one_end_against_their_loops() {
    // Three edges in one set that meet at the corner (40, 0, 10).
    assert_nodes(
        include_bytes!("../../../../corpus/f3d/fillet_three_edges_at_corner.f3d"),
        &[[20.0, 0.0, 10.0], [40.0, 15.0, 10.0], [40.0, 0.0, 5.0]],
    );
    // Three vertical edges in three sets.
    assert_nodes(
        include_bytes!("../../../../corpus/f3d/chamfer_mixed_sets.f3d"),
        &[[0.0, 0.0, 5.0], [40.0, 0.0, 5.0], [40.0, 30.0, 5.0]],
    );
}
