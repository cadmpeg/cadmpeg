// SPDX-License-Identifier: Apache-2.0

use crate::curve::topology_suffix_candidates;
use crate::curve::TopologySuffixCandidate;
use std::num::NonZeroU32;

#[test]
fn curve_row_identifiers_and_references_accept_the_packed_tier() {
    let row = [
        0xc0, 0x42, 0x4b, // curve 16971
        0x00, // type
        0xc0, 0x49, 0x70, // feature 18800
        0x01, 0xf6, 0xff, // directions and opaque parameter body
        0xc0, 0x44, 0x90, // F0 17552
        0xc0, 0x44, 0x7e, // F1 17534
        0xc0, 0x44, 0x9b, // E0 17563
        0xc0, 0x44, 0x96, // E1 17558
        0x00, 0x00, // R0 and R1
        0xe3,
    ];
    let prefix = crate::curve::topology_prefix_fields(&row, 0).expect("packed prefix");
    assert_eq!((prefix.id, prefix.feature_id), (16971, 18800));
    assert_eq!(prefix.directions, [0x01, 0xf6]);
    let candidates: Vec<_> = topology_suffix_candidates(&row)
        .expect("suffix candidates")
        .into_iter()
        .flatten()
        .collect();
    assert!(candidates.contains(&TopologySuffixCandidate {
        start: 10,
        faces: [17552, 17534].map(NonZeroU32::new),
        next_edges: [17563, 17558],
        reference_geometry: [0, 0],
    }));
}

#[test]
fn reference_geometry_accepts_the_packed_tier() {
    let row = [10, 11, 7, 7, 0, 0xc0, 0x49, 0xc9, 0xe3];
    assert_eq!(
        topology_suffix_candidates(&row)
            .map(|candidates| candidates.into_iter().flatten().collect::<Vec<_>>()),
        Some(vec![TopologySuffixCandidate {
            start: 0,
            faces: [10, 11].map(NonZeroU32::new),
            next_edges: [7, 7],
            reference_geometry: [0, 18889],
        }])
    );
}

#[test]
fn packed_values_below_the_packed_tier_are_not_identifiers() {
    let row = [0xc0, 0x00, 0x80, 0x00, 0x9e, 0xf2, 0x01, 0xf6];
    assert!(crate::curve::topology_prefix_fields(&row, 0).is_none());
}

#[test]
fn topology_suffix_reference_geometry_accepts_more_than_three_lengths() {
    let row = [0xc1, 0x80, 0x01, 0xc1, 0x01, 0x01, 0xe3];
    assert!(topology_suffix_candidates(&row).is_some());
}
