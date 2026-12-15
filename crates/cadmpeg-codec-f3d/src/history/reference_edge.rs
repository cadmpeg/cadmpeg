// SPDX-License-Identifier: Apache-2.0
//! Resolve the common boundary named by a recipe's primary side.

use crate::records::topology::edge_recipe::DesignEdgeRecipeStructure;
use crate::records::topology::historical_context::DesignEdgeRecipeReferenceContext;
use std::collections::BTreeSet;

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
    let mut common: Option<Vec<i64>> = None;
    for value in [side.header_value, *scalar] {
        let ordinal = usize::try_from(value).ok()?;
        let context = reference_contexts.get(ordinal)?;
        if usize::try_from(context.reference_ordinal).ok()? != ordinal {
            return None;
        }
        match &mut common {
            None => common = Some(context.shared_edge_slots.clone()),
            Some(edges) => edges.retain(|edge| context.shared_edge_slots.contains(edge)),
        }
    }
    let mut edges = common?;
    edges.retain(|edge| transition_deleted_edges.contains(edge));
    edges.sort_unstable();
    edges.dedup();
    match edges.as_slice() {
        [edge] => Some(*edge),
        _ => None,
    }
}

pub(super) fn primary_reference_common_edge(
    structure: &DesignEdgeRecipeStructure,
    mut boundary: impl FnMut(usize) -> Option<(i64, Vec<i64>)>,
) -> Option<i64> {
    if structure.root != 2 || structure.sides.len() != 2 {
        return None;
    }
    let side = structure.sides.first()?;
    let mut ordinals = BTreeSet::new();
    for value in std::iter::once(side.header_value).chain(side.scalars.iter().copied()) {
        if value != 0 {
            ordinals.insert(usize::try_from(value).ok()?.checked_sub(1)?);
        }
    }
    if ordinals.len() < 2 {
        return None;
    }
    let mut faces = BTreeSet::new();
    let mut common: Option<BTreeSet<i64>> = None;
    for ordinal in ordinals {
        let (face, edges) = boundary(ordinal)?;
        faces.insert(face);
        let edges = edges.into_iter().collect::<BTreeSet<_>>();
        match &mut common {
            Some(common) => common.retain(|edge| edges.contains(edge)),
            None => common = Some(edges),
        }
    }
    if faces.len() < 2 {
        return None;
    }
    let common = common?;
    if common.len() == 1 {
        common.into_iter().next()
    } else {
        None
    }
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
