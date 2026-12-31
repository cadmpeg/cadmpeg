// SPDX-License-Identifier: Apache-2.0
//! Operation-header validation and record-boundary tests.

use crate::om::tests::{operation_labels, operation_records_with_labels_and_ordinals};
use crate::om::UnlabeledOperationRecord;

fn unlabeled_operation_body_write_frames(
    record: UnlabeledOperationRecord<'_>,
) -> Vec<crate::om::body_write::BodyWriteFrame<usize>> {
    crate::om::unlabeled_operation_body_write_frames(record)
}

fn unlabeled_operation_records_with_ordinals<'a>(
    bytes: &'a [u8],
    base_offset: usize,
    labels: &[crate::om::OperationLabel<'a>],
) -> Vec<(usize, crate::om::UnlabeledOperationRecord<'a>)> {
    {
        crate::om::unlabeled_operation_records_with_ordinals(
            bytes,
            base_offset,
            &crate::om::validated_operation_headers(bytes, base_offset),
            labels,
        )
    }
}

#[test]
fn unlabeled_operation_header_still_bounds_adjacent_records() {
    const HEADER: &[u8] = b"\x80\xcd\x01\x04\x01\x2f\xa4\x7a\xe1\x47\xae\x14\x7b\xff\xff";
    let mut bytes = Vec::new();
    bytes.extend(b"\x80\xcd\x01\x04\x01\x2f\x5a\x36\xe2\xeb\x1c\x43\x2d\xff\xff");
    bytes.extend(b"\xff\xff\xff\xff\x03\x07BLOCK\0owned");
    bytes.extend(HEADER);
    bytes.extend(b"\xff\xff\xff\xff\x01\x02\x0b\x21\x97\x75\x01\x02\x10\x22\xff");
    bytes.extend(HEADER);
    bytes.extend(b"\xff\xff\xff\xff\x03\x08SKETCH\0tail");

    let labels = operation_labels(&bytes, 100);
    let records = operation_records_with_labels_and_ordinals(&bytes, 100, &labels);
    assert_eq!(labels.len(), 2);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].0, 0);
    assert_eq!(records[0].1.label().value, "BLOCK");
    assert_eq!(records[0].1.payload(), b"owned");
    assert_eq!(records[1].0, 2);
    assert_eq!(records[1].1.label().value, "SKETCH");
    assert_eq!(records[1].1.payload(), b"tail");

    let unlabeled = unlabeled_operation_records_with_ordinals(&bytes, 100, &labels);
    let [(ordinal, record)] = unlabeled.as_slice() else {
        panic!("one unlabeled operation record");
    };
    assert_eq!(*ordinal, 1);
    assert_eq!(record.header().offset(), 100 + 32);
    assert_eq!(record.header().end_offset(), 100 + 51);
    assert_eq!(record.header().objects().values(), [None; 4]);
    let writes = unlabeled_operation_body_write_frames(*record);
    let [write] = writes.as_slice() else {
        panic!("one independently bounded unlabeled body write");
    };
    assert_eq!(write.body_identity(), 0x0b);
    assert_eq!(write.group_node().value(), 0x21);
    assert_eq!(write.body_image().value(), 0x22);
}

#[test]
fn operation_header_scan_skips_accepted_header_bytes() {
    // Embed the 5-byte operation header marker (80 cd 01 04 01) inside the
    // 8-byte shifted binary64 scalar of a real header, with 0x2f at byte 11
    // (shifted f64 lead byte) and two 2-byte references followed by two null
    // references (`ff ff` at bytes 19..21) so the inner marker also parses as
    // a valid header if the scanner steps byte-by-byte into the first frame.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&[0x80, 0xcd, 0x01, 0x04, 0x01]);
    bytes.extend_from_slice(&[0x2f, 0x80, 0xcd, 0x01, 0x04, 0x01, 0x2f, 0x00]);
    bytes.extend_from_slice(&[0xff, 0xff]);
    bytes.extend_from_slice(&[0x80, 0x11, 0x80, 0x22, 0xff, 0xff]);
    bytes.extend_from_slice(b"\x03\x07BLOCK\0owned");

    let headers = crate::om::validated_operation_headers(&bytes, 100);
    assert_eq!(
        headers.len(),
        1,
        "marker inside accepted header scalar must not split the header: {headers:?}"
    );
    let labels = operation_labels(&bytes, 100);
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].value, "BLOCK");
}
