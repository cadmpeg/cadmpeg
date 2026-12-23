use super::open_selection_search;
use crate::solve::mesh_quotient::quotient::MeshQuotient;
use crate::solve::mesh_quotient::{
    MAX_FACE_EQUATION_CACHE_ENTRIES, MAX_MESH_CONSTRAINT_OPERATIONS,
};
use crate::solve::missing_edge::{MeshBoundaryEdgeCandidate, MeshFaceBoundaryAssignment};
use cadmpeg_core::decode::WorkBudget;
use std::collections::HashSet;
use std::sync::Arc;

#[test]
fn face_equation_cache_ignores_unrelated_quotient_components() {
    catia_test_context!(ctx);
    let assignments = vec![vec![MeshFaceBoundaryAssignment {
        boundaries: vec![vec![
            MeshBoundaryEdgeCandidate {
                edge: 0,
                start: 0,
                end: 1,
                reversed: None,
            },
            MeshBoundaryEdgeCandidate {
                edge: 1,
                start: 1,
                end: 0,
                reversed: None,
            },
        ]],
    }]];
    let candidates = vec![vec![]; 3];
    let search = open_selection_search(&ctx, &assignments, &candidates);
    let mut quotient =
        MeshQuotient::new((0..6).map(|_| Arc::new(HashSet::from([0, 1, 2]))).collect());

    assert!(search
        .propagate_forced_face_equations_from(
            &mut quotient,
            None,
            &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
        )
        .expect("propagate the forced face equations"));
    assert_eq!(search.face_equation_cache.borrow().len(), 1);
    quotient
        .merge(4, 5)
        .expect("merge the components")
        .expect("unrelated component merge");
    assert!(search
        .propagate_forced_face_equations_from(
            &mut quotient,
            None,
            &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
        )
        .expect("propagate the forced face equations"));
    assert_eq!(search.face_equation_cache.borrow().len(), 1);
    quotient
        .merge(0, 4)
        .expect("merge the components")
        .expect("component joined to a face port");
    assert!(search
        .propagate_forced_face_equations_from(
            &mut quotient,
            None,
            &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
        )
        .expect("propagate the forced face equations"));
    assert_eq!(search.face_equation_cache.borrow().len(), 2);
    {
        let mut cache = search.face_equation_cache.borrow_mut();
        for key in 1..=MAX_FACE_EQUATION_CACHE_ENTRIES {
            cache.insert((key, Vec::new()), Vec::new());
        }
    }
    quotient
        .merge(1, 2)
        .expect("merge the components")
        .expect("new face-component merge");
    assert!(search
        .propagate_forced_face_equations_from(
            &mut quotient,
            None,
            &WorkBudget::new(MAX_MESH_CONSTRAINT_OPERATIONS),
        )
        .expect("propagate the forced face equations"));
    assert_eq!(search.face_equation_cache.borrow().len(), 1);
}
