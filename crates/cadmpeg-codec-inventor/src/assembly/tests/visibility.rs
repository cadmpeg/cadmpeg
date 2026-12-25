// SPDX-License-Identifier: Apache-2.0
//! Visibility-off record, occurrence-path record, and occurrence-state unit
//! tests.

use super::*;

#[test]
fn a_shown_occurrence_in_the_active_view_stays_visible() {
    let representations = [design_view_representation_record(
        "Default",
        1,
        &[0x8000_0003],
    )];
    let mut shown = visibility_off_record(2, &[8]);
    shown.value = 1;
    let projection = project_two_in_view(Some("Default"), &representations, &[shown]);
    assert_eq!(projection.occurrences[0].visible, None);
    assert_eq!(projection.occurrences[1].visible, None);
}

#[test]
fn an_external_reference_factory_state_does_not_suppress_an_occurrence() {
    let projection = project_under_service_full(
        &[ufrx_occurrence(4, 7, 0)],
        &[external_reference(4, "part.ipt", [0x2000, 0])],
        &[assembly_occurrence(7)],
        &[assembly_placement(7)],
        crate::assembly::OccurrenceStates {
            record_ordinals: Some(&every_record_stored()),
            ..Default::default()
        },
    );
    let [occurrence] = projection.occurrences.as_slice() else {
        panic!("one occurrence must be projected");
    };
    assert_eq!(occurrence.suppressed, None);
    assert_eq!(projection.suppressed_flagged, 0);
}
