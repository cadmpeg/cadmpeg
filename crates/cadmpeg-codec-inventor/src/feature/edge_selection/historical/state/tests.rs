// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use cadmpeg_asm::sab::{Record, Token};

use super::*;
use crate::feature::history_states::stream_subtype_table;
use crate::pmdc::PmDcReference;
use cadmpeg_asm::test_support::sab::record;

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

/// A `{ref N}` of a state counts the definitions of the whole stream, also
/// those of revisions that the state does not hold.
#[test]
fn a_spline_reference_of_a_state_counts_the_definitions_of_the_stream() {
    use super::super::super::geometry::tests::quadratic_edge_records;
    let mut records = quadratic_edge_records(2.0);
    let mut defining = records.pop().expect("spline carrier");
    defining.index = 40;
    let mut other = quadratic_edge_records(-2.0).pop().expect("spline carrier");
    other.index = 50;
    records.push(record(
        6,
        "intcurve",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::False,
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(0),
            Token::SubtypeClose,
        ],
    ));
    records.push(attribute(7, 1, 9, 29, 0));
    // The revision that defines the spline comes first in the stream, and the
    // state does not hold it.
    let removed = i64::try_from(records.len()).expect("revision");
    records.push(defining);
    records.push(other);
    let archive = records
        .into_iter()
        .enumerate()
        .map(|(at, mut record)| {
            let revision = i64::try_from(at).expect("revision");
            record.offset = at;
            (revision, record)
        })
        .collect::<HashMap<_, _>>();
    let before = archive
        .iter()
        .filter(|(revision, _)| **revision != removed)
        .map(|(revision, record)| (i64::try_from(record.index).expect("slot"), *revision))
        .collect();
    let selector = StoredSelector {
        source: 9,
        generators: vec![5],
        secondary: Vec::new(),
        key: 29,
        body: PmDcReference::from_packed(1),
        body_source: 1,
        item: PmDcReference::from_packed(8),
        context: PmDcReference::from_packed(1),
    };
    let edges = resolve(
        &crate::native::test_ctx(),
        Stream {
            archive: &archive,
            subtypes: &stream_subtype_table(&archive, None),
        },
        &attributes(&archive, 44),
        &HashMap::from([(9, &selector)]),
        &[9],
        &before,
        &BTreeMap::from([(1, None)]),
    )
    .expect("no resource refusal");
    // The parameter midpoint of the curve with the middle pole (1, 2, 0.5).
    let interior = edges[&9].geometry.interior.as_raw();
    assert!((interior.y - 10.0).abs() < 1.0e-9, "{interior:?}");
}
