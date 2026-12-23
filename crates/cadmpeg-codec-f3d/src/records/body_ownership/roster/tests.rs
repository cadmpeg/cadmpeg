// SPDX-License-Identifier: Apache-2.0

use super::{names_once, owner_links, roster_links};
use crate::layout::body_container_owner as owner_layout;
use crate::layout::body_container_owner_roster_head as roster_layout;

fn reference(target: u64) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn roster(count: u32, owners: &[u64], component: u64) -> Vec<u8> {
    let mut bytes = [0; roster_layout::OWNER_COUNT].to_vec();
    bytes.extend_from_slice(&count.to_le_bytes());
    for target in owners.iter().chain([&component]) {
        bytes.extend_from_slice(&reference(*target));
    }
    bytes
}

#[test]
fn a_roster_reads_its_counted_owners_and_its_component_definition() {
    for owners in [&[][..], &[69][..], &[69, 70][..]] {
        let bytes = roster(u32::try_from(owners.len()).unwrap(), owners, 40);
        let links = roster_links(&bytes).unwrap();
        assert_eq!(links.owners(), owners);
        assert_eq!(links.component(), 40);
        for (ordinal, owner) in owners.iter().enumerate() {
            let proof = links.proof(60, ordinal).unwrap();
            assert_eq!(proof.record_index, 60);
            assert_eq!(proof.owner(), Some(*owner));
            assert_eq!(proof.component(), Some(40));
        }
        assert!(links.proof(60, owners.len()).is_none());
    }
}

#[test]
fn a_roster_refuses_a_wrong_count_a_repeated_owner_a_null_target_and_other_extents() {
    assert!(roster_links(&roster(1, &[69, 70], 40)).is_none());
    assert!(roster_links(&roster(3, &[69, 70], 40)).is_none());
    assert!(roster_links(&roster(u32::MAX, &[69, 70], 40)).is_none());
    assert!(roster_links(&roster(2, &[70, 70], 40)).is_none());
    assert!(roster_links(&roster(1, &[0], 40)).is_none());
    assert!(roster_links(&roster(1, &[70], 0)).is_none());
    let valid = roster(2, &[69, 70], 40);
    for end in 0..valid.len() {
        assert!(roster_links(&valid[..end]).is_none(), "end {end}");
    }
    let mut longer = valid;
    longer.push(0);
    assert!(roster_links(&longer).is_none());
}

#[test]
fn an_owner_record_names_its_container_and_its_roster_at_fixed_offsets() {
    let mut bytes = [0; owner_layout::LEN].to_vec();
    for (at, target) in [
        (owner_layout::BODY_CONTAINER, 501),
        (owner_layout::ROSTER, 60),
    ] {
        bytes[at..at + 11].copy_from_slice(&reference(target));
    }
    assert_eq!(owner_links(&bytes), Some((501, 60)));
    for at in [owner_layout::BODY_CONTAINER, owner_layout::ROSTER] {
        let mut absent = bytes.clone();
        absent[at] = 0;
        assert_eq!(owner_links(&absent), None);
    }
    assert_eq!(owner_links(&bytes[..owner_layout::LEN - 1]), None);
    bytes.push(0);
    assert_eq!(owner_links(&bytes), None);
}

#[test]
fn one_reference_names_a_record_once() {
    let mut bytes = [7; 5].to_vec();
    bytes.extend_from_slice(&reference(60));
    assert!(names_once(&bytes, 60));
    assert!(!names_once(&bytes, 61));
    bytes.extend_from_slice(&reference(60));
    assert!(!names_once(&bytes, 60));
    assert!(!names_once(&[], 60));
}
