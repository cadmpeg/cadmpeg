// SPDX-License-Identifier: Apache-2.0

use super::exact_assembly_operand_path;
use crate::design::decode::meta::StreamTypes;
use crate::test_support::indexed_header;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPathLink;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
const GUID: &str = "11111111-1111-1111-1111-111111111111";
fn path_link() -> DesignAssemblyOperandPathLink {
    DesignAssemblyOperandPathLink {
        locator_reference_offset: 0,
        locator_record_index: 64,
        locator_class_tag: "304".to_owned().try_into().unwrap(),
        locator_byte_offset: 0,
        locator_scope_reference_offset: 0,
        wrapper_record_index: 66,
        wrapper_reference_offset: 0,
        wrapper_class_tag: "382".to_owned().try_into().unwrap(),
        wrapper_byte_offset: 0,
        path_reference_offset: 0,
    }
}
fn push_guid(bytes: &mut Vec<u8>, guid: &str) {
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    for unit in guid.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
}
fn identity_qualified_path_bytes(class_tag: [u8; 3], identities: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&class_tag);
    bytes.extend_from_slice(&65_u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_guid(&mut bytes, GUID);
    if identities {
        push_guid(&mut bytes, "22222222-2222-2222-2222-222222222222");
        push_guid(&mut bytes, "33333333-3333-3333-3333-333333333333");
        bytes.extend_from_slice(&2_u64.to_le_bytes());
        push_guid(&mut bytes, "44444444-4444-4444-4444-444444444444");
        push_guid(&mut bytes, "55555555-5555-5555-5555-555555555555");
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
    }
    bytes
}
#[test]
fn occurrence_lists_keep_their_lengths_through_the_wire_form() {
    use cadmpeg_f3d_native::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let plain = identity_qualified_path_bytes(*b"366", true);
    let mut bytes = plain[..plain.len() - 8].to_vec();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for count in [2_u32, 3] {
        bytes.extend_from_slice(&count.to_le_bytes());
        for _ in 0..count {
            push_guid(&mut bytes, "66666666-6666-6666-6666-666666666666");
        }
    }
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
        .expect("typed path with two lists");
    let wire = json::to_value(&path).unwrap();
    assert_eq!(wire["occurrence_list_lengths"], cadmpeg_core::json!([2, 3]));
    let mut overflowing = wire.clone();
    overflowing["occurrence_list_lengths"] = cadmpeg_core::json!([usize::MAX, 2]);
    assert!(json::from_value::<
        cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath,
    >(overflowing)
    .is_err());
    let read: cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandPath =
        json::from_value(wire).unwrap();
    assert_eq!(read, path);
}

/// A locator of record 64, its path record 65 and its wrapper of record 66,
/// for the scope of record 7. The wrapper holds `byte` after its zero run.
fn envelope_bytes(byte: u8) -> Vec<u8> {
    fn reference(bytes: &mut Vec<u8>, record: u32) {
        bytes.push(1);
        bytes.extend_from_slice(&record.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"304", 64);
    bytes.extend_from_slice(&[0; 10]);
    reference(&mut bytes, 9);
    bytes.push(0);
    for ordinal in 0..16 {
        let value = if ordinal % 5 == 0 { 1.0_f64 } else { 0.0 };
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(0);
    reference(&mut bytes, 7);
    reference(&mut bytes, 66);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend(identity_qualified_path_bytes(*b"386", true));
    indexed_header(&mut bytes, *b"382", 66);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(byte);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    reference(&mut bytes, 65);
    indexed_header(&mut bytes, *b"300", 67);
    bytes
}

#[test]
fn an_assembly_path_wrapper_may_hold_zero_or_one_after_its_zero_run() {
    let scope =
        DesignParameterScope::try_empty("stream:scope#7", DesignScopePayload::Loft(None), 7)
            .unwrap();
    let read = |byte| {
        super::exact_assembly_operand_path_envelope(
            &envelope_bytes(byte),
            &scope,
            &StreamTypes::default(),
            64,
            0,
            0,
            |_, _| Some(()),
        )
    };
    assert!(read(1).is_some());
    assert!(read(0).is_some());
    assert!(read(2).is_none());
}
