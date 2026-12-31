// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::decode::operation::{Effect, Profile};
use crate::feature::dimensions::ModelDimension;
use crate::feature::rows::rows;
use std::collections::BTreeSet;

fn scan(choice: &[u8]) -> ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    let mut payload = b"#AllFeatur\n\x07\x90\x01\x00\xe6\xe3\xf6\x83\x95\xe1\x01\x00\xc1\x00\x00\x00\xe4\x04\x00\xe5\x10\x00\xe5\x00\x83\xdf\xf6\xe3\x00".to_vec();
    payload.extend_from_slice(choice);
    payload.extend_from_slice(b"\x00\xf6\xe3");
    scan.features.rows = rows(&payload, &BTreeSet::from([7]), 0);
    scan.features.dimensions.push(ModelDimension {
        feature_id: Some(7),
        dim_type: 62,
        value: Some(8.0),
        offset: 0,
    });
    scan
}

fn measured(length: f64) -> Extrude {
    Extrude {
        profile: Profile::Unread,
        travel: Travel::new([0.0, 0.0, 1.0]),
        extent: Some(ExtrudeExtent::OneSided(depth(length))),
        measured_from_section: false,
        effect: Effect::Join,
        solid: Some(cadmpeg_ir::design::options::BodyForm::Solid),
    }
}

fn depth(length: f64) -> NonZeroLength {
    NonZeroLength::new(length).expect("nonzero fixture length")
}

#[test]
fn stored_depth_choices_precede_surviving_faces() {
    for (bytes, expected) in [
        (&b"\xc4\x10\x00"[..], ExtrudeExtent::OneSided(depth(8.0))),
        (
            &b"\xeb\x10\x00\x10\x00"[..],
            ExtrudeExtent::Symmetric(depth(8.0)),
        ),
        (&b"\xd0\x10\x00"[..], ExtrudeExtent::ThroughAll),
    ] {
        let result = with_stored_extent(&scan(bytes), 7, measured(8.0));
        assert_eq!(result.extent, Some(expected));
        assert!(result.measured_from_section);
    }
    let result = with_stored_extent(&scan(b"\xc4\x10\x00"), 7, measured(3.0));
    assert_eq!(result.extent, Some(ExtrudeExtent::OneSided(depth(8.0))));
    assert_eq!(result.travel, Travel::Unread);
}

#[test]
fn a_direction_without_a_measured_length_stays_with_the_stored_depth() {
    let direction = Extrude {
        extent: None,
        ..measured(8.0)
    };
    let result = with_stored_extent(&scan(b"\xc4\x10\x00"), 7, direction);
    assert_eq!(result.extent, Some(ExtrudeExtent::OneSided(depth(8.0))));
    assert_eq!(result.travel, Travel::new([0.0, 0.0, 1.0]));
}

#[test]
fn unread_start_and_duplicate_depths_do_not_become_blind_sweeps() {
    let result = with_stored_extent(&scan(b"\xc4\x08\x00"), 7, measured(8.0));
    assert_eq!(result.extent, None);
    assert!(!result.measured_from_section);
    let mut duplicate = scan(b"\xc4\x10\x00");
    let dimension = *duplicate.features.dimensions.first().expect("depth row");
    duplicate.features.dimensions.push(dimension);
    let result = with_stored_extent(&duplicate, 7, measured(8.0));
    assert_eq!(result.extent, None);
    assert_eq!(result.travel, Travel::Unread);
    duplicate.features.dimensions.clear();
    assert_eq!(
        with_stored_extent(&duplicate, 7, measured(8.0)).extent,
        None
    );
}
