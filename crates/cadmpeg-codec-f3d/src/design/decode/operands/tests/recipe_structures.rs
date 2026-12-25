// SPDX-License-Identifier: Apache-2.0
use super::super::recipe_structure::{
    edge_recipe_structure, edge_recipe_structure_within, face_recipe_nodes, RECIPE_SIDE_SEARCH_WORK,
};
use super::super::FaceRecipeProgramKind;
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

#[test]
fn face_recipe_nodes_split_at_each_node_marker() {
    let program = [0, -1, 4, -1, -1, 2, 7];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let nodes = face_recipe_nodes(
        &ctx,
        &program,
        0,
        FaceRecipeProgramKind::Counted { header_value: 4 },
        &mut 0,
    )
    .unwrap()
    .unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].program, [-1, -1, 2, 7]);
    assert_eq!(nodes[0].byte_offset, 12);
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
fn edge_recipe_admits_variable_preludes_single_headers_and_empty_extended_payloads() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for prelude in [
        vec![-1, -1, 2, 0, 1, 1, 0],
        vec![0, 1, 1, 1, -1],
        vec![0, 0, 2, 1, 1, 2, 0],
    ] {
        for field in [
            vec![0],
            vec![0, -1, 0, 0, -1],
            vec![0, 0, 0, 0, -1],
            vec![2, 0, 0, 0, -1, 0, -1, 0, 0, -1],
        ] {
            for tag in [-1, 0, 1] {
                let mut program = prelude.clone();
                program.extend_from_slice(&[1, 1, 1, 0, 1]);
                program.extend_from_slice(&field);
                program.extend_from_slice(&[0, tag]);
                let parsed = edge_recipe_structure(&ctx, &program)
                    .unwrap()
                    .expect("one complete side");
                assert_eq!(parsed.root, 1);
                assert_eq!(parsed.sides.len(), 1);
                assert_eq!(parsed.sides[0].header_value, 0);
                assert!(parsed.sides[0].scalars.is_empty());
                assert_eq!(parsed.sides[0].payload_prefix, field);
                assert!(parsed.sides[0].entries.is_empty());
                program.pop();
                assert!(edge_recipe_structure(&ctx, &program).unwrap().is_none());
                program.push(2);
                assert!(edge_recipe_structure(&ctx, &program).unwrap().is_none());
            }
        }
    }
}

#[test]
fn edge_recipe_requires_valid_prelude_ordinals_tags_and_complete_terminal() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let program = [-1, -1, 2, 0, -1, 1, -1, 1, -1, 1, 0, -1, 0, 0, -1];
    assert!(edge_recipe_structure(&ctx, &program).unwrap().is_some());
    for offset in [0, 1, 2, 3, 4, 5, 6, 8, 11, 14] {
        let mut invalid = program;
        invalid[offset] = 9;
        assert!(
            edge_recipe_structure(&ctx, &invalid).unwrap().is_none(),
            "offset {offset}"
        );
    }
    for invalid in [
        vec![0, -1, 0],
        vec![0, -1, 1, 2, -1, 1, -1, 1, 0, -1, 0, 0, -1],
        vec![0, 2, 1, 1, -1, 1, -1, 1, 0, -1, 0, 0, -1],
    ] {
        assert!(edge_recipe_structure(&ctx, &invalid).unwrap().is_none());
    }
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
fn face_recipe_second_prelude_counts_its_side_clauses() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let single = [
        1, -1, 0, -1, 1, -1, 2, 0, -1, 1, -1, 0, 1, 0, 2, 1, 1, 1, 1, 0, 1, -1,
    ];
    let structure = super::super::recipe_structure::face_recipe_structure(&ctx, &single)
        .unwrap()
        .unwrap();
    assert_eq!((structure.root, structure.prelude), (1, [0, 1]));
    let [side] = structure.sides.as_slice() else {
        panic!("one side clause");
    };
    assert_eq!((side.header_value, side.scalars.as_slice()), (0, &[1][..]));
    assert_eq!(side.entries.len(), 1);

    let mut double = single.to_vec();
    double[4] = 2;
    assert!(
        super::super::recipe_structure::face_recipe_structure(&ctx, &double)
            .unwrap()
            .is_none()
    );

    let two = [
        0, -1, 2, -1, 2, -1, 2, 0, -1, 1, -1, 0, 0, -1, 2, 0, -1, 1, -1, 0, 0, -1,
    ];
    assert_eq!(
        super::super::recipe_structure::face_recipe_structure(&ctx, &two)
            .unwrap()
            .unwrap()
            .sides
            .len(),
        2
    );
    for count in [0, 1, 3] {
        let mut miscounted = two;
        miscounted[4] = count;
        assert!(
            super::super::recipe_structure::face_recipe_structure(&ctx, &miscounted)
                .unwrap()
                .is_none()
        );
    }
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
