// SPDX-License-Identifier: Apache-2.0

use super::{parse_frame, DesignExternalDerive};
use cadmpeg_core::text::is_guid_hyphenated;

const ASSET: &str = "11111111-2222-3333-4444-555555555555";
const COMPONENT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const BODY_TYPE: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";

fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
    for unit in text.bytes() {
        bytes.extend_from_slice(&[unit, 0]);
    }
    bytes
}

fn external(target: u64, key: u64, type_guid: &str) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&key.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&36u32.to_le_bytes());
    bytes.extend_from_slice(type_guid.as_bytes());
    bytes
}

fn reference(target: u64) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// A derive frame with `results` host entities and one source body.
fn frame(index: u32, results: &[u64]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"390");
    bytes.extend_from_slice(&index.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&u32::try_from(results.len()).unwrap().to_le_bytes());
    for target in results {
        bytes.extend_from_slice(&reference(*target));
        bytes.extend_from_slice(&1u32.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend_from_slice(&utf16(ASSET));
    bytes.extend_from_slice(&external(3, 77, COMPONENT_TYPE));
    bytes.push(0);
    bytes.extend_from_slice(&utf16("source"));
    bytes.extend_from_slice(&utf16("source"));
    for target in [203, 207, 215] {
        bytes.extend_from_slice(&reference(target));
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&external(275, 77, BODY_TYPE));
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend_from_slice(&utf16("ExternalDerived"));
    bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(&utf16("Derived from source"));
    bytes.extend_from_slice(&reference(202));
    bytes
}

#[test]
fn derive_record_names_its_source_asset_scope_and_elements() {
    let derive = parse_frame(&frame(202, &[232]), 202).unwrap();
    assert_eq!(
        derive,
        DesignExternalDerive {
            record_index: 202,
            source_asset_guid: ASSET.into(),
            source_name: "source".into(),
            derived_name: "Derived from source".into(),
            scope_records: vec![203, 207, 215],
            result_count: 1,
            source_targets: vec![275],
            body_targets: vec![275],
            sketch_targets: Vec::new(),
        }
    );
}

#[test]
fn derive_record_splits_its_source_elements_by_type() {
    let mut bytes = frame(202, &[232]);
    let at = bytes
        .windows(4)
        .position(|window| window == [0xff; 4])
        .unwrap();
    let mut tail = bytes.split_off(at);
    bytes.extend_from_slice(&external(276, 77, SKETCH_TYPE));
    bytes.append(&mut tail);
    let derive = parse_frame(&bytes, 202).unwrap();
    assert_eq!(derive.source_targets, vec![275, 276]);
    assert_eq!(derive.body_targets, vec![275]);
    assert_eq!(derive.sketch_targets, vec![276]);
}

#[test]
fn derive_record_lists_every_result_entity() {
    let derive = parse_frame(&frame(202, &[226, 287, 326]), 202).unwrap();
    assert_eq!(derive.result_count, 3);
    assert_eq!(derive.source_asset_guid, ASSET);
}

#[test]
fn derive_record_refuses_a_foreign_index_a_missing_kind_and_truncation() {
    assert!(parse_frame(&frame(202, &[232]), 203).is_none());
    let mut bytes = frame(202, &[232]);
    let kind = utf16("ExternalDerived");
    let at = bytes
        .windows(kind.len())
        .position(|window| window == kind.as_slice())
        .unwrap();
    bytes[at + 4] = b'X';
    assert!(parse_frame(&bytes, 202).is_none());
    let bytes = frame(202, &[232]);
    assert!(parse_frame(&bytes[..bytes.len() / 2], 202).is_none());
    let mut bytes = frame(202, &[232]);
    bytes[19] = 0;
    assert!(parse_frame(&bytes, 202).is_none());
}

#[test]
fn guid_text_requires_hyphens_and_hex_digits() {
    assert!(is_guid_hyphenated(ASSET));
    assert!(!is_guid_hyphenated("11111111-2222-3333-4444-55555555555"));
    assert!(!is_guid_hyphenated("1111111g-2222-3333-4444-555555555555"));
    assert!(!is_guid_hyphenated("111111112222333344445555555555555555"));
}
