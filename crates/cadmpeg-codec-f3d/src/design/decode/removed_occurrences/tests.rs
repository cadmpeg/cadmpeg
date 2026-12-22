// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use super::*;
use crate::design::decode::hidden_occurrences::tests::{carrier, occurrence, parents, STREAM};
use crate::metastream::RecordIndexEntry;
use crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{indexed_header, local_reference, lp_ascii, lp_utf16};

const TAG: [u8; 3] = *b"333";
const COMPANION: u64 = 90;
const OWNER: u64 = 91;
const REMOVE: u32 = 40;
const RELATION: u64 = 41;
const MOVED_KEY: &str = "11111111-2222-3333-4444-555555555555";

fn typed_reference(target: u64, guid: &str) -> Vec<u8> {
    let mut out = vec![1];
    out.extend(target.to_le_bytes());
    lp_ascii(&mut out, guid);
    out.extend([0; 2]);
    out
}

/// The item tail forms of `f3d.md` "Feature item tail".
#[derive(Debug, Clone, Copy)]
enum Tail {
    Plain78,
    Plain77,
    Typed196,
}

/// The state of an item tail: state bytes, no-result flag, rolled-back flag.
type State = ([u8; 3], u8, u8);

const APPLIED: State = ([0; 3], 0, 0);

fn tail_reference(form: Tail, target: u64, guid: &str) -> Vec<u8> {
    match form {
        Tail::Plain78 | Tail::Plain77 => local_reference(target),
        Tail::Typed196 => typed_reference(target, guid),
    }
}

fn item_tail(form: Tail, (state, no_result, rolled_back): State) -> Vec<u8> {
    let mut out = 1_u32.to_le_bytes().to_vec();
    out.extend([0; 12]);
    out.extend(state);
    out.extend(tail_reference(
        form,
        COMPANION,
        "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA",
    ));
    if !matches!(form, Tail::Typed196) {
        out.push(0);
    }
    out.extend(u32::MAX.to_le_bytes());
    out.extend(132_u32.to_le_bytes());
    out.extend(0.5_f64.to_le_bytes());
    out.extend(132_u32.to_le_bytes());
    out.extend(tail_reference(
        form,
        COMPANION,
        "5FBE538E-139B-46D4-BCAF-CC796D1E1F78",
    ));
    if matches!(form, Tail::Plain78) {
        out.push(1);
    }
    out.extend([no_result, rolled_back]);
    out.extend(tail_reference(
        form,
        COMPANION,
        "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
    ));
    out.extend([0; 2]);
    let length = match form {
        Tail::Plain78 => 78,
        Tail::Plain77 => 77,
        Tail::Typed196 => 196,
    };
    assert_eq!(out.len(), length, "{form:?}");
    out
}

/// A `RemoveInstance` record up to its paired header: `captured` bytes after
/// the indexed header, the relation reference, the key, the history state, the
/// kind and the item tail.
fn removal(captured: &[u8], relation: &[u8], key: &str, tail: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, TAG, REMOVE);
    out.extend(captured);
    out.extend(relation);
    lp_utf16(&mut out, key);
    out.extend([0; 7]);
    out.extend(u32::MAX.to_le_bytes());
    lp_utf16(&mut out, KIND);
    out.extend(tail);
    out
}

fn plain_removal(state: State) -> Vec<u8> {
    removal(
        &[0; 22],
        &local_reference(RELATION),
        NULL_KEY,
        &item_tail(Tail::Plain78, state),
    )
}

fn paired(mut record: Vec<u8>, index: u32) -> Vec<u8> {
    indexed_header(&mut record, TAG, index);
    record.extend([0; 8]);
    record.extend(local_reference(OWNER));
    record
}

fn relation_record(index: u32, carrier: u64) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, TAG, index);
    out.extend([0; 10]);
    out.extend(local_reference(carrier));
    out.extend([0; 2]);
    out.extend(local_reference(COMPANION));
    out.push(0);
    out.extend(local_reference(u64::from(REMOVE)));
    out
}

/// The removed occurrences of a Design stream that holds `remove` and the
/// relation record 41 of the carrier 10, registered as `relation_type`.
fn removed_with(remove: Vec<u8>, relation_type: &str) -> Vec<RemovedOccurrence> {
    let relation = relation_record(41, 10);
    let relation_end = relation.len();
    let mut bytes = paired(relation, 41);
    let remove_at = bytes.len();
    let remove_end = remove_at + remove.len();
    bytes.extend(paired(remove, REMOVE));
    let offset = |at: usize| u64::try_from(at).unwrap();
    let meta = design_metastream_with_records(
        &[
            (
                REMOVE_INSTANCE_TYPE_GUID,
                "",
                3,
                "Fusion",
                &[u64::from(REMOVE)],
            ),
            (relation_type, "", 0, "Fusion", &[RELATION]),
        ],
        &[(RELATION, 0), (u64::from(REMOVE), offset(remove_at))],
    );
    let mut meta = crate::metastream::parse(&meta, "Design1/MetaStream.dat").unwrap();
    meta.secondary_records = [(RELATION, relation_end), (u64::from(REMOVE), remove_end)]
        .into_iter()
        .map(|(entity_id, at)| RecordIndexEntry {
            entity_id,
            bulk_offset: offset(at),
        })
        .collect();
    removed_in_stream(&bytes, &meta, STREAM).unwrap()
}

fn removed(target: u32) -> RemovedOccurrence {
    RemovedOccurrence {
        stream: STREAM.to_owned(),
        target,
    }
}

#[test]
fn an_applied_remove_reads_its_relation_in_each_tail_and_reference_form() {
    for form in [Tail::Plain78, Tail::Plain77, Tail::Typed196] {
        let relation = tail_reference(form, RELATION, DERIVED_INSTANCE_RELATION_TYPE_GUID);
        let record = removal(&[0; 22], &relation, NULL_KEY, &item_tail(form, APPLIED));
        assert_eq!(
            applied_removal_relation(&record),
            Some(RELATION),
            "{form:?}"
        );
    }
}

#[test]
fn a_suppressed_or_rolled_back_remove_removes_nothing() {
    for state in [
        ([0, 1, 0], 1, 0),
        ([1, 0, 0], 1, 0),
        ([0; 3], 1, 0),
        ([0; 3], 0, 1),
        ([0, 1, 0], 1, 1),
    ] {
        assert_eq!(
            applied_removal_relation(&plain_removal(state)),
            None,
            "{state:?}"
        );
    }
    assert_eq!(
        applied_removal_relation(&plain_removal(APPLIED)),
        Some(RELATION)
    );
}

#[test]
fn a_remove_without_a_readable_state_removes_nothing() {
    let mut record = plain_removal(APPLIED);
    record.pop();
    assert_eq!(applied_removal_relation(&record), None);
}

#[test]
fn the_state_before_the_relation_does_not_move_the_reading() {
    let mut captured = vec![0; 18];
    captured.extend(1_u32.to_le_bytes());
    captured.extend(typed_reference(7, OCCURRENCE_PLACEMENT_TYPE_GUID));
    let record = removal(
        &captured,
        &local_reference(RELATION),
        NULL_KEY,
        &item_tail(Tail::Plain77, APPLIED),
    );
    assert_eq!(applied_removal_relation(&record), Some(RELATION));
}

#[test]
fn the_removal_half_of_a_cut_paste_removes_nothing() {
    let record = removal(
        &[0; 22],
        &local_reference(RELATION),
        MOVED_KEY,
        &item_tail(Tail::Plain78, APPLIED),
    );
    assert_eq!(applied_removal_relation(&record), None);
}

#[test]
fn a_second_kind_or_a_nonzero_separator_gives_no_relation() {
    let mut captured = vec![0; 22];
    lp_utf16(&mut captured, KIND);
    let second = removal(
        &captured,
        &local_reference(RELATION),
        NULL_KEY,
        &item_tail(Tail::Plain78, APPLIED),
    );
    assert_eq!(applied_removal_relation(&second), None);
    let mut separator = plain_removal(APPLIED);
    separator[prefix::ZERO_RUN_7] = 1;
    assert_eq!(applied_removal_relation(&separator), None);
}

#[test]
fn an_applied_remove_names_the_carrier_of_its_registered_relation() {
    let found = removed_with(plain_removal(APPLIED), DERIVED_INSTANCE_RELATION_TYPE_GUID);
    assert_eq!(found, vec![removed(10)]);
    let found = removed_with(plain_removal(APPLIED), OCCURRENCE_PLACEMENT_TYPE_GUID);
    assert!(found.is_empty(), "{found:?}");
    let found = removed_with(
        plain_removal(([0; 3], 0, 1)),
        DERIVED_INSTANCE_RELATION_TYPE_GUID,
    );
    assert!(found.is_empty(), "{found:?}");
}

fn suppressed(occurrences: &[Occurrence]) -> Vec<Option<bool>> {
    occurrences
        .iter()
        .map(|occurrence| occurrence.suppressed)
        .collect()
}

fn apply(
    occurrences: &mut [Occurrence],
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    carriers: &[DesignComponentOccurrence],
    paths: &[RemovedOccurrence],
) -> usize {
    apply_removed_occurrences(
        occurrences,
        parents,
        carriers,
        &[],
        &paths.iter().cloned().collect::<BTreeSet<_>>(),
        &BTreeMap::new(),
    )
}

#[test]
fn a_removed_carrier_leaves_the_other_placements_of_its_component() {
    let carriers = [carrier(10), carrier(11)];
    let mut occurrences = vec![
        occurrence("first", &carriers[0]),
        occurrence("second", &carriers[1]),
    ];
    assert_eq!(occurrences[0].prototype, occurrences[1].prototype);
    let count = apply(&mut occurrences, &parents(&[]), &carriers, &[removed(10)]);
    assert_eq!(count, 1);
    assert_eq!(suppressed(&occurrences), vec![Some(true), None]);
    assert_eq!(occurrences[0].visible, None);
}

#[test]
fn a_removed_carrier_leaves_every_placement_of_its_containing_component() {
    let carriers = [carrier(10), carrier(20), carrier(21)];
    let mut occurrences = vec![
        occurrence("first", &carriers[1]),
        occurrence("inside_first", &carriers[0]),
        occurrence("second", &carriers[2]),
        occurrence("inside_second", &carriers[0]),
    ];
    let parents = parents(&[("inside_first", "first"), ("inside_second", "second")]);
    let count = apply(&mut occurrences, &parents, &carriers, &[removed(10)]);
    assert_eq!(count, 2);
    assert_eq!(
        suppressed(&occurrences),
        vec![None, Some(true), None, Some(true)]
    );
}

#[test]
fn an_occurrence_inside_a_removed_one_keeps_its_own_state() {
    let carriers = [carrier(10), carrier(20)];
    let mut occurrences = vec![
        occurrence("outer", &carriers[1]),
        occurrence("inside", &carriers[0]),
    ];
    let parents = parents(&[("inside", "outer")]);
    let count = apply(&mut occurrences, &parents, &carriers, &[removed(20)]);
    assert_eq!(count, 1);
    assert_eq!(suppressed(&occurrences), vec![Some(true), None]);
}

#[test]
fn a_removed_carrier_without_an_occurrence_changes_nothing() {
    let carriers = [carrier(10)];
    let mut occurrences = vec![occurrence("first", &carriers[0])];
    let count = apply(&mut occurrences, &parents(&[]), &carriers, &[removed(12)]);
    assert_eq!(count, 0);
    assert_eq!(suppressed(&occurrences), vec![None]);
}
