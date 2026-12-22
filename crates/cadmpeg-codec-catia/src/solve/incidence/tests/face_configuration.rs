// SPDX-License-Identifier: Apache-2.0
//! face configuration tests.

use super::{
    prune_face_configuration_singleton_support, prune_face_configuration_support,
    prune_ordered_face_endpoint_support, sparse_degrees, BTreeMap, DeadIncidenceStates, HashMap,
    IncidenceSearchState, MeshBoundaryEdgeCandidate, MeshFaceBoundaryAssignment,
    MeshFaceBoundaryDomain, RefCell, WorkBudget, MAX_MESH_CONSTRAINT_OPERATIONS,
};
use crate::solve::incidence::{prepare_face_configuration_domains, FaceFactorGraph};
use crate::solve::mesh_quotient::MeshFaceEndpointConfigurations;

#[test]
fn incidence_face_configuration_support_retains_shared_edge_correlations() {
    catia_test_context!(ctx);
    let correlated = vec![
        vec![(0, [0, 1]), (1, [2, 3])],
        vec![(0, [4, 5]), (1, [6, 7])],
    ];
    let mut domains = vec![correlated.clone(), vec![vec![(0, [0, 1]), (1, [2, 3])]]];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);

    assert!(
        prune_face_configuration_support(&ctx, &mut domains, &budget)
            .expect("prune face configuration support")
    );
    assert_eq!(domains[0], vec![correlated[0].clone()]);

    let mut incompatible = vec![correlated, vec![vec![(0, [0, 1]), (1, [6, 7])]]];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    assert!(
        !prune_face_configuration_support(&ctx, &mut incompatible, &budget)
            .expect("prune face configuration support")
    );

    let preserved = incompatible.clone();
    let budget = WorkBudget::new(0);
    assert!(
        prune_face_configuration_support(&ctx, &mut incompatible, &budget)
            .expect("prune face configuration support")
    );
    assert_eq!(incompatible, preserved);
    assert!(budget.exhausted());
}

#[test]
fn incidence_face_configuration_support_propagates_across_a_factor_chain() {
    catia_test_context!(ctx);
    let mut domains = vec![
        vec![vec![(0, [0, 1])], vec![(0, [0, 2])]],
        vec![
            vec![(0, [0, 1]), (1, [1, 2])],
            vec![(0, [0, 2]), (1, [2, 3])],
        ],
        vec![vec![(1, [1, 2])]],
    ];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);

    assert!(
        prune_face_configuration_support(&ctx, &mut domains, &budget)
            .expect("prune face configuration support")
    );
    assert_eq!(
        domains,
        vec![
            vec![vec![(0, [0, 1])]],
            vec![vec![(0, [0, 1]), (1, [1, 2])]],
            vec![vec![(1, [1, 2])]],
        ]
    );

    let mut optional = vec![vec![vec![(0, [0, 1])]], vec![vec![], vec![(0, [0, 2])]]];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    assert!(
        prune_face_configuration_support(&ctx, &mut optional, &budget)
            .expect("prune face configuration support")
    );
    assert_eq!(optional[0], vec![vec![(0, [0, 1])]]);
}

/// Three faces share one edge, and face 0 loses a configuration while the arc
/// from face 2 to face 0 is still queued.
fn domains_with_a_repeated_arc() -> Vec<MeshFaceEndpointConfigurations> {
    vec![
        vec![vec![(0, [0, 1])], vec![(0, [0, 2])]],
        vec![vec![(0, [0, 1])]],
        vec![vec![(0, [0, 1])]],
    ]
}

#[test]
fn incidence_face_configuration_support_charges_each_repeated_arc() {
    catia_test_context!(ctx);
    let prune = |limit| {
        let mut domains = domains_with_a_repeated_arc();
        let budget = WorkBudget::new(limit);
        assert!(
            prune_face_configuration_support(&ctx, &mut domains, &budget)
                .expect("prune face configuration support")
        );
        (domains[0].len(), budget.exhausted())
    };

    // The arc that shrinks face 0 owes 5 units. The five other arcs and the
    // repeated arc owe 3 units each.
    assert_eq!(prune(23), (1, false));
    assert_eq!(prune(22), (1, true));
}

#[test]
fn face_factor_propagation_charges_each_repeated_arc() {
    catia_test_context!(ctx);
    let graph = FaceFactorGraph::compile(
        &ctx,
        &domains_with_a_repeated_arc(),
        &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
    )
    .expect("compile the face factor graph")
    .expect("the graph is within its budget");
    let propagate = |limit| {
        let mut active = graph.full_state(&ctx).expect("full configuration state");
        let budget = WorkBudget::new(limit);
        let propagated = graph.propagate_all(&mut active, &budget);
        (propagated, active[0].clone(), budget.exhausted())
    };

    // The arc that shrinks face 0 owes 2 units. The five other arcs and the
    // two repeated arcs owe 1 unit each.
    assert_eq!(propagate(9), (Some(true), vec![1], false));
    assert_eq!(propagate(8), (None, vec![1], true));
}

#[test]
fn incidence_face_singleton_support_rejects_an_inconsistent_factor_cycle() {
    catia_test_context!(ctx);
    let equal = |left, right| {
        vec![
            vec![(left, [0, 0]), (right, [0, 0])],
            vec![(left, [1, 1]), (right, [1, 1])],
        ]
    };
    let different = vec![
        vec![(0, [0, 0]), (2, [1, 1])],
        vec![(0, [1, 1]), (2, [0, 0])],
    ];
    let mut inconsistent = vec![equal(0, 1), equal(1, 2), different];
    let arc_budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);

    assert!(
        prune_face_configuration_support(&ctx, &mut inconsistent, &arc_budget)
            .expect("prune face configuration support")
    );
    assert!(inconsistent.iter().all(|domain| domain.len() == 2));

    let singleton_budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    assert!(!prune_face_configuration_singleton_support(
        &ctx,
        &mut inconsistent,
        &singleton_budget,
    )
    .expect("prune face configuration singleton support"));

    let mut consistent = vec![equal(0, 1), equal(1, 2), equal(2, 0)];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    assert!(
        prune_face_configuration_singleton_support(&ctx, &mut consistent, &budget,)
            .expect("prune face configuration singleton support")
    );
    assert!(consistent.iter().all(|domain| domain.len() == 2));

    let preserved = consistent.clone();
    let exhausted = WorkBudget::new(0);
    assert!(
        prune_face_configuration_singleton_support(&ctx, &mut consistent, &exhausted,)
            .expect("prune face configuration singleton support")
    );
    assert_eq!(consistent, preserved);
    assert!(exhausted.exhausted());
}

#[test]
fn incidence_face_singleton_support_tracks_multiword_configuration_masks() {
    catia_test_context!(ctx);
    let wide = (0..130)
        .map(|point| vec![(0, [point, point])])
        .collect::<Vec<_>>();
    let mut domains = vec![wide, vec![vec![(0, [129, 129])]]];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);

    assert!(
        prune_face_configuration_singleton_support(&ctx, &mut domains, &budget,)
            .expect("prune face configuration singleton support")
    );
    assert_eq!(domains[0], vec![vec![(0, [129, 129])]]);
    assert_eq!(domains[1], vec![vec![(0, [129, 129])]]);
}

#[test]
fn ordered_face_support_prunes_edge_pairs_to_complete_configurations() {
    catia_test_context!(ctx);
    let use_ = |edge| MeshBoundaryEdgeCandidate {
        edge,
        start: 0,
        end: 0,
        reversed: None,
    };
    let domains = vec![MeshFaceBoundaryDomain::Ordered(vec![
        MeshFaceBoundaryAssignment {
            boundaries: vec![vec![use_(0), use_(1)]],
        },
    ])];
    let mut choices = vec![vec![[0, 1], [0, 2], [3, 4]], vec![[0, 1], [0, 2]]];
    let budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);

    assert!(
        prune_ordered_face_endpoint_support(&ctx, &domains, &mut choices, &budget,)
            .expect("prune ordered face endpoint support")
    );
    assert_eq!(choices, vec![vec![[0, 1], [0, 2]], vec![[0, 1], [0, 2]]]);

    let mut unpruned = vec![vec![[0, 1], [0, 2], [3, 4]], vec![[0, 1], [0, 2]]];
    let exhausted = WorkBudget::new(0);
    assert!(
        prune_ordered_face_endpoint_support(&ctx, &domains, &mut unpruned, &exhausted,)
            .expect("prune ordered face endpoint support")
    );
    assert_eq!(
        unpruned,
        vec![vec![[0, 1], [0, 2], [3, 4]], vec![[0, 1], [0, 2]]]
    );
    assert!(exhausted.exhausted());
}

#[test]
fn incidence_forced_face_chain_does_not_consume_branch_budget() {
    catia_test_context!(ctx);
    let use_ = |edge| MeshBoundaryEdgeCandidate {
        edge,
        start: 0,
        end: 0,
        reversed: Some(false),
    };
    let choices = vec![vec![[0, 0]], vec![[1, 1]]];
    let edge_faces = [[0, 0], [1, 1]];
    let face_edges = vec![vec![0], vec![1]];
    let assignments = vec![
        MeshFaceBoundaryDomain::Ordered(vec![MeshFaceBoundaryAssignment {
            boundaries: vec![vec![use_(0)]],
        }]),
        MeshFaceBoundaryDomain::Ordered(vec![MeshFaceBoundaryAssignment {
            boundaries: vec![vec![use_(1)]],
        }]),
    ];
    let budget = WorkBudget::new(1);
    let propagation_budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    let mut search = crate::solve::incidence::IncidenceComponentSearch {
        ctx: &ctx,
        choices: &choices,
        explicit_point_supports: Vec::new(),
        point_support_edges: Vec::new(),
        degree_support_witnesses: RefCell::new(HashMap::new()),
        edge_faces: &edge_faces,
        face_edges: &face_edges,
        mesh_assignments: Some(&assignments),
        face_configuration_domains: None,
        coordinate_domains: None,
        active: vec![true, true],
        edges: &[0, 1],
        constraints: Vec::new(),
        assignment: vec![None, None],
        degrees: vec![BTreeMap::new(), BTreeMap::new()],
        solutions: Vec::new(),
        solution_filter: None,
        solution_visitor: None,
        partial_solution_filter: None,
        dead_states: DeadIncidenceStates::default(),
        budget: &budget,
        degree_support_budget: &propagation_budget,
        coordinate_propagation_budget: &propagation_budget,
        boundary_propagation_budget: &propagation_budget,
        state: IncidenceSearchState::Open,
    };

    search.search().expect("search the face configurations");

    assert_ne!(search.state, IncidenceSearchState::Exhausted);
    assert_eq!(search.solutions, vec![vec![(0, [0, 0]), (1, [1, 1])]]);
}

#[test]
fn incidence_forced_face_configuration_closes_its_frontier_atomically() {
    catia_test_context!(ctx);
    let use_ = |edge| MeshBoundaryEdgeCandidate {
        edge,
        start: 0,
        end: 0,
        reversed: Some(false),
    };
    let choices = vec![vec![[0, 1]], vec![[0, 1]]];
    let edge_faces = [[0, 0], [0, 0]];
    let face_edges = vec![vec![0, 1]];
    let assignments = vec![MeshFaceBoundaryDomain::Ordered(vec![
        MeshFaceBoundaryAssignment {
            boundaries: vec![vec![use_(0), use_(1)]],
        },
    ])];
    let budget = WorkBudget::new(1);
    let propagation_budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    let mut search = crate::solve::incidence::IncidenceComponentSearch {
        ctx: &ctx,
        choices: &choices,
        explicit_point_supports: Vec::new(),
        point_support_edges: Vec::new(),
        degree_support_witnesses: RefCell::new(HashMap::new()),
        edge_faces: &edge_faces,
        face_edges: &face_edges,
        mesh_assignments: Some(&assignments),
        face_configuration_domains: None,
        coordinate_domains: None,
        active: vec![true, true],
        edges: &[0, 1],
        constraints: vec![(0, 0), (0, 1)],
        assignment: vec![None, None],
        degrees: vec![BTreeMap::new()],
        solutions: Vec::new(),
        solution_filter: None,
        solution_visitor: None,
        partial_solution_filter: None,
        dead_states: DeadIncidenceStates::default(),
        budget: &budget,
        degree_support_budget: &propagation_budget,
        coordinate_propagation_budget: &propagation_budget,
        boundary_propagation_budget: &propagation_budget,
        state: IncidenceSearchState::Open,
    };

    search.search().expect("search the face configurations");

    assert_ne!(search.state, IncidenceSearchState::Exhausted);
    assert_eq!(search.solutions, vec![vec![(0, [0, 1]), (1, [0, 1])]]);
}

#[test]
fn incidence_candidate_uses_a_separate_global_quotient_validation_budget() {
    catia_test_context!(ctx);
    let choices = vec![vec![[0, 0]]];
    let edge_faces = [[0, 0]];
    let face_edges = vec![vec![0]];
    let assignments = vec![MeshFaceBoundaryDomain::DeferredValidation(
        crate::solve::missing_edge::MeshDeferredFaceBoundary {
            cycles: vec![crate::solve::missing_edge::MeshDeferredBoundaryCycle {
                length: 1,
                exact_uses: vec![(
                    MeshBoundaryEdgeCandidate {
                        edge: 0,
                        start: 0,
                        end: 0,
                        reversed: Some(false),
                    },
                    1,
                )],
            }],
            missing_edges: Vec::new(),
        },
    )];
    let budget = WorkBudget::new(0);
    let propagation_budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    let mut search = crate::solve::incidence::IncidenceComponentSearch {
        ctx: &ctx,
        choices: &choices,
        explicit_point_supports: Vec::new(),
        point_support_edges: Vec::new(),
        degree_support_witnesses: RefCell::new(HashMap::new()),
        edge_faces: &edge_faces,
        face_edges: &face_edges,
        mesh_assignments: Some(&assignments),
        face_configuration_domains: None,
        coordinate_domains: None,
        active: vec![true],
        edges: &[0],
        constraints: vec![(0, 0)],
        assignment: vec![None],
        degrees: vec![BTreeMap::new()],
        solutions: Vec::new(),
        solution_filter: None,
        solution_visitor: None,
        partial_solution_filter: None,
        dead_states: DeadIncidenceStates::default(),
        budget: &budget,
        degree_support_budget: &propagation_budget,
        coordinate_propagation_budget: &propagation_budget,
        boundary_propagation_budget: &propagation_budget,
        state: IncidenceSearchState::Open,
    };

    assert!(search
        .candidate_fits(0, [0, 0])
        .expect("check that the candidate fits"));
    assert!(!budget.exhausted());
    search.adjust(0, [0, 0]);
    search.assignment[0] = Some([0, 0]);
    assert!(search
        .ordered_faces_feasible([0])
        .expect("check ordered faces feasible"));
    assert!(!budget.exhausted());
}

#[test]
fn incidence_selection_validates_only_its_affected_faces() {
    catia_test_context!(ctx);
    let choices = vec![vec![[0, 0]], vec![[0, 1]]];
    let edge_faces = [[0, 0], [1, 1]];
    let face_edges = vec![vec![0], vec![1]];
    let assignments = vec![
        MeshFaceBoundaryDomain::UnorderedFullCycle(vec![0]),
        MeshFaceBoundaryDomain::UnorderedFullCycle(vec![1]),
    ];
    let budget = WorkBudget::new(1_000);
    let propagation_budget = WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS);
    let mut search = crate::solve::incidence::IncidenceComponentSearch {
        ctx: &ctx,
        choices: &choices,
        explicit_point_supports: Vec::new(),
        point_support_edges: Vec::new(),
        degree_support_witnesses: RefCell::new(HashMap::new()),
        edge_faces: &edge_faces,
        face_edges: &face_edges,
        mesh_assignments: Some(&assignments),
        face_configuration_domains: None,
        coordinate_domains: None,
        active: vec![true, false],
        edges: &[0],
        constraints: vec![(0, 0)],
        assignment: vec![Some([0, 0]), Some([0, 1])],
        degrees: sparse_degrees(&[&[2, 0], &[1, 1]]),
        solutions: Vec::new(),
        solution_filter: None,
        solution_visitor: None,
        partial_solution_filter: None,
        dead_states: DeadIncidenceStates::default(),
        budget: &budget,
        degree_support_budget: &propagation_budget,
        coordinate_propagation_budget: &propagation_budget,
        boundary_propagation_budget: &propagation_budget,
        state: IncidenceSearchState::Open,
    };

    assert!(search
        .ordered_faces_feasible([0])
        .expect("check ordered faces feasible"));
    assert!(!search
        .ordered_faces_feasible([1])
        .expect("check ordered faces feasible"));
}

#[test]
fn face_configuration_domains_prepare_for_shared_edge_faces() {
    let edge = MeshBoundaryEdgeCandidate {
        edge: 0,
        start: 0,
        end: 0,
        reversed: Some(false),
    };
    let assignments = vec![
        MeshFaceBoundaryDomain::Ordered(vec![MeshFaceBoundaryAssignment {
            boundaries: vec![vec![edge]],
        }]),
        MeshFaceBoundaryDomain::Ordered(vec![MeshFaceBoundaryAssignment {
            boundaries: vec![vec![edge]],
        }]),
    ];
    let choices = vec![vec![[0, 0], [1, 1]]];
    catia_test_context!(service_ctx);
    assert!(prepare_face_configuration_domains(
        &service_ctx,
        Some(&assignments),
        &choices,
        &[None],
        &[true],
        &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
    )
    .expect("prepare face configuration domains")
    .is_some());
}

#[test]
fn ordered_face_support_pruning_accepts_a_two_edge_boundary() {
    let use_ = |edge| MeshBoundaryEdgeCandidate {
        edge,
        start: 0,
        end: 0,
        reversed: None,
    };
    let domains = [MeshFaceBoundaryDomain::Ordered(vec![
        MeshFaceBoundaryAssignment {
            boundaries: vec![vec![use_(0), use_(1)]],
        },
    ])];
    let choices = vec![vec![[0, 1]], vec![[0, 1]]];
    catia_test_context!(service_ctx);
    let mut service_choices = choices.clone();
    assert!(prune_ordered_face_endpoint_support(
        &service_ctx,
        &domains,
        &mut service_choices,
        &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
    )
    .expect("prune ordered face endpoint support"));
}
