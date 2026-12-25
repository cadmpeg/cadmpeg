// SPDX-License-Identifier: Apache-2.0
//! Terminal edges named by counted-name recipe operands.

use crate::design::edge_resolve::shared_edge::primary_side_shared_edge;
use crate::records::topology::edge_recipe::{DesignEdgeRecipeStructure, DesignTopologyRecipeSide};

fn side(header_value: i32, scalars: [i32; 2]) -> DesignTopologyRecipeSide {
    DesignTopologyRecipeSide {
        header_value,
        scalars: scalars.to_vec(),
        payload_prefix: vec![0],
        entries: Vec::new(),
    }
}

/// A primary side that names ordinals 2 and 1.
fn structure() -> DesignEdgeRecipeStructure {
    DesignEdgeRecipeStructure {
        root: 2,
        sides: vec![side(0, [2, 1]), side(0, [1, 3])],
    }
}

#[test]
fn primary_operands_share_one_candidate_boundary_edge() {
    let sets = [vec![10, 11, 12], vec![12, 13, 14], vec![99]];
    let edges = |ordinal: usize| sets.get(ordinal).cloned();
    assert_eq!(
        primary_side_shared_edge(Some(&structure()), edges, &[11, 12, 13]),
        Some(12)
    );
    assert_eq!(
        primary_side_shared_edge(Some(&structure()), edges, &[11, 13]),
        None
    );
    let wide = [vec![10, 11, 12], vec![10, 12, 13]];
    assert_eq!(
        primary_side_shared_edge(
            Some(&structure()),
            |ordinal| wide.get(ordinal).cloned(),
            &[10, 11, 12, 13]
        ),
        None
    );
}
