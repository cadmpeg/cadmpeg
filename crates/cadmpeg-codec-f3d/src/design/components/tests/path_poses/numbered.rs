// SPDX-License-Identifier: Apache-2.0
//! Component paths whose closing run states the numbers of the occurrences.

use super::super::super::paths::{mark_superseded, occurrence_chain, superseded_paths};
use super::*;

const MODULE: u64 = 100;
const MODULE_NUMBER: u32 = 1;
const SUB_NUMBER: u32 = 2;
const LEAF_NUMBER: u32 = 3;
const UNKNOWN_NUMBER: u32 = 9;
const SECOND_MODULE: u64 = 400;

/// `path` with a closing run of no reference and `numbers`.
pub(super) fn numbered_frame(path: DesignComponentPath, numbers: &[u32]) -> DesignComponentPath {
    let (mut path, count_at) = closing_frame(path, &[]);
    let mut run = vec![3];
    run.extend_from_slice(&u32::try_from(numbers.len()).unwrap().to_le_bytes());
    for number in numbers {
        run.extend_from_slice(&number.to_le_bytes());
    }
    run.push(1);
    run.extend_from_slice(&2_u64.to_le_bytes());
    run.extend_from_slice(&[0, 0]);
    let mut frame = path.frame_bytes.as_ref().to_vec();
    let run_at = count_at + size_of::<u32>();
    frame.splice(run_at..run_at, run);
    let magic = Some(crate::metastream::MODERN_SERIALIZER_MAGIC);
    assert!(crate::xref::component_path_carrier(&frame, magic).is_some());
    path.frame_bytes = frame.into();
    path
}

/// [`fixture`] with one module and the numbers of its occurrences.
pub(super) fn numbered_fixture() -> (
    Vec<DesignComponentOccurrence>,
    BTreeMap<String, StreamComponents>,
) {
    let (carriers, mut components) = fixture(1);
    components.get_mut(STREAM).unwrap().occurrence_numbers = [
        (MODULE_NUMBER, MODULE),
        (SUB_NUMBER, SUB_MODULE),
        (LEAF_NUMBER, LEAF),
    ]
    .into();
    (carriers, components)
}

fn leaf_path(numbers: &[u32], rows: [[f64; 4]; 4]) -> DesignComponentPath {
    let elements = [(159, Kind::Component), (LEAF, Kind::Occurrence)];
    numbered_frame(path(900, &elements, rows), numbers)
}

#[test]
fn the_numbers_of_the_closing_run_name_its_occurrences() {
    let (carriers, mut components) = numbered_fixture();
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let present = leaf_path(&[MODULE_NUMBER, SUB_NUMBER, LEAF_NUMBER], rows);
    let former = leaf_path(&[LEAF_NUMBER], rows);
    let unknown = leaf_path(&[UNKNOWN_NUMBER, LEAF_NUMBER], rows);
    for (path, chain, superseded) in [
        (&present, Some(vec![MODULE, SUB_MODULE, LEAF]), false),
        (&former, Some(vec![LEAF]), true),
        (&unknown, None, false),
    ] {
        assert_eq!(occurrence_chain(path, &components[STREAM]), chain);
        let paths = std::slice::from_ref(path);
        let found = superseded_paths(paths, &carriers, &components);
        assert_eq!(!found.is_empty(), superseded);
    }
    components
        .get_mut(STREAM)
        .unwrap()
        .occurrence_numbers
        .clear();
    assert_eq!(occurrence_chain(&former, &components[STREAM]), None);
}

#[test]
fn a_numbered_chain_without_the_present_container_does_not_pose_the_occurrence() {
    let (carriers, components) = numbered_fixture();
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let id = instance(&carriers, &[100, 500, 600]);
    let stored = project(&carriers, &components, &[]);
    let former = project(&carriers, &components, &[leaf_path(&[LEAF_NUMBER], rows)]);
    assert_close(world(&former, &id), world(&stored, &id));
    assert!(has(&former, F3dLossCode::LocalOccurrencePathPoseSuperseded));
    let numbers = [MODULE_NUMBER, SUB_NUMBER, LEAF_NUMBER];
    let present = project(&carriers, &components, &[leaf_path(&numbers, rows)]);
    assert_close(world(&present, &id), millimetres(rows));
    assert!(!has(
        &present,
        F3dLossCode::LocalOccurrencePathPoseSuperseded
    ));
}

#[test]
fn the_age_of_a_record_is_assumed_unless_numbers_show_that_the_occurrence_moved() {
    let (carriers, components) = numbered_fixture();
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let elements = [(159, Kind::Component), (LEAF, Kind::Occurrence)];
    let referenced = |chain: &[u64]| closing_frame(path(901, &elements, rows), chain).0;
    let id = instance(&carriers, &[100, 500, 600]);
    let stored = world(&project(&carriers, &components, &[]), &id);
    let assumed = |paths: &[DesignComponentPath]| {
        let projection = project(&carriers, &components, paths);
        assert_close(world(&projection, &id), stored);
        assert!(!has(
            &projection,
            F3dLossCode::LocalOccurrencePathChainUnresolved
        ));
        projection
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::LocalOccurrencePathPoseSuperseded.kind())
            .map(|loss| loss.message.contains("assumed"))
            .collect::<Vec<_>>()
    };
    assert_eq!(assumed(&[leaf_path(&[LEAF_NUMBER], rows)]), [false]);
    assert_eq!(
        assumed(&[leaf_path(&[MODULE_NUMBER, LEAF_NUMBER], rows)]),
        [false]
    );
    assert_eq!(
        assumed(&[leaf_path(&[SUB_NUMBER, LEAF_NUMBER], rows)]),
        [true]
    );
    assert_eq!(assumed(&[referenced(&[LEAF])]), [true]);
    assert_eq!(assumed(&[referenced(&[SUB_MODULE, LEAF])]), [true]);
    assert_eq!(
        assumed(&[leaf_path(&[LEAF_NUMBER], rows), referenced(&[LEAF])]),
        [false, true]
    );
}

#[test]
fn numbers_that_give_no_chain_to_the_target_leave_the_elements_to_decide_with_a_loss() {
    let (carriers, components) = numbered_fixture();
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let id = instance(&carriers, &[100, 500, 600]);
    for numbers in [
        &[UNKNOWN_NUMBER][..],
        &[UNKNOWN_NUMBER, LEAF_NUMBER],
        &[MODULE_NUMBER, SUB_NUMBER],
    ] {
        let projection = project(&carriers, &components, &[leaf_path(numbers, rows)]);
        assert_close(world(&projection, &id), millimetres(rows));
        assert!(
            message(&projection, F3dLossCode::LocalOccurrencePathChainUnresolved)
                .starts_with("1 component-path carrier(s)")
        );
        assert!(!has(
            &projection,
            F3dLossCode::LocalOccurrencePathPoseSuperseded
        ));
    }
    let numbers = [MODULE_NUMBER, SUB_NUMBER, LEAF_NUMBER];
    let projection = project(&carriers, &components, &[leaf_path(&numbers, rows)]);
    assert_close(world(&projection, &id), millimetres(rows));
    assert!(!has(
        &projection,
        F3dLossCode::LocalOccurrencePathChainUnresolved
    ));
}

#[test]
fn a_root_contained_pose_with_an_unresolved_number_is_reported() {
    let (mut carriers, components) = fixture(2);
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let elements = [(100, Kind::Component), (SECOND_MODULE, Kind::Occurrence)];
    let path = numbered_frame(path(900, &elements, rows), &[UNKNOWN_NUMBER]);
    let at = carriers
        .iter()
        .position(|carrier| u64::from(carrier.record_index) == SECOND_MODULE)
        .unwrap();
    carriers[at].current_pose = Some(crate::records::xref::XrefCurrentPose {
        carrier_record_index: 900,
        frame_bytes: path.frame_bytes.clone(),
        transform: Some(rows.try_into().unwrap()),
        superseded: false,
    });
    let projection = project(&carriers, &components, &[path]);
    let module = instance(&carriers, &[400]);
    assert_close(world(&projection, &module), millimetres(rows));
    assert!(has(&projection, F3dLossCode::LocalOccurrenceCurrentPose));
    assert!(has(
        &projection,
        F3dLossCode::LocalOccurrencePathChainUnresolved
    ));
}

#[test]
fn a_pose_with_a_superseded_chain_of_numbers_is_marked_and_passes_validation() {
    const SECOND_NUMBER: u32 = 4;
    let (mut carriers, mut components) = fixture(2);
    components.get_mut(STREAM).unwrap().occurrence_numbers =
        [(MODULE_NUMBER, MODULE), (SECOND_NUMBER, SECOND_MODULE)].into();
    let at = carriers
        .iter()
        .position(|carrier| u64::from(carrier.record_index) == SECOND_MODULE)
        .unwrap();
    let rows = pose(EYE, [2.0, 3.0, 4.0]);
    let elements = [(100, Kind::Component), (SECOND_MODULE, Kind::Occurrence)];
    let mut state = |path: DesignComponentPath| {
        carriers[at].current_pose = Some(crate::records::xref::XrefCurrentPose {
            carrier_record_index: 900,
            frame_bytes: path.frame_bytes.clone(),
            transform: Some(rows.try_into().unwrap()),
            superseded: false,
        });
        mark_superseded(&mut carriers, &[path], &components);
        let marked = carriers[at].current_pose.as_ref().unwrap().superseded;
        assert!(crate::xref::local_current_pose_matches(&carriers[at]));
        carriers[at].current_pose.as_mut().unwrap().superseded = true;
        (
            marked,
            crate::xref::local_current_pose_matches(&carriers[at]),
        )
    };
    let mut numbered = |numbers: &[u32]| state(numbered_frame(path(900, &elements, rows), numbers));
    assert_eq!(numbered(&[MODULE_NUMBER, SECOND_NUMBER]), (true, true));
    // The path does not show which occurrence a number names.
    assert_eq!(numbered(&[SECOND_NUMBER]), (false, true));
    assert_eq!(numbered(&[UNKNOWN_NUMBER]), (false, true));
    // Neither an empty run nor a run to another occurrence is a chain of the pose.
    assert_eq!(numbered(&[]), (false, false));
    let referenced = closing_frame(path(900, &elements, rows), &[MODULE]).0;
    assert_eq!(state(referenced), (false, false));
}
