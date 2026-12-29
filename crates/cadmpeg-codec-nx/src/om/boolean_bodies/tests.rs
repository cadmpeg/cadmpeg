// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the lists of the bodies that an operation combines.

use super::{combined_bodies, CombinedBodies};

const HOLDER: usize = 0x200;

/// A payload whose Boolean component begins with `lists`.
fn payload(lists: &[u8]) -> Vec<u8> {
    [
        &[0x21, 0x00, 0x00, 0x01, 0x00][..],
        &[0xe0, 0x7f, 0xff, 0xff, 0xff, 0x01],
        lists,
        &[0x00, 0x00, 0xff, 0xff, 0x00],
    ]
    .concat()
}

#[test]
fn a_component_lists_its_target_and_its_tools() {
    let target = CombinedBodies {
        targets: vec![0x695],
        tools: Vec::new(),
    };
    assert_eq!(
        combined_bodies(
            &payload(&[0x00, 0x01, 0x02, 0x86, 0x95, 0x00, 0x00]),
            HOLDER
        ),
        Some(target)
    );
    let tools = CombinedBodies {
        targets: vec![HOLDER - 8],
        tools: vec![HOLDER + 1, 0x103],
    };
    assert_eq!(
        combined_bodies(
            &payload(&[0x01, 0x01, 0x02, 0x38, 0x00, 0x01, 0x03, 0x41, 0x81, 0x03]),
            HOLDER
        ),
        Some(tools)
    );
}

#[test]
fn a_component_of_a_new_body_lists_none() {
    assert_eq!(
        combined_bodies(&payload(&[0x00, 0x00, 0x00, 0x00]), HOLDER),
        Some(CombinedBodies::default())
    );
}

#[test]
fn a_null_body_or_two_components_do_not_read() {
    let null = payload(&[0x00, 0x01, 0x02, 0xff, 0x00, 0x00]);
    assert_eq!(combined_bodies(&null, HOLDER), None);
    let one = payload(&[0x00, 0x00, 0x00, 0x00]);
    assert_eq!(combined_bodies(&[&one[..], &one].concat(), HOLDER), None);
    assert_eq!(combined_bodies(&[0x21, 0x00], HOLDER), None);
}
