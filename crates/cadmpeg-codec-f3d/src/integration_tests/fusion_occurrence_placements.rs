// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of component occurrences whose placements are set when the
//! occurrence is created or moved after it.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::zip_fixture::with_member;
use crate::F3dCodec;

const TOLERANCE_MM: f64 = 1e-9;

/// One expected placement: the component name, the origin in millimetres,
/// and the X and Y axes of the occurrence frame.
type Placement = (&'static str, [f64; 3], [f64; 3], [f64; 3]);

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const MINUS_X: [f64; 3] = [-1.0, 0.0, 0.0];

/// The occurrence B:1 that a 90 degree turn about Z and a translation move
/// after its creation.
const MOVED_B: Placement = ("B", [30.0, 15.0, 5.0], Y, MINUS_X);
const ORIGIN_A: Placement = ("A", [0.0, 0.0, 0.0], X, Y);

fn decoded(bytes: &[u8]) -> cadmpeg_ir::DecodeResult {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    for code in [
        F3dLossCode::LocalOccurrenceUnplaced,
        F3dLossCode::StoredFrameOccurrence,
        F3dLossCode::LocalOccurrenceInstanceNameAssumed,
    ] {
        assert!(
            result
                .report()
                .losses
                .iter()
                .all(|loss| loss.code != code.kind()),
            "{:?}",
            code.kind()
        );
    }
    result
}

fn current_poses(result: &cadmpeg_ir::DecodeResult) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::LocalOccurrenceCurrentPose.kind())
}

fn close(actual: [f64; 3], expected: [f64; 3]) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(actual, expected)| (actual - expected).abs() <= TOLERANCE_MM)
}

/// Each expected placement, in the containing component, names a distinct
/// occurrence of its component, and every occurrence has one expected placement.
fn assert_placements(result: &cadmpeg_ir::DecodeResult, expected: &[Placement]) {
    let model = &result.ir().model;
    assert_eq!(model.occurrences.len(), expected.len());
    let mut unmatched = model.occurrences.iter().collect::<Vec<_>>();
    for &(component, origin, x_axis, y_axis) in expected {
        let found = unmatched.iter().position(|occurrence| {
            let name = model
                .product_definitions
                .iter()
                .find(|definition| definition.id == occurrence.prototype)
                .and_then(|definition| definition.source_name.as_deref());
            let Some(rows) = occurrence
                .transform
                .map(cadmpeg_ir::transform::Transform::rows)
            else {
                return false;
            };
            let column = |index: usize| [rows[0][index], rows[1][index], rows[2][index]];
            name == Some(component)
                && close(column(3), origin)
                && close(column(0), x_axis)
                && close(column(1), y_axis)
        });
        let Some(found) = found else {
            panic!("no occurrence of {component} at {origin:?}");
        };
        unmatched.remove(found);
    }
}

#[test]
fn a_move_after_creation_places_the_occurrence_from_its_component_path() {
    for bytes in [
        &include_bytes!("../../../../corpus/f3d/occurrence_moved_uncaptured.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/occurrence_moved_captured.f3d")[..],
    ] {
        let result = decoded(bytes);
        assert_placements(&result, &[ORIGIN_A, MOVED_B]);
        assert!(current_poses(&result));
    }
}

#[test]
fn a_second_occurrence_takes_its_component_path_pose_over_its_closing_matrix() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/occurrence_moved_second_instance.f3d"
    ));
    assert_placements(
        &result,
        &[ORIGIN_A, MOVED_B, ("B", [-20.0, 0.0, 0.0], X, Y)],
    );
    // The paste takes the browser name of the occurrence that it makes.
    let pasted = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref())
        .filter(|name| name.starts_with("CopyPaste"))
        .collect::<Vec<_>>();
    assert_eq!(pasted, ["CopyPaste B:2"]);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureConstructionNameComposed.kind()));
    assert!(current_poses(&result));
}

/// The component path from before the move into the component names the
/// occurrence as root-contained.
#[test]
fn a_component_path_from_before_a_move_into_a_component_gives_no_pose() {
    const OUTER: Placement = ("Outer", [0.0, 80.0, 40.0], X, Y);
    for (bytes, moved) in [
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_moved_into_component.f3d")[..],
            [30.0, -65.0, 5.0],
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_moved_into_component_group.f3d")[..],
            [0.0, -80.0, -40.0],
        ),
    ] {
        let result = decoded(bytes);
        assert_placements(&result, &[ORIGIN_A, OUTER, ("B", moved, X, Y)]);
        let superseded = messages(&result, F3dLossCode::LocalOccurrencePathPoseSuperseded);
        assert!(matches!(superseded[..], [message] if !message.contains("assumed")));
        assert!(messages(&result, F3dLossCode::LocalOccurrencePathChainUnresolved).is_empty());
        let marked = f3d_native(result.ir())
            .design_component_occurrences
            .iter()
            .filter_map(|occurrence| occurrence.current_pose.as_ref())
            .filter(|pose| pose.superseded)
            .count();
        assert_eq!(marked, 1);
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, result.ir()).unwrap()
        });
        assert!(!findings
            .iter()
            .any(|finding| finding.message.contains("current pose does not match")));
    }
}

/// The operation table of the copy has a path of references and ends at the
/// last captured pose.
#[test]
fn the_component_path_of_a_nested_copy_decides_against_its_operation_table() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/occurrence_nested_copy_moved.f3d"
    ));
    assert_placements(
        &result,
        &[
            ("Outer", [100.0, 0.0, 0.0], Y, MINUS_X),
            ("Leaf", [0.0, 0.0, 7.0], X, Y),
            ("Leaf (1)", [5.0, 30.0, 9.0], X, Y),
        ],
    );
    let overruled = result.report().losses.iter().any(|loss| {
        loss.code == F3dLossCode::OperationPoseNative.kind()
            && loss.message.contains("takes precedence")
    });
    assert!(overruled);
}

fn messages(result: &cadmpeg_ir::DecodeResult, code: F3dLossCode) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

/// `archive` with the occurrence number `from` of the ACT instance record of
/// `target` replaced by `to`.
fn renumbered(archive: &[u8], target: u64, (from, to): (u32, u32)) -> Vec<u8> {
    let run = |number: u32| {
        let mut run = vec![1];
        run.extend_from_slice(&target.to_le_bytes());
        run.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
        run.extend_from_slice(&number.to_le_bytes());
        run
    };
    let (from, to) = (run(from), run(to));
    with_member(
        archive,
        "FusionAssetName[Active]/FusionACTSegmentType1/BulkStream.dat",
        |payload| {
            let mut payload = payload.to_vec();
            let found = payload
                .windows(from.len())
                .enumerate()
                .filter(|(_, window)| *window == from)
                .map(|(at, _)| at)
                .collect::<Vec<_>>();
            let [at] = found[..] else {
                panic!("{} ACT records have the number", found.len());
            };
            payload[at..at + to.len()].copy_from_slice(&to);
            payload
        },
    )
}

/// Two ACT instance records have the number of `B:1`, so the number names
/// neither occurrence and the elements of the record select `B:1`.
#[test]
fn a_number_of_two_occurrences_leaves_the_record_applied_with_a_loss() {
    const A_RECORD: u64 = 253;
    let archive = renumbered(
        include_bytes!("../../../../corpus/f3d/occurrence_moved_into_component.f3d"),
        A_RECORD,
        (1, 2),
    );
    let result = decoded(&archive);
    assert_placements(
        &result,
        &[
            ORIGIN_A,
            ("Outer", [0.0, 80.0, 40.0], X, Y),
            ("B", [30.0, -65.0, -28.0], X, Y),
        ],
    );
    let unresolved = messages(&result, F3dLossCode::LocalOccurrencePathChainUnresolved);
    assert!(
        matches!(unresolved[..], [message] if message.starts_with("1 component-path carrier(s)"))
    );
    assert!(messages(&result, F3dLossCode::LocalOccurrencePathPoseSuperseded).is_empty());
}

#[test]
fn placements_set_at_creation_are_the_closing_matrices() {
    let placements = |part: &'static str| -> [Placement; 4] {
        [
            ("PCB", [0.0, 0.0, 0.0], X, Y),
            (part, [5.0, 5.0, 1.6], X, Y),
            ("C1", [12.0, 5.0, 1.6], X, Y),
            ("U1", [20.0, 10.0, 1.6], X, Y),
        ]
    };
    for (bytes, part) in [
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_creation_placements.f3d")[..],
            "R1",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/occurrence_component_renamed.f3d")[..],
            "renamed_part",
        ),
    ] {
        let result = decoded(bytes);
        assert_placements(&result, &placements(part));
        assert!(!current_poses(&result));
    }
}
