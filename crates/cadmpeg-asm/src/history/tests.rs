// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::carrier::put_int;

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
fn walk_refuses_a_revisited_node() {
    let states = vec![
        state(0, None, Some(1), &[]),
        state(1, Some(0), Some(0), &[]),
    ];
    let (closed, seen) = walk_states(&states, 1, &[]);
    assert!(!closed);
    assert_eq!(seen.len(), 2);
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

fn with_records<'a>(
    mut view: DeltaStateView<'a>,
    records: Vec<StateRecordView<'a>>,
) -> DeltaStateView<'a> {
    view.records = records;
    view
}

fn record_bytes(name: &str) -> Vec<u8> {
    let mut out = vec![0x0d, u8::try_from(name.len()).unwrap()];
    out.extend_from_slice(name.as_bytes());
    out.push(0x11);
    out
}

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
        decode_record_archive_with_frames(ctx, states, bytes, RefWidth::Eight, Some(active), None)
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

fn delta_state(width: RefWidth, header: [i64; 8], changes: &[(i64, i64)]) -> Vec<u8> {
    let mut out = vec![0x0d, 0x0b];
    out.extend_from_slice(b"delta_state");
    for (index, value) in header.into_iter().enumerate() {
        put_int(&mut out, width, if index < 3 { 0x04 } else { 0x0c }, value);
    }
    out.push(0x0b);
    put_int(&mut out, width, 0x04, 1);
    put_int(&mut out, width, 0x0c, header[5]);
    put_int(&mut out, width, 0x04, 1);
    for &(old, new) in changes {
        put_int(&mut out, width, 0x04, 1);
        put_int(&mut out, width, 0x0c, old);
        put_int(&mut out, width, 0x0c, new);
    }
    put_int(&mut out, width, 0x04, 0);
    put_int(&mut out, width, 0x04, 0);
    out.push(0x11);
    out
}

const BOTH_WIDTHS: [RefWidth; 2] = [RefWidth::Four, RefWidth::Eight];

fn frame_chain(bytes: &[u8], width: RefWidth) -> Result<ChainFraming, CodecError> {
    crate::test_support::with_service_context(bytes, |ctx| frame_history_chain(ctx, bytes, width))?
}

#[test]
fn entity_version_walker_and_slot_versions_match_walk_and_handle_edge_slots() {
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
        for archived_ids in [vec![100, 101, 201, 202], vec![101]] {
            let mut walk_steps = Vec::new();
            let walk_done = walk_entity_versions(&views, 3, &archived_ids, |idx, map| {
                walk_steps.push((idx, map.iter().map(|(&k, &v)| (k, v)).collect::<Vec<_>>()));
            });

            let mut walker = EntityVersionWalker::new(&views, 3, &archived_ids);
            let mut stepped = Vec::new();
            while let Some(idx) = walker.next_step() {
                let mut pairs: Vec<(i64, i64)> = walker.versions().iter().collect();
                pairs.sort_unstable();
                stepped.push((idx, pairs));
            }
            let walker_done = walker.finish();

            assert_eq!(walk_done, walker_done);
            assert_eq!(stepped, walk_steps);
        }

        let truncated = &views[..2];
        let mut walker = EntityVersionWalker::new(truncated, 3, &[100, 101, 201, 202]);
        while walker.next_step().is_some() {}
        assert!(!walker.complete());
        assert!(!walker.finish());
    }
}

/// A string payload that holds the `delta_state` marker bytes is not a state.
/// `frame_history_chain` keeps the real state (`asm.md` §3, history partition).
#[test]
fn a_string_token_holding_the_delta_state_marker_stays_framed() {
    let width = RefWidth::Eight;
    let mut bytes = Vec::new();
    crate::test_support::carrier::put_name(&mut bytes, "face");
    let marker = DELTA_STATE_MARKER;
    bytes.push(0x07);
    bytes.push(u8::try_from(marker.len()).unwrap());
    bytes.extend_from_slice(marker);
    bytes.push(0x11);
    bytes.extend(delta_state(width, [10, 1, 0, -1, -1, 0, -1, -1], &[]));
    let ChainFraming::Framed(chain) = frame_chain(&bytes, width).expect("no operation error")
    else {
        panic!("a string token holding the delta_state marker leaves the chain framed");
    };
    assert_eq!(chain.states.len(), 1);
    assert_eq!(chain.states[0].header.state_id, 10);
}

#[test]
fn active_span_frames_acis_binary_headers_at_history_boundary() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"ACIS BinaryFile");
    bytes.extend_from_slice(&700_u32.to_le_bytes());
    bytes.resize(crate::layout::acisheader_binaryfile4::LEN, 0);
    bytes[crate::layout::acisheader_binaryfile4::FLAGS] |= 1;
    for _ in 0..3 {
        bytes.extend_from_slice(&[0x07, 0]);
    }
    for _ in 0..3 {
        crate::test_support::carrier::put_double(&mut bytes, 1.0);
    }
    let start = bytes.len();
    crate::test_support::carrier::put_plain(&mut bytes, RefWidth::Four, "point", &[]);
    let end = bytes.len();
    crate::test_support::carrier::put_name(&mut bytes, "Begin-of-ACIS-History-Data");
    bytes.push(0x11);
    assert_eq!(active_span(&bytes), Some(start..end));
}
