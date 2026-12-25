// SPDX-License-Identifier: Apache-2.0
//! The edges that several edge sets hold in common.

use crate::records::feature::scope_layout::sole;
use crate::records::topology::edge_recipe::DesignEdgeRecipeStructure;

/// The edges that every edge set holds, ascending and once each. `None` when
/// there is no edge set, or one is absent.
pub(crate) fn common_edges<E: AsRef<[i64]>>(
    edge_sets: impl IntoIterator<Item = Option<E>>,
) -> Option<Vec<i64>> {
    let mut edge_sets = edge_sets.into_iter();
    let mut common = edge_sets.next()??.as_ref().to_vec();
    common.sort_unstable();
    common.dedup();
    let mut held = vec![false; common.len()];
    for edges in edge_sets {
        held.fill(false);
        for edge in edges?.as_ref() {
            if let Ok(at) = common.binary_search(edge) {
                held[at] = true;
            }
        }
        let mut kept = held.iter();
        common.retain(|_| kept.next().is_some_and(|kept| *kept));
        held.truncate(common.len());
    }
    Some(common)
}

/// The one edge of `boundary_edges` that both references of the first side of a
/// two-sided recipe without topology entries hold. `edges` gives the edges of a
/// reference.
pub(crate) fn primary_side_shared_edge<E: AsRef<[i64]>>(
    structure: Option<&DesignEdgeRecipeStructure>,
    mut edges: impl FnMut(usize) -> Option<E>,
    boundary_edges: &[i64],
) -> Option<i64> {
    let [side, _] = structure?.two_bare_sides()?;
    let ordinals = side.reference_ordinals()?;
    let [first, second] = ordinals.as_slice() else {
        return None;
    };
    let common = common_edges([edges(*first), edges(*second)])?;
    sole(
        common
            .into_iter()
            .filter(|edge| boundary_edges.contains(edge)),
    )
}
