// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;

use cadmpeg_asm::sab::{Record, Token};

use super::*;
use crate::feature::history_states::{stream_subtype_table, Chain, StateIndex};
use crate::pmdc::PmDcReference;
use cadmpeg_asm::test_support::sab::record;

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

fn selector() -> StoredSelector {
    StoredSelector {
        source: 9,
        generators: vec![5],
        secondary: Vec::new(),
        key: 29,
        body: PmDcReference::from_packed(1),
        body_source: 1,
        item: PmDcReference::from_packed(8),
        context: PmDcReference::from_packed(1),
    }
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

type StateRevisions = SlotVersions;
type LaterRevisions = HashMap<i64, Option<i64>, FastBuildHasher>;

fn slot_versions(entries: impl IntoIterator<Item = (i64, i64)>) -> SlotVersions {
    let mut versions = SlotVersions::new(0);
    for (slot, revision) in entries {
        versions.insert(slot, revision);
    }
    versions
}

fn states() -> (StateRevisions, LaterRevisions, LaterRevisions) {
    let before = slot_versions([(4, 0), (5, 1), (6, 2), (7, 3), (11, 4), (12, 5), (13, 6)]);
    let removed = [(11, None), (12, None), (13, Some(6))]
        .into_iter()
        .collect();
    let kept = [(11, Some(4)), (12, Some(5)), (13, Some(6))]
        .into_iter()
        .collect();
    (before, removed, kept)
}

#[test]
fn pieces_are_the_edge_owners_that_the_step_after_the_state_removes_or_changes() {
    let archive = owner_archive();
    let attributes = attributes(&archive, 44);
    let (before, removed, kept) = states();
    assert_eq!(
        pieces(&attributes, (9, 29), &archive, &before, &removed),
        vec![(11, false), (12, false)]
    );
    assert!(pieces(&attributes, (9, 29), &archive, &before, &kept).is_empty());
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
    let before = slot_versions([(5, 1), (6, 2), (7, 3), (11, 4), (12, 5), (13, 6)]);
    assert_eq!(
        pieces(&attributes, (9, 29), &archive, &before, &removed),
        vec![(12, false)]
    );
}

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
    let before = slot_versions(
        archive
            .iter()
            .filter(|(revision, _)| **revision != removed)
            .map(|(revision, record)| (i64::try_from(record.index).expect("slot"), *revision)),
    );
    let selector = selector();
    let key = selector.key().expect("item");
    let edges = resolve(
        &crate::native::test_ctx(),
        Stream {
            archive: &archive,
            subtypes: &stream_subtype_table(&archive, None),
        },
        &attributes(&archive, 44),
        &HashMap::from([(key, &selector)]),
        &[key],
        &before,
        &[(1, None)].into_iter().collect(),
    )
    .expect("no resource refusal");
    let interior = edges[&key].geometry.interior.as_raw();
    assert!((interior.y - 10.0).abs() < 1.0e-9, "{interior:?}");
}

#[test]
fn a_walk_over_its_work_limit_names_the_features_without_an_input_state() {
    use cadmpeg_asm::history::{DeltaStateView, RecordArchiveFrames};

    let state = |id: i64, previous, next| DeltaStateView {
        state_id: id,
        node_index: id,
        previous_ref: previous,
        next_ref: next,
        changes: Vec::new(),
        records: Vec::new(),
    };
    let closed = Closed::new(
        Chain {
            views: vec![
                state(30, None, Some(20)),
                state(20, Some(30), Some(10)),
                state(10, Some(20), None),
            ],
            frames: RecordArchiveFrames {
                active: vec![edge_owner(0)],
                archived: HashMap::new(),
            },
            archived_ids: Vec::new(),
            active_count: 1,
        },
        StateIndex {
            first: HashMap::from([(1, 1), (2, 1), (3, 2)]),
            ..StateIndex::default()
        },
        None,
    );
    let selector = selector();
    let key = selector.key().expect("item");
    let wanted = [1, 2, 3].map(|feature| (feature, vec![key]));
    let cut = |limit| {
        selected(
            &crate::native::test_ctx(),
            &closed,
            44,
            std::slice::from_ref(&selector),
            &wanted,
            limit,
        )
        .expect("no resource refusal");
        closed.take_cut()
    };
    assert_eq!(cut(0), [(StateReader::TreatmentEdges, 3)]);
    // One unit for each of the two newest states, and one for the version of the second.
    assert_eq!(cut(3), [(StateReader::TreatmentEdges, 2)]);
    assert_eq!(cut(MAX_INPUT_STATE_WORK), []);
}
