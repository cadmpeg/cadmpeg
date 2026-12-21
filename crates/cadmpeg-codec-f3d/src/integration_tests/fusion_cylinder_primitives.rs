// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of Cylinder primitives on a root plane, an offset plane
//! and block faces, as new bodies, joins and a cut. The expected values are
//! Fusion's own readback.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{
    bodies_after, feature, operation, pick_records, scalar, wire,
};
use crate::F3dCodec;

const TOLERANCE_MM: f64 = 1e-6;
/// Fusion prints volumes with four decimals.
const TOLERANCE_MM3: f64 = 1e-3;

struct Expected {
    base: [f64; 3],
    axis: [f64; 3],
    diameter: f64,
    height: f64,
    operation: &'static str,
    /// The bodies that the cylinder acts on.
    targets: usize,
    volume: f64,
}

fn close(actual: f64, expected: f64, tolerance: f64) -> bool {
    (actual - expected).abs() < tolerance
}

fn assert_cylinder(bytes: &[u8], expected: &Expected) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result.report().losses.iter().all(|loss| {
        loss.code != F3dLossCode::CylinderPlacementUnbound.kind()
            && loss.code != F3dLossCode::CylinderLocalFrameAssumed.kind()
    }));
    let wire = wire(result.ir());
    let cylinder = feature(&wire, "CylinderPrimitive1");
    let primitive = operation(cylinder, "primitive");

    let frame = &primitive["placement"]["resolved"];
    for (name, expected) in [("origin", expected.base), ("z_axis", expected.axis)] {
        for (axis, expected) in ["x", "y", "z"].into_iter().zip(expected) {
            let actual = frame[name][axis].as_f64().unwrap();
            assert!(close(actual, expected, TOLERANCE_MM), "{name} {frame}");
        }
    }
    let shape = &primitive["shape"]["value"];
    assert_eq!(shape["radius"]["kind"], "diameter", "{shape}");
    let diameter = scalar(&wire, &shape["radius"]["value"]);
    assert!(close(diameter, expected.diameter, TOLERANCE_MM), "{shape}");
    let height = scalar(&wire, &shape["height"]).abs();
    assert!(close(height, expected.height, TOLERANCE_MM), "{shape}");

    let boolean = &primitive["output"]["boolean"];
    if expected.targets == 0 {
        assert_eq!(boolean["kind"], expected.operation, "{boolean}");
    } else {
        assert_eq!(boolean["op"]["kind"], expected.operation, "{boolean}");
        assert_eq!(selected(boolean).len(), expected.targets, "{boolean}");
    }

    assert_eq!(bodies_after(&wire, cylinder).len(), 1);
    let report = cadmpeg_measure::test_support::round_trip::measured("cylinder", result.ir())
        .expect("measure the bodies");
    let [body] = &report.bodies()[..] else {
        panic!("one body");
    };
    let volume = body
        .volume()
        .as_ref()
        .and_then(|volume| volume.measured())
        .expect("the body volume")
        .value()
        .value
        .get();
    assert!(close(volume, expected.volume, TOLERANCE_MM3), "{volume}");
}

fn selected(boolean: &Value) -> Vec<Vec<u64>> {
    assert_eq!(boolean["targets"]["kind"], "selected", "{boolean}");
    pick_records(&boolean["targets"]["value"])
}

#[test]
fn a_cylinder_on_a_root_plane_is_a_new_body() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_xy.f3d"),
        &Expected {
            base: [10.0, 5.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            diameter: 8.0,
            height: 12.0,
            operation: "new_body",
            targets: 0,
            volume: 603.1858,
        },
    );
}

#[test]
fn a_cylinder_on_an_offset_plane_stands_on_that_plane() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_offset_plane.f3d"),
        &Expected {
            base: [10.0, 5.0, 7.0],
            axis: [0.0, 0.0, 1.0],
            diameter: 8.0,
            height: 12.0,
            operation: "new_body",
            targets: 0,
            volume: 603.1858,
        },
    );
}

#[test]
fn a_cylinder_of_negative_height_runs_against_its_plane() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_neg.f3d"),
        &Expected {
            base: [10.0, 5.0, 0.0],
            axis: [0.0, 0.0, -1.0],
            diameter: 8.0,
            height: 10.0,
            operation: "new_body",
            targets: 0,
            volume: 502.6548,
        },
    );
}

#[test]
fn an_edited_cylinder_takes_its_edited_sizes() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_edited.f3d"),
        &Expected {
            base: [10.0, 5.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            diameter: 10.0,
            height: 15.0,
            operation: "new_body",
            targets: 0,
            volume: 1178.0972,
        },
    );
}

#[test]
fn a_cylinder_joined_onto_a_face_targets_its_block() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_join_face.f3d"),
        &Expected {
            base: [20.0, 15.0, 10.0],
            axis: [0.0, 0.0, 1.0],
            diameter: 8.0,
            height: 12.0,
            operation: "join",
            targets: 1,
            volume: 12603.1858,
        },
    );
}

#[test]
fn a_cylinder_cut_into_a_face_targets_its_block() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_cut.f3d"),
        &Expected {
            base: [20.0, 15.0, 10.0],
            axis: [0.0, 0.0, -1.0],
            diameter: 8.0,
            height: 6.0,
            operation: "cut",
            targets: 1,
            volume: 11698.4071,
        },
    );
}

#[test]
fn a_cylinder_on_a_side_face_stands_along_its_normal() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_on_face_sketch.f3d"),
        &Expected {
            base: [40.0, 14.0, 5.0],
            axis: [1.0, 0.0, 0.0],
            diameter: 6.0,
            height: 8.0,
            operation: "join",
            targets: 1,
            volume: 12226.1947,
        },
    );
}

#[test]
fn a_cylinder_that_bridges_two_blocks_targets_both() {
    assert_cylinder(
        include_bytes!("../../../../corpus/f3d/cyl_join_two.f3d"),
        &Expected {
            base: [25.0, 15.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            diameter: 16.0,
            height: 10.0,
            operation: "join",
            targets: 2,
            volume: 13488.6682,
        },
    );
}
