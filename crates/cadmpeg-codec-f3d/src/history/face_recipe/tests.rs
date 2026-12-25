// SPDX-License-Identifier: Apache-2.0
use super::{fan_matches, FaceRecipeIndex};
use crate::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::records::topology::face::{DesignFaceOperand, DesignFaceRecipeNode};
use crate::test_support::history::four_face_bounded_operand;
use crate::test_support::history::tetrahedron_topology;
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;

mod feature_side;
mod own_name;
mod profile_cap;

#[test]
fn bounded_face_nodes_resolve_the_complete_referenced_boundary() {
    let topology = tetrahedron_topology();
    let operand = four_face_bounded_operand();
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), Some(100));
    assert!(operand.preceding_candidate_faces.is_empty());
    assert!(operand.candidate_faces.is_empty());
}

fn topology_with_four_face_edge() -> AsmHistoricalTopology {
    let mut topology = tetrahedron_topology();
    topology.edges.push(16);
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge: 16,
        start_vertex: 1,
        end_vertex: 4,
    });
    for face in [104, 105] {
        add_two_edge_face(&mut topology, face, [13, 16]);
    }
    topology
}

fn set_node_fans(operand: &mut DesignFaceOperand, index: usize, fans: [&[i32]; 2]) {
    let node = &mut operand.recipe_nodes[index];
    let structure = node.recipe_structure.as_ref().unwrap();
    let mut fields = vec![structure.root, -1, structure.prelude[0], -1, 2, -1];
    for fan in fans {
        fields.push(i32::try_from(fan.len()).unwrap());
        for &ordinal in fan {
            fields.extend([ordinal, -1]);
        }
        fields.extend([0, 0, -1]);
    }
    node.recipe_structure = crate::test_support::with_decode_context(|ctx| {
        crate::design::decode::operands::recipe_structure::face_recipe_structure(ctx, &fields)
            .unwrap()
    });
    node.program = vec![-1, -1, 2];
    node.program.extend(fields);
    operand.recipe_program = vec![0, -1, i32::try_from(operand.recipe_nodes.len()).unwrap()];
    for node in &operand.recipe_nodes {
        operand.recipe_program.extend_from_slice(&node.program);
    }
}

#[test]
fn bounded_face_nodes_use_the_clause_to_cross_a_four_face_edge() {
    let index = FaceRecipeIndex::new(&topology_with_four_face_edge());
    let mut operand = four_face_bounded_operand();
    for ordinal in [4, 5] {
        let mut reference = operand.recipe_references[0].clone();
        reference.selector_offset = ordinal;
        reference.token_offset = ordinal;
        reference.design_reference = i64::try_from(ordinal).unwrap();
        reference.design_reference_offset = ordinal;
        reference.candidate_faces = vec![crate::ids::brep_face_id(
            100 + i64::try_from(ordinal).unwrap(),
        )];
        operand.recipe_references.push(reference);
    }
    set_node_fans(&mut operand, 0, [&[0, 1, 4, 5, 3], &[0, 1, 2]]);
    set_node_fans(&mut operand, 2, [&[0, 2, 3], &[0, 1, 4, 5, 3]]);
    assert_eq!(index.resolve(&operand), Some(100));
    assert_eq!(index.resolve_loop(&operand), Some(100));
    operand.recipe_references[1]
        .candidate_faces
        .push(crate::ids::brep_face_id(104));
    operand.recipe_references[3]
        .candidate_faces
        .push(crate::ids::brep_face_id(105));
    set_node_fans(&mut operand, 0, [&[0, 1, 1, 3, 3], &[0, 1, 2]]);
    set_node_fans(&mut operand, 2, [&[0, 2, 3], &[0, 1, 1, 3, 3]]);
    assert_eq!(index.resolve(&operand), Some(100));
    for invalid in [&[0, 1, 4, 3, 5][..], &[0, 1, 4, 3], &[0, 1, 4, 4, 3]] {
        set_node_fans(&mut operand, 0, [invalid, &[0, 1, 2]]);
        assert_eq!(index.resolve(&operand), None);
        assert_eq!(index.resolve_loop(&operand), None);
    }
}

/// Face 100 gains an inner loop whose one closed edge 20, at vertex 5, it
/// shares with face 104.
fn topology_with_inner_loop() -> AsmHistoricalTopology {
    let mut topology = tetrahedron_topology();
    topology.faces.push(104);
    topology.edges.push(20);
    topology.vertices.push(5);
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge: 20,
        start_vertex: 5,
        end_vertex: 5,
    });
    topology.face_loops[0].member_refs.push(300);
    topology.face_loops.push(AsmHistoricalRelation {
        owner_ref: 104,
        member_refs: vec![301],
    });
    for (loop_, coedge, radial_next) in [(300, 2000, 2001), (301, 2001, 2000)] {
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: vec![coedge],
        });
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge,
            owner_loop: loop_,
            edge: 20,
            next: coedge,
            previous: coedge,
            radial_next,
        });
    }
    topology
}

#[test]
fn bounded_face_nodes_resolve_a_complete_loop_of_a_face_with_an_inner_loop() {
    let topology = topology_with_inner_loop();
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    assert_eq!(index.resolve(&operand), None);
    assert_eq!(index.resolve_loop(&operand), Some(100));
    operand.recipe_nodes.truncate(2);
    operand.recipe_program[2] = 2;
    assert_eq!(index.resolve_loop(&operand), None);
}

/// Add operand 4 for face 104 and a node for the closed edge between faces
/// 100 and 104. The node has one endpoint clause with the fan `fan`.
fn add_closed_edge_node(operand: &mut DesignFaceOperand, fan: [i32; 2]) {
    let mut reference = operand.recipe_references[3].clone();
    reference.selector_offset = 4;
    reference.token_offset = 4;
    reference.design_reference = 4;
    reference.design_reference_offset = 4;
    reference.candidate_faces = vec![crate::ids::brep_face_id(104)];
    operand.recipe_references.push(reference);
    let fields = vec![0, -1, 4, -1, 1, -1, 2, fan[0], -1, fan[1], -1, 0, 0, -1];
    let structure = crate::test_support::with_decode_context(|ctx| {
        crate::design::decode::operands::recipe_structure::face_recipe_structure(ctx, &fields)
            .unwrap()
            .unwrap()
    });
    assert_eq!(structure.sides.len(), 1);
    let mut program = vec![-1, -1, 2];
    program.extend(fields);
    operand.recipe_program[2] = 4;
    operand.recipe_program.extend(&program);
    operand.recipe_nodes.push(DesignFaceRecipeNode {
        byte_offset: 0,
        end_byte_offset: 12,
        program,
        recipe_structure: Some(structure),
    });
}

#[test]
fn a_one_clause_node_binds_a_closed_edge_by_the_fan_at_its_one_vertex() {
    let index = FaceRecipeIndex::new(&topology_with_inner_loop());
    let mut operand = four_face_bounded_operand();
    add_closed_edge_node(&mut operand, [4, 0]);
    assert_eq!(operand.recipe_program[2], 4);
    assert_eq!(
        operand
            .recipe_nodes
            .iter()
            .map(|node| node.recipe_structure.as_ref().unwrap().prelude[1])
            .collect::<Vec<_>>(),
        [2, 2, 2, 1]
    );
    assert_eq!(index.resolve(&operand), Some(100));
    let mut operand = four_face_bounded_operand();
    add_closed_edge_node(&mut operand, [4, 1]);
    assert_eq!(index.resolve(&operand), None);
}

#[test]
fn a_one_clause_node_refuses_a_closed_edge_whose_vertex_meets_another_edge() {
    let mut operand = four_face_bounded_operand();
    add_closed_edge_node(&mut operand, [4, 0]);
    let mut topology = topology_with_inner_loop();
    topology.edges.push(21);
    topology.vertices.push(6);
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge: 21,
        start_vertex: 5,
        end_vertex: 6,
    });
    let index = FaceRecipeIndex::new(&topology);
    assert!(!index.edge_faces.contains_key(&21));
    assert_eq!(index.closed_edge_fan(20, 5), None);
    assert_eq!(index.resolve(&operand), None);
}

/// Add face `face` with one loop of the two edges `edges`.
fn add_two_edge_face(topology: &mut AsmHistoricalTopology, face: i64, edges: [i64; 2]) {
    let loop_ = face + 100;
    let first = face * 10;
    topology.faces.push(face);
    topology.face_loops.push(AsmHistoricalRelation {
        owner_ref: face,
        member_refs: vec![loop_],
    });
    topology.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: loop_,
        member_refs: vec![first, first + 1],
    });
    for (coedge, edge, other) in [(first, edges[0], first + 1), (first + 1, edges[1], first)] {
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge,
            owner_loop: loop_,
            edge,
            next: other,
            previous: other,
            radial_next: 0,
        });
    }
}

fn add_edge(topology: &mut AsmHistoricalTopology, edge: i64, vertices: [i64; 2]) {
    topology.edges.push(edge);
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge,
        start_vertex: vertices[0],
        end_vertex: vertices[1],
    });
}

fn singleton_lanes() -> Vec<BTreeSet<i64>> {
    (100..=107).map(|face| BTreeSet::from([face])).collect()
}

/// Whether the corner walk at `vertex` from edge 10 and face 100 matches
/// `ordinals` in their stored order, without the vertex shape gates.
fn corner_walk_without_gates(index: &FaceRecipeIndex, vertex: i64, ordinals: &[i32]) -> bool {
    let corners = &index.corners[&vertex];
    let mut incidence = super::FastMap::<_, Vec<_>>::default();
    for (position, corner) in corners.iter().enumerate() {
        for &edge in &corner.edges {
            incidence.entry(edge).or_default().push(position);
        }
    }
    let lanes = singleton_lanes();
    let pattern: Vec<_> = ordinals
        .iter()
        .map(|&ordinal| &lanes[usize::try_from(ordinal).unwrap()])
        .collect();
    super::corner_walk_matches(10, 100, corners, &incidence, &pattern)
}

#[test]
fn a_branching_fan_refuses_a_second_four_use_edge() {
    let mut topology = topology_with_four_face_edge();
    add_edge(&mut topology, 17, [1, 4]);
    add_two_edge_face(&mut topology, 106, [16, 17]);
    add_two_edge_face(&mut topology, 107, [17, 16]);
    let index = FaceRecipeIndex::new(&topology);
    let ordinals = [0, 3, 4, 6, 7, 5, 1];
    assert!(corner_walk_without_gates(&index, 1, &ordinals));
    assert!(!index.branching_fan_matches(10, 1, 100, &ordinals, &singleton_lanes()));
}

#[test]
fn a_branching_fan_refuses_a_three_use_edge() {
    let mut topology = topology_with_four_face_edge();
    add_edge(&mut topology, 17, [1, 4]);
    add_two_edge_face(&mut topology, 106, [16, 17]);
    let index = FaceRecipeIndex::new(&topology);
    for ordinals in [[0, 3, 4, 6, 5, 1], [0, 3, 5, 6, 4, 1]] {
        assert!(!index.branching_fan_matches(10, 1, 100, &ordinals, &singleton_lanes()));
    }
}

#[test]
fn a_branching_fan_refuses_an_edge_without_a_corner_at_its_vertex() {
    let mut topology = topology_with_four_face_edge();
    let ordinals = [0, 1, 4, 5, 3];
    let index = FaceRecipeIndex::new(&topology);
    assert!(index.branching_fan_matches(10, 1, 100, &ordinals, &singleton_lanes()));
    add_edge(&mut topology, 18, [1, 9]);
    let index = FaceRecipeIndex::new(&topology);
    assert!(!index.branching_fan_matches(10, 1, 100, &ordinals, &singleton_lanes()));
}

#[test]
fn a_counted_recipe_numbers_its_prefix_operands_once_for_all_nodes() {
    let operand = four_face_bounded_operand();
    assert_eq!(operand.recipe_nodes.len(), 3);
    let numberings = crate::records::topology::face::count_prefix_numberings(|| {
        assert!(FaceRecipeIndex::counted(&operand).is_some());
    });
    assert_eq!(numberings, 1);
}

#[test]
fn a_candidate_face_without_a_complete_boundary_vetoes_the_group() {
    let mut topology = tetrahedron_topology();
    topology.faces.push(104);
    topology.face_loops.push(AsmHistoricalRelation {
        owner_ref: 104,
        member_refs: vec![204],
    });
    let mut operand = four_face_bounded_operand();
    operand.recipe_references[0]
        .candidate_faces
        .push(crate::ids::brep_face_id(104));
    let index = FaceRecipeIndex::new(&topology);
    assert!(!index.boundaries.contains_key(&104));
    assert_eq!(index.resolve(&operand), Some(100));
    let mut recipe = index.prepare(&operand, super::Lanes::Any).unwrap();
    recipe.candidates.insert(104);
    assert_eq!(index.resolve_prepared_boundary(&recipe, false), None);
}

#[test]
fn a_one_clause_closed_edge_leaves_the_loop_recipe_unresolved() {
    let index = FaceRecipeIndex::new(&topology_with_inner_loop());
    let mut operand = four_face_bounded_operand();
    add_closed_edge_node(&mut operand, [4, 0]);
    let node = operand.recipe_nodes.pop().unwrap();
    operand.recipe_program = vec![0, -1, 1];
    operand.recipe_program.extend_from_slice(&node.program);
    operand.recipe_nodes = vec![node];
    let structure = operand.recipe_nodes[0].recipe_structure.as_ref().unwrap();
    assert_eq!(structure.prelude[1], 1);
    assert!(structure.has_valid_boundary_edge_ordinals(&operand.recipe_references));
    assert!(operand.resolved_face_slots.is_empty());
    assert_eq!(operand.group_record_index(), Some(20));
    let mut lanes: Vec<_> = (100..=104).map(|face| BTreeSet::from([face])).collect();
    assert!(index.node_matches(structure, 20, &lanes, super::ClauseDirection::Either));
    assert_eq!(index.resolve_loop(&operand), None);

    let mut topology = topology_with_inner_loop();
    topology.faces.retain(|face| *face != 104);
    let other = topology.face_loops.pop().unwrap();
    topology.face_loops[0].member_refs.extend(other.member_refs);
    operand.recipe_references[4].candidate_faces = vec![crate::ids::brep_face_id(100)];
    lanes[4] = lanes[0].clone();
    let index = FaceRecipeIndex::new(&topology);
    assert_eq!(index.edge_faces[&20], [100, 100]);
    assert!(index.node_matches(structure, 20, &lanes, super::ClauseDirection::Either));
    assert_eq!(index.resolve_loop(&operand), None);
}

#[test]
fn a_one_clause_node_does_not_bind_an_open_edge() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    let mut operand = four_face_bounded_operand();
    let structure = operand.recipe_nodes[0].recipe_structure.as_mut().unwrap();
    structure.sides.truncate(1);
    assert_eq!(index.resolve(&operand), None);
}

#[test]
fn bounded_face_loop_proof_requires_one_face_across_all_candidate_lanes() {
    let mut topology = tetrahedron_topology();
    let mut other = topology.clone();
    for face in &mut other.faces {
        *face += 1000;
    }
    for edge in &mut other.edge_vertices {
        edge.edge += 1000;
        edge.start_vertex += 1000;
        edge.end_vertex += 1000;
    }
    for row in other.face_loops.iter_mut().chain(&mut other.loop_coedges) {
        row.owner_ref += 1000;
        for member in &mut row.member_refs {
            *member += 1000;
        }
    }
    for row in &mut other.coedge_topology {
        row.coedge += 1000;
        row.owner_loop += 1000;
        row.edge += 1000;
        row.next += 1000;
        row.previous += 1000;
    }
    topology.faces.extend(other.faces);
    topology.edge_vertices.extend(other.edge_vertices);
    topology.face_loops.extend(other.face_loops);
    topology.loop_coedges.extend(other.loop_coedges);
    topology.coedge_topology.extend(other.coedge_topology);
    let mut operand = four_face_bounded_operand();
    for (ordinal, reference) in operand.recipe_references.iter_mut().enumerate() {
        reference.candidate_faces.push(crate::ids::brep_face_id(
            1100 + i64::try_from(ordinal).unwrap(),
        ));
    }
    assert_eq!(FaceRecipeIndex::new(&topology).resolve_loop(&operand), None);
}

#[test]
fn bounded_face_nodes_keep_grouped_reference_ordinals() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    let mut additional = operand.recipe_references[0].clone();
    additional.design_reference = 999;
    additional.candidate_faces.clear();
    operand.recipe_references.insert(1, additional);
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), Some(100));
}

#[test]
fn bounded_face_nodes_join_a_packed_token_reference_to_the_preceding_operand() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    let mut packed = operand.recipe_references[0].clone();
    packed.selector_offset = 10;
    packed.token_offset = 14;
    packed.design_reference = 999;
    operand.recipe_references.insert(1, packed);
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), Some(100));
}

#[test]
fn a_negative_design_reference_adds_no_face_to_its_lane() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    let every_face: Vec<_> = [100, 101, 102, 103]
        .into_iter()
        .map(crate::ids::brep_face_id)
        .collect();
    let mut references = Vec::new();
    for reference in &operand.recipe_references {
        let mut changed = reference.clone();
        changed.design_reference = -5;
        changed.candidate_faces.clone_from(&every_face);
        references.extend([reference.clone(), changed]);
    }
    operand.recipe_references = references;
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), Some(100));
}

#[test]
fn a_leading_packed_token_reference_resolves_no_face() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    operand.recipe_references[0].token_offset = operand.recipe_references[0].selector_offset + 4;
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
}

#[test]
fn bounded_face_nodes_require_every_distinct_boundary_edge_and_fan() {
    let topology = tetrahedron_topology();
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    operand.recipe_nodes[2] = operand.recipe_nodes[0].clone();
    assert_eq!(index.resolve(&operand), None);
    let mut operand = four_face_bounded_operand();
    operand.recipe_nodes[0]
        .recipe_structure
        .as_mut()
        .unwrap()
        .sides[0]
        .scalars[0] = 2;
    assert_eq!(index.resolve(&operand), None);
    let mut operand = four_face_bounded_operand();
    operand.recipe_nodes[0].recipe_structure = None;
    assert_eq!(index.resolve(&operand), None);
    let mut operand = four_face_bounded_operand();
    operand.recipe_program[2] = 4;
    assert_eq!(index.resolve(&operand), None);
}

#[test]
fn boundary_lookup_accepts_unordered_rows_but_rejects_repeated_keys() {
    let mut topology = tetrahedron_topology();
    topology.face_loops.reverse();
    topology.loop_coedges.reverse();
    let operand = four_face_bounded_operand();
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), Some(100));

    topology.loop_coedges.reverse();
    let first_loop = topology.loop_coedges[0].clone();
    topology.loop_coedges.insert(0, first_loop);
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
}

#[test]
fn bounded_face_nodes_require_unique_topology_rows_and_candidate_faces() {
    let mut topology = tetrahedron_topology();
    let first_edge = topology.edge_vertices[0].clone();
    topology.edge_vertices.push(first_edge);
    assert_eq!(
        FaceRecipeIndex::new(&topology).resolve(&four_face_bounded_operand()),
        None
    );
    let mut topology = tetrahedron_topology();
    let first_face_loop = topology.face_loops[0].clone();
    topology.face_loops.push(first_face_loop);
    assert_eq!(
        FaceRecipeIndex::new(&topology).resolve(&four_face_bounded_operand()),
        None
    );
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    operand.recipe_references[0].candidate_faces.clear();
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
}

#[test]
fn endpoint_fans_retain_multiplicity_and_cyclic_adjacency() {
    let lanes: Vec<BTreeSet<_>> = (10..14).map(|face| BTreeSet::from([face])).collect();
    assert!(fan_matches(&[0, 1, 2, 3], &[12, 13, 10, 11], &lanes));
    assert!(fan_matches(&[0, 1, 2, 3], &[13, 12, 11, 10], &lanes));
    assert!(!fan_matches(&[0, 1, 2, 3], &[10, 12, 11, 13], &lanes));
    assert!(!fan_matches(&[0, 0, 2, 3], &[10, 11, 12, 13], &lanes));
    assert!(!fan_matches(&[0, 1, 2], &[10, 11, 12, 13], &lanes));
}

#[test]
fn delete_face_selection_retains_native_group_until_every_member_has_boundary_proof() {
    use crate::design::face_resolve::FaceSelection;
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:test:scope#10",
        crate::records::feature::scope::DesignFeatureKind::DeleteFace,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.feature_ordinal_offset = draft.paired_byte_offset - 76;
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.previous_history_state_id_offset = Some(draft.feature_ordinal_offset + 30);
        })
        .unwrap();
    let group: crate::records::topology::construction::DesignConstructionOperandGroup =
        json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:group#20", "scope_record_index": 10, "scope_reference_ordinal": 0,
            "record_index": 20, "byte_offset": 0, "class_tag": "338", "role": 0,
            "members": [21], "member_offsets": [0], "frame": {
                "member_count_offset": 0, "opaque_index": 1, "opaque_index_offset": 18,
                "opaque_scalar": 0.0, "opaque_scalar_offset": 22, "variant": false
            }, "role_offset": 0, "paired_class_tag": "261", "paired_byte_offset": 0
        }))
        .unwrap();
    let native = FaceSelection::Native(group.id.clone());
    let mut selection = native.clone();
    let mut operand = four_face_bounded_operand();
    operand.candidate_faces = vec![crate::ids::brep_face_id(101)];
    operand.preceding_candidate_faces = operand.candidate_faces.clone();
    super::super::selection::bind_face_selection(
        &mut selection,
        &scope,
        std::slice::from_ref(&group),
        std::slice::from_ref(&operand),
        &[101],
    );
    assert_eq!(selection, native);
    operand.resolved_face_slots = FaceRecipeIndex::new(&tetrahedron_topology())
        .resolve(&operand)
        .into_iter()
        .collect();
    super::super::selection::bind_face_selection(
        &mut selection,
        &scope,
        std::slice::from_ref(&group),
        std::slice::from_ref(&operand),
        &[101],
    );
    let feature = crate::record_ids::neutral_feature_id(&scope);
    let expected =
        crate::ids::history_input_face_id(&crate::ids::feature_input_prefix(&feature, 1), 100);
    assert!(
        matches!(selection, FaceSelection::Historical { faces, .. } if faces.as_slice() == [expected])
    );
}

#[test]
fn bounded_face_nodes_select_by_incidence_across_both_pair_lanes() {
    let mut operand = four_face_bounded_operand();
    operand.recipe_references.swap(0, 1);
    let remap = |value| match value {
        0 => 1,
        1 => 0,
        other => other,
    };
    for node in &mut operand.recipe_nodes {
        let node = node.recipe_structure.as_mut().unwrap();
        node.root = remap(node.root);
        node.prelude[0] = remap(node.prelude[0]);
        for side in &mut node.sides {
            side.header_value = remap(side.header_value);
            for scalar in &mut side.scalars {
                *scalar = remap(*scalar);
            }
        }
    }
    assert_eq!(
        FaceRecipeIndex::new(&tetrahedron_topology()).resolve(&operand),
        Some(100)
    );
}

/// Three faces of two edges each between two vertices.
fn two_edge_loops() -> AsmHistoricalTopology {
    let mut topology = tetrahedron_topology();
    topology.faces = vec![100, 101, 102].into();
    topology.edge_vertices.truncate(3);
    for edge in &mut topology.edge_vertices {
        edge.start_vertex = 1;
        edge.end_vertex = 2;
    }
    topology.face_loops.truncate(3);
    topology.loop_coedges.truncate(3);
    topology.coedge_topology.clear();
    for (ordinal, edges) in [[10, 11], [11, 12], [12, 10]].into_iter().enumerate() {
        let loop_ = &mut topology.loop_coedges[ordinal];
        loop_.member_refs.truncate(2);
        for (index, edge) in edges.into_iter().enumerate() {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge: loop_.member_refs[index],
                owner_loop: loop_.owner_ref,
                edge,
                next: loop_.member_refs[1 - index],
                previous: loop_.member_refs[1 - index],
                radial_next: 0,
            });
        }
    }
    topology
}

#[test]
fn bounded_face_nodes_bind_two_edge_loops_with_two_shared_vertices() {
    let topology = two_edge_loops();
    let mut operand = four_face_bounded_operand();
    operand.recipe_program[2] = 2;
    operand.recipe_nodes.truncate(2);
    for (index, node) in operand.recipe_nodes.iter_mut().enumerate() {
        let node = node.recipe_structure.as_mut().unwrap();
        node.root = 0;
        node.prelude[0] = i32::try_from(index + 1).unwrap();
        for side in &mut node.sides {
            side.header_value = 0;
            side.scalars = vec![1, 2];
        }
    }
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), Some(100));
}

#[test]
fn edge_clauses_match_two_edge_loops_in_either_direction() {
    let index = FaceRecipeIndex::new(&two_edge_loops());
    let lanes = [100, 101, 102].map(|face| BTreeSet::from([face]));
    let mut operand = four_face_bounded_operand();
    let node = operand.recipe_nodes[0].recipe_structure.as_mut().unwrap();
    node.root = 0;
    node.prelude[0] = 1;
    for scalars in [vec![1, 2], vec![2, 1]] {
        for side in &mut node.sides {
            side.header_value = 0;
            side.scalars.clone_from(&scalars);
        }
        assert_eq!(index.node_edges(node, &lanes, &[10, 11, 12]), vec![11]);
    }
}

/// The index of the faces of `loops`, a `(face, edges of its one loop)` list,
/// over the `(edge, start vertex, end vertex)` list `edges`.
fn index_of_loops(edges: &[(i64, i64, i64)], loops: &[(i64, &[i64])]) -> FaceRecipeIndex {
    let mut topology = AsmHistoricalTopology::default();
    for &(edge, start_vertex, end_vertex) in edges {
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge,
            start_vertex,
            end_vertex,
        });
    }
    for &(face, edges) in loops {
        let loop_ = face * 10;
        let coedges = (loop_ * 10..).take(edges.len()).collect::<Vec<_>>();
        topology.faces.push(face);
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![loop_],
        });
        for (&coedge, &edge) in coedges.iter().zip(edges) {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: loop_,
                edge,
                next: 0,
                previous: 0,
                radial_next: 0,
            });
        }
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: coedges,
        });
    }
    FaceRecipeIndex::new(&topology)
}

/// The edges of `edges` that endpoint clauses `clauses` bind between the
/// faces 100 and 101, which are prefix operands zero and one.
fn clause_edges(index: &FaceRecipeIndex, clauses: &[&[i32]], edges: &[i64]) -> Vec<i64> {
    let node = crate::records::topology::face::DesignFaceRecipeStructure {
        root: 0,
        prelude: [1, i32::try_from(clauses.len()).unwrap()],
        sides: clauses
            .iter()
            .map(
                |clause| crate::records::topology::edge_recipe::DesignTopologyRecipeSide {
                    header_value: clause[0],
                    scalars: clause[1..].to_vec(),
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                },
            )
            .collect(),
        postlude_value: None,
    };
    let lanes = [100, 101].map(|face| BTreeSet::from([face]));
    index.node_edges(&node, &lanes, edges)
}

#[test]
fn a_one_clause_fan_counts_a_face_twice_where_its_seam_meets_the_closed_edge() {
    // Face 100 is a cylinder with the seam 2 between the circles 1 and 3.
    let index = index_of_loops(
        &[(1, 5, 5), (2, 5, 6), (3, 6, 6)],
        &[(100, &[1, 2, 3, 2]), (101, &[1]), (102, &[3])],
    );
    for clause in [[0, 1, 0], [1, 0, 0], [0, 0, 1]] {
        assert_eq!(clause_edges(&index, &[&clause], &[1, 2, 3]), vec![1]);
    }
    for clause in [&[0, 1][..], &[0, 1, 1], &[0, 1, 0, 0]] {
        assert_eq!(
            clause_edges(&index, &[clause], &[1, 2, 3]),
            Vec::<i64>::new()
        );
    }
}

#[test]
fn a_loop_can_run_along_an_edge_and_back() {
    // The edges 1 and 2 bound face 101. Edge 3 starts at one of their
    // vertices and ends inside face 100, which uses it twice in succession.
    let index = index_of_loops(
        &[(1, 5, 6), (2, 6, 5), (3, 6, 7)],
        &[(100, &[1, 3, 3, 2]), (101, &[2, 1])],
    );
    assert_eq!(
        clause_edges(&index, &[&[0, 1, 0], &[0, 1]], &[1, 2]),
        vec![1, 2]
    );
    assert_eq!(
        clause_edges(&index, &[&[0, 1], &[0, 1]], &[1, 2]),
        Vec::<i64>::new()
    );
}

#[test]
fn a_one_clause_node_leaves_the_bounded_face_member_unresolved() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    let structure = operand.recipe_nodes[0].recipe_structure.as_mut().unwrap();
    structure.prelude[1] = 1;
    structure.sides.truncate(1);
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
}

/// Face 100 owns both coedges of closed edge 20 in a one-edge loop.
#[test]
fn counted_shell_program_binds_a_one_clause_closed_edge_loop() {
    let mut topology = topology_with_inner_loop();
    topology.faces.retain(|face| *face != 104);
    let other = topology.face_loops.pop().unwrap();
    topology.face_loops[0].member_refs.extend(other.member_refs);
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    add_closed_edge_node(&mut operand, [4, 0]);
    operand.recipe_references[4].candidate_faces = vec![crate::ids::brep_face_id(100)];
    let node = operand.recipe_nodes.pop().unwrap();
    operand.recipe_program = vec![0, -1, 1];
    operand.recipe_program.extend_from_slice(&node.program);
    operand.recipe_nodes = vec![node];
    let recipe = index.prepare(&operand, super::Lanes::Any).unwrap();
    assert_eq!(recipe.nodes[0].prelude[1], 1);
    assert_eq!(recipe.candidates, BTreeSet::from([100]));
    assert!(index.node_matches(
        recipe.nodes[0],
        20,
        &recipe.lanes,
        super::ClauseDirection::Either
    ));
    assert_eq!(
        index
            .resolve_loop_program(
                &operand,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        Some(100)
    );
    assert!(super::bind_operation_operand(
        &mut operand,
        &crate::records::feature::scope::DesignFeatureKind::Shell,
        &topology,
        &mut super::SnapshotCache::default(),
    )
    .is_none());
    assert_eq!(operand.resolved_face_slots, [100]);
}

#[test]
fn counted_shell_program_binds_aliased_neighbor_faces() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    let mut operand = four_face_bounded_operand();
    let neighbors = vec![crate::ids::brep_face_id(101), crate::ids::brep_face_id(102)];
    operand.recipe_references[1].candidate_faces = neighbors.clone();
    operand.recipe_references[2].candidate_faces = neighbors;
    assert_eq!(index.resolve_loop(&operand), None);
    assert_eq!(
        index
            .resolve_loop_program(
                &operand,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        Some(100)
    );
}

#[test]
fn offset_faces_assigns_aliased_nodes_to_a_complete_input_boundary() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    let neighbors = vec![crate::ids::brep_face_id(101), crate::ids::brep_face_id(102)];
    operand.recipe_references[1].candidate_faces = neighbors.clone();
    operand.recipe_references[2].candidate_faces = neighbors;
    assert_eq!(FaceRecipeIndex::new(&topology).resolve(&operand), None);
    assert!(super::bind_operation_operand(
        &mut operand,
        &crate::records::feature::scope::DesignFeatureKind::OffsetFaces,
        &topology,
        &mut super::SnapshotCache::default(),
    )
    .is_none());
    assert_eq!(operand.resolved_face_slots, [100]);
}

#[test]
fn offset_faces_does_not_select_a_boundary_with_an_uncovered_edge() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    operand.recipe_nodes[1] = operand.recipe_nodes[0].clone();
    operand.recipe_program = [0, -1, 3]
        .into_iter()
        .chain(
            operand
                .recipe_nodes
                .iter()
                .flat_map(|node| node.program.iter().copied()),
        )
        .collect();
    assert!(super::bind_operation_operand(
        &mut operand,
        &crate::records::feature::scope::DesignFeatureKind::OffsetFaces,
        &topology,
        &mut super::SnapshotCache::default(),
    )
    .is_none());
    assert!(operand.resolved_face_slots.is_empty());
}

#[test]
fn offset_faces_keeps_multiple_complete_boundary_assignments_unresolved() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    for reference in &mut operand.recipe_references {
        reference.candidate_faces = (100..104).map(crate::ids::brep_face_id).collect();
    }
    assert!(super::bind_operation_operand(
        &mut operand,
        &crate::records::feature::scope::DesignFeatureKind::OffsetFaces,
        &topology,
        &mut super::SnapshotCache::default(),
    )
    .is_none());
    assert!(operand.resolved_face_slots.is_empty());
}

#[test]
fn counted_shell_program_reports_work_exhaustion() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    assert!(index
        .resolve_loop_program(
            &four_face_bounded_operand(),
            &cadmpeg_core::decode::WorkBudget::new(0)
        )
        .is_err());
}

#[test]
fn a_complete_profile_boundary_can_name_one_prior_feature() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    for reference in &mut operand.recipe_references {
        reference.design_reference = -5;
    }
    operand.unreferenced_candidate_faces = vec![crate::ids::brep_face_id(101)];
    let index = FaceRecipeIndex::new(&topology);
    assert_eq!(index.resolve(&operand), None);
    assert_eq!(index.resolve_prior_feature(&operand), Some(100));
    operand.recipe_references[0].design_reference = -6;
    assert_eq!(index.resolve_prior_feature(&operand), None);
}

#[test]
fn prior_feature_references_require_every_boundary_node() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    for reference in &mut operand.recipe_references {
        reference.design_reference = -5;
    }
    operand.recipe_nodes.pop();
    assert_eq!(
        FaceRecipeIndex::new(&topology).resolve_prior_feature(&operand),
        None
    );
}

#[test]
fn prior_feature_references_require_bound_face_lanes() {
    let topology = tetrahedron_topology();
    let mut operand = four_face_bounded_operand();
    for reference in &mut operand.recipe_references {
        reference.design_reference = -5;
    }
    operand.recipe_references[0].candidate_faces.clear();
    assert_eq!(
        FaceRecipeIndex::new(&topology).resolve_prior_feature(&operand),
        None
    );
}

#[test]
fn only_a_counted_bounded_face_recipe_reads_the_index() {
    let topology = tetrahedron_topology();
    let index = FaceRecipeIndex::new(&topology);
    let operand = four_face_bounded_operand();
    assert!(FaceRecipeIndex::reads(&operand));
    assert_eq!(index.resolve(&operand), Some(100));
    let mut uncounted = operand.clone();
    uncounted.recipe_nodes.pop();
    let mut unstructured = operand.clone();
    unstructured.recipe_nodes[0].recipe_structure = None;
    let mut other_kind = operand;
    other_kind.recipe_kind = crate::records::recipes::ConstructionRecipeKind::Face;
    for operand in [uncounted, unstructured, other_kind] {
        assert!(!FaceRecipeIndex::reads(&operand));
        assert_eq!(index.resolve(&operand), None);
        assert_eq!(index.resolve_loop(&operand), None);
        assert_eq!(index.resolve_prior_feature(&operand), None);
    }
}

/// Add a second tetrahedron, faces 110 to 113, with the shape of faces 100 to
/// 103.
fn twin_tetrahedra() -> AsmHistoricalTopology {
    let mut topology = tetrahedron_topology();
    let twin = tetrahedron_topology();
    topology
        .faces
        .extend(twin.faces.iter().map(|face| face + 10));
    topology
        .edges
        .extend(twin.edges.iter().map(|edge| edge + 10));
    topology
        .vertices
        .extend(twin.vertices.iter().map(|vertex| vertex + 10));
    topology
        .edge_vertices
        .extend(twin.edge_vertices.iter().map(|edge| AsmHistoricalEdge {
            edge: edge.edge + 10,
            start_vertex: edge.start_vertex + 10,
            end_vertex: edge.end_vertex + 10,
        }));
    topology
        .face_loops
        .extend(twin.face_loops.iter().map(|relation| {
            AsmHistoricalRelation {
                owner_ref: relation.owner_ref + 10,
                member_refs: relation
                    .member_refs
                    .iter()
                    .map(|loop_| loop_ + 10)
                    .collect(),
            }
        }));
    topology
        .loop_coedges
        .extend(twin.loop_coedges.iter().map(|relation| {
            AsmHistoricalRelation {
                owner_ref: relation.owner_ref + 10,
                member_refs: relation
                    .member_refs
                    .iter()
                    .map(|coedge| coedge + 1000)
                    .collect(),
            }
        }));
    topology
        .coedge_topology
        .extend(
            twin.coedge_topology
                .iter()
                .map(|coedge| AsmHistoricalCoedge {
                    coedge: coedge.coedge + 1000,
                    owner_loop: coedge.owner_loop + 10,
                    edge: coedge.edge + 10,
                    next: coedge.next + 1000,
                    previous: coedge.previous + 1000,
                    radial_next: 0,
                }),
        );
    topology
}

/// Let the first Design reference of each operand also name the twin face,
/// and add a second Design reference of the operand that names `second`.
fn name_twins(operand: &mut DesignFaceOperand, second: impl Fn(i64) -> Vec<i64>) {
    let mut seconds = Vec::new();
    for (ordinal, reference) in (0..).zip(&mut operand.recipe_references) {
        reference
            .candidate_faces
            .push(crate::ids::brep_face_id(110 + ordinal));
        let mut other = reference.clone();
        other.design_reference = 10 + ordinal;
        other.candidate_faces = second(ordinal)
            .into_iter()
            .map(crate::ids::brep_face_id)
            .collect();
        seconds.push(other);
    }
    operand.recipe_references.extend(seconds);
}

#[test]
fn every_name_selects_the_one_complete_boundary_whose_faces_carry_all_references() {
    let topology = twin_tetrahedra();
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    name_twins(&mut operand, |ordinal| vec![100 + ordinal]);
    assert_eq!(index.resolve(&operand), None);
    assert_eq!(index.complete_boundaries(&operand), Some(vec![100, 110]));
    assert_eq!(index.resolve_every_name(&operand), Some(100));

    let mut both = four_face_bounded_operand();
    name_twins(&mut both, |ordinal| vec![100 + ordinal, 110 + ordinal]);
    assert_eq!(index.complete_boundaries(&both), Some(vec![100, 110]));
    assert_eq!(index.resolve_every_name(&both), None);

    let unique = four_face_bounded_operand();
    assert_eq!(index.complete_boundaries(&unique), Some(vec![100]));
    assert_eq!(index.resolve_every_name(&unique), None);
}

#[test]
fn a_sketch_source_that_every_name_selects_is_marked() {
    use crate::history::sketch_derivations::{resolve_face_source, SketchDerivationCaches};
    use crate::history_records::AsmHistoricalPersistentSubentityTag;
    let source = |operand: &mut DesignFaceOperand| {
        let mut topology = twin_tetrahedra();
        for reference in &operand.recipe_references {
            for face in &reference.candidate_faces {
                topology
                    .persistent_subentity_tags
                    .push(AsmHistoricalPersistentSubentityTag {
                        entity_kind:
                            crate::records::topology::body_recipe::AsmHistoricalEntityKind::Face,
                        entity_ref: crate::history::body_closures::stable_ref(face.as_str())
                            .unwrap(),
                        selector: reference.selector,
                        token: reference.token.clone().into(),
                        token_integer: reference.token_integer,
                        discriminator: reference.discriminator,
                        design_references: vec![reference.design_reference].into(),
                        ordinal: 0,
                    });
            }
        }
        resolve_face_source(
            operand,
            1,
            &topology,
            &mut SketchDerivationCaches::default(),
        )
        .unwrap()
        .map(|face| (face.slot, face.every_name))
    };
    let mut twins = four_face_bounded_operand();
    name_twins(&mut twins, |ordinal| vec![100 + ordinal]);
    assert_eq!(source(&mut twins), Some((100, true)));
    assert_eq!(source(&mut four_face_bounded_operand()), Some((100, false)));
}

#[test]
fn boundary_program_binds_aliased_neighbor_faces_and_vetoes_incomplete_candidate() {
    let topology = tetrahedron_topology();
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    let neighbors = vec![crate::ids::brep_face_id(101), crate::ids::brep_face_id(102)];
    operand.recipe_references[1].candidate_faces = neighbors.clone();
    operand.recipe_references[2].candidate_faces = neighbors;
    assert_eq!(index.resolve(&operand), None);
    let budget = cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK);
    assert_eq!(
        index.resolve_boundary_program(&operand, &budget).unwrap(),
        Some(100)
    );
    assert!(index
        .resolve_boundary_program(&operand, &cadmpeg_core::decode::WorkBudget::new(0))
        .is_err());

    // A candidate face without a complete boundary vetoes the whole binding.
    let mut incomplete = topology;
    incomplete.faces.push(199);
    let incomplete_index = FaceRecipeIndex::new(&incomplete);
    let mut recipe = incomplete_index
        .prepare(&operand, super::Lanes::Any)
        .unwrap();
    recipe.candidates.insert(199);
    assert_eq!(
        incomplete_index
            .resolve_program(
                &recipe,
                false,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        None
    );
}

#[test]
fn boundary_program_rejects_ambiguous_twin_faces() {
    let topology = twin_tetrahedra();
    let index = FaceRecipeIndex::new(&topology);
    let mut operand = four_face_bounded_operand();
    for (ordinal, reference) in (0..).zip(&mut operand.recipe_references) {
        reference
            .candidate_faces
            .push(crate::ids::brep_face_id(110 + ordinal));
    }
    assert_eq!(
        index
            .resolve_boundary_program(
                &operand,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        None
    );
}

fn edge_ref(ordinal: u64, edge: i64) -> crate::records::dimensions::DesignRecipeReference {
    crate::records::dimensions::DesignRecipeReference {
        selector: 1,
        selector_offset: ordinal,
        token: format!("edge{ordinal}"),
        token_integer: 0,
        discriminator: 0,
        token_offset: ordinal,
        design_reference: i64::try_from(ordinal).unwrap(),
        design_reference_offset: ordinal,
        candidate_faces: Vec::new(),
        alternate_selector_faces: Vec::new(),
        candidate_edges: vec![
            cadmpeg_ir::ids::EdgeId::mint(format!("f3d:brep:entity#{edge}")).unwrap(),
        ],
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }
}

fn mixed_edge_pair_operand(edge_10_ref: i64, edge_12_ref: i64) -> DesignFaceOperand {
    let mut operand = four_face_bounded_operand();
    operand.recipe_references.push(edge_ref(4, edge_10_ref));
    operand.recipe_references.push(edge_ref(5, edge_12_ref));
    let mut program = vec![0, -1, 3];
    // EdgePair node for edge 10 (lane 4) between faces 0 and 1, with explicit edge back-ref 4 on each side.
    program.extend([4, -1, 2, 0, -1, 1, -1, 2, -1]);
    for fan in [[0, 1, 3], [0, 1, 2]] {
        program.extend([
            3, fan[0], -1, fan[1], -1, fan[2], -1, 1, 4, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1,
            -1,
        ]);
    }
    // Pair node between faces 0 and 2.
    program.extend([-1, -1, 2, 0, -1, 2, -1, 2, -1]);
    for fan in [[0, 1, 2], [0, 2, 3]] {
        program.extend([3, fan[0], -1, fan[1], -1, fan[2], -1, 0, 0, -1]);
    }
    // Bare edge back-ref node for edge 12 (lane 5).
    program.extend([5, -1, 0, 0, -1]);
    operand.recipe_program = program;
    operand.recipe_nodes.clear();
    operand
}

#[test]
fn mixed_edge_pair_and_bare_edge_nodes_bind_unique_face_and_reject_mismatches() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    let valid = mixed_edge_pair_operand(10, 12);
    assert!(FaceRecipeIndex::reads(&valid));
    assert_eq!(
        index
            .resolve_boundary_program(
                &valid,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        Some(100)
    );
    assert!(index
        .resolve_boundary_program(&valid, &cadmpeg_core::decode::WorkBudget::new(0))
        .is_err());

    // Contradictory edge id (edge 15 is not on face 100).
    let wrong_edge = mixed_edge_pair_operand(10, 15);
    assert_eq!(
        index
            .resolve_boundary_program(
                &wrong_edge,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        None
    );

    // Extra trailing word breaks exact program consumption.
    let mut trailing = mixed_edge_pair_operand(10, 12);
    trailing.recipe_program.push(99);
    assert_eq!(
        index
            .resolve_boundary_program(
                &trailing,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        None
    );

    // Negative design_reference on the edge lane removes its edge evidence.
    let mut negative = mixed_edge_pair_operand(10, 12);
    negative.recipe_references[4].design_reference = -1;
    assert_eq!(
        index
            .resolve_boundary_program(
                &negative,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        None
    );
}

#[test]
fn zero_delimits_the_fields_of_a_node_with_an_edge_reference() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    // The words after the two faces and the clause count of the first node.
    for delimiters in [&[7][..], &[9], &[11], &[7, 9, 11]] {
        let mut operand = mixed_edge_pair_operand(10, 12);
        for &at in delimiters {
            assert_eq!(operand.recipe_program[at], -1);
            operand.recipe_program[at] = 0;
        }
        assert_eq!(
            index
                .resolve_boundary_program(
                    &operand,
                    &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
                )
                .unwrap(),
            Some(100),
            "{delimiters:?}"
        );
    }
}

/// The face that `operand` selects on `index` with `word` at each of `offsets`.
fn mixed_face_with(
    index: &FaceRecipeIndex,
    operand: &DesignFaceOperand,
    offsets: &[usize],
    word: i32,
) -> Option<i64> {
    let mut operand = operand.clone();
    for &at in offsets {
        assert_eq!(operand.recipe_program[at], -1, "{at}");
        operand.recipe_program[at] = word;
    }
    index
        .resolve_boundary_program(
            &operand,
            &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
        )
        .unwrap()
}

#[test]
fn a_node_with_an_edge_reference_reads_each_tag_after_a_face_ordinal() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    let operand = mixed_edge_pair_operand(10, 12);
    // The tags after the two faces of each pair, and after the header and the
    // scalars of each side.
    let tags = [7, 9, 14, 16, 18, 37, 39, 41, 62, 64, 69, 71, 73, 79, 81, 83];
    for tag in [0, 1] {
        assert_eq!(mixed_face_with(&index, &operand, &tags, tag), Some(100));
    }
    for at in tags {
        assert_eq!(
            mixed_face_with(&index, &operand, &[at], 1),
            Some(100),
            "{at}"
        );
        assert_eq!(mixed_face_with(&index, &operand, &[at], 2), None, "{at}");
    }
    // The delimiters after each clause count and after each side.
    for at in [11, 34, 57, 66, 76, 86] {
        assert_eq!(
            mixed_face_with(&index, &operand, &[at], 0),
            Some(100),
            "{at}"
        );
        assert_eq!(mixed_face_with(&index, &operand, &[at], 1), None, "{at}");
    }
}

fn open_two_face_sheet() -> AsmHistoricalTopology {
    crate::test_support::history::triangle_face_topology(
        &[(10, 1, 2), (11, 2, 3), (12, 3, 1), (13, 1, 4), (14, 4, 2)],
        &[[10, 11, 12], [10, 13, 14]],
    )
}

#[test]
fn mixed_edge_face_open_sheet_node_binds_unique_face_and_rejects_wrong_edge_pair() {
    let index = FaceRecipeIndex::new(&open_two_face_sheet());
    let build = |e11_edge: i64, e12_edge: i64| {
        let mut operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
            "id": "f3d:test:face-operand#31", "scope_record_index": 10, "scope_reference_ordinal": 1,
            "group_record_index": 20, "group_member_ordinal": 0, "record_index": 31, "byte_offset": 0,
            "class_tag": "282", "paired_byte_offset": 12, "paired_class_tag": "259",
            "recipe_record_index": 34, "recipe_record_byte_offset": 24, "recipe_id": "f3d:test:recipe#32",
            "recipe_prefix_offset": 35, "recipe_prefix_bytes": "", "recipe_references": [],
            "recipe_kind": "bounded_face", "recipe_program_offset": 0, "recipe_program": [],
            "recipe_node_offsets": [], "recipe_nodes": [], "next_record_index": 33, "next_byte_offset": 36
        }))
        .unwrap();
        let face_ref =
            |ordinal: u64, face: i64| crate::records::dimensions::DesignRecipeReference {
                selector: 1,
                selector_offset: ordinal,
                token: format!("face{ordinal}"),
                token_integer: 0,
                discriminator: 0,
                token_offset: ordinal,
                design_reference: i64::try_from(ordinal).unwrap(),
                design_reference_offset: ordinal,
                candidate_faces: vec![crate::ids::brep_face_id(face)],
                alternate_selector_faces: Vec::new(),
                candidate_edges: Vec::new(),
                alternate_selector_edges: Vec::new(),
                operand_offset: None,
            };
        operand.recipe_references = vec![
            face_ref(0, 100),
            face_ref(1, 101),
            edge_ref(2, e11_edge),
            edge_ref(3, e12_edge),
        ];
        // 3 boundary edges of face 100:
        // - EdgeFace node for free boundary edge 11 (lane 2) on face 100 (lane 0),
        //   meeting open 2-face fan [0, 1] with edge 2 at vertex 2 and 1-face corner [0] with edges [2, 3] at vertex 3.
        // - Pair node for shared edge between face 0 and face 1, meeting open 2-face fans with explicit edge back-refs.
        // - Bare edge back-ref node for edge 12 (lane 3).
        let mut program = vec![0, -1, 3];
        program.extend([2, -1, 1, 0, -1, 2, -1]);
        program.extend([
            2, 0, -1, 1, -1, 1, 2, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1, -1,
        ]);
        program.extend([
            1, 0, -1, 2, 2, -1, 0, 0, -1, 3, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1, -1,
        ]);
        program.extend([-1, -1, 2, 0, -1, 1, -1, 2, -1]);
        program.extend([
            2, 0, -1, 1, -1, 1, 2, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1, -1,
        ]);
        program.extend([
            2, 0, -1, 1, -1, 1, 3, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1, -1,
        ]);
        program.extend([3, -1, 0, 0, -1]);
        operand.recipe_program = program;
        operand
    };

    let valid = build(11, 12);
    assert_eq!(
        index
            .resolve_boundary_program(
                &valid,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        Some(100)
    );

    // Zero delimits the face and the clause count of the EdgeFace node.
    let mut zero = build(11, 12);
    for at in [7, 9] {
        assert_eq!(zero.recipe_program[at], -1);
        zero.recipe_program[at] = 0;
    }
    assert_eq!(
        index
            .resolve_boundary_program(
                &zero,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        Some(100)
    );

    // The tags after the face of the EdgeFace node and after the header and the
    // scalar of its sides.
    for tag in [0, 1] {
        assert_eq!(
            mixed_face_with(&index, &valid, &[7, 12, 14, 33], tag),
            Some(100)
        );
    }
    assert_eq!(mixed_face_with(&index, &valid, &[9], 1), None);

    // Swapping edge back-ref 11 with edge 14 (which belongs to face 101, not face 100) must reject.
    let wrong = build(14, 12);
    assert_eq!(
        index
            .resolve_boundary_program(
                &wrong,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        None
    );
}

#[test]
fn mixed_nodes_side_candidates_is_linear_in_prefix_not_remaining_len() {
    let mut words = vec![2, 0, -1, 1, -1, 0, 0, -1];
    words.extend(std::iter::repeat_n(0, 5000));
    let budget = cadmpeg_core::decode::WorkBudget::new(32);
    let candidates = super::mixed_nodes::side_candidates(&budget, &words, 2);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].0 .1, Vec::<i32>::new());
    assert!(!budget.exhausted());
}

#[test]
fn loop_corner_vertices_and_vertex_edges_handle_two_coedge_loops_and_dedup() {
    let mut endpoints = super::FastMap::default();
    endpoints.insert(1, Some([5, 2]));
    endpoints.insert(2, Some([2, 5]));
    endpoints.insert(3, Some([5, 7]));
    endpoints.insert(4, Some([7, 2]));
    endpoints.insert(5, Some([5, 5]));
    endpoints.insert(6, Some([2, 2]));
    assert_eq!(
        super::loop_corner_vertices(&[1, 2], &endpoints),
        Some(vec![vec![2, 5], Vec::new()])
    );
    assert_eq!(
        super::loop_corner_vertices(&[1, 3, 4], &endpoints),
        Some(vec![vec![5], vec![7], vec![2]])
    );
    assert_eq!(super::loop_corner_vertices(&[5, 6], &endpoints), None);

    let mut topology = tetrahedron_topology();
    // Duplicate an edge_vertices row to verify vertex_edges keeps unique edge slots.
    let dup = topology.edge_vertices[0].clone();
    topology.edge_vertices.push(dup);
    let index = FaceRecipeIndex::new(&topology);
    for edges in index.vertex_edges.values() {
        let mut sorted = edges.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(edges.len(), sorted.len());
    }
}
