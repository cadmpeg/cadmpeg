// SPDX-License-Identifier: Apache-2.0

use super::super::recipe_structure::{
    edge_recipe_structure, edge_recipe_structure_within, RECIPE_SIDE_SEARCH_WORK,
};
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodePolicy, ResourceDimension, WorkBudget,
};
use cadmpeg_core::CodecError;

const EDGE_RECIPE: [i32; 25] = [
    -1, -1, 2, 0, -1, 1, -1, 1, -1, 2, 0, -1, 1, -1, 0, 1, 1, 4, 1, 1, 1, 4, 4, 4, -1,
];

#[test]
fn edge_recipe_structure_refuses_recursion_limit() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 0;

    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    assert!(matches!(
        edge_recipe_structure(&ctx, &EDGE_RECIPE),
        Err(CodecError::ResourceLimit(failure))
            if failure.dimension == ResourceDimension::RecursionDepth
                && failure.operation == "f3d recipe side recursion"
    ));
}

fn exhausting_edge_recipe_program() -> Vec<i32> {
    let mut program = vec![-1, -1, 2, 0, -1, 1, -1];
    program.extend_from_slice(&[1, -1, 2, 5, -1, 7, -1]);
    program.extend_from_slice(&[0; 3000]);
    program
}

#[test]
fn edge_recipe_side_search_skips_the_structure_past_its_work_cap() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let program = exhausting_edge_recipe_program();
    assert_eq!(edge_recipe_structure(&ctx, &program).unwrap(), None);
    let budget = WorkBudget::new(RECIPE_SIDE_SEARCH_WORK);
    assert_eq!(
        edge_recipe_structure_within(&ctx, &budget, &program).unwrap(),
        None
    );
    assert!(budget.exhausted());
    assert_eq!(ctx.resource_refusal(), None);

    let budget = WorkBudget::new(RECIPE_SIDE_SEARCH_WORK);
    assert!(edge_recipe_structure_within(&ctx, &budget, &EDGE_RECIPE)
        .unwrap()
        .is_some());
    assert!(!budget.exhausted());
    let budget = WorkBudget::new(1);
    assert_eq!(
        edge_recipe_structure_within(&ctx, &budget, &EDGE_RECIPE).unwrap(),
        None
    );
    assert!(budget.exhausted());
}

#[test]
fn a_topology_triplet_can_end_at_another_loop_vertex() {
    let entries = |words: [i32; 8]| super::super::recipe_structure::edge_recipe_entries(&words);
    let end_at = std::num::NonZeroU32::new;
    for (words, ends) in [
        ([0, 6, 3, 3, 4, 5, 2, 5], [end_at(4), None]),
        ([0, 6, 2, 2, 5, 6, 6, 1], [end_at(5), end_at(1)]),
    ] {
        let read = entries(words).expect("one entry");
        for (triplet, (stored, end)) in read[0]
            .topology_triplets
            .iter()
            .zip(words[2..].chunks_exact(3).zip(ends))
        {
            assert_eq!(i64::from(triplet.outer.get()), i64::from(stored[0]));
            assert_eq!(triplet.middle, stored[1]);
            assert_eq!(triplet.outer_end, end);
            assert_eq!(triplet.incident, None);
        }
    }
    for third in [-1, 0, 7] {
        assert_eq!(entries([0, 6, 3, 3, third, 5, 2, 5]), None, "{third}");
    }
    assert_eq!(entries([0, 6, 7, 6, 2, 5, 2, 5]), None);
}

#[test]
fn face_recipe_retains_its_tag_delimiter_and_header_count_domain() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let program = [
        0, -1, 2, -1, 2, -1, 2, 0, -1, 1, -1, 0, 0, -1, 2, 0, -1, 1, -1, 0, 0, -1,
    ];
    let with = |offset: usize, word: i32| {
        let mut program = program;
        program[offset] = word;
        super::super::recipe_structure::face_recipe_structure(&ctx, &program).unwrap()
    };
    let structure = with(1, -1);
    assert!(structure.is_some());
    for offset in [1, 3, 8, 10, 16, 18] {
        for tag in [-1, 0, 1, 2, 7] {
            assert_eq!(with(offset, tag), structure, "{offset} {tag}");
        }
        assert!(with(offset, -2).is_none(), "{offset}");
    }
    for offset in [5, 13, 21] {
        assert_eq!(with(offset, 0), structure, "{offset}");
        assert!(with(offset, 1).is_none(), "{offset}");
    }
    let mut single_header = program.to_vec();
    single_header[6] = 1;
    single_header.drain(9..11);
    assert!(
        super::super::recipe_structure::face_recipe_structure(&ctx, &single_header)
            .unwrap()
            .is_none()
    );
}

#[test]
fn edge_recipe_takes_the_ordinal_of_each_closing_table_entry_as_a_tag() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let with = |offset: usize, word: i32| {
        let mut program = EDGE_RECIPE;
        program[offset] = word;
        edge_recipe_structure(&ctx, &program).unwrap()
    };
    let structure = with(4, -1);
    assert!(structure.is_some());
    for offset in [4, 6, 11, 13] {
        for tag in [2, 7] {
            assert_eq!(with(offset, tag), structure, "{offset} {tag}");
        }
        assert!(with(offset, -2).is_none(), "{offset}");
    }
    for delimiter in [8, 24] {
        assert!(with(delimiter, 2).is_none(), "{delimiter}");
    }
    let counted = |tag: i32| {
        let mut program = vec![0, tag, 2, 1, tag, 2, tag];
        program.extend(&EDGE_RECIPE[7..]);
        edge_recipe_structure(&ctx, &program).unwrap()
    };
    assert_eq!(counted(2), structure);
}

#[test]
fn an_edge_recipe_without_clauses_takes_each_closing_table_ordinal_as_a_tag() {
    use super::super::recipe_structure::names_faces_without_clauses;
    assert!(names_faces_without_clauses(&[-1, -1, 2, 0, 2, 1, 3, 0, -1]));
    assert!(!names_faces_without_clauses(&[-1, -1, 2, 0, 2, 1, 3, 0, 2]));
}

#[test]
fn face_recipe_side_prefix_scan_is_linear_on_long_dead_tail() {
    let mut words = vec![2, 0, -1, 1, -1, 0, 0, -1];
    words.extend(std::iter::repeat_n(0, 5000));
    let budget = WorkBudget::new(32);
    let candidates = super::super::recipe_structure::edge_recipe_counted_side_candidates(
        &budget,
        &words,
        super::super::recipe_structure::RecipeSideGrammar::Face,
    );
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].0.payload_prefix, vec![0]);
    assert!(!budget.exhausted());
}

#[test]
fn a_face_recipe_prefix_reads_a_later_edge_of_ordinal_zero() {
    let prefix = [2, 3, -1, 0, 0, -1, 0, -1, 0, 0, -1];
    let mut words = vec![2, 0, -1, 1, -1];
    words.extend(prefix);
    words.extend([1, 0, 6, 2, 2, 5, 6, 6, 1]);
    let budget = WorkBudget::new(1_000);
    let candidates = super::super::recipe_structure::edge_recipe_counted_side_candidates(
        &budget,
        &words,
        super::super::recipe_structure::RecipeSideGrammar::Face,
    );
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].0.payload_prefix, prefix);
}
