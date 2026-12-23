// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn extrude_states_the_region_of_a_closed_stored_spline() {
    let operation = build_extent_extrusion(
        ExtentCase {
            output: Output::Solid,
            operation: 3,
            extent: 1,
            symmetric: false,
            solid_input: SolidInput::None,
            plane_side_assumed: false,
            slot_count: 30,
            closed_spline: true,
        },
        &[],
        Vec::new(),
        IDENTITY_MATRIX,
        |_| {},
        |_, _, _, _| {},
    )
    .expect("extrude");
    let Operation::Extrude {
        profile: ProfileRead::Regions { regions, .. },
        ..
    } = operation
    else {
        panic!("stated spline region");
    };
    assert!(
        matches!(regions.as_slice(), [crate::feature::maps::RegionRead::Loops { outer, holes }]
        if outer.len() == 1 && holes.is_empty()
        && outer[0].as_str() == "inventor:design:sketch-entity#generated-7")
    );
}
