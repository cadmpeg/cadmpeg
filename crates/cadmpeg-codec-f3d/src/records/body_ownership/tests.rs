// SPDX-License-Identifier: Apache-2.0

use super::{membership, terminal_membership, COMPONENT_GUID};
use crate::test_support::typed_local_reference;

fn local_tail(bodies: &[u64], owner: u64) -> Vec<u8> {
    let reference = |bytes: &mut Vec<u8>, target: u64| {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
    };
    let count = u32::try_from(bodies.len()).unwrap().to_le_bytes();
    let mut bytes = count.to_vec();
    for body in bodies {
        reference(&mut bytes, *body);
    }
    bytes.extend_from_slice(&count);
    for body in bodies {
        reference(&mut bytes, *body);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
    }
    reference(&mut bytes, owner);
    bytes
}

#[test]
fn paired_lists_join_unique_bodies_independently_of_order() {
    let mut bytes = local_tail(&[900, 901, 902], 40);
    let repeated = 4 + 3 * 11 + 4;
    for i in 0..15 {
        bytes.swap(repeated + i, repeated + 30 + i);
    }
    let join = membership(&bytes).unwrap();
    assert_eq!(terminal_membership(&bytes), Some(0));
    for (ordinal, body) in [900, 901, 902].into_iter().enumerate() {
        assert_eq!(
            join.proof(60, 100, ordinal).unwrap().component_for(body),
            Some(40)
        );
    }
    for at in [5, repeated + 1] {
        let mut duplicate = bytes.clone();
        duplicate[at..at + 8].copy_from_slice(&901_u64.to_le_bytes());
        assert!(membership(&duplicate).is_none());
    }
    let mut different = bytes;
    different[repeated + 1..repeated + 9].copy_from_slice(&903_u64.to_le_bytes());
    assert!(membership(&different).is_none());
}

fn local_ref(target: u64) -> Vec<u8> {
    let mut out = vec![1];
    out.extend_from_slice(&target.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

#[test]
fn back_reference_proof_accepts_matching_local_and_typed_forms_and_rejects_invalid_ones() {
    use super::{back_reference_proof, CONTAINER_GUID};

    let mut local_body = [0xaa; 16].to_vec();
    local_body.extend_from_slice(&local_ref(7));
    let mut local_container = [0xbb; 12].to_vec();
    local_container.extend_from_slice(&local_ref(3));
    let proof = back_reference_proof(&local_body, 100, |id| {
        (id == 7).then_some(local_container.as_slice())
    })
    .unwrap();
    assert_eq!(proof.container_record_index, 7);
    assert_eq!(proof.byte_offset, 116);
    assert_eq!(proof.byte_end, 127);
    assert_eq!(proof.component_for(900), Some(3));
    assert_eq!(proof.component_for(0), None);
    let mut bad_extent = proof.clone();
    bad_extent.byte_end -= 1;
    assert_eq!(bad_extent.component_for(900), None);
    let mut bad_container = proof.clone();
    bad_container.container_record_index = 8;
    assert_eq!(bad_container.component_for(900), None);
    let mut bad_ordinal = proof.clone();
    bad_ordinal.body_ordinal = 1;
    assert_eq!(bad_ordinal.component_for(900), None);

    let mut typed_body = [0xcc; 20].to_vec();
    typed_local_reference(&mut typed_body, 7, CONTAINER_GUID);
    let mut typed_container = [0xdd; 12].to_vec();
    typed_local_reference(&mut typed_container, 3, COMPONENT_GUID);
    let typed = back_reference_proof(&typed_body, 50, |id| {
        (id == 7).then_some(typed_container.as_slice())
    })
    .unwrap();
    assert_eq!(typed.container_record_index, 7);
    assert_eq!(typed.byte_offset, 70);
    assert_eq!(typed.byte_end, 121);
    assert_eq!(typed.component_for(900), Some(3));

    // Form mismatch: typed body ref to local container ref is rejected.
    assert!(back_reference_proof(&typed_body, 0, |id| {
        (id == 7).then_some(local_container.as_slice())
    })
    .is_none());
    // Form mismatch: local body ref to typed container ref is rejected.
    assert!(back_reference_proof(&local_body, 0, |id| {
        (id == 7).then_some(typed_container.as_slice())
    })
    .is_none());
    // Dangling container ref is rejected.
    assert!(back_reference_proof(&local_body, 0, |_| None).is_none());
    // Zero owner target is rejected.
    let mut zero_owner = [0xbb; 12].to_vec();
    zero_owner.extend_from_slice(&local_ref(0));
    assert!(back_reference_proof(&local_body, 0, |id| {
        (id == 7).then_some(zero_owner.as_slice())
    })
    .is_none());
    // Wrong typed GUID on body ref is rejected.
    let mut wrong_guid = [0xcc; 8].to_vec();
    typed_local_reference(&mut wrong_guid, 7, COMPONENT_GUID);
    assert!(back_reference_proof(&wrong_guid, 0, |id| {
        (id == 7).then_some(typed_container.as_slice())
    })
    .is_none());
}
