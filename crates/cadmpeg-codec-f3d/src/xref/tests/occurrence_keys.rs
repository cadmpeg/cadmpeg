// SPDX-License-Identifier: Apache-2.0
//! The occurrence key of a legacy typed occurrence placement (f3d.md §3.1).

use cadmpeg_test_support::bytes::push_lp_utf16;

use crate::test_support::occurrence_reference;

const COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const FIRST: &str = "11111111-2222-4333-8444-555555555555";
const KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";

fn typed_placement(separated: bool, second_target: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, *b"281", 10);
    bytes.extend([0; 8]);
    bytes.push(1);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(occurrence_reference(3, 17, COMPONENT));
    bytes.push(0);
    bytes.extend(3_u32.to_le_bytes());
    if separated {
        bytes.extend(1_u32.to_le_bytes());
    }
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
fn a_typed_placement_gives_its_key_only_in_a_complete_frame_that_names_one_target() {
    let text = KEY
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    for separated in [false, true] {
        let body = typed_placement(separated, 3);
        let key = super::super::placement_occurrence_key(&body)
            .unwrap()
            .unwrap();
        assert_eq!(key.value.as_str(), KEY);
        assert_eq!(
            super::super::assumes_occurrence_key(&body).unwrap(),
            separated
        );
        assert_eq!(&body[key.offset..key.offset + text.len()], text);
    }
    let mut longer = typed_placement(true, 3);
    longer.push(0);
    for body in [typed_placement(true, 4), longer] {
        assert!(super::super::placement_occurrence_key(&body)
            .unwrap()
            .is_none());
    }
}

#[test]
fn an_identity_insertion_carrier_gives_its_key_only_in_a_complete_frame() {
    let mut body =
        crate::test_support::component_insert_fixture::identity_insert_carrier(FIRST, 10);
    let key = super::super::placement_occurrence_key(&body)
        .unwrap()
        .unwrap();
    assert_eq!(key.value.as_str(), KEY);
    body.push(0);
    assert!(super::super::placement_occurrence_key(&body)
        .unwrap()
        .is_none());
}
