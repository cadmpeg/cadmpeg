// SPDX-License-Identifier: Apache-2.0

use crate::feature::definitions::positional_segment_table;
use crate::feature::definitions::FeatureCircleSegment;
use crate::feature::definitions::FeatureOpaqueSegment;
use crate::feature::definitions::FeaturePointSegment;
use crate::feature::definitions::FeatureReferenceLineSegment;
use crate::feature::definitions::FeatureSegment;
use crate::feature::definitions::FeatureSegmentKind;
use crate::feature::definitions::FeatureSegmentTable;
use crate::feature::segment_rows::SegmentRow;

/// The offset of the `fb` that follows the table class.
const ENTRY: usize = 13;
/// The offset of the first row after its entry class.
const FIRST_ROW: usize = 17;
const LINE: &[u8] = b"\x02\xf6\xe4\x00\x00\x01\xf6\x00\x02\xf6\xf6\x04\xe2";
const LATER_LINE: &[u8] = b"\x02\x00\x01\x00\x01\x02\xf6\x00\x00\xf6\xf6\x05\xe2";
const TRAILER: &[u8] = b"\xf1\xf7\x1b\xe3\xe2\x00\xf6";

fn table(count: u8, entry: &[&[u8]], later: &[u8]) -> Option<FeatureSegmentTable> {
    let mut payload = b"\xe3S2D0007\0\xf8".to_vec();
    payload.push(count);
    payload.extend_from_slice(b"\xf7\x4d");
    payload.extend_from_slice(&entry.concat());
    payload.extend_from_slice(b"\xf2\xf7\x4d\xe2");
    payload.extend_from_slice(later);
    positional_segment_table(&payload, 0, payload.len())
}

fn table_with_first_row(first: &[u8]) -> FeatureSegmentTable {
    table(2, &[b"\xfb\xe2\xf7\x4e", first, TRAILER], LATER_LINE).expect("segment table")
}

#[test]
fn the_first_unnamed_segment_row_is_a_line_or_an_arc() {
    for (first, expected) in [
        (
            LINE,
            FeatureSegment {
                construction: false,
                kind: FeatureSegmentKind::Line([0, 1]),
                directions: [None, Some(1), Some(0)],
                center_id: None,
                arc_orientation: Some(0),
                vertical_horizontal: Some(2),
                radius_ref: None,
                radius2_ref: None,
                external_id: 4,
                body: LINE.to_vec(),
                offset: FIRST_ROW,
            },
        ),
        (
            b"\xc0\x80\x03\xf6\x00\xe4\x00\x01\x02\x00\xf6\x00\xf6\x02\xe2".as_slice(),
            FeatureSegment {
                construction: true,
                kind: FeatureSegmentKind::Arc([0, 1]),
                directions: [None, Some(0), Some(1)],
                center_id: Some(2),
                arc_orientation: Some(0),
                vertical_horizontal: None,
                radius_ref: Some(0),
                radius2_ref: None,
                external_id: 2,
                body: b"\xc0\x80\x03\xf6\x00\xe4\x00\x01\x02\x00\xf6\x00\xf6\x02\xe2".to_vec(),
                offset: FIRST_ROW,
            },
        ),
    ] {
        let table = table_with_first_row(first);
        assert!(table.is_complete());
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.segment(expected.external_id), Some(&expected));
        assert!(table.segment(5).is_some());
    }
}

#[test]
fn the_first_unnamed_segment_row_is_a_circle_a_point_an_axis_or_an_opaque_row() {
    for (first, external_id, expected) in [
        (
            b"\xc0\x80\x0a\x00\xe5\xf6\xe4\x00\x00\x00\x00\xf6\x02\xe2".as_slice(),
            2,
            SegmentRow::Circle(FeatureCircleSegment {
                construction: true,
                center_id: 0,
                radius_ref: 0,
                external_id: 2,
                offset: FIRST_ROW,
            }),
        ),
        (
            b"\x01\x00\xe5\xf6\xe4\x03\x00\x00\xf6\xf6\x02\xe2".as_slice(),
            2,
            SegmentRow::Point(FeaturePointSegment {
                construction: false,
                point_id: 3,
                external_id: 2,
                offset: FIRST_ROW,
            }),
        ),
        (
            b"\xc1\x00\x19\x00\xe5\xf6\xe4\xf6\x00\x00\xf6\xf6\x00\xe2".as_slice(),
            0,
            SegmentRow::ReferenceLine(FeatureReferenceLineSegment {
                construction: true,
                directions: [Some(0); 3],
                point_ids: [None, Some(1)],
                vertical_horizontal: Some(0),
                external_id: 0,
                offset: FIRST_ROW,
            }),
        ),
        (
            b"\x41\x00\xe5\xf6\xe4\x03\x00\x00\xf6\xf6\x02\xe2".as_slice(),
            2,
            SegmentRow::Opaque(FeatureOpaqueSegment {
                construction: false,
                kind: 65,
                directions: [Some(0); 3],
                point_ids: [None, Some(1)],
                center_id: Some(3),
                arc_orientation: Some(0),
                vertical_horizontal: Some(0),
                radius_ref: None,
                radius2_ref: None,
                external_id: 2,
                body: b"\x41\x00\xe5\xf6\xe4\x03\x00\x00\xf6\xf6\x02\xe2".to_vec(),
                offset: FIRST_ROW,
            }),
        ),
    ] {
        let table = table_with_first_row(first);
        assert!(table.is_complete());
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows.get(external_id), Some(&expected));
    }
}

#[test]
fn the_fields_after_the_first_unnamed_segment_row_end_at_the_class_close() {
    for trailer in [
        b"\xe3\xe2\x00\xf6".as_slice(),
        b"\xf1\xf7\x80\x9b\xe3\xe2\x18\x0a",
        b"\x05\x06\xf7\x1b\xe3\xe2\x00\xf6",
        b"\xf0\xf7\x1b\x05\x06\xf7\x1c\xe3\xe2\x00\x1b",
        b"\xf0\xf7\x1b\x05\xeb\x01\x02\x03\x04\xf7\x1c\xe3\xe2\x00\xf6",
        b"\xe0\x01font\0\x00\xe0\x01color\0\x03\xe3\xe2\x18\x01",
        b"\xe0\x01attributes_arr\0\xf8\x01\x05\xe3\xe2\x00\xf6",
    ] {
        let table =
            table(2, &[b"\xfb\xe2\xf7\x4e", LINE, trailer], LATER_LINE).expect("segment table");
        assert!(table.is_complete(), "{trailer:x?}");
        assert!(table.segment(4).is_some(), "{trailer:x?}");
    }
}

#[test]
fn a_first_unnamed_segment_row_that_breaks_off_stays_unread() {
    let entries: [&[&[u8]]; 6] = [
        &[],
        &[b"\xfb\xe2", LINE, TRAILER],
        &[
            b"\xfb\xe2\xf7\x4e",
            b"\x02\xf6\xe4\x00\x00\x01\xf6\x00\x02\xf6\x04\xe2",
            TRAILER,
        ],
        &[b"\xfb\xe2\xf7\x4e", LINE],
        &[b"\xfb\xe2\xf7\x4e", LINE, b"\xf1\xf7\x1b\xe3\xe2\x00"],
        &[b"\xfb\xe2\xf7\x4e", LINE, TRAILER, b"\x07"],
    ];
    for entry in entries {
        let table = table(2, entry, LATER_LINE).expect("segment table");
        assert!(!table.is_complete(), "{entry:x?}");
        assert_eq!(table.rows.len(), 1, "{entry:x?}");
        assert_eq!(table.rows.rows_end(), ENTRY, "{entry:x?}");
        assert!(table.unique_segment(5).is_some(), "{entry:x?}");
        assert_eq!(table.segment(5), None, "{entry:x?}");
    }
}

#[test]
fn a_declared_count_of_one_states_only_the_first_unnamed_segment_row() {
    let table = table(1, &[b"\xfb\xe2\xf7\x4e", LINE, TRAILER], b"").expect("segment table");
    assert!(table.is_complete());
    assert_eq!(table.rows.len(), 1);
    assert!(table.segment(4).is_some());
}

#[test]
fn a_declared_count_of_zero_refuses_the_unnamed_segment_table() {
    assert_eq!(table(0, &[b"\xfb\xe2\xf7\x4e", LINE, TRAILER], b""), None);
}

#[test]
fn a_missing_later_segment_row_leaves_the_unnamed_table_incomplete() {
    let table = table(3, &[b"\xfb\xe2\xf7\x4e", LINE, TRAILER], LATER_LINE).expect("table");
    assert!(!table.is_complete());
    assert_eq!(table.rows.len(), 2);
    assert!(table.unique_segment(4).is_some());
}

#[test]
fn named_and_positional_types_keep_the_same_stored_class() {
    for wrapper in [&[][..], &[0xc0, 0x80], &[0xc1, 0x00]] {
        for kind in [2_u8, 3, 5, 10] {
            let mut named = b"segtab_ptr\0\xf8\x01\xf7\x01\xfb\xe2type\0".to_vec();
            named.extend_from_slice(wrapper);
            named.push(kind);
            named.extend_from_slice(b"dir\0\xf8\x03\x00\xe5pointid\0\xf8\x02");
            let points = if kind == 10 {
                b"\xf6\xe4".as_slice()
            } else {
                b"\x00\x01".as_slice()
            };
            named.extend_from_slice(points);
            named.extend_from_slice(b"cntrid\0\x02arcorient\0\x00verhor\0\x00radius\0\x00radius2\0\xf6ext_id\0\x04\xf2\xf7\x01\xe2");
            let table = crate::feature::definitions::segment_table(&named, 0, named.len())
                .expect("segtab_ptr");
            assert_eq!(
                table.rows.get(4).expect("named row").construction(),
                !wrapper.is_empty()
            );
            let mut row = wrapper.to_vec();
            row.extend_from_slice(&[kind, 0, 0xe5]);
            row.extend_from_slice(points);
            row.extend_from_slice(b"\x02\x00\x00\x00\xf6\x04\xe2");
            let table = table_with_first_row(&row);
            assert_eq!(
                table.rows.get(4).expect("positional row").construction(),
                !wrapper.is_empty()
            );
        }
    }
}

#[test]
fn an_unknown_or_truncated_type_wrapper_does_not_state_a_class() {
    for wrapper in [&[0xc0][..], &[0xc1], &[0xc0, 0x81], &[0xc1, 0x01]] {
        let mut row = wrapper.to_vec();
        row.extend_from_slice(LINE);
        let table = table_with_first_row(&row);
        assert!(!table.is_complete());
        assert!(table.rows.get(4).is_none());
    }
}

#[test]
fn named_types_keep_plain_compact_and_constant_encodings() {
    for (image, kind) in [(b"\x80\xc8".as_slice(), 200), (b"\xe4".as_slice(), 1)] {
        let mut payload = b"segtab_ptr\0\xf8\x01\xf7\x01\xfb\xe2type\0".to_vec();
        payload.extend_from_slice(image);
        payload.extend_from_slice(b"dir\0\xf8\x03\x00\xe5pointid\0\xf8\x02\xf6\xe4cntrid\0\x02arcorient\0\x00verhor\0\x00radius\0\xf6radius2\0\xf6ext_id\0\x04\xf2\xf7\x01\xe2");
        let table = crate::feature::definitions::segment_table(&payload, 0, payload.len())
            .expect("segtab_ptr");
        let row = table.rows.get(4).expect("plain named row");
        assert!(!row.construction());
        match row {
            SegmentRow::Opaque(row) => assert_eq!(row.kind, kind),
            SegmentRow::Point(row) => {
                assert_eq!(kind, 1);
                assert_eq!(row.point_id, 2);
            }
            _ => panic!("an opaque kind or a point"),
        }
    }
}

#[test]
fn positional_types_use_the_same_compact_and_constant_slots_as_named_types() {
    for image in [b"\x80\xc8".as_slice(), b"\xe4"] {
        let mut row = image.to_vec();
        row.extend_from_slice(b"\x00\xe5\xf6\xe4\x03\x00\x00\xf6\xf6\x02\xe2");
        let table = table_with_first_row(&row);
        assert!(table.is_complete());
        assert!(!table.rows.get(2).expect("row").construction());
    }
}
