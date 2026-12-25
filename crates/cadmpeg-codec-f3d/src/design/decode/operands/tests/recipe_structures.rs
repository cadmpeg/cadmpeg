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

/// An edge-recipe program whose one counted side has 3,000 payload-prefix
/// splits, so the side search needs more work than its cap allows.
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

    // The same search on a resolvable program completes within the cap and
    // keeps its structure; a cap too small for it skips the structure.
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
    // The tags after the root, the first prelude word, and the header and the
    // scalar of each side.
    for offset in [1, 3, 8, 10, 16, 18] {
        for tag in [-1, 0, 1] {
            assert_eq!(with(offset, tag), structure, "{offset} {tag}");
        }
        for word in [-2, 2] {
            assert!(with(offset, word).is_none(), "{offset} {word}");
        }
    }
    // The delimiters after the second prelude word and after each side.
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
