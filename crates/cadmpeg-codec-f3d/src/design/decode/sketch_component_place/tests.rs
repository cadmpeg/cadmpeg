// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::sketch_container::{sketch_container, ContainerVersion, HALF_TURN};

const SKETCH: u32 = 42;

fn placement(bytes: &[u8]) -> Option<[[f64; 4]; 4]> {
    let records = IndexedRecordOffsets::build(bytes);
    component_placement(bytes, &records, u64::from(SKETCH)).map(SketchPlacementMatrix::rows)
}

#[test]
fn each_container_version_states_the_placement_of_its_component() {
    for version in [
        ContainerVersion::V15,
        ContainerVersion::V16,
        ContainerVersion::V18,
    ] {
        let placed = sketch_container(version, SKETCH, Some(HALF_TURN));
        assert_eq!(placement(&placed), Some(HALF_TURN));
        assert_eq!(placement(&sketch_container(version, SKETCH, None)), None);
    }
}

#[test]
fn a_container_that_does_not_end_at_its_geometry_member_states_no_placement() {
    let placed = sketch_container(ContainerVersion::V18, SKETCH, Some(HALF_TURN));
    let member = placed.len() - 11;
    let mut longer = placed.clone();
    longer.insert(member, 0);
    assert_eq!(placement(&longer), None);
    assert_eq!(placement(&placed[..member]), None);
}

#[test]
fn another_sketch_and_a_skewed_matrix_state_no_placement() {
    let other = sketch_container(ContainerVersion::V16, SKETCH + 1, Some(HALF_TURN));
    assert_eq!(placement(&other), None);
    let mut skewed = HALF_TURN;
    skewed[0][1] = 0.5;
    let skewed = sketch_container(ContainerVersion::V16, SKETCH, Some(skewed));
    assert_eq!(placement(&skewed), None);
}
