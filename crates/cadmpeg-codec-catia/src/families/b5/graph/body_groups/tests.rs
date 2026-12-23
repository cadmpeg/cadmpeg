// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashSet};

use super::B5BodyGroup;
use crate::families::b5::graph::{
    object_frame, object_stream_frames, select_object_stream_population, ObjectStreamSelection,
};
use crate::test_support::test_b5::{
    append_b5_record, b5_closed_triangle_stream_with_native_vertex_chain, b5_object_ref,
};

const FACE: u32 = 500;

fn references(ids: &[u32]) -> Vec<u8> {
    let count = 0x80 + u8::try_from(ids.len()).expect("one-byte count");
    let mut payload = vec![count];
    payload.extend(ids.iter().copied().flat_map(b5_object_ref));
    payload
}

/// Append a face without a loop record in the stream.
fn append_face(bytes: &mut Vec<u8>, id: u32, flag: u8) {
    let start = bytes.len();
    let mut payload = references(&[100, id + 1]);
    payload.push(0x05);
    append_b5_record(bytes, 0x5f, id, &payload);
    bytes[start + 1] = flag;
}

/// Append a class-`5b` group with the chain `65`, `60`, `61`, or with the
/// class-`61` sheet alone.
fn append_group(bytes: &mut Vec<u8>, id: u32, body_root: bool, faces: &[u32]) {
    let sheet = id + 3;
    if body_root {
        append_b5_record(bytes, 0x5b, id, &references(&[id + 1]));
        append_b5_record(bytes, 0x65, id + 1, &references(&[id + 2]));
        append_b5_record(bytes, 0x60, id + 2, &references(&[sheet]));
    } else {
        append_b5_record(bytes, 0x5b, id, &references(&[sheet]));
    }
    append_b5_record(bytes, 0x61, sheet, &references(faces));
}

fn select(streams: &[Vec<u8>], shown: &[u32]) -> Option<(Vec<u8>, Vec<B5BodyGroup>)> {
    let shown = shown.iter().copied().collect::<HashSet<_>>();
    match select_object_stream_population(streams, &shown, None) {
        ObjectStreamSelection::Selected { source, groups, .. } => Some((source, groups)),
        _ => None,
    }
}

fn group(object_id: u32, complete: bool, shown: bool, solid: bool) -> B5BodyGroup {
    B5BodyGroup {
        object_id,
        faces: vec![FACE],
        complete,
        shown,
        solid,
        chart_senses: BTreeMap::new(),
    }
}

#[test]
fn a_shown_group_owns_its_result_faces_and_no_datum_face() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    append_face(&mut bytes, 510, 0x93);
    append_group(&mut bytes, 900, true, &[FACE, 510]);
    append_group(&mut bytes, 910, false, &[510]);
    append_group(&mut bytes, 920, false, &[FACE, 599]);
    let (_, groups) = select(&[bytes], &[900, 910, 920]).expect("one topology run");
    assert_eq!(
        groups,
        [group(900, true, true, true), group(920, false, true, false)]
    );
}

#[test]
fn body_groups_counts_omitted_closed_groups() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    append_group(&mut bytes, 900, true, &[FACE]);
    append_group(&mut bytes, 910, true, &[FACE]);
    append_group(&mut bytes, 920, false, &[]);
    let count = |bytes: &[u8], shown: &[u32]| -> (Vec<B5BodyGroup>, usize) {
        let shown = shown.iter().copied().collect::<HashSet<_>>();
        match select_object_stream_population(&[bytes.to_vec()], &shown, None) {
            ObjectStreamSelection::Selected {
                groups,
                excluded_groups,
                ..
            } => (groups, excluded_groups),
            _ => panic!("expected one selected run"),
        }
    };
    // Shown 900 omits closed solid 910.
    let (selected, excluded) = count(&bytes, &[900]);
    assert_eq!(selected, [group(900, true, true, true)]);
    assert_eq!(excluded, 1);
    // Shown 920 owns no face, leaving 2 solid hidden groups -> neither transfers, 2 excluded.
    let (selected, excluded) = count(&bytes, &[920]);
    assert!(selected.is_empty());
    assert_eq!(excluded, 2);
    // With only one solid hidden group and empty shown, that group transfers -> 0 excluded.
    let mut single = b5_closed_triangle_stream_with_native_vertex_chain();
    append_group(&mut single, 900, true, &[FACE]);
    append_group(&mut single, 920, false, &[]);
    let (selected, excluded) = count(&single, &[920]);
    assert_eq!(selected, [group(900, true, false, true)]);
    assert_eq!(excluded, 0);
}

#[test]
fn the_one_body_root_is_hidden_when_no_shown_group_owns_a_result_face() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    append_group(&mut bytes, 900, true, &[FACE]);
    append_group(&mut bytes, 910, false, &[FACE]);
    append_group(&mut bytes, 920, false, &[]);
    let groups = |bytes: &[u8], shown| select(&[bytes.to_vec()], shown).expect("one run").1;
    assert_eq!(groups(&bytes, &[920]), [group(900, true, false, true)]);
    assert!(groups(&bytes, &[7]).is_empty());
    append_group(&mut bytes, 930, true, &[FACE]);
    assert!(groups(&bytes, &[920]).is_empty());
}

#[test]
fn the_run_that_holds_a_shown_group_is_the_population() {
    let bare = b5_closed_triangle_stream_with_native_vertex_chain();
    let mut named = bare.clone();
    append_group(&mut named, 900, true, &[FACE]);
    let streams = [bare, named.clone()];
    assert_eq!(select(&streams, &[900]).expect("shown run").0, named);
    assert!(select(&streams, &[]).is_none());
    assert!(select(&[named.clone(), named], &[900]).is_none());
}

#[test]
fn a_frame_with_a_two_byte_word_stays_in_its_run() {
    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 1, &[]);
    bytes.extend([0xb7, 0x0b, 0x5e, 2]);
    bytes.extend(300_u32.to_le_bytes());
    bytes.extend([0x01, 0x00, 0x85, 0x86]);
    append_b5_record(&mut bytes, 0x5f, 500, &[]);
    assert_eq!(object_frame(&bytes, 8), Some((20, 0xb5, 0x5e, 300)));
    let frames = object_stream_frames(&bytes).collect::<Vec<_>>();
    assert_eq!(
        frames
            .iter()
            .map(|frame| (frame.start, frame.end, frame.object_id))
            .collect::<Vec<_>>(),
        [(0, 8, 1), (8, 20, 300), (20, 28, 500)]
    );
    assert_eq!(
        super::frame_payload(&bytes, &frames[1]),
        Some(&[0x85, 0x86][..])
    );
}

#[test]
fn groups_sharing_a_long_roster_chain_stop_at_the_read_budget() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    let chain = 200_u32;
    let mut previous = FACE;
    for step in 0..chain {
        let roster = 1_000 + step;
        append_b5_record(&mut bytes, 0x60, roster, &references(&[previous]));
        previous = roster;
    }
    // Keep one shown group pointing at the shared chain and many more sharing it.
    let first_shown = 10_000;
    for offset in 0..200_u32 {
        append_b5_record(
            &mut bytes,
            0x5b,
            first_shown + offset,
            &references(&[previous]),
        );
    }
    let shown = (first_shown..first_shown + 200).collect::<Vec<_>>();
    let (_, groups) = select(&[bytes], &shown).expect("one topology run");
    assert!(!groups.is_empty());
    assert!(groups[0].complete);
    assert!(groups.len() < 200);
    assert!(groups.last().is_some_and(|group| !group.complete) || groups.len() < 200);
}

#[test]
fn wide_header_rosters_are_traversed_and_conflicting_duplicate_ids_are_incomplete() {
    let mut bytes = b5_closed_triangle_stream_with_native_vertex_chain();
    // Wide-header A8 class-61 rosters hold body faces and signed chart senses when the payload exceeds a B5 byte length.
    let mut a8_payload = references(&[FACE]);
    a8_payload.extend(b5_object_ref(1));
    a8_payload.push(0x0d);
    a8_payload.extend((-1_i16).to_le_bytes());
    a8_payload.push(0x03);
    let mut a8 = vec![0xa8, 0x03, 0x61];
    a8.extend(u32::try_from(a8_payload.len()).expect("len").to_le_bytes());
    a8.extend(901_u32.to_le_bytes());
    a8.append(&mut a8_payload);
    append_b5_record(&mut bytes, 0x5b, 900, &references(&[901]));
    bytes.extend(a8);
    let (_, groups) = select(&[bytes], &[900]).expect("one run");
    let mut expected = group(900, true, true, false);
    expected
        .chart_senses
        .insert(FACE, cadmpeg_ir::topology::Sense::Forward);
    assert_eq!(groups, [expected]);

    // Conflicting duplicate frame for a referenced face is ambiguous and marks the group incomplete.
    let mut conflict = b5_closed_triangle_stream_with_native_vertex_chain();
    append_face(&mut conflict, 502, 0x03);
    append_group(&mut conflict, 900, true, &[FACE, 502]);
    append_b5_record(&mut conflict, 0x5f, FACE, &references(&[100, 999]));
    let (_, groups) = select(&[conflict], &[900]).expect("one run");
    assert_eq!(
        groups,
        [B5BodyGroup {
            object_id: 900,
            faces: vec![502],
            complete: false,
            shown: true,
            solid: true,
            chart_senses: BTreeMap::new(),
        }]
    );
}
