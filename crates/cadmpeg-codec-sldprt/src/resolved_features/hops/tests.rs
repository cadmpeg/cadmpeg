// SPDX-License-Identifier: Apache-2.0

use super::selection_hops;
use crate::records::FeatureInputLane;
use crate::test_support::hops::Class::{Declared, Tag};
use crate::test_support::hops::{EdgeLane, Hop};

const SIDE: &str = "moFromSktEntSurfIdRep_c";
const END: &str = "moEndFaceSurfIdRep_c";
const FILLET: &str = "moFilletSurfIdRep_c";

fn hops(
    lane: &FeatureInputLane,
    declared: &[&str],
    faces: &[&[u32]],
) -> Vec<Option<Vec<Vec<u32>>>> {
    let mut read = selection_hops(lane, declared.iter().copied(), faces.iter().copied()).hops;
    lane.edge_selections
        .iter()
        .map(|vector| read.remove(&vector.offset))
        .collect()
}

fn lane(vectors: &[&[Option<Hop<'_>>]]) -> FeatureInputLane {
    let mut lane = EdgeLane::new();
    for hops in vectors {
        lane.vector("record", None, &[1], hops);
    }
    lane.lane()
}

#[test]
fn a_tag_names_the_one_class_the_declaration_order_gives_it() {
    let vectors: [&[Option<Hop<'_>>]; 2] = [
        &[
            Some((Declared(SIDE), [9, 100], &[4])),
            Some((Declared(END), [9, 100], &[1, 0])),
        ],
        &[
            Some((Tag(0x150), [9, 100], &[0, 0])),
            Some((Tag(0x140), [9, 100], &[2])),
        ],
    ];
    assert_eq!(
        hops(&lane(&vectors), &[], &[])[1],
        Some(vec![vec![40, 9, 100, 0, 0, 0], vec![74, 9, 100, 0, 2]])
    );
    assert_eq!(hops(&lane(&vectors), &[FILLET], &[])[1], None);
}

#[test]
fn faces_that_give_a_tag_two_classes_name_none() {
    let lane = lane(&[&[Some((Tag(0x140), [9, 100], &[2]))]]);
    assert_eq!(
        hops(
            &lane,
            &[SIDE, FILLET],
            &[&[74, 9, 100, 0, 2], &[72, 9, 100, 0, 2]]
        ),
        [None]
    );
}

#[test]
fn a_class_declared_after_the_first_use_of_a_tag_is_not_its_class() {
    let mut lane = EdgeLane::new();
    lane.vector("record", None, &[1], &[Some((Tag(0x140), [9, 100], &[2]))])
        .declare(FILLET);
    assert_eq!(
        hops(&lane.lane(), &[SIDE], &[]),
        [Some(vec![vec![74, 9, 100, 0, 2]])]
    );
}

#[test]
fn a_vector_with_a_null_or_a_wrapping_hop_is_not_read() {
    let side = Some((Declared(SIDE), [9, 100], &[4][..]));
    let wrapping = Some((Declared("moMirPatternSurfIdRep_c"), [9, 100], &[][..]));
    assert_eq!(hops(&lane(&[&[side, None]]), &[], &[]), [None]);
    assert_eq!(hops(&lane(&[&[wrapping, side]]), &[], &[]), [None]);
}

#[test]
fn declaration_order_survives_an_impossible_candidate_join() {
    let third = "moFromSktEnt3IntSurfIdRep_c";
    let lane = lane(&[
        &[Some((Tag(0x140), [9, 100], &[2]))],
        &[Some((Tag(0x150), [9, 100], &[2, 0]))],
        &[Some((Tag(0x160), [9, 100], &[2, 0, 3]))],
    ]);
    let faces: &[&[u32]] = &[&[74, 9, 100, 0, 2], &[40, 9, 100, 0, 2, 0]];
    let read = selection_hops(&lane, [SIDE, END, third].into_iter(), faces.iter().copied());
    assert_eq!(read.contradicted, [0x160]);
    assert_eq!(read.classes.get(&0x140), Some(&SIDE));
    assert_eq!(read.classes.get(&0x150), Some(&END));
    assert_eq!(read.classes.get(&0x160), None);
    let read = read.hops;
    let expected = [
        vec![74, 9, 100, 0, 2],
        vec![40, 9, 100, 0, 2, 0],
        vec![83, 9, 100, 0, 2, 0, 3],
    ];
    for (vector, list) in lane.edge_selections.iter().zip(expected) {
        assert_eq!(read.get(&vector.offset), Some(&vec![list]));
    }
}

#[test]
fn a_wrapped_list_opens_into_its_hop_its_words_and_the_inner_list() {
    for (list, words) in [
        (&[59, 20, 9, 0, 36, 47, 5, 0][..], &[][..]),
        (&[132, 20, 9, 0, 1, 36, 47, 5, 0], &[1]),
        (&[124, 20, 9, 0, 0, 2, 36, 47, 5, 0], &[0, 2]),
    ] {
        let wrapped = super::split_wrapped(list).expect("a wrapping class");
        assert_eq!((wrapped.code, wrapped.producer), (list[0], 20));
        assert_eq!(wrapped.words, words);
        assert_eq!(wrapped.inner, [36, 47, 5, 0]);
    }
    assert!(super::split_wrapped(&[36, 47, 5, 0]).is_none());
    assert!(super::split_wrapped(&[59, 20, 9, 1, 36, 47, 5, 0]).is_none());
}

#[test]
fn a_circular_hop_names_a_signed_instance() {
    assert_eq!(super::circular_instance(52, &[3]), Some(3));
    assert_eq!(super::circular_instance(124, &[3, 0]), Some(3));
    assert_eq!(super::circular_instance(124, &[0, 3]), Some(-3));
    assert_eq!(super::circular_instance(124, &[1, 3]), None);
    assert_eq!(super::circular_instance(57, &[1, 0]), None);
}

#[test]
fn tags_that_join_only_the_same_class_take_their_declaration_order() {
    let vectors: [&[Option<Hop<'_>>]; 2] = [
        &[
            Some((Declared(END), [9, 100], &[1, 0])),
            Some((Declared(SIDE), [9, 100], &[4])),
        ],
        &[
            Some((Tag(0x118), [9, 100], &[1, 100_000])),
            Some((Tag(0x11b), [9, 100], &[11])),
        ],
    ];
    let first: &[u32] = &[74, 9, 100, 0, 1];
    let side: &[u32] = &[74, 9, 100, 0, 11];
    assert_eq!(
        hops(&lane(&vectors), &[], &[first, side])[1],
        Some(vec![vec![40, 9, 100, 0, 1, 100_000], side.to_vec()])
    );
}

#[test]
fn of_two_tags_that_join_one_class_only_the_one_that_the_order_allows_has_it() {
    const DRAFTED: &str = "moBackDraftSurfIdRep_c";
    let mut lane = EdgeLane::new();
    lane.vector("record", None, &[1], &[Some((Tag(0x140), [9, 100], &[4]))])
        .declare(DRAFTED)
        .vector("record", None, &[1], &[Some((Tag(0x250), [9, 100], &[4]))]);
    let side: &[u32] = &[74, 9, 100, 0, 4];
    let lane = lane.lane();
    assert_eq!(
        hops(&lane, &[SIDE, FILLET], &[side]),
        [Some(vec![side.to_vec()]), None]
    );
    let read = selection_hops(&lane, [SIDE, FILLET].into_iter(), [side].into_iter());
    assert_eq!(read.classes.get(&0x140), Some(&SIDE));
    assert_ne!(read.classes.get(&0x250), Some(&SIDE));
    assert!(read.contradicted.is_empty());
}

/// The classes of four tags from `0x140` to `0x170` in a lane whose classes
/// `Config-N` declares: the first two tags join only the class of `first`, the
/// last two only that of `last`.
fn contested(
    declared: &[&'static str],
    first: (&[u32], &[u32]),
    last: (&[u32], &[u32]),
) -> Vec<Option<&'static str>> {
    const TAGS: [u16; 4] = [0x140, 0x150, 0x160, 0x170];
    let mut lane = EdgeLane::new();
    for (tag, own) in TAGS.into_iter().zip([first.1, first.1, last.1, last.1]) {
        lane.vector("record", None, &[1], &[Some((Tag(tag), [9, 100], own))]);
    }
    let lane = lane.lane();
    let faces = [first.0, last.0].into_iter();
    let read = selection_hops(&lane, declared.iter().copied(), faces);
    assert!(read.contradicted.is_empty());
    let named = |tag| {
        let found = read.classes.get(tag)?;
        Some(*declared.iter().find(|name| *name == found).unwrap())
    };
    TAGS.iter().map(named).collect()
}

#[test]
fn several_contested_classes_are_settled_together_or_not_at_all() {
    const DRAFT: &str = "moDraftSurfIdRep_c";
    const SIMPLE: &str = "moSimpleSurfIdRep_c";
    const RADIATE: &str = "moRadiateSurfIdRep_c";
    const THIN: &str = "moThinOffsetSurfIdRep_c";
    let draft: (&[u32], &[u32]) = (&[70, 9, 100, 0, 4], &[4]);
    let end: (&[u32], &[u32]) = (&[40, 9, 100, 0, 2, 0], &[2, 0]);
    // Each class alone has one possible tag, but the two tags stand in the
    // wrong order for the declarations.
    let crossed = [FILLET, SIMPLE, END, DRAFT, RADIATE, THIN];
    assert_eq!(contested(&crossed, draft, end), [None; 4]);
    // Each of the two tags of a class can have it.
    let open = [FILLET, SIMPLE, DRAFT, END, RADIATE, THIN];
    assert_eq!(contested(&open, draft, end), [None; 4]);
    // No tag can have a class, because the classes are fewer than the tags.
    assert_eq!(contested(&[DRAFT, END], draft, end), [None; 4]);
    // One tag of each class can have it, and both together.
    let settled = [DRAFT, FILLET, END, RADIATE, THIN];
    assert_eq!(
        contested(&settled, draft, end),
        [Some(DRAFT), Some(FILLET), Some(END), None]
    );
}

#[test]
fn a_tag_without_a_map_index_opens_no_hop() {
    let lane = lane(&[
        &[Some((Tag(0x150), [9, 100], &[2]))],
        &[Some((Tag(0), [9, 100], &[7]))],
    ]);
    assert_eq!(
        hops(&lane, &[SIDE], &[]),
        [Some(vec![vec![74, 9, 100, 0, 2]]), None]
    );
}

#[test]
fn idrep2_declarations_keep_their_tag_order() {
    const DERIVED2: &str = "moDerivedSurfIdRep2_c";
    let lane = lane(&[
        &[Some((Tag(0x140), [9, 100], &[2]))],
        &[Some((Tag(0x150), [9, 100], &[4]))],
    ]);
    let read = selection_hops(&lane, [DERIVED2, SIDE].into_iter(), std::iter::empty());
    assert_eq!(read.classes.get(&0x140), Some(&DERIVED2));
    assert_eq!(read.classes.get(&0x150), Some(&SIDE));
}

#[test]
fn a_vector_of_more_than_64_hops_is_read() {
    let entries = vec![Some((Declared(SIDE), [9, 100], &[4][..])); 65];
    let expected = vec![vec![74, 9, 100, 0, 4]; 65];
    assert_eq!(hops(&lane(&[&entries]), &[], &[]), [Some(expected)]);
}
