use std::collections::BTreeMap;

use super::{fields, Field};
use crate::test_support::carchive::inline_declaration;
use crate::test_support::history::{in_place_block, in_place_feature, nameless_feature};

/// The object identifier of the feature whose block holds the input.
const OUTER: u32 = 41;
/// Twelve bytes that state a built and a suppressed feature.
const BUILT: [u8; 12] = [0; 12];
const SUPPRESSED: [u8; 12] = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
/// The last bytes of an input written in place.
const VALUES: [u8; 4] = [9; 4];

/// The offset of the flag of the last block of `bytes`, which ends with
/// [`in_place_block`] of `head`.
fn flag_at(bytes: &[u8], head: &[u8]) -> usize {
    bytes.len() - in_place_block(head).len() + head.len() - 8
}

/// The outer feature with a nameless feature and [`VALUES`] in its input.
fn outer(head: &[u8]) -> Vec<u8> {
    in_place_feature(
        "B",
        OUTER,
        &[nameless_feature(), VALUES.to_vec()].concat(),
        head,
    )
}

#[test]
fn the_flag_is_that_of_the_outer_block_and_not_of_the_block_in_its_input() {
    for head in [BUILT, SUPPRESSED] {
        let bytes = outer(&head);
        let at = flag_at(&bytes, &head);
        assert_eq!(bytes[at], head[4]);
        assert_eq!(fields(&bytes), BTreeMap::from([(OUTER, Field::At(at))]));
    }
}

#[test]
fn blocks_nested_in_place_each_give_their_own_flag() {
    const INNER: u32 = 42;
    let inner = in_place_feature("C", INNER, &VALUES, &SUPPRESSED);
    let inputs = [
        inline_declaration("moOuter_c"),
        inner.clone(),
        VALUES.to_vec(),
    ]
    .concat();
    let bytes = in_place_feature("B", OUTER, &inputs, &BUILT);
    let inner_at = bytes
        .windows(inner.len())
        .position(|window| window == inner)
        .unwrap()
        + flag_at(&inner, &SUPPRESSED);
    assert_eq!(
        fields(&bytes),
        BTreeMap::from([
            (OUTER, Field::At(flag_at(&bytes, &BUILT))),
            (INNER, Field::At(inner_at)),
        ])
    );
}

#[test]
fn zero_in_a_longer_zero_run_or_before_a_count_is_not_settled() {
    let count = [0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0];
    for head in [[0; 20].as_slice(), &count] {
        assert_eq!(
            fields(&outer(head)),
            BTreeMap::from([(OUTER, Field::Unsettled)])
        );
    }
}

#[test]
fn one_in_a_longer_zero_run_is_the_flag() {
    let head = [[0; 8].as_slice(), &SUPPRESSED].concat();
    let bytes = outer(&head);
    let at = flag_at(&bytes, &head);
    assert_eq!(bytes[at], 1);
    assert_eq!(fields(&bytes), BTreeMap::from([(OUTER, Field::At(at))]));
}

#[test]
fn another_value_or_a_word_beside_the_flag_gives_no_field() {
    for (at, value) in [(4, 2), (0, 1), (6, 1)] {
        let mut head = BUILT;
        head[at] = value;
        assert_eq!(fields(&outer(&head)), BTreeMap::new(), "{at}");
    }
}

#[test]
fn a_lane_whose_blocks_do_not_pair_gives_no_field() {
    let bytes = outer(&SUPPRESSED);
    let end_without_header = [in_place_block(&SUPPRESSED), bytes.clone()].concat();
    let end_after = [bytes.clone(), in_place_block(&SUPPRESSED)].concat();
    let header_without_end = {
        let whole = outer(&SUPPRESSED);
        let cut = whole.len() - in_place_block(&SUPPRESSED).len();
        [bytes, whole[..cut].to_vec()].concat()
    };
    for bytes in [end_without_header, end_after, header_without_end] {
        assert_eq!(fields(&bytes), BTreeMap::new());
    }
}
