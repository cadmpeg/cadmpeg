// SPDX-License-Identifier: Apache-2.0
//! The edges that several edge sets hold in common.

use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::edge_recipe::DesignEdgeRecipeStructure;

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
