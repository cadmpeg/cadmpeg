// SPDX-License-Identifier: Apache-2.0
//! Collection-limit tests for mesh selection and edge-class constraints.

use crate::solve::missing_edge::MeshFaceBoundaryAssignment;

use crate::solve::mesh_quotient::selection_state::edge_class_search_constraint;

use crate::solve::missing_edge::MeshBoundaryEdgeCandidate;

use super::open_selection_search;
use crate::solve::mesh_quotient::selection_state::MeshSelectionSearch;

#[test]
fn single_edge_class_choice_yields_a_search_constraint() {
    let choices = [vec![[0usize, 1usize]]];
    assert!(edge_class_search_constraint(&[0], &choices).is_some());
}

#[test]
fn selected_face_with_open_edge_direction_is_orientable() {
    use cadmpeg_core::decode::DecodeContext;

    catia_test_context!(service_ctx);
    let assignments = vec![vec![MeshFaceBoundaryAssignment {
        boundaries: vec![vec![MeshBoundaryEdgeCandidate {
            edge: 0,
            start: 0,
            end: 1,
            reversed: None,
        }]],
    }]];
    let run = |ctx: &DecodeContext<'_>| {
        let search = MeshSelectionSearch {
            selected: vec![Some((0, vec![vec![false]]))],
            ..open_selection_search(ctx, &assignments, &[])
        };
        search.selected_orientable()
    };
    assert!(run(&service_ctx));
}

#[test]
fn remaining_face_with_fixed_edge_direction_is_orientable() {
    use cadmpeg_core::decode::DecodeArena;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::decode::DecodePolicy;
    catia_test_context!(service_ctx);
    let assignments = vec![vec![MeshFaceBoundaryAssignment {
        boundaries: vec![vec![MeshBoundaryEdgeCandidate {
            edge: 0,
            start: 0,
            end: 1,
            reversed: Some(false),
        }]],
    }]];
    let mut search = open_selection_search(&service_ctx, &assignments, &[]);
    assert!(search.fixed_remaining_faces_are_orientable());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("fixture fits the input limit");
    search.ctx = &ctx;
}

#[test]
fn selected_face_reports_its_boundary_edge() {
    use std::collections::HashSet;
    let assignments = vec![vec![MeshFaceBoundaryAssignment {
        boundaries: vec![vec![MeshBoundaryEdgeCandidate {
            edge: 7,
            start: 0,
            end: 1,
            reversed: None,
        }]],
    }]];
    let run = |ctx: &cadmpeg_core::decode::DecodeContext<'_>| {
        let search = MeshSelectionSearch {
            possible_face_equations: Vec::new(),
            possible_face_choices: Vec::new(),
            selected: vec![Some((0, vec![vec![false]]))],
            ..open_selection_search(ctx, &assignments, &[])
        };
        search.selected_edges()
    };
    crate::test_support::with_service_context(|ctx| {
        assert_eq!(run(ctx), HashSet::from([7]));
    });
}
