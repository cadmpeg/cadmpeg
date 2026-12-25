// SPDX-License-Identifier: Apache-2.0

use super::exact_assembly_operand_path;
use crate::records::feature::assembly::DesignAssemblyOperandPathLink;
use cadmpeg_core::serde_erase::json;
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
/// An identity-qualified counted path record whose dynamic class tag is
/// `class_tag`: one occurrence GUID, then the four identity GUIDs.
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
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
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
        .unwrap()
        .expect("typed path with two lists");
    let wire = json::to_value(&path).unwrap();
    assert_eq!(wire["occurrence_list_lengths"], cadmpeg_core::json!([2, 3]));
    let mut overflowing = wire.clone();
    overflowing["occurrence_list_lengths"] = cadmpeg_core::json!([usize::MAX, 2]);
    assert!(
        json::from_value::<crate::records::feature::assembly::DesignAssemblyOperandPath>(
            overflowing
        )
        .is_err()
    );
    let read: crate::records::feature::assembly::DesignAssemblyOperandPath =
        json::from_value(wire).unwrap();
    assert_eq!(read, path);
}
