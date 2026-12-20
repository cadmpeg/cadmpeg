// SPDX-License-Identifier: Apache-2.0
//! Visibility-off record, occurrence-path record, and occurrence-state unit
//! tests.

use super::*;

#[test]
fn visibility_off_reference_names_the_selected_occurrence_path() {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 5);
    push_u32(&mut bytes, 0x8000_0012);
    bytes.push(0);
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic visibility reference fits policy");
    let mut paths = std::collections::HashMap::new();
    paths.insert(17, (vec![10, 8], View::over_retained(&[0x21])));
    let positions = every_record_stored();
    let state = parse_visibility_off(root, 22, &paths, Some(&positions), "synthetic")
        .expect("referenced path parses");
    assert_eq!(state.occurrence_path, vec![10, 8]);
    assert_eq!(state.value, 0);
    assert_eq!(state.path_tail.window(), &[0x21]);
    assert!(state.suffix.window().is_empty());
}

#[test]
fn visibility_off_reference_selecting_no_path_is_refused() {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 5);
    push_u32(&mut bytes, 0x8000_0012);
    bytes.push(0);
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic visibility reference fits policy");
    let positions = every_record_stored();
    assert!(parse_visibility_off(
        root,
        22,
        &std::collections::HashMap::new(),
        Some(&positions),
        "synthetic"
    )
    .is_err());
}

#[test]
fn occurrence_path_reads_its_key_list_and_tail() {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 0x24);
    push_u16(&mut bytes, 2);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 2);
    push_u32(&mut bytes, 7);
    push_u32(&mut bytes, 8);
    push_u32(&mut bytes, 13);
    push_u32(&mut bytes, 16);
    bytes.extend_from_slice(&[0x03, 0x02, 0x00, 0x00]);
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic occurrence path fits policy");
    let (keys, tail) = parse_occurrence_path(root, 22).expect("occurrence path parses");
    assert_eq!(keys, vec![13, 16]);
    assert_eq!(tail.window(), &[0x03, 0x02, 0x00, 0x00]);
}

#[test]
fn a_shown_occurrence_in_the_active_view_stays_visible() {
    let ufrx = [ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)];
    let representations = [design_view_representation_record(
        "Default",
        1,
        &[0x8000_0003],
    )];
    let mut shown = visibility_off_record(2, &[8]);
    shown.value = 1;
    let projection = project_under_service_full(
        &ufrx,
        &[external_reference(4, "part.ipt", [0, 0])],
        &[assembly_occurrence(7), assembly_occurrence(8)],
        &[assembly_placement(7), assembly_placement(8)],
        crate::assembly::OccurrenceStates {
            record_ordinals: Some(&every_record_stored()),
            active_design_view: Some("Default"),
            representations: &representations,
            visibility_off: &[shown],
            ..Default::default()
        },
    );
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

#[test]
fn an_occurrence_identity_without_a_ufrx_occurrence_is_counted() {
    let projection = project_under_service_full(
        &[],
        &[external_reference(4, "part.ipt", [0, 0])],
        &[assembly_occurrence(7)],
        &[assembly_placement(7)],
        crate::assembly::OccurrenceStates::default(),
    );
    assert!(projection.occurrences.is_empty());
    assert_eq!(projection.unblocked, 1);
}

#[test]
fn a_segment_version_15_visibility_off_references_an_occurrence_path() {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 0x0c);
    push_u32(&mut bytes, 0x8000_0005);
    bytes.push(0);
    let arena = DecodeArena::new();
    let mut paths = HashMap::new();
    paths.insert(4u32, (vec![87u32], View::over_retained(&[])));
    let mut positions = RecordReferenceTargets::default();
    positions.count_segment("synthetic", [0u32, 1, 2, 3, 4]);
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic visibility state fits policy");
    let state = parse_visibility_off(root, 15, &paths, Some(&positions), "synthetic")
        .expect("version 15 visibility state parses");
    assert_eq!(state.occurrence_path, vec![87]);
    assert_eq!(state.value, 0);
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic visibility state fits policy");
    assert!(parse_visibility_off(root, 14, &paths, Some(&positions), "synthetic").is_err());
}

#[test]
fn a_segment_version_15_occurrence_path_stores_no_version_word() {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 0x0d);
    push_u16(&mut bytes, 2);
    push_u16(&mut bytes, 0x3000);
    push_u32(&mut bytes, 1);
    push_u32(&mut bytes, 6);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 87);
    bytes.extend_from_slice(&[0x03, 0x02, 0x00, 0x00]);
    let arena = DecodeArena::new();
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic occurrence path fits policy");
    let (keys, tail) = parse_occurrence_path(root, 15).expect("version 15 path parses");
    assert_eq!(keys, vec![87]);
    assert_eq!(tail.window(), &[0x03, 0x02, 0x00, 0x00]);
    let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic occurrence path fits policy");
    assert!(parse_occurrence_path(root, 14).is_err());
}
