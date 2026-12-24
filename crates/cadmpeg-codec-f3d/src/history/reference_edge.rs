// SPDX-License-Identifier: Apache-2.0
//! The edge that the faces named by the first side of an edge recipe share.

use super::edge_operand_history::SideOneEdge;
use crate::records::feature::scope_layout::sole;
use crate::records::topology::edge_recipe::{
    DesignEdgeRecipeSelectorContext, DesignEdgeRecipeStructure,
};
use crate::records::topology::historical_context::DesignEdgeRecipeReferenceContext;
use std::collections::BTreeSet;

/// The edges that every edge set holds, ascending and once each. `None` when
/// there is no edge set, or one is absent.
pub(crate) fn common_edges<E: AsRef<[i64]>>(
    edge_sets: impl IntoIterator<Item = Option<E>>,
) -> Option<Vec<i64>> {
    let mut edge_sets = edge_sets.into_iter();
    let mut common = edge_sets.next()??.as_ref().to_vec();
    for edges in edge_sets {
        let edges = edges?;
        common.retain(|edge| edges.as_ref().contains(edge));
    }
    common.sort_unstable();
    common.dedup();
    Some(common)
}

/// The edge of `common` that a first side selects: the only one among
/// `candidates`, or, when none is among them, the only one, which is inferred
/// unless `proven` accepts it.
pub(super) fn side_one_edge(
    common: &[i64],
    candidates: &[i64],
    proven: impl FnOnce(i64) -> bool,
) -> Option<SideOneEdge> {
    let mut held = common
        .iter()
        .copied()
        .filter(|edge| candidates.contains(edge));
    match (held.next(), held.next(), common) {
        (Some(slot), None, _) => Some(SideOneEdge {
            slot,
            inferred: false,
        }),
        (None, _, &[slot]) => Some(SideOneEdge {
            slot,
            inferred: !proven(slot),
        }),
        _ => None,
    }
}

/// The one candidate edge that every face set named by the first side of an
/// edge recipe bounds, where the side names two references or more.
pub(super) fn side_one_common_edge(
    structure: Option<&DesignEdgeRecipeStructure>,
    reference_contexts: &[DesignEdgeRecipeReferenceContext],
    candidate_edges: &[i64],
) -> Option<i64> {
    let ordinals = structure?.sides.first()?.reference_ordinals()?;
    if ordinals.len() < 2 {
        return None;
    }
    let common = common_edges(
        ordinals
            .into_iter()
            .map(|ordinal| shared_edges(reference_contexts, ordinal)),
    )?;
    sole(
        common
            .into_iter()
            .filter(|edge| candidate_edges.contains(edge)),
    )
}

/// The one candidate edge that every face set named by the first side of an
/// edge recipe bounds, or the edge that the selectors and these face sets
/// agree on. One reference is enough.
pub(super) fn side_one_recipe_edge(
    structure: Option<&DesignEdgeRecipeStructure>,
    reference_contexts: &[DesignEdgeRecipeReferenceContext],
    selectors: &[DesignEdgeRecipeSelectorContext],
    candidate_edges: &[i64],
) -> Option<i64> {
    let ordinals = structure?.sides.first()?.reference_ordinals()?;
    let edge_sets = ordinals
        .into_iter()
        .map(|ordinal| shared_edges(reference_contexts, ordinal).filter(|edges| !edges.is_empty()))
        .collect::<Option<Vec<_>>>()?;
    let common = common_edges(edge_sets.iter().map(Some))?;
    sole(
        common
            .into_iter()
            .filter(|edge| candidate_edges.contains(edge)),
    )
    .or_else(|| {
        crate::design::edge_resolve::resolved_edge_candidate_intersection(selectors, edge_sets)
    })
}

fn shared_edges(contexts: &[DesignEdgeRecipeReferenceContext], ordinal: usize) -> Option<&[i64]> {
    DesignEdgeRecipeReferenceContext::at(contexts, ordinal)
        .map(|context| context.shared_edge_slots.as_slice())
}

/// The edge that a one-side recipe selects. Its one side clause stores two
/// distinct zero-based prefix-reference ordinals, `[header_value, scalar]`,
/// that name the two faces the edge bounds. The edge is the one stable edge
/// that bounds both faces and the recipe's candidate faces
/// (`shared_edge_slots` of both contexts) and that the feature transition
/// deletes.
pub(super) fn fan_pair_common_edge(
    structure: Option<&DesignEdgeRecipeStructure>,
    reference_contexts: &[DesignEdgeRecipeReferenceContext],
    transition_deleted_edges: &[i64],
) -> Option<i64> {
    let [side] = structure?.sides.as_slice() else {
        return None;
    };
    let [scalar] = side.scalars.as_slice() else {
        return None;
    };
    if side.header_value == *scalar {
        return None;
    }
    let common = common_edges([side.header_value, *scalar].map(|value| {
        usize::try_from(value)
            .ok()
            .and_then(|ordinal| shared_edges(reference_contexts, ordinal))
    }))?;
    sole(
        common
            .into_iter()
            .filter(|edge| transition_deleted_edges.contains(edge)),
    )
}

/// The one edge that the first side of a two-sided recipe selects, where the
/// side names two different faces or more. `boundary` gives the face of a
/// reference and the edges of its boundary.
pub(super) fn primary_reference_common_edge(
    structure: &DesignEdgeRecipeStructure,
    mut boundary: impl FnMut(usize) -> Option<(i64, Vec<i64>)>,
) -> Option<i64> {
    let [side, _] = structure.two_sides()?;
    let mut faces = BTreeSet::new();
    let common = common_edges(side.reference_ordinals()?.into_iter().map(|ordinal| {
        let (face, edges) = boundary(ordinal)?;
        faces.insert(face);
        Some(edges)
    }))?;
    if faces.len() < 2 {
        return None;
    }
    sole(common.into_iter())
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

#[cfg(test)]
mod tests {
    use crate::history::reference_edge::{fan_pair_common_edge, primary_reference_common_edge};
    use crate::records::topology::edge_recipe::DesignEdgeRecipeStructure;
    use crate::records::topology::historical_context::DesignEdgeRecipeReferenceContext;
    use cadmpeg_core::serde_erase::json;

    const PROGRAM: &[i32] = &[
        -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0, -1,
        0, 0, -1,
    ];

    fn structure() -> DesignEdgeRecipeStructure {
        crate::design::decode::operands::recipe_structure::edge_recipe_structure(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            PROGRAM,
        )
        .unwrap()
        .expect("complete two-side recipe")
    }

    #[test]
    fn primary_reference_program_refuses_each_truncation() {
        for end in 0..PROGRAM.len() {
            assert!(
                crate::design::decode::operands::recipe_structure::edge_recipe_structure(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &PROGRAM[..end],
                )
                .unwrap()
                .is_none()
            );
        }
    }

    #[test]
    fn primary_references_resolve_one_common_boundary() {
        assert_eq!(
            primary_reference_common_edge(&structure(), |ordinal| {
                [(10, vec![30, 31]), (20, vec![31, 32])]
                    .get(ordinal)
                    .cloned()
            }),
            Some(31)
        );
    }

    #[test]
    fn primary_references_refuse_multiple_common_edges() {
        assert_eq!(
            primary_reference_common_edge(&structure(), |ordinal| {
                [(10, vec![30, 31]), (20, vec![30, 31])]
                    .get(ordinal)
                    .cloned()
            }),
            None
        );
    }

    #[test]
    fn primary_references_refuse_missing_or_disjoint_boundaries() {
        assert_eq!(primary_reference_common_edge(&structure(), |_| None), None);
        assert_eq!(
            primary_reference_common_edge(&structure(), |ordinal| {
                [(10, vec![30]), (20, vec![31])].get(ordinal).cloned()
            }),
            None
        );
        assert_eq!(
            primary_reference_common_edge(&structure(), |ordinal| {
                [(10, vec![30]), (20, Vec::new())].get(ordinal).cloned()
            }),
            None
        );
    }

    #[test]
    fn primary_references_require_distinct_faces_and_ordinals() {
        assert_eq!(
            primary_reference_common_edge(&structure(), |_| Some((10, vec![31]))),
            None
        );
        let mut repeated = structure();
        repeated.sides[0].scalars = vec![0, 1];
        assert_eq!(
            primary_reference_common_edge(&repeated, |_| Some((10, vec![31]))),
            None
        );
    }

    #[test]
    fn primary_references_refuse_truncated_or_invalid_ordinals() {
        let mut truncated = structure();
        truncated.sides.pop();
        assert_eq!(
            primary_reference_common_edge(&truncated, |_| Some((10, vec![31]))),
            None
        );
        let mut invalid = structure();
        invalid.sides[0].header_value = -1;
        assert_eq!(
            primary_reference_common_edge(&invalid, |_| Some((10, vec![31]))),
            None
        );
        let mut missing = structure();
        missing.sides[0].scalars = vec![0, 3];
        assert_eq!(
            primary_reference_common_edge(&missing, |ordinal| {
                [(10, vec![31]), (20, vec![31])].get(ordinal).cloned()
            }),
            None
        );
    }
    fn one_side(header_value: i32, scalars: &[i32]) -> DesignEdgeRecipeStructure {
        json::from_value(cadmpeg_core::json!({
            "root": 1,
            "sides": [{
                "field_count": scalars.len() + 1,
                "header_value": header_value,
                "scalars": scalars,
                "payload_prefix": [0],
                "payload_entry_count": 0,
                "entries": []
            }]
        }))
        .unwrap()
    }

    fn contexts(shared: &[&[i64]]) -> Vec<DesignEdgeRecipeReferenceContext> {
        shared
            .iter()
            .enumerate()
            .map(|(ordinal, edges)| {
                json::from_value(cadmpeg_core::json!({
                    "reference_ordinal": ordinal,
                    "result_faces": [],
                    "result_shared_edge_slots": [],
                    "preceding_faces": [],
                    "shared_edge_slots": edges,
                    "changed_shared_edge_slots": []
                }))
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn one_side_pair_selects_the_common_deleted_edge_in_either_order() {
        let contexts = contexts(&[&[30, 31, 32], &[31, 33]]);
        for (header_value, scalar) in [(0, 1), (1, 0)] {
            assert_eq!(
                fan_pair_common_edge(
                    Some(&one_side(header_value, &[scalar])),
                    &contexts,
                    &[31, 40],
                ),
                Some(31)
            );
        }
    }

    #[test]
    fn one_side_pair_keeps_the_deleted_edge_of_several_common_edges() {
        let contexts = contexts(&[&[30, 31], &[30, 31]]);
        assert_eq!(
            fan_pair_common_edge(Some(&one_side(0, &[1])), &contexts, &[31]),
            Some(31)
        );
        assert_eq!(
            fan_pair_common_edge(Some(&one_side(0, &[1])), &contexts, &[30, 31]),
            None
        );
    }

    #[test]
    fn one_side_pair_refuses_an_edge_the_transition_keeps() {
        let contexts = contexts(&[&[30, 31], &[31, 32]]);
        assert_eq!(
            fan_pair_common_edge(Some(&one_side(0, &[1])), &contexts, &[30, 32]),
            None
        );
        assert_eq!(
            fan_pair_common_edge(Some(&one_side(0, &[1])), &contexts, &[]),
            None
        );
    }

    #[test]
    fn one_side_pair_refuses_other_clause_shapes() {
        let contexts = contexts(&[&[31], &[31], &[31]]);
        let deleted = [31];
        for structure in [
            one_side(0, &[0]),
            one_side(0, &[3]),
            one_side(-1, &[1]),
            one_side(0, &[1, 2]),
            one_side(0, &[]),
        ] {
            assert_eq!(
                fan_pair_common_edge(Some(&structure), &contexts, &deleted),
                None
            );
        }
        assert_eq!(fan_pair_common_edge(None, &contexts, &deleted), None);
        assert_eq!(
            fan_pair_common_edge(Some(&structure()), &contexts, &deleted),
            None
        );
    }

    #[test]
    fn one_side_pair_refuses_a_face_without_boundary() {
        let contexts = contexts(&[&[31], &[]]);
        assert_eq!(
            fan_pair_common_edge(Some(&one_side(0, &[1])), &contexts, &[31]),
            None
        );
    }
}
