// SPDX-License-Identifier: Apache-2.0
//! Codec-native validation composes placement frame admission.

use crate::test_support::nx_arena;
use crate::test_support::{assert_native_link_error, set_nx_arena};
use crate::test_support::{decode_prt, native_findings};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::native::bytes::NativeBytes;

/// The source bytes of placement `A`, whose first translation byte is `x`.
fn placement_frame(x: u8) -> Vec<u8> {
    let mut bytes = vec![0x45, 1, 4, 1];
    bytes.extend([1, 0, 0, x, 0, 1, 0, 0, 0, 0, 1, 0]);
    bytes.extend([0, 0, 0, 1, 63, 0xf0, 0, 0, 0]);
    bytes.extend(b"\x03\x03A\0\x03\x2601234567-89ab-cdef-0123-456789abcdef\0");
    bytes
}

/// The record of the identity placement that `raw_frame` states, at offset 123.
fn placement_record(raw_frame: &[u8]) -> serde_json::Value {
    cadmpeg_core::json!({
        "id":"nx:assembly:placement#123", "raw_frame":NativeBytes::new(raw_frame),
        "matrix":[1.,0.,0.,0., 0.,1.,0.,0., 0.,0.,1.,0.],
        "weight":1.0, "part_reference":0,
        "label":"A", "identity":"01234567-89ab-cdef-0123-456789abcdef",
        "source_entry":"/Root/UG_PART/UG_PART", "source_offset":123,
    })
}

#[test]
fn placement_native_validator_rejects_matrix_that_disagrees_with_source_bytes() {
    let bytes = placement_frame(0);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut wire = placement_record(&bytes);
    set_nx_arena(&ctx, &mut ir, "assembly_placements", &[&wire]);
    assert!(native_findings(&ctx, &ir).is_empty());
    wire["matrix"][3] = cadmpeg_core::json!(1.0);
    set_nx_arena(&ctx, &mut ir, "assembly_placements", &[&wire]);
    let findings = native_findings(&ctx, &ir);
    assert_native_link_error(&findings, "fields must match");
}

#[test]
fn placement_native_validator_checks_its_bounded_object_reference() {
    let bytes = placement_frame(0);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut placement = placement_record(&bytes);
    placement["object_record"] = "nx:om-record:entry#1".into();
    let mut object = cadmpeg_core::json!({
        "id":"nx:om-record:entry#1", "object_id":17, "object_id_source_offset":16,
        "section_ordinal":0, "record_ordinal":0, "section_offset":0,
        "byte_len":bytes.len(), "sha256":"0000000000000000000000000000000000000000000000000000000000000000",
        "source_entry":"/Root/UG_PART/UG_PART", "source_offset":123,
    });
    set_nx_arena(&ctx, &mut ir, "assembly_placements", &[&placement]);
    set_nx_arena(&ctx, &mut ir, "object_records", &[&object]);
    assert!(native_findings(&ctx, &ir).is_empty());
    object["source_offset"] = cadmpeg_core::json!(124);
    set_nx_arena(&ctx, &mut ir, "object_records", &[&object]);
    assert_eq!(native_findings(&ctx, &ir).len(), 1);
}

#[test]
fn decode_binds_distinct_placements_to_their_bounded_object_records() {
    let frame = |x: u8| [vec![0xff, 0], placement_frame(x)].concat();
    let mut section = vec![
        0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, b'O', b'M', 1, 1,
    ];
    let index = section.len();
    section.extend_from_slice(&[0; 20]);
    section.extend_from_slice(&4_u32.to_le_bytes());
    for id in [0_u32, 1234, 73, 42] {
        section.extend_from_slice(&id.to_le_bytes());
    }
    section.extend_from_slice(b"\x06\x01\x05NX \0");
    let first = section.len();
    section.extend(frame(0));
    let second = section.len();
    section.extend(frame(1));
    let end = section.len();
    for (slot, position) in [first, first, second, end].into_iter().enumerate() {
        let value = u32::try_from(position - 14).unwrap();
        let at = index + 4 * (slot + 1);
        section[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let payload_len = u32::try_from(section.len() - 16).unwrap();
    section[8..12].copy_from_slice(&payload_len.to_be_bytes());
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[(
        "/Root/UG_PART/UG_PART",
        section,
    )]);
    let result = decode_prt(file);
    let placements: Vec<serde_json::Value> = nx_arena(result.ir(), "assembly_placements");
    let records: Vec<serde_json::Value> = nx_arena(result.ir(), "object_records");
    assert_eq!(placements.len(), 2);
    for (expected_id, expected_x) in [(73_u64, 0.0), (42, 1.0)] {
        let record = records
            .iter()
            .find(|record| record["object_id"].as_u64() == Some(expected_id))
            .unwrap();
        let target = record["id"].as_str().unwrap();
        let placement = placements
            .iter()
            .find(|placement| placement["object_record"].as_str() == Some(target))
            .unwrap();
        assert!((placement["matrix"][3].as_f64().unwrap() - expected_x).abs() < 1e-12);
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    assert!(native_findings(&ctx, result.ir()).is_empty());
}
