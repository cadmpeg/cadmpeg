// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::sab::{Record, Token};

fn tagged(out: &mut Vec<u8>, tag: u8, value: i64) {
    out.push(tag);
    out.extend_from_slice(&value.to_le_bytes());
}

type Board<'a> = (i64, i64, &'a [(i64, i64)]);

fn chain(entries: &[Board<'_>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(owner, number, changes) in entries {
        tagged(&mut bytes, 0x04, 1);
        tagged(&mut bytes, 0x0c, owner);
        tagged(&mut bytes, 0x04, number);
        for &(old, new) in changes {
            tagged(&mut bytes, 0x04, 1);
            tagged(&mut bytes, 0x0c, old);
            tagged(&mut bytes, 0x0c, new);
        }
        tagged(&mut bytes, 0x04, 0);
    }
    tagged(&mut bytes, 0x04, 0);
    bytes
}

fn walk(bytes: &[u8]) -> Option<(Vec<BulletinBoardItem>, usize)> {
    let mut items = Vec::new();
    let end = walk_bulletin_boards(bytes, 0, RefWidth::Eight, |item| items.push(item))?;
    Some((items, end))
}

#[test]
fn walk_classifies_insert_delete_and_update() {
    let bytes = chain(&[(3, 7, &[(-1, 4), (5, -1), (6, 8)])]);
    let (items, end) = walk(&bytes).unwrap();
    assert_eq!(end, bytes.len());
    assert_eq!(
        items,
        [
            BulletinBoardItem::Board {
                offset: 0,
                owner_ref: 3,
                number: 7
            },
            BulletinBoardItem::Change {
                offset: 27,
                kind: EntityChange::Insert { new: 4 }
            },
            BulletinBoardItem::Change {
                offset: 54,
                kind: EntityChange::Delete { old: 5 }
            },
            BulletinBoardItem::Change {
                offset: 81,
                kind: EntityChange::Update { old: 6, new: 8 }
            },
        ]
    );
}

#[test]
fn walk_refuses_a_change_with_two_null_references() {
    assert!(walk(&chain(&[(0, 1, &[(-1, -1)])])).is_none());
}

#[test]
fn walk_refuses_a_truncated_chain() {
    let bytes = chain(&[(0, 1, &[(-1, 2)])]);
    assert!(walk(&bytes[..bytes.len() - 1]).is_none());
}

#[test]
fn walk_returns_an_immediate_record_delimiter_unchanged() {
    let mut items = 0;
    assert_eq!(
        walk_bulletin_boards(&[0x11], 0, RefWidth::Four, |_| items += 1),
        Some(0)
    );
    assert_eq!(items, 0);
}

#[test]
fn walk_reads_four_byte_references() {
    let mut bytes = Vec::new();
    for (tag, value) in [(0x04, 1_i32), (0x0c, 2), (0x04, 3), (0x04, 0), (0x04, 0)] {
        bytes.push(tag);
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let mut items = Vec::new();
    let end = walk_bulletin_boards(&bytes, 0, RefWidth::Four, |item| items.push(item));
    assert_eq!(end, Some(bytes.len()));
    assert_eq!(
        items,
        [BulletinBoardItem::Board {
            offset: 0,
            owner_ref: 2,
            number: 3
        }]
    );
}

fn record(index: usize, refs: &[i64]) -> Record {
    Record {
        index,
        name: "face".into(),
        tokens: refs
            .iter()
            .map(|&r| Token::Ref(r))
            .collect::<Vec<_>>()
            .into(),
        offset: 0,
        len: 0,
    }
}

fn materialize(versions: &[(i64, i64)], records: &[(i64, Record)]) -> Option<Vec<Record>> {
    let versions: BTreeMap<i64, i64> = versions.iter().copied().collect();
    materialize_record_table(&versions, |revision| {
        records
            .iter()
            .find(|(r, _)| *r == revision)
            .map(|(_, record)| record)
    })
}

#[test]
fn materialize_orders_records_by_index() {
    let records = [(10, record(1, &[0, -1])), (11, record(0, &[]))];
    let table = materialize(&[(1, 10), (0, 11)], &records).unwrap();
    let indices: Vec<_> = table.iter().map(|r| r.index).collect();
    assert_eq!(indices, [0, 1]);
}

#[test]
fn materialize_refuses_a_reference_outside_the_slot_set() {
    let records = [(0, record(0, &[5]))];
    assert!(materialize(&[(0, 0)], &records).is_none());
}

#[test]
fn materialize_refuses_an_index_that_differs_from_its_slot() {
    let records = [(0, record(1, &[]))];
    assert!(materialize(&[(0, 0)], &records).is_none());
}

#[test]
fn materialize_refuses_an_empty_map_and_a_missing_revision() {
    assert!(materialize(&[], &[]).is_none());
    assert!(materialize(&[(0, 9)], &[]).is_none());
}

fn state(
    node_index: i64,
    previous_ref: Option<i64>,
    next_ref: Option<i64>,
    changes: &[EntityChange],
) -> DeltaStateView<'static> {
    DeltaStateView {
        state_id: node_index,
        node_index,
        previous_ref,
        next_ref,
        changes: changes.to_vec(),
        records: Vec::new(),
    }
}

/// The states of a single chain, whose changes are given head first, in
/// the order Fusion stores them (f3d.md §3.1, "History chain"): the records
/// stand in node-index order, and the node indices alternate between the
/// two ends of the chain, the head `0`, the tail `1`, the head's next state
/// `2`, the tail's previous state `3`, and so on. The state identities
/// decrease from the head to `2` at the tail.
fn chain_of(changes: &[&[EntityChange]]) -> Vec<DeltaStateView<'static>> {
    let last = changes.len() - 1;
    let node = |at: usize| {
        let node = if at <= last / 2 {
            2 * at
        } else {
            2 * (last - at) + 1
        };
        i64::try_from(node).unwrap()
    };
    let mut states = changes
        .iter()
        .enumerate()
        .map(|(at, &c)| DeltaStateView {
            state_id: i64::try_from(2 + last - at).unwrap(),
            ..state(
                node(at),
                (at > 0).then(|| node(at - 1)),
                (at < last).then(|| node(at + 1)),
                c,
            )
        })
        .collect::<Vec<_>>();
    states.sort_by_key(|state| state.node_index);
    states
}

type VisitedMap = (usize, Vec<(i64, i64)>);

fn walk_states(
    states: &[DeltaStateView<'_>],
    active_count: i64,
    archived_ids: &[i64],
) -> (bool, Vec<VisitedMap>) {
    let mut seen = Vec::new();
    let closed = walk_entity_versions(states, active_count, archived_ids, |ordinal, versions| {
        seen.push((ordinal, versions.iter().map(|(&k, &v)| (k, v)).collect()));
    });
    (closed, seen)
}

#[test]
fn walk_closes_a_chain_that_removes_every_slot_but_zero() {
    let states = chain_of(&[
        &[EntityChange::Insert { new: 2 }],
        &[EntityChange::Insert { new: 1 }],
    ]);
    let (closed, seen) = walk_states(&states, 3, &[]);
    assert!(closed);
    assert_eq!(
        seen,
        [(0, vec![(0, 0), (1, 1), (2, 2)]), (1, vec![(0, 0), (1, 1)]),]
    );
}

#[test]
fn walk_follows_the_links_of_a_stored_chain_from_the_head_to_the_tail() {
    let states = chain_of(&[
        &[EntityChange::Insert { new: 3 }],
        &[EntityChange::Insert { new: 2 }],
        &[EntityChange::Insert { new: 1 }],
    ]);
    assert_eq!(
        states
            .iter()
            .map(|state| (
                state.state_id,
                state.node_index,
                state.previous_ref,
                state.next_ref
            ))
            .collect::<Vec<_>>(),
        [
            (4, 0, None, Some(2)),
            (2, 1, Some(2), None),
            (3, 2, Some(0), Some(1))
        ]
    );
    let (closed, seen) = walk_states(&states, 4, &[]);
    assert!(closed);
    assert_eq!(
        seen,
        [
            (0, vec![(0, 0), (1, 1), (2, 2), (3, 3)]),
            (2, vec![(0, 0), (1, 1), (2, 2)]),
            (1, vec![(0, 0), (1, 1)]),
        ]
    );
}

#[test]
fn walk_until_stops_at_the_first_refused_visit() {
    let states = chain_of(&[
        &[EntityChange::Insert { new: 2 }],
        &[EntityChange::Insert { new: 1 }],
    ]);
    let mut seen = Vec::new();
    let end = walk_entity_versions_until(&states, 3, &[], |ordinal, _| {
        seen.push(ordinal);
        false
    });
    assert_eq!(end, std::ops::ControlFlow::Break(()));
    assert_eq!(seen, [0]);
    let end = walk_entity_versions_until(&states, 3, &[], |_, _| true);
    assert_eq!(end, std::ops::ControlFlow::Continue(true));
}

#[test]
fn walk_visits_a_state_before_its_changes_apply() {
    let states = chain_of(&[&[EntityChange::Insert { new: 1 }]]);
    let (closed, seen) = walk_states(&states, 2, &[]);
    assert!(closed);
    assert_eq!(seen, [(0, vec![(0, 0), (1, 1)])]);
}

#[test]
fn walk_update_maps_the_new_slot_to_the_old_revision() {
    let states = chain_of(&[
        &[EntityChange::Update { old: 5, new: 1 }],
        &[EntityChange::Insert { new: 1 }],
    ]);
    let (closed, seen) = walk_states(&states, 2, &[5]);
    assert!(closed);
    assert_eq!(seen[1], (1, vec![(0, 0), (1, 5)]));
}

#[test]
fn walk_update_refuses_an_absent_new_slot_and_an_unarchived_old_revision() {
    let absent = chain_of(&[&[EntityChange::Update { old: 5, new: 7 }]]);
    assert!(!walk_states(&absent, 1, &[5]).0);
    let unarchived = chain_of(&[&[EntityChange::Update { old: 5, new: 1 }]]);
    assert!(!walk_states(&unarchived, 2, &[4]).0);
}

#[test]
fn walk_delete_restores_the_old_slot_to_itself() {
    let states = chain_of(&[
        &[EntityChange::Delete { old: 3 }],
        &[EntityChange::Insert { new: 3 }],
    ]);
    let (closed, seen) = walk_states(&states, 1, &[3]);
    assert!(closed);
    assert_eq!(seen[1], (1, vec![(0, 0), (3, 3)]));
}

#[test]
fn walk_delete_refuses_a_present_slot_and_an_unarchived_revision() {
    let present = chain_of(&[&[EntityChange::Delete { old: 0 }]]);
    assert!(!walk_states(&present, 1, &[0]).0);
    let unarchived = chain_of(&[&[EntityChange::Delete { old: 3 }]]);
    assert!(!walk_states(&unarchived, 1, &[4]).0);
}

#[test]
fn walk_insert_refuses_an_absent_slot() {
    let states = chain_of(&[&[EntityChange::Insert { new: 4 }]]);
    assert!(!walk_states(&states, 2, &[]).0);
}

#[test]
fn walk_refuses_duplicate_node_indices_without_visiting() {
    let states = vec![state(0, None, Some(0), &[]), state(0, Some(0), None, &[])];
    let (closed, seen) = walk_states(&states, 1, &[]);
    assert!(!closed);
    assert!(seen.is_empty());
}

#[test]
fn walk_requires_exactly_one_head() {
    let no_head = vec![
        state(0, Some(1), Some(1), &[]),
        state(1, Some(0), Some(0), &[]),
    ];
    assert!(!walk_states(&no_head, 1, &[]).0);
    let two_heads = vec![state(0, None, None, &[]), state(1, None, None, &[])];
    let (closed, seen) = walk_states(&two_heads, 1, &[]);
    assert!(!closed);
    assert!(seen.is_empty());
}

#[test]
fn walk_refuses_a_revisited_node() {
    let states = vec![
        state(0, None, Some(1), &[]),
        state(1, Some(0), Some(0), &[]),
    ];
    let (closed, seen) = walk_states(&states, 1, &[]);
    assert!(!closed);
    assert_eq!(seen.len(), 2);
}

#[test]
fn walk_refuses_an_unreached_state_and_a_dangling_next_ref() {
    let unreached = vec![state(0, None, None, &[]), state(1, Some(0), None, &[])];
    assert!(!walk_states(&unreached, 1, &[]).0);
    let dangling = vec![state(0, None, Some(9), &[])];
    assert!(!walk_states(&dangling, 1, &[]).0);
}

#[test]
fn walk_refuses_a_final_map_other_than_zero_to_zero() {
    let unreduced = chain_of(&[&[]]);
    let (closed, seen) = walk_states(&unreduced, 2, &[]);
    assert!(!closed);
    assert_eq!(seen.len(), 1);
    let wrong_slot = chain_of(&[&[EntityChange::Insert { new: 0 }]]);
    assert!(!walk_states(&wrong_slot, 2, &[]).0);
    let remapped = chain_of(&[&[EntityChange::Update { old: 5, new: 0 }]]);
    assert!(!walk_states(&remapped, 1, &[5]).0);
}

fn archived<'a>(
    revision_id: i64,
    byte_offset: u64,
    raw: &'a [u8],
    name: &'a str,
) -> StateRecordView<'a> {
    StateRecordView {
        revision_id: Some(revision_id),
        byte_offset,
        raw_bytes: raw,
        name,
    }
}

fn boundary(name: &'static str) -> StateRecordView<'static> {
    StateRecordView {
        revision_id: None,
        byte_offset: 0,
        raw_bytes: &[],
        name,
    }
}

fn with_records<'a>(
    mut view: DeltaStateView<'a>,
    records: Vec<StateRecordView<'a>>,
) -> DeltaStateView<'a> {
    view.records = records;
    view
}

#[test]
fn archived_count_is_the_first_of_a_run_of_revision_ids() {
    let states = [with_records(
        state(0, None, None, &[]),
        vec![archived(4, 0, &[], "a"), archived(3, 0, &[], "b")],
    )];
    assert_eq!(archived_active_record_count(&states).unwrap(), Some(3));
    let gap = [with_records(
        state(0, None, None, &[]),
        vec![archived(3, 0, &[], "a"), archived(5, 0, &[], "b")],
    )];
    assert_eq!(archived_active_record_count(&gap).unwrap(), None);
    let zero = [with_records(
        state(0, None, None, &[]),
        vec![archived(0, 0, &[], "a")],
    )];
    assert_eq!(archived_active_record_count(&zero).unwrap(), None);
    assert_eq!(archived_active_record_count(&[]).unwrap(), None);
}

#[test]
fn insert_only_count_covers_every_slot_once() {
    let covering = [with_records(
        state(
            0,
            None,
            None,
            &[
                EntityChange::Insert { new: 2 },
                EntityChange::Insert { new: 1 },
            ],
        ),
        vec![boundary("End-of-ASM-data")],
    )];
    assert_eq!(insert_only_active_record_count(&covering), Some(3));
    let gap = [with_records(
        state(0, None, None, &[EntityChange::Insert { new: 2 }]),
        vec![boundary("End-of-ASM-History-Section")],
    )];
    assert_eq!(insert_only_active_record_count(&gap), None);
    let repeated = [with_records(
        state(
            0,
            None,
            None,
            &[
                EntityChange::Insert { new: 1 },
                EntityChange::Insert { new: 1 },
            ],
        ),
        vec![boundary("End-of-ASM-data")],
    )];
    assert_eq!(insert_only_active_record_count(&repeated), None);
    let update = [with_records(
        state(0, None, None, &[EntityChange::Update { old: 1, new: 1 }]),
        vec![boundary("End-of-ASM-data")],
    )];
    assert_eq!(insert_only_active_record_count(&update), None);
    let other_record = [with_records(
        state(0, None, None, &[EntityChange::Insert { new: 1 }]),
        vec![boundary("face")],
    )];
    assert_eq!(insert_only_active_record_count(&other_record), None);
    let no_record = [state(0, None, None, &[EntityChange::Insert { new: 1 }])];
    assert_eq!(insert_only_active_record_count(&no_record), None);
}

fn record_bytes(name: &str) -> Vec<u8> {
    let mut out = vec![0x0d, u8::try_from(name.len()).unwrap()];
    out.extend_from_slice(name.as_bytes());
    out.push(0x11);
    out
}

/// A `BinaryFile8` stream with an empty history partition flag, and the
/// `(offset, length)` of each record after the header.
fn stream(names: &[&str]) -> (Vec<u8>, Vec<(usize, usize)>) {
    let mut bytes = b"ASM BinaryFile8".to_vec();
    bytes.resize(crate::layout::asmheader_binaryfile8::LEN, 0);
    for _ in 0..3 {
        bytes.extend_from_slice(&[0x07, 0]);
    }
    for _ in 0..3 {
        bytes.push(0x06);
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
    }
    let mut extents = Vec::new();
    for name in names {
        let record = record_bytes(name);
        extents.push((bytes.len(), record.len()));
        bytes.extend_from_slice(&record);
    }
    (bytes, extents)
}

fn archive(
    states: &[DeltaStateView<'_>],
    bytes: &[u8],
) -> Result<Option<RecordArchiveFrames>, CodecError> {
    crate::test_support::with_service_context(bytes, |ctx| {
        decode_record_archive(ctx, states, bytes, RefWidth::Eight)
    })?
}

/// Two active records, then archived records with revisions 2 and 3.
fn archived_fixture() -> (Vec<u8>, Vec<(usize, usize)>) {
    stream(&["face", "edge", "loop", "coedge"])
}

fn archived_states<'a>(
    bytes: &'a [u8],
    extents: &[(usize, usize)],
    names: [&'a str; 2],
) -> Vec<DeltaStateView<'a>> {
    let records = (0..2)
        .map(|i| {
            let (offset, len) = extents[2 + i];
            archived(
                2 + i64::try_from(i).unwrap(),
                u64::try_from(offset).unwrap(),
                &bytes[offset..offset + len],
                names[i],
            )
        })
        .collect();
    vec![with_records(state(0, None, None, &[]), records)]
}

fn archive_with_active(
    states: &[DeltaStateView<'_>],
    bytes: &[u8],
    active: FramedSpan,
) -> Result<Option<RecordArchiveFrames>, CodecError> {
    crate::test_support::with_service_context(bytes, |ctx| {
        decode_record_archive_with_frames::<std::collections::hash_map::RandomState>(
            ctx,
            states,
            bytes,
            RefWidth::Eight,
            Some(active),
            None,
        )
    })?
}

#[test]
fn archive_reuses_an_active_span_only_when_it_frames_the_same_bytes() {
    let (bytes, extents) = archived_fixture();
    let states = archived_states(&bytes, &extents, ["loop", "coedge"]);
    let span = |width| {
        let mut records = archive(&states, &bytes).unwrap().unwrap().active;
        records[0].name = "marker".to_owned();
        FramedSpan {
            start: extents[0].0,
            limit: bytes.len(),
            width,
            records,
        }
    };
    let first = |frames: RecordArchiveFrames| frames.active[0].name.clone();
    let reused = archive_with_active(&states, &bytes, span(RefWidth::Eight)).unwrap();
    assert_eq!(reused.map(first).as_deref(), Some("marker"));
    let other_width = archive_with_active(&states, &bytes, span(RefWidth::Four)).unwrap();
    assert_eq!(other_width.map(first).as_deref(), Some("face"));
    let mut shifted = span(RefWidth::Eight);
    shifted.start += 1;
    let moved = archive_with_active(&states, &bytes, shifted).unwrap();
    assert_eq!(moved.map(first).as_deref(), Some("face"));
}

#[test]
fn archive_frames_active_and_archived_records() {
    let (bytes, extents) = archived_fixture();
    let states = archived_states(&bytes, &extents, ["loop", "coedge"]);
    let frames = archive(&states, &bytes).unwrap().unwrap();
    let active: Vec<_> = frames
        .active
        .iter()
        .map(|r| (r.index, r.name.as_str()))
        .collect();
    assert_eq!(active, [(0, "face"), (1, "edge")]);
    assert_eq!(frames.archived.len(), 2);
    assert_eq!(frames.archived[&2].name, "loop");
    assert_eq!(frames.archived[&3].name, "coedge");
}

#[test]
fn archive_frames_an_insert_only_history_of_exactly_the_active_count() {
    let (bytes, _) = stream(&["face", "edge", "loop"]);
    let states = [with_records(
        state(
            0,
            None,
            None,
            &[
                EntityChange::Insert { new: 1 },
                EntityChange::Insert { new: 2 },
            ],
        ),
        vec![boundary("End-of-ASM-data")],
    )];
    let frames = archive(&states, &bytes).unwrap().unwrap();
    assert_eq!(frames.active.len(), 3);
    assert!(frames.archived.is_empty());
    let (longer, _) = stream(&["face", "edge", "loop", "coedge"]);
    assert!(archive(&states, &longer).unwrap().is_none());
}

#[test]
fn archive_refuses_a_stream_without_a_record_start() {
    let states = [state(0, None, None, &[])];
    assert!(archive(&states, b"not an ASM stream").unwrap().is_none());
}

#[test]
fn archive_refuses_a_history_with_no_active_count() {
    let (bytes, _) = stream(&["face", "edge"]);
    assert!(archive(&[state(0, None, None, &[])], &bytes)
        .unwrap()
        .is_none());
}

#[test]
fn archive_refuses_a_stream_that_does_not_frame() {
    let (mut bytes, extents) = archived_fixture();
    let states_bytes = bytes.clone();
    let states = archived_states(&states_bytes, &extents, ["loop", "coedge"]);
    bytes.extend_from_slice(&[0x20, 0x20]);
    assert!(archive(&states, &bytes).unwrap().is_none());
}

#[test]
fn archive_refuses_fewer_framed_records_than_the_active_count() {
    let (bytes, _) = stream(&["face", "edge"]);
    let raw = record_bytes("loop");
    let states = [with_records(
        state(0, None, None, &[]),
        vec![archived(5, 0, &raw, "loop")],
    )];
    assert!(archive(&states, &bytes).unwrap().is_none());
}

#[test]
fn archive_refuses_raw_bytes_that_differ_from_the_stream() {
    let (bytes, extents) = archived_fixture();
    let mut states = archived_states(&bytes, &extents, ["loop", "coedge"]);
    let other = record_bytes("lump");
    states[0].records[0].raw_bytes = &other;
    assert!(archive(&states, &bytes).unwrap().is_none());
    let (offset, _) = extents[2];
    states[0].records[0].raw_bytes = &bytes[offset..offset + 3];
    assert!(archive(&states, &bytes).unwrap().is_none());
}

#[test]
fn archive_refuses_an_offset_beyond_the_stream() {
    let (bytes, extents) = archived_fixture();
    let mut states = archived_states(&bytes, &extents, ["loop", "coedge"]);
    states[0].records[0].byte_offset = u64::MAX;
    assert!(archive(&states, &bytes).unwrap().is_none());
}

#[test]
fn archive_refuses_a_record_name_that_differs() {
    let (bytes, extents) = archived_fixture();
    let states = archived_states(&bytes, &extents, ["loop", "vertex"]);
    assert!(archive(&states, &bytes).unwrap().is_none());
}

#[test]
fn archive_refuses_raw_bytes_that_frame_to_more_than_one_record() {
    let (bytes, extents) = archived_fixture();
    let (offset, len) = extents[2];
    let both = &bytes[offset..offset + len + extents[3].1];
    let states = [with_records(
        state(0, None, None, &[]),
        vec![
            archived(2, u64::try_from(offset).unwrap(), both, "loop"),
            archived(
                3,
                u64::try_from(extents[3].0).unwrap(),
                &bytes[extents[3].0..extents[3].0 + extents[3].1],
                "coedge",
            ),
        ],
    )];
    assert!(archive(&states, &bytes).unwrap().is_none());
}

#[test]
fn archive_refuses_a_repeated_revision_id() {
    let (bytes, extents) = archived_fixture();
    let mut states = archived_states(&bytes, &extents, ["loop", "coedge"]);
    states[0].records[1].revision_id = Some(2);
    assert!(archive(&states, &bytes).unwrap().is_none());
}

fn put(out: &mut Vec<u8>, width: RefWidth, tag: u8, value: i64) {
    out.push(tag);
    match width {
        RefWidth::Four => out.extend_from_slice(&i32::try_from(value).unwrap().to_le_bytes()),
        RefWidth::Eight => out.extend_from_slice(&value.to_le_bytes()),
    }
}

/// A `delta_state` record with the given header integers and one board.
fn delta_state(width: RefWidth, header: [i64; 8], changes: &[(i64, i64)]) -> Vec<u8> {
    let mut out = vec![0x0d, 0x0b];
    out.extend_from_slice(b"delta_state");
    for (index, value) in header.into_iter().enumerate() {
        put(&mut out, width, if index < 3 { 0x04 } else { 0x0c }, value);
    }
    out.push(0x0b);
    put(&mut out, width, 0x04, 1);
    put(&mut out, width, 0x0c, header[5]);
    put(&mut out, width, 0x04, 1);
    for &(old, new) in changes {
        put(&mut out, width, 0x04, 1);
        put(&mut out, width, 0x0c, old);
        put(&mut out, width, 0x0c, new);
    }
    put(&mut out, width, 0x04, 0);
    put(&mut out, width, 0x04, 0);
    out.push(0x11);
    out
}

const BOTH_WIDTHS: [RefWidth; 2] = [RefWidth::Four, RefWidth::Eight];

#[test]
fn delta_state_offsets_lists_every_marker_in_stream_order() {
    let mut bytes = b"head".to_vec();
    bytes.push(0x11);
    let first = bytes.len() - 1;
    bytes.extend_from_slice(&[0x0d, 0x0b]);
    bytes.extend_from_slice(b"delta_state");
    bytes.extend_from_slice(b"delta_state");
    bytes.push(0x11);
    let second = bytes.len() - 1;
    bytes.extend_from_slice(&[0x0d, 0x0b]);
    bytes.extend_from_slice(b"delta_state");
    assert_eq!(delta_state_offsets(&bytes), [first, second]);
    assert!(delta_state_offsets(b"delta_state").is_empty());
}

#[test]
fn delta_state_header_reads_its_eight_integers_in_both_widths() {
    for width in BOTH_WIDTHS {
        let mut bytes = vec![0x11];
        bytes.extend(delta_state(width, [7, 1, 0, -1, 4, 3, -1, 9], &[]));
        let DeltaStateHeaderRead::Framed(header) = read_delta_state_header(&bytes, 0, width) else {
            panic!("header did not frame at {width:?}");
        };
        assert_eq!(
            (
                header.state_id,
                header.version_flag,
                header.state_flag,
                header.previous,
                header.next,
                header.node_index,
                header.partner,
                header.owner_ref
            ),
            (7, 1, 0, -1, 4, 3, -1, 9)
        );
        assert_eq!(header.offset, 0);
        assert_eq!(bytes[header.body_start - 1], 0x0b);
    }
}

#[test]
fn delta_state_header_distinguishes_a_missing_body_from_a_bad_integer() {
    for width in BOTH_WIDTHS {
        let good = {
            let mut bytes = vec![0x11];
            bytes.extend(delta_state(width, [7, 1, 0, -1, 4, 3, -1, 9], &[]));
            bytes
        };
        let body_marker = 1 + 13 + 3 * (1 + width.bytes()) + 5 * (1 + width.bytes());
        let mut unframed = good.clone();
        unframed[body_marker] = 0x11;
        assert_eq!(
            read_delta_state_header(&unframed, 0, width),
            DeltaStateHeaderRead::Unframed
        );
        let mut mistagged = good.clone();
        mistagged[1 + 13] = 0x0c;
        assert_eq!(
            read_delta_state_header(&mistagged, 0, width),
            DeltaStateHeaderRead::Invalid
        );
        assert_eq!(
            read_delta_state_header(&good[..good.len() / 2], 0, width),
            DeltaStateHeaderRead::Invalid
        );
    }
}

#[test]
fn snapshot_revision_ids_need_a_run_that_matches_the_record_count() {
    let changes = [
        EntityChange::Update { old: 6, new: 1 },
        EntityChange::Insert { new: 2 },
        EntityChange::Update { old: 5, new: 3 },
        EntityChange::Delete { old: 7 },
    ];
    assert_eq!(snapshot_revision_ids(changes.into_iter(), 3), Some(5..8));
    assert_eq!(snapshot_revision_ids(changes.into_iter(), 2), None);
    let gap = [
        EntityChange::Update { old: 5, new: 1 },
        EntityChange::Update { old: 7, new: 2 },
    ];
    assert_eq!(snapshot_revision_ids(gap.into_iter(), 2), None);
    assert_eq!(
        snapshot_revision_ids([EntityChange::Insert { new: 1 }].into_iter(), 0),
        None
    );
}

fn frame_chain(bytes: &[u8], width: RefWidth) -> Result<ChainFraming, CodecError> {
    crate::test_support::with_service_context(bytes, |ctx| frame_history_chain(ctx, bytes, width))?
}

#[test]
fn chain_framing_reads_states_changes_records_and_revision_ids() {
    for width in BOTH_WIDTHS {
        let mut bytes = Vec::new();
        bytes.extend(record_bytes("face"));
        bytes.extend(delta_state(width, [11, 1, 0, -1, 1, 0, -1, -1], &[(-1, 3)]));
        let archived_at = bytes.len();
        bytes.extend(delta_state(
            width,
            [12, 1, 0, 0, -1, 1, -1, -1],
            &[(4, 1), (-1, 2)],
        ));
        let record = record_bytes("body");
        let record_at = bytes.len();
        bytes.extend(&record);
        let ChainFraming::Framed(chain) = frame_chain(&bytes, width).unwrap() else {
            panic!("chain did not frame at {width:?}");
        };
        assert_eq!(chain.states.len(), 2);
        assert_eq!(chain.states[0].header.state_id, 11);
        assert_eq!(chain.states[0].changes, [EntityChange::Insert { new: 3 }]);
        assert!(chain.states[0].records.is_empty());
        assert_eq!(
            chain.states[1].changes,
            [
                EntityChange::Update { old: 4, new: 1 },
                EntityChange::Insert { new: 2 }
            ]
        );
        assert_eq!(
            chain.states[1].records,
            [ChainRecord {
                revision_id: Some(4),
                offset: record_at,
                len: record.len(),
                name: "body".to_owned()
            }]
        );
        let views = chain.views(&bytes);
        assert_eq!(views[1].state_id, 12);
        assert_eq!(views[1].previous_ref, Some(0));
        assert_eq!(views[1].next_ref, None);
        assert_eq!(views[0].next_ref, Some(1));
        assert_eq!(views[1].records[0].raw_bytes, &record[..]);
        assert!(archived_at < record_at);
    }
}

#[test]
fn chain_framing_reports_absent_and_unframed_histories() {
    for width in BOTH_WIDTHS {
        let mut bytes = record_bytes("face");
        assert!(matches!(
            frame_chain(&bytes, width).unwrap(),
            ChainFraming::Absent
        ));
        let state = delta_state(width, [11, 1, 0, -1, -1, 0, -1, -1], &[]);
        let mut truncated = bytes.clone();
        truncated.extend(&state[..state.len() - 4]);
        assert!(matches!(
            frame_chain(&truncated, width).unwrap(),
            ChainFraming::Unframed { .. }
        ));
        let mut bad_integer = bytes.clone();
        bad_integer.extend(&state);
        bad_integer[bytes.len() + 13] = 0x7f;
        assert!(matches!(
            frame_chain(&bad_integer, width).unwrap(),
            ChainFraming::Unframed { .. }
        ));
        bytes.extend(&state);
        assert!(matches!(
            frame_chain(&bytes, width).unwrap(),
            ChainFraming::Framed(_)
        ));
    }
}

#[test]
fn old_ref_names_the_old_entity_of_update_and_delete_only() {
    assert_eq!(EntityChange::Insert { new: 7 }.old_ref(), None);
    assert_eq!(EntityChange::Delete { old: 8 }.old_ref(), Some(8));
    assert_eq!(EntityChange::Update { old: 9, new: 7 }.old_ref(), Some(9));
}

#[test]
fn entity_version_walker_and_slot_versions_match_walk_and_handle_edge_slots() {
    use std::ops::ControlFlow;

    // Exercise dense 0..active_count slots plus overflow/deleted slots and i64::MIN sentinel.
    let mut sv = SlotVersions::new(4);
    assert_eq!(sv.len(), 4);
    assert!(!sv.is_empty());
    assert!(!sv.has_overflow());
    assert_eq!(sv.get(2), Some(2));
    assert_eq!(sv.remove(2), Some(2));
    assert_eq!(sv.get(2), None);
    sv.insert(-5, 99);
    sv.insert(10, i64::MIN);
    sv.insert(1, i64::MIN);
    assert!(sv.has_overflow());
    assert_eq!(sv.get(-5), Some(99));
    assert_eq!(sv.get(10), Some(i64::MIN));
    assert_eq!(sv.get(1), Some(i64::MIN));
    assert_eq!(sv.len(), 5);
    assert_eq!(sv.remove(10), Some(i64::MIN));
    assert_eq!(sv.len(), 4);

    for width in BOTH_WIDTHS {
        let mut bytes = record_bytes("face");
        // Head (node 0, state 10) -> previous (-1), next (1).
        // Changes from node 0: Update(old=100, new=0), Delete(old=101), Insert(new=2).
        // Wait: in forward bulletin board -> undo: Insert(2) deletes 2, Update(100->0) restores 0->100, Delete(101) inserts 101->101.
        bytes.extend(&delta_state(
            width,
            [10, 1, 0, -1, 1, 0, -1, 0],
            &[(100, 0), (101, -1), (-1, 2)],
        ));
        bytes.extend(&delta_state(
            width,
            [20, 1, 0, 0, 2, 1, -1, 0],
            &[(201, 1), (202, -1)],
        ));
        bytes.extend(&delta_state(width, [30, 1, 0, 1, -1, 2, -1, -1], &[]));

        let ChainFraming::Framed(chain) = frame_chain(&bytes, width).expect("framed") else {
            panic!("expected framed chain");
        };
        let views = chain.views(&bytes);
        // Contiguous archived_ids [101, 102] vs non-contiguous [100, 101, 201, 202].
        for archived_ids in [vec![100, 101, 201, 202], vec![101]] {
            let mut walk_steps = Vec::new();
            let walk_done = try_walk_entity_versions_hashed::<
                std::collections::hash_map::RandomState,
            >(&views, 3, &archived_ids, |idx, map| {
                let mut pairs: Vec<(i64, i64)> = map.iter().map(|(&k, &v)| (k, v)).collect();
                pairs.sort_unstable();
                walk_steps.push((idx, pairs));
                ControlFlow::Continue(())
            });

            let mut walker = EntityVersionWalker::<std::collections::hash_map::RandomState>::new(
                &views,
                3,
                &archived_ids,
            );
            let mut stepped = Vec::new();
            while let Some(idx) = walker.next_step() {
                let mut pairs: Vec<(i64, i64)> = walker.versions().iter().collect();
                pairs.sort_unstable();
                stepped.push((idx, pairs));
            }
            let walker_done = walker.finish();

            assert_eq!(walk_done, ControlFlow::Continue(walker_done));
            assert_eq!(stepped, walk_steps);
        }

        // Broken chain -> incomplete walk matches on both paths.
        let truncated = &views[..2];
        let mut walker = EntityVersionWalker::<std::collections::hash_map::RandomState>::new(
            truncated,
            3,
            &[100, 101, 201, 202],
        );
        while walker.next_step().is_some() {}
        assert!(!walker.complete());
        assert!(!walker.finish());
    }
}
