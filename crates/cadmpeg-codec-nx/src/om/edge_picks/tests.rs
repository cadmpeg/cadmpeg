// SPDX-License-Identifier: Apache-2.0
//! Unit tests for edge names and for the lists of picked edges.

use std::collections::BTreeMap;

use super::{blend_records, chamfer_records, edge_name, EdgeName, FaceName};

const HOLDER: usize = 0x200;
const TOLERANCE: [u8; 8] = [0x2f, 0x70, 0x62, 0x4d, 0xd2, 0xf1, 0xa9, 0xfc];

/// A `BLEND` payload that lists `records`, with the stored count `count`.
fn blend(count: u8, records: &[&[u8]]) -> Vec<u8> {
    let mut payload = vec![0x25, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00];
    payload.extend_from_slice(&TOLERANCE);
    payload.extend_from_slice(&[0xff, 0x01, count]);
    for record in records {
        payload.extend_from_slice(&[0x27, 0xff, 0xff, 0xff, 0x01, 0x01, 0x01, 0x00]);
        payload.extend_from_slice(&TOLERANCE);
        payload.extend_from_slice(record);
        payload.extend_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00]);
    }
    payload.extend_from_slice(&[0x00, 0x00, 0x01, 0x02, 0xf0, 0x11]);
    payload
}

/// A `CHAMFER` payload with `rest` after its tolerance.
fn chamfer(rest: &[u8]) -> Vec<u8> {
    [&[0x24, 0x00, 0x00, 0x01, 0x00], &TOLERANCE[..], rest].concat()
}

#[test]
fn a_blend_lists_direct_and_relative_records() {
    assert_eq!(
        blend_records(&blend(3, &[&[0x85, 0x68], &[0x3e]]), HOLDER),
        Some(vec![0x568, HOLDER - 2])
    );
}

#[test]
fn a_blend_with_another_count_or_a_null_record_lists_nothing() {
    for payload in [
        blend(1, &[]),
        blend(2, &[&[0x85, 0x68], &[0x3e]]),
        blend(4, &[&[0x85, 0x68], &[0x3e]]),
        blend(3, &[&[0x85, 0x68], &[0xff]]),
    ] {
        assert_eq!(blend_records(&payload, HOLDER), None, "{payload:02x?}");
    }
}

#[test]
fn a_chamfer_lists_the_records_of_its_chains() {
    let payload = |second_count: u8| {
        chamfer(&[
            0x01,
            0x02,
            0xf0,
            0x3c,
            0x01,
            0x02,
            0x1c,
            0xf0,
            0x3d,
            0xff,
            0xff, // sizes
            0x01,
            0x03, // two chains
            0x1e,
            0x01,
            0x03,
            0x81,
            0x02,
            0x41,
            0x01,
            0x03,
            0x00,
            0x01,
            0x01,
            0x00, //
            0x1e,
            0x01,
            0x02,
            0x81,
            0x04,
            0x01,
            second_count,
            0x01,
            0x00,
            0x00,
        ])
    };
    assert_eq!(
        chamfer_records(&payload(2), HOLDER),
        Some(vec![0x102, HOLDER + 1, 0x104])
    );
    assert_eq!(chamfer_records(&payload(3), HOLDER), None);
}

#[test]
fn a_chamfer_of_the_older_form_lists_its_records() {
    let payload = |second_count: u8| {
        let mut rest = vec![0x00; 15];
        rest.extend_from_slice(&[0xf0, 0x11, 0xf0, 0x12, 0xf0, 0x13, 0xff, 0x01, 0x03]);
        rest.extend_from_slice(&[0x81, 0xdc, 0x44, 0x00, second_count, 0x01, 0xf0, 0x14]);
        chamfer(&rest)
    };
    assert_eq!(
        chamfer_records(&payload(3), HOLDER),
        Some(vec![0x1dc, HOLDER + 4])
    );
    assert_eq!(chamfer_records(&payload(4), HOLDER), None);
}

#[test]
fn a_name_record_names_an_edge_by_its_two_faces() {
    const RECORD: usize = 0x300;
    let places = BTreeMap::from([(0x625, 4), (RECORD - 1, 7)]);
    let name = Some(EdgeName {
        faces: [
            FaceName {
                operation: 4,
                label: 120,
            },
            FaceName {
                operation: 7,
                label: 190,
            },
        ],
        number: 2,
    });
    let faces = [0x00, 0x02, 0x86, 0x25, 0x3f, 0x79, 0x80, 0xbe, 0xf0, 0x55];
    let gone = [&faces[..], &[0x01, 0x01, 0x01]].concat();
    let live = [&faces[..], &[0x41, 0x82, 0x10, 0x93, 0x8a]].concat();
    let face = [&faces[..], &[0x41, 0x82, 0x10, 0x93, 0x8c]].concat();
    let longer = [&gone[..], &[0x17]].concat();
    assert_eq!(edge_name(&gone, RECORD, &places), name);
    assert_eq!(edge_name(&live, RECORD, &places), name);
    assert_eq!(edge_name(&face, RECORD, &places), None);
    assert_eq!(edge_name(&longer, RECORD, &places), None);
    assert_eq!(
        edge_name(&gone, RECORD, &BTreeMap::from([(0x625, 4)])),
        None
    );
}
