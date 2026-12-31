// SPDX-License-Identifier: Apache-2.0
use super::{fan_matches, FaceRecipeIndex};
use crate::test_support::history::four_face_bounded_operand;
use crate::test_support::history::tetrahedron_topology;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceRecipeNode};
mod feature_side;
mod four_face_nodes;
mod one_face_nodes;
mod own_name;
mod profile_cap;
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
        reference.candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(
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
        .push(cadmpeg_f3d_native::ids::brep_face_id(104));
    operand.recipe_references[3]
        .candidate_faces
        .push(cadmpeg_f3d_native::ids::brep_face_id(105));
    set_node_fans(&mut operand, 0, [&[0, 1, 1, 3, 3], &[0, 1, 2]]);
    set_node_fans(&mut operand, 2, [&[0, 2, 3], &[0, 1, 1, 3, 3]]);
    assert_eq!(index.resolve(&operand), Some(100));
    for invalid in [&[0, 1, 4, 3, 5][..], &[0, 1, 4, 3], &[0, 1, 4, 4, 3]] {
        set_node_fans(&mut operand, 0, [invalid, &[0, 1, 2]]);
        assert_eq!(index.resolve(&operand), None);
        assert_eq!(index.resolve_loop(&operand), None);
    }
}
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
fn add_closed_edge_node(operand: &mut DesignFaceOperand, fan: [i32; 2]) {
    let mut reference = operand.recipe_references[3].clone();
    reference.selector_offset = 4;
    reference.token_offset = 4;
    reference.design_reference = 4;
    reference.design_reference_offset = 4;
    reference.candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(104)];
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
fn singleton_lanes() -> Vec<super::FastSet<i64>> {
    (100..=107)
        .map(|face| std::iter::once(face).collect())
        .collect()
}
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
    assert!(!index.branching_fan_matches((10, 2), 1, 100, &ordinals, &singleton_lanes()));
}
#[test]
fn endpoint_fans_retain_multiplicity_and_cyclic_adjacency() {
    let lanes: Vec<super::FastSet<_>> = (10..14)
        .map(|face| std::iter::once(face).collect())
        .collect();
    assert!(fan_matches(&[0, 1, 2, 3], &[12, 13, 10, 11], &lanes));
    assert!(fan_matches(&[0, 1, 2, 3], &[13, 12, 11, 10], &lanes));
    assert!(!fan_matches(&[0, 1, 2, 3], &[10, 12, 11, 13], &lanes));
    assert!(!fan_matches(&[0, 0, 2, 3], &[10, 11, 12, 13], &lanes));
    assert!(!fan_matches(&[0, 1, 2], &[10, 11, 12, 13], &lanes));
}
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
fn clause_edges(index: &FaceRecipeIndex, clauses: &[&[i32]], edges: &[i64]) -> Vec<i64> {
    let node = cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure {
        root: 0,
        prelude: [1, i32::try_from(clauses.len()).unwrap()],
        sides: clauses
            .iter()
            .map(|clause| {
                cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide {
                    header_value: clause[0],
                    scalars: clause[1..].to_vec(),
                    payload_prefix: vec![0],
                    entries: Vec::new(),
                }
            })
            .collect(),
        postlude_value: None,
    };
    let lanes = [100, 101].map(|face| std::iter::once(face).collect());
    index.node_edges(&node, &lanes, edges)
}
#[test]
fn a_one_clause_fan_counts_a_face_twice_where_its_seam_meets_the_closed_edge() {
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
fn counted_shell_program_reports_work_exhaustion() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    assert!(index
        .resolve_loop_program(
            &four_face_bounded_operand(),
            &cadmpeg_core::decode::WorkBudget::new(0)
        )
        .is_err());
}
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
fn name_twins(operand: &mut DesignFaceOperand, second: impl Fn(i64) -> Vec<i64>) {
    let mut seconds = Vec::new();
    for (ordinal, reference) in (0..).zip(&mut operand.recipe_references) {
        reference
            .candidate_faces
            .push(cadmpeg_f3d_native::ids::brep_face_id(110 + ordinal));
        let mut other = reference.clone();
        other.design_reference = 10 + ordinal;
        other.candidate_faces = second(ordinal)
            .into_iter()
            .map(cadmpeg_f3d_native::ids::brep_face_id)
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

/// Persistent tags that bind each reference of `operand` to its candidate faces.
fn tag_named_faces(topology: &mut AsmHistoricalTopology, operand: &DesignFaceOperand) {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPersistentSubentityTag;
    for reference in &operand.recipe_references {
        for face in &reference.candidate_faces {
            topology
                .persistent_subentity_tags
                .push(AsmHistoricalPersistentSubentityTag {
                    entity_kind:
                        cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Face,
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
}

#[test]
fn a_sketch_source_that_every_name_selects_is_marked() {
    use crate::history::sketch_derivations::{resolve_face_source, SketchDerivationCaches};
    let source = |operand: &mut DesignFaceOperand| {
        let mut topology = twin_tetrahedra();
        tag_named_faces(&mut topology, operand);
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
fn a_sketch_source_whose_search_reaches_the_work_limit_is_counted() {
    use crate::history::sketch_derivations::{resolve_face_source, SketchDerivationCaches};
    let mut topology = twin_tetrahedra();
    // Faces around vertex 1 until one edge match there passes the work limit.
    for ordinal in 0..3000 {
        let far = 100 + ordinal;
        let edges = [1000 + 2 * ordinal, 1001 + 2 * ordinal];
        topology.vertices.push(far);
        for edge in edges {
            add_edge(&mut topology, edge, [1, far]);
        }
        add_two_edge_face(&mut topology, 10_000 + ordinal, edges);
    }
    let mut operand = four_face_bounded_operand();
    name_twins(&mut operand, |ordinal| vec![100 + ordinal]);
    tag_named_faces(&mut topology, &operand);

    let source = resolve_face_source(
        &mut operand,
        1,
        &topology,
        &mut SketchDerivationCaches::default(),
    )
    .unwrap();

    assert!(source.is_none());
    assert_eq!(operand.recipe_search_exhaustions, 1);
}

fn edge_ref(
    ordinal: u64,
    edge: i64,
) -> cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
    cadmpeg_f3d_native::records::dimensions::DesignRecipeReference {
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
    program.extend([4, -1, 2, 0, -1, 1, -1, 2, -1]);
    for fan in [[0, 1, 3], [0, 1, 2]] {
        program.extend([
            3, fan[0], -1, fan[1], -1, fan[2], -1, 1, 4, -1, 0, 0, -1, 1, 0, 4, 1, 1, 1, 1, 1, 1,
            -1,
        ]);
    }
    program.extend([-1, -1, 2, 0, -1, 2, -1, 2, -1]);
    for fan in [[0, 1, 2], [0, 2, 3]] {
        program.extend([3, fan[0], -1, fan[1], -1, fan[2], -1, 0, 0, -1]);
    }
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
fn a_recipe_with_three_closing_table_entries_binds_its_face() {
    let index = FaceRecipeIndex::new(&tetrahedron_topology());
    let tagged = |fields: &mut [i32], tags: &[usize]| {
        for (tag, &at) in (0..3).cycle().zip(tags) {
            assert_eq!(fields[at], -1, "{at}");
            fields[at] = tag;
        }
    };
    let mut operand = four_face_bounded_operand();
    for node in &mut operand.recipe_nodes {
        tagged(&mut node.program, &[4, 6, 11, 13, 15, 21, 23, 25]);
        node.recipe_structure = crate::test_support::with_decode_context(|ctx| {
            crate::design::decode::operands::recipe_structure::face_recipe_structure(
                ctx,
                &node.program[3..],
            )
            .unwrap()
        });
    }
    assert_eq!(index.resolve(&operand), Some(100));

    let mut operand = mixed_edge_pair_operand(10, 12);
    tagged(
        &mut operand.recipe_program,
        &[7, 9, 14, 16, 18, 37, 39, 41, 62, 64],
    );
    assert_eq!(
        index
            .resolve_boundary_program(
                &operand,
                &cadmpeg_core::decode::WorkBudget::new(super::MAX_FACE_RECIPE_MATCH_WORK),
            )
            .unwrap(),
        Some(100)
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
fn a_plain_recipe_matches_an_open_fan_at_a_sheet_boundary_vertex() {
    let index = index_of_loops(
        &[
            (10, 1, 2),
            (11, 2, 3),
            (12, 3, 1),
            (13, 3, 4),
            (14, 4, 1),
            (15, 4, 1),
        ],
        &[(100, &[10, 11, 12]), (101, &[12, 13, 14]), (102, &[14, 15])],
    );
    let side = |vals: &[i32]| {
        cadmpeg_f3d_native::records::topology::edge_recipe::DesignTopologyRecipeSide {
            header_value: vals[0],
            scalars: vals[1..].to_vec(),
            payload_prefix: vec![0],
            entries: Vec::new(),
        }
    };
    let node = cadmpeg_f3d_native::records::topology::face::DesignFaceRecipeStructure {
        root: 0,
        prelude: [1, 2],
        sides: vec![side(&[0, 1]), side(&[0, 1, 2])],
        postlude_value: None,
    };
    let lanes: Vec<cadmpeg_f3d_native::history_records::fast_map::FastSet<i64>> = [100, 101, 102]
        .into_iter()
        .map(|f| std::iter::once(f).collect())
        .collect();
    assert!(index.node_matches(&node, 12, &lanes, super::ClauseDirection::Either));
}
