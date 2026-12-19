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

#[test]
fn attributes_hold_the_edge_pairs_of_qualifier_zero() {
    let archive = archive(vec![
        attribute(4, 11, 9, 29, 0),
        attribute(5, 12, 9, 29, 0),
        attribute(6, 11, 9, 30, 1),
        record(7, "edge", vec![Token::Ref(-1)]),
    ]);
    let attributes = attributes(&archive, 44);
    assert_eq!(attributes.len(), 2);
    assert_eq!(attributes[0].pair, (9, 29));
    assert_eq!(attributes[0].owner, 11);
    assert_eq!(attributes[0].slot, 4);
    assert_eq!(attributes[1].owner, 12);
    assert_eq!(named_slots(&attributes), vec![4, 5, 11, 12]);
}

/// The state before a treatment: revision 0 of slots 4 and 11, revision 1 of
/// slot 5, and revision 0 of slot 12. The state after it keeps slots 4, 5, and
/// 11 and stores slot 12 at revision 3.
fn states() -> (BTreeMap<i64, i64>, BTreeMap<i64, Option<i64>>) {
    let before = BTreeMap::from([(4, 0), (5, 1), (11, 0), (12, 0)]);
    let after = BTreeMap::from([(4, Some(0)), (5, Some(1)), (11, Some(0)), (12, Some(3))]);
    (before, after)
}

#[test]
fn pieces_are_the_edges_that_the_step_after_the_state_removes_or_changes() {
    let archive = archive(vec![attribute(4, 11, 9, 29, 0), attribute(5, 12, 9, 29, 0)]);
    let attributes = attributes(&archive, 44);
    let (before, after) = states();
    assert_eq!(pieces(&attributes, (9, 29), &before, &after), vec![12]);
    assert!(pieces(&attributes, (9, 30), &before, &after).is_empty());
    let unchanged = BTreeMap::from([(11, Some(0)), (12, Some(0))]);
    assert!(pieces(&attributes, (9, 29), &before, &unchanged).is_empty());
    let gone = BTreeMap::from([(11, None), (12, None)]);
    assert_eq!(pieces(&attributes, (9, 29), &before, &gone), vec![11, 12]);
}

#[test]
fn a_pair_whose_attribute_is_not_live_in_the_state_has_no_piece() {
    let archive = archive(vec![attribute(4, 11, 9, 29, 0)]);
    let attributes = attributes(&archive, 44);
    let (_, after) = states();
    let before = BTreeMap::from([(4, 0), (11, 0)]);
    assert!(pieces(&attributes, (9, 29), &before, &after).is_empty());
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
