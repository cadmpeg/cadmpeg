// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::EditableDecodeResult;

use crate::container;
use crate::test_support::{build_prt, loop_array_frame};

fn row(id: u8, body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![id, 2, 3, 4, 5, 6, 7];
    bytes.extend_from_slice(body);
    bytes.push(0xe3);
    bytes
}
use super::scan;

#[test]
fn retains_bounded_rows_and_frame_header() {
    let payload = loop_array_frame(
        2,
        &[
            row(1, &[0xe2, 0x10]).as_slice(),
            row(8, &[0xe2, 0x11]).as_slice(),
        ]
        .concat(),
    );
    let parsed = scan(&payload);

    assert_eq!(parsed.frames.len(), 1);
    assert_eq!(parsed.frames[0].variant, Some(super::LayoutMarker::F3));
    assert_eq!(parsed.frames[0].declared_count, 2);
    assert_eq!(parsed.frames[0].class_id, 0x2a);
    assert_eq!(parsed.frames[0].overfull_rows, None);
    assert_eq!(parsed.records.len(), 2);
    assert_eq!(parsed.records[0].lo_id, 1);
    assert_eq!(parsed.records[0].feature_id, 4);
    assert_eq!(parsed.records[0].attributes, 5);
    assert_eq!(parsed.records[0].direction, 6);
    assert_eq!(parsed.records[0].next_lo_ptr, 7);
    assert_eq!(parsed.records[0].body, [0xe2, 0x10, 0xe3]);
    assert_eq!(parsed.records[1].lo_id, 8);
}

#[test]
fn withholds_an_overfull_frame() {
    let rows = [
        row(1, &[0xe2, 0x10]).as_slice(),
        row(8, &[0xe2, 0x11]).as_slice(),
    ]
    .concat();
    let parsed = scan(&loop_array_frame(1, &rows));

    assert_eq!(parsed.frames.len(), 1);
    assert_eq!(parsed.frames[0].overfull_rows, Some(2));
    assert!(parsed.records.is_empty());
}

#[test]
fn container_and_native_arenas_retain_loop_roster() {
    let payload = loop_array_frame(1, &row(1, &[0xe2, 0x10]));
    let data = build_prt("c", &[("VisibGeom", payload)]);
    let scan = container::scan_bytes_ok(data.clone());

    assert_eq!(scan.loop_arrays.frames.len(), 1);
    assert_eq!(scan.loop_arrays.records.len(), 1);
    assert_eq!(scan.loop_arrays.records[0].lo_id, 1);

    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    let namespace = result.ir().native.namespace_any("creo").unwrap();
    assert_eq!(namespace.arenas()["loop_array_frames"].len(), 1);
    let records = &namespace.arenas()["loop_array_records"];
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].fields().unwrap()["lo_id"], 1);
    assert_eq!(records[0].fields().unwrap()["next_lo_ptr"], 7);
    assert_eq!(
        result.source_fidelity().annotations.provenance[records[0].id()]
            .tag
            .as_deref(),
        Some("loop_array_record")
    );
}

#[test]
fn compact_attributes_require_a_complete_prefix_within_its_bound() {
    let bytes = [1, 2, 3, 4, 0xbf, 0xff, 6, 7];
    for end in 0..bytes.len() {
        assert!(super::row_prefix(&bytes[..end], 0, end).is_none());
    }
    assert!(super::row_prefix(&[1, 2, 3, 4, 0xe3, 6, 7], 0, 7).is_none());
    assert!(super::row_prefix(&bytes, 0, 5).is_none());
    let rows = [1, 2, 3, 4, 0xbf, 0xff, 6, 7, 0xe3];
    let parsed = scan(&loop_array_frame(1, &rows));
    assert_eq!(u64::from(parsed.records[0].attributes), 16383);
}

#[test]
fn nested_object_close_does_not_end_row_early() {
    let body = [0xe2, 0x10, 0xe3, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17];
    let payload = loop_array_frame(2, &row(1, &body));
    let parsed = scan(&payload);

    assert_eq!(parsed.records.len(), 1);
    assert_eq!(parsed.frames[0].overfull_rows, None);
    let mut expected = body.to_vec();
    expected.push(0xe3);
    assert_eq!(parsed.records[0].body, expected);
}

/// An `e2` inside a body that does not start with one takes no close.
#[test]
fn a_continuation_byte_in_a_row_body_takes_no_close() {
    let rows = [
        row(1, &[0xf8, 0x01, 0xfb, 0xe2, 0x10]).as_slice(),
        row(8, &[0xf8, 0x01, 0xfb, 0xe2, 0x11]).as_slice(),
    ]
    .concat();
    let parsed = scan(&loop_array_frame(2, &rows));
    assert_eq!(parsed.records.len(), 2);
    assert_eq!(parsed.records[1].lo_id, 8);
}

#[test]
fn an_overfull_loop_table_reports_the_rows_that_it_holds() {
    let rows = [
        row(1, &[0xe2, 0x10]).as_slice(),
        row(8, &[0xe2, 0x11]).as_slice(),
        row(9, &[0xe2, 0x12]).as_slice(),
    ]
    .concat();
    let data = build_prt("c", &[("VisibGeom", loop_array_frame(1, &rows))]);
    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::CreoLossCode::LoopArrayOverfull.kind()
        && loss.message.contains("holds 3 rows")));
}

/// Bytes after the last declared row that read as a row prefix and close no
/// row are not a counted row.
#[test]
fn an_overfull_loop_table_without_a_further_row_states_no_row_count() {
    let rows = [row(1, &[0x10]).as_slice(), &[8, 2, 3, 4, 5, 6, 7]].concat();
    let data = build_prt("c", &[("VisibGeom", loop_array_frame(1, &rows))]);
    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == crate::loss::CreoLossCode::LoopArrayOverfull.kind())
        .expect("overfull loss");
    assert!(!loss.message.contains("holds 1 rows"), "{}", loss.message);
}
