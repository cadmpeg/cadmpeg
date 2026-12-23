// SPDX-License-Identifier: Apache-2.0
//! Resource admission for mesh orientation and edge-domain search.

use crate::solve::missing_edge::MeshBoundaryEdgeCandidate;

use crate::solve::missing_edge::MeshFaceBoundaryAssignment;

use crate::solve::mesh_quotient::quotient::MeshQuotient;
use cadmpeg_core::decode::WorkBudget;
use std::sync::Arc;

/// A face whose one boundary holds edge 0 forward and stays open.
fn open_single_edge_boundary() -> MeshFaceBoundaryAssignment {
    MeshFaceBoundaryAssignment {
        boundaries: vec![vec![MeshBoundaryEdgeCandidate {
            edge: 0,
            start: 0,
            end: 1,
            reversed: Some(false),
        }]],
    }
}

/// The two ports of one edge, fixed to points 0 and 1.
fn two_point_quotient() -> MeshQuotient {
    MeshQuotient::new(
        [vec![0], vec![1]]
            .map(|domain| Arc::new(domain.into_iter().collect()))
            .into(),
    )
}

#[test]
fn open_single_edge_boundary_has_no_orientation_options() {
    use std::collections::HashSet;
    let assignment = open_single_edge_boundary();
    let quotient = two_point_quotient();
    let options = quotient
        .assignment_options_limited(
            &assignment,
            &[vec![[0, 1]]],
            &HashSet::new(),
            1,
            &WorkBudget::new(64),
        )
        .expect("find the assignment orientation options");
    assert!(options.is_empty());
}

#[test]
fn edge_domains_outside_the_quotient_are_not_viable() {
    let mut quotient = two_point_quotient();
    assert!(!quotient
        .edge_domains_viable(&[vec![[2, 3]]])
        .expect("check that the edge domains are viable"));
}

#[test]
fn open_single_edge_boundary_has_no_fixed_direction_options() {
    let assignment = open_single_edge_boundary();
    let quotient = two_point_quotient();
    let options = vec![vec![vec![false]]];
    assert!(quotient
        .assignment_options_for_directions(&assignment, &options, 1, None)
        .expect("compute the assignment options for directions")
        .is_empty());
}

#[test]
fn open_single_edge_boundary_cannot_merge_label_directions() {
    let assignment = open_single_edge_boundary();

    let mut quotient = two_point_quotient();
    assert!(quotient
        .merge_label_directions_in_place(&assignment, &[vec![false]], &[Some(false)], None,)
        .expect("merge label directions")
        .is_none());
}
