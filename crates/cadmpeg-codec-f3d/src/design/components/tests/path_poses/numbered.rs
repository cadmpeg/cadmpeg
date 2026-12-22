// SPDX-License-Identifier: Apache-2.0
//! Component paths whose closing run states the numbers of the occurrences.

use super::super::super::paths::{occurrence_chain, superseded_paths};
use super::*;

const MODULE: u64 = 100;
const MODULE_NUMBER: u32 = 1;
const SUB_NUMBER: u32 = 2;
const LEAF_NUMBER: u32 = 3;
const UNKNOWN_NUMBER: u32 = 9;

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
