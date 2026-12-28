// SPDX-License-Identifier: Apache-2.0
//! The occurrence key of a legacy typed occurrence placement (f3d.md §3.1).

use cadmpeg_test_support::bytes::push_lp_utf16;

use crate::test_support::occurrence_reference;

const COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const FIRST: &str = "11111111-2222-4333-8444-555555555555";
const KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";

fn typed_placement(second_target: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, *b"281", 10);
    bytes.extend([0; 8]);
    bytes.push(1);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(occurrence_reference(3, 17, COMPONENT));
    bytes.push(0);
    bytes.extend(3_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend(1_u32.to_le_bytes());
    push_lp_utf16(&mut bytes, FIRST);
    push_lp_utf16(&mut bytes, KEY);
    bytes.push(0);
    bytes.extend(occurrence_reference(second_target, 17, COMPONENT));
    bytes.push(0);
    bytes.push(1);
    bytes.extend([0; 4]);
    push_lp_utf16(&mut bytes, FIRST);
    bytes.extend([0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

#[test]
fn a_typed_placement_gives_its_key_only_when_both_references_name_one_target() {
    let body = typed_placement(3);
    let key = super::super::placement_occurrence_key(&body)
        .unwrap()
        .unwrap();
    assert_eq!(key.value.as_str(), KEY);
    let text = KEY
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(&body[key.offset..key.offset + text.len()], text);
    assert!(super::super::placement_occurrence_key(&typed_placement(4))
        .unwrap()
        .is_none());
}
