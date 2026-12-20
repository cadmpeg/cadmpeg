// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use cadmpeg_asm::sab::{Record, Token};

use super::*;

fn record(index: usize, name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index,
        name: name.to_owned(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

/// A schema-44 `INV_NMX_MATCHED_ATTRIB` attribute of qualifier `qualifier`
/// that names the edge record `owner` for the pair (`source`, `key`).
fn attribute(index: usize, owner: i64, source: i64, key: i64, qualifier: i64) -> Record {
    let tokens = vec![
        Token::Ref(-1),
        Token::Long(-1),
        Token::Ref(-1),
        Token::Ref(-1),
        Token::Ref(owner),
        Token::Str("INV_NMX_MATCHED_ATTRIB".to_owned()),
        Token::Long(1),
        Token::Long(44),
        Token::Long(1),
        Token::Long(source),
        Token::Long(-1),
        Token::Long(key),
        Token::Long(qualifier),
    ];
    record(index, "ATTRIB_CUSTOM-attrib", tokens)
}

fn archive(records: Vec<Record>) -> HashMap<i64, Record> {
    records
        .into_iter()
        .enumerate()
        .map(|(revision, record)| (i64::try_from(revision).expect("revision"), record))
        .collect()
}

fn edge_owner(index: usize) -> Record {
    record(index, "edge", vec![Token::Ref(-1)])
}

fn vertex_owner(index: usize) -> Record {
    record(index, "vertex", vec![Token::Ref(-1)])
}

/// The archive of the state tests: matched attributes on the edge owners 11
/// and 12 and on the vertex owner 13, and the owner records themselves.
fn owner_archive() -> HashMap<i64, Record> {
    archive(vec![
        attribute(4, 11, 9, 29, 0),
        attribute(5, 12, 9, 29, 0),
        attribute(6, 11, 9, 30, 1),
        attribute(7, 13, 9, 29, 1),
        edge_owner(11),
        edge_owner(12),
        vertex_owner(13),
    ])
}

#[test]
fn attributes_hold_every_matched_attribute_with_its_qualifier() {
    let archive = owner_archive();
    let attributes = attributes(&archive, 44);
    assert_eq!(attributes.len(), 4);
    assert_eq!(attributes[0].pair, (9, 29));
    assert_eq!(attributes[0].owner, 11);
    assert_eq!(attributes[0].slot, 4);
    assert_eq!(attributes[0].qualifier, 0);
    assert_eq!(attributes[2].pair, (9, 29));
    assert_eq!(attributes[2].owner, 13);
    assert_eq!(attributes[2].qualifier, 1);
    assert_eq!(attributes[3].pair, (9, 30));
    assert_eq!(attributes[3].owner, 11);
    assert_eq!(attributes[3].qualifier, 1);
    assert_eq!(named_slots(&attributes), vec![4, 5, 6, 7, 11, 12, 13]);
}

type StateRevisions = BTreeMap<i64, i64>;
type LaterRevisions = BTreeMap<i64, Option<i64>>;

/// The state before a treatment and two states after it: one that removes the
/// owners 11 and 12, and one that keeps every owner at its revision.
fn states() -> (StateRevisions, LaterRevisions, LaterRevisions) {
    let before = BTreeMap::from([(4, 0), (5, 1), (6, 2), (7, 3), (11, 4), (12, 5), (13, 6)]);
    let removed = BTreeMap::from([(11, None), (12, None), (13, Some(6))]);
    let kept = BTreeMap::from([(11, Some(4)), (12, Some(5)), (13, Some(6))]);
    (before, removed, kept)
}

#[test]
fn pieces_are_the_edge_owners_that_the_step_after_the_state_removes_or_changes() {
    let archive = owner_archive();
    let attributes = attributes(&archive, 44);
    let (before, removed, kept) = states();
    // The pair (9, 29) names the edge owners 11 and 12 and the vertex owner
    // 13; only the edge owners become pieces, and only when the step removes
    // them.
    assert_eq!(
        pieces(&attributes, (9, 29), &archive, &before, &removed),
        vec![(11, false), (12, false)]
    );
    assert!(pieces(&attributes, (9, 29), &archive, &before, &kept).is_empty());
    // The pair (9, 30) names the edge owner 11 through an attribute whose
    // qualifier is not zero; the piece carries that assumption.
    assert_eq!(
        pieces(&attributes, (9, 30), &archive, &before, &removed),
        vec![(11, true)]
    );
    assert!(pieces(&attributes, (9, 30), &archive, &before, &kept).is_empty());
}

#[test]
fn a_pair_whose_attribute_is_not_live_in_the_state_has_no_piece() {
    let archive = owner_archive();
    let attributes = attributes(&archive, 44);
    let (_, removed, _) = states();
    // The attribute at slot 4 is not live in this state.
    let before = BTreeMap::from([(5, 1), (6, 2), (7, 3), (11, 4), (12, 5), (13, 6)]);
    assert_eq!(
        pieces(&attributes, (9, 29), &archive, &before, &removed),
        vec![(12, false)]
    );
}

fn edge(index: usize, refs: &[i64]) -> Record {
    let mut tokens = vec![Token::Ref(-1), Token::Long(-1)];
    tokens.extend(refs.iter().copied().map(Token::Ref));
    record(index, "edge", tokens)
}

fn vertex(index: usize, point: i64) -> Record {
    let mut tokens = vec![Token::Ref(-1), Token::Long(-1), Token::Long(0)];
    tokens.extend([Token::Ref(-1), Token::Long(-1), Token::Ref(point)]);
    record(index, "vertex", tokens)
}

fn point(index: usize) -> Record {
    record(index, "point", vec![Token::Ref(-1), Token::Long(-1)])
}

#[test]
fn the_window_holds_the_records_that_reach_from_the_edge_within_the_depth() {
    let archive = archive(vec![
        edge(20, &[-1, 21, -1, 22, -1, 30]),
        vertex(21, 23),
        vertex(22, 24),
        point(23),
        point(24),
        record(30, "straight", vec![Token::Ref(-1)]),
    ]);
    let versions = BTreeMap::from([(20, 0), (21, 1), (22, 2), (23, 3), (24, 4), (30, 5)]);
    let records = window(&archive, &versions, &[20]);
    let mut slots = records.keys().copied().collect::<Vec<_>>();
    slots.sort_unstable();
    assert_eq!(slots, vec![20, 21, 22, 23, 24, 30]);
}

#[test]
fn the_window_skips_records_that_the_state_does_not_hold() {
    let archive = archive(vec![
        edge(20, &[-1, 21, -1, 22, -1, 30]),
        vertex(21, 23),
        vertex(22, 24),
        point(23),
        point(24),
        record(30, "straight", vec![Token::Ref(-1)]),
    ]);
    let versions = BTreeMap::from([(20, 0), (21, 1), (23, 3), (30, 5)]);
    let records = window(&archive, &versions, &[20]);
    let mut slots = records.keys().copied().collect::<Vec<_>>();
    slots.sort_unstable();
    assert_eq!(slots, vec![20, 21, 23, 30]);
}
