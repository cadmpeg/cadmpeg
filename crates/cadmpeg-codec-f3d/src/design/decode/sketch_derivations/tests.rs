// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::{indexed_header, push_marked_reference};
use cadmpeg_test_support::bytes::push_lp;

fn reference(bytes: &mut Vec<u8>, target: u32, guid: &str, typed: bool) {
    if typed {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(target).to_le_bytes());
        push_lp(bytes, guid);
        bytes.extend_from_slice(&[0; 2]);
    } else {
        push_marked_reference(bytes, target);
    }
}

fn record(version: u32, typed: bool, separator: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", 10);
    bytes.extend_from_slice(&[0; 10]);
    match version {
        1 => {}
        3 => bytes.extend_from_slice(&[0; 2]),
        4 => bytes.extend_from_slice(&[1, 0, 0]),
        _ => panic!("unsupported fixture version"),
    }
    bytes.push(1);
    reference(&mut bytes, 11, RESULT_MAP_TYPE, typed);
    if version != 1 {
        bytes.push(1);
        bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    }
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    reference(&mut bytes, 12, SKETCH_SCOPE_TYPE, typed);
    reference(&mut bytes, 13, SOURCE_SELECTION_TYPE, typed);
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes.extend_from_slice(&0.125_f64.to_le_bytes());
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    reference(&mut bytes, 14, RESULT_MAP_TYPE, typed);
    bytes.extend_from_slice(separator);
    reference(&mut bytes, 15, RESULT_MAP_TYPE, typed);
    bytes.push(0);
    reference(&mut bytes, 12, SKETCH_SCOPE_TYPE, typed);
    bytes
}

fn decoded(payload: &[u8], version: u32) -> (Vec<SketchDerivation>, Vec<LossNote>) {
    let mut bytes = payload.to_vec();
    let map_at = u64_from_index(bytes.len());
    indexed_header(&mut bytes, *b"257", 11);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for result in [u64::MAX, 30] {
        push_marked_reference(&mut bytes, 16);
        bytes.extend_from_slice(&result.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    let sketch_at = u64_from_index(bytes.len());
    indexed_header(&mut bytes, *b"258", 12);
    let source_at = u64_from_index(bytes.len());
    indexed_header(&mut bytes, *b"259", 13);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[
            (DERIVATION_TYPE, "", version, "Fusion", &[10]),
            (RESULT_MAP_TYPE, "", 0, "Fusion", &[11]),
            (SKETCH_SCOPE_TYPE, "", 1, "Fusion", &[12]),
            (SOURCE_SELECTION_TYPE, "", 1, "Fusion", &[13]),
        ],
        &[(10, 0), (11, map_at), (12, sketch_at), (13, source_at)],
    );
    let meta = crate::metastream::parse(&meta, "Design1/MetaStream.dat").unwrap();
    let frames = super::super::meta::design_primary_frames(&bytes, &meta).unwrap();
    let mut losses = Vec::new();
    let records = decode_stream(&bytes, "Design1/BulkStream.dat", &frames, &mut losses);
    (records, losses)
}

#[test]
fn version_three_keeps_the_source_and_ordered_results_of_the_other_versions() {
    for version in [1, 3, 4] {
        for typed in [false, true] {
            for separator in [&[0, 0][..], &[1, 0, 0], &[1, 1, 0], &[1, 1, 1]] {
                let (records, losses) = decoded(&record(version, typed, separator), version);
                assert!(losses.is_empty());
                let [derived] = records.as_slice() else {
                    panic!("one derivation required");
                };
                assert_eq!(derived.record_index, 10);
                assert_eq!(derived.version, version);
                assert!(derived.projected);
                assert_eq!(derived.kind, 3);
                assert_eq!(derived.sketch_reference, 12);
                assert_eq!(derived.source_reference, 13);
                assert_eq!(derived.results, [None, Some(30)]);
            }
        }
    }
}

#[test]
fn a_version_three_record_with_another_tail_owner_stays_native() {
    let mut payload = record(3, false, &[1, 0, 0]);
    let owner_value = payload.len().checked_sub(10).unwrap();
    payload
        .get_mut(owner_value..owner_value + 8)
        .unwrap()
        .copy_from_slice(&17_u64.to_le_bytes());
    let (records, losses) = decoded(&payload, 3);
    assert!(records.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses.first().unwrap().code,
        F3dLossCode::SketchDerivationUndecoded.kind()
    );
}

#[test]
fn a_version_three_record_with_an_incomplete_tail_stays_native() {
    let mut payload = record(3, false, &[1, 0, 0]);
    payload.pop();
    let (records, losses) = decoded(&payload, 3);
    assert!(records.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses.first().unwrap().code,
        F3dLossCode::SketchDerivationUndecoded.kind()
    );
}
