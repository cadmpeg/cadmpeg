// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of root-level component occurrences whose placements are
//! set when the occurrence is created or moved after it.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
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

/// Each expected placement names a distinct root-level occurrence of its
/// component, and every occurrence has one expected placement.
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
