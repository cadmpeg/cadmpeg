// SPDX-License-Identifier: Apache-2.0
//! The frame that a design states for a Joint Origin and for a User Coordinate
//! System.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::selection::Picks;

use super::decode;
use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{operation, rows, wire};
use crate::test_support::placement_frame_fixture::{f3d_with_placement, Owner, Placement};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;

const AXES: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 2.0],
    [0.0, 1.0, 0.0, 1.5],
    [0.0, 0.0, 1.0, 1.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn frame(placement: Placement) -> Option<FrameValue> {
    read(placement).0
}

fn read(placement: Placement) -> (Option<FrameValue>, bool) {
    let result = decode(f3d_with_placement(&synthetic_geometry_smbh(), placement));
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let features = &result.ir().design.features;
    assert!(
        !features.is_empty(),
        "the design states no feature: {:#?}",
        result.report().losses
    );
    let mut frames = features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Datum(datum) => match &datum.element {
                DatumElement::Frame(frame) => Some(frame.resolved.clone()),
                _ => None,
            },
            _ => None,
        });
    let frame = frames.next().flatten();
    assert!(frames.next().is_none(), "one frame datum");
    let assumed =
        result.report().losses.iter().any(|loss| {
            loss.code.to_string() == "f3d/feature.coordinate-system-input-count-assumed"
        });
    (frame, assumed)
}

fn close(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < 1e-9, "{actual} {expected}");
    }
}

fn assert_frame(frame: Option<FrameValue>, origin: [f64; 3], x: [f64; 3], z: [f64; 3]) {
    let frame = frame.expect("a solved frame");
    let at = frame.origin.get();
    close([at.x, at.y, at.z], origin);
    let axis = frame.x_axis.as_raw();
    close([axis.x, axis.y, axis.z], x);
    let axis = frame.z_axis.as_raw();
    close([axis.x, axis.y, axis.z], z);
}

#[test]
fn a_coordinate_system_states_its_turned_axes_and_its_unturned_offsets() {
    let (sin_x, cos_x) = 10_f64.to_radians().sin_cos();
    let (sin_y, cos_y) = 20_f64.to_radians().sin_cos();
    let (sin_z, cos_z) = 30_f64.to_radians().sin_cos();
    let x = [
        cos_y * cos_z,
        cos_x * sin_z + sin_x * sin_y * cos_z,
        sin_x * sin_z - cos_x * sin_y * cos_z,
    ];
    let y = [
        -cos_y * sin_z,
        cos_x * cos_z - sin_x * sin_y * sin_z,
        sin_x * cos_z + cos_x * sin_y * sin_z,
    ];
    let z = [sin_y, -sin_x * cos_y, cos_x * cos_y];
    let matrix = [
        [x[0], y[0], z[0], 4.1],
        [x[1], y[1], z[1], 3.2],
        [x[2], y[2], z[2], 1.3],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for inputs in 1..=4 {
        let placement = Placement {
            owner: Owner::CoordinateSystem,
            inputs,
            flip: 0,
            matrix,
        };
        let (frame, assumed) = read(placement);
        assert_frame(frame, [41.0, 32.0, 13.0], x, z);
        assert_eq!(assumed, inputs > 2, "{inputs} inputs");
    }
}

#[test]
fn a_flipped_joint_origin_states_its_solved_frame() {
    let (sin, cos) = 30_f64.to_radians().sin_cos();
    let origin = [
        2.0 + 0.1 * cos + 0.2 * sin,
        1.5 + 0.1 * sin - 0.2 * cos,
        0.7,
    ];
    let matrix = [
        [cos, sin, 0.0, origin[0]],
        [sin, -cos, 0.0, origin[1]],
        [0.0, 0.0, -1.0, origin[2]],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for inputs in 1..=4 {
        let placement = Placement {
            owner: Owner::JointOrigin,
            inputs,
            flip: 1,
            matrix,
        };
        assert_frame(
            frame(placement),
            origin.map(|centimetres| 10.0 * centimetres),
            [cos, sin, 0.0],
            [0.0, 0.0, -1.0],
        );
    }
}

#[test]
fn an_unflipped_joint_origin_states_its_solved_frame() {
    let placement = Placement {
        owner: Owner::JointOrigin,
        inputs: 2,
        flip: 0,
        matrix: AXES,
    };
    assert_frame(
        frame(placement),
        [20.0, 15.0, 10.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
    );
}

#[test]
fn a_joint_origin_whose_carrier_stores_no_scalar_owner_states_its_solved_frame() {
    for inputs in 1..=4 {
        let placement = Placement {
            owner: Owner::JointOriginWithoutValues,
            inputs,
            flip: 0,
            matrix: AXES,
        };
        assert_frame(
            frame(placement),
            [20.0, 15.0, 10.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        let expected = (0..inputs).map(|_| vec![2402]).collect::<Vec<_>>();
        assert_eq!(input_records(placement), expected);
    }
}

fn input_records(placement: Placement) -> Vec<Vec<i64>> {
    let result = decode(f3d_with_placement(&synthetic_geometry_smbh(), placement));
    let mut frames = result.ir().design.features.iter().filter_map(|feature| {
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            return None;
        };
        match &datum.element {
            DatumElement::Frame(frame) => Some(frame.inputs.as_slice()),
            _ => None,
        }
    });
    let inputs = frames.next().expect("a frame datum");
    inputs
        .iter()
        .map(|input| {
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("a selection")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("a named pick")
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick")
            };
            match pick.native.as_ref().map(|name| &name.value) {
                Some(NativeNameValue::Integers(record)) => record.clone(),
                name => panic!("a record number, found {name:?}"),
            }
        })
        .collect()
}

#[test]
fn a_frame_states_each_input_record_of_its_carrier() {
    for (owner, inputs) in [
        (Owner::JointOrigin, 1),
        (Owner::JointOrigin, 3),
        (Owner::CoordinateSystem, 2),
    ] {
        let placement = Placement {
            owner,
            inputs,
            flip: 0,
            matrix: AXES,
        };
        let expected = (0..inputs).map(|_| vec![2402]).collect::<Vec<_>>();
        assert_eq!(input_records(placement), expected);
    }
}

#[test]
fn a_carrier_of_another_form_states_no_frame() {
    for (owner, inputs, flip) in [
        (Owner::CoordinateSystem, 5, 0),
        (Owner::CoordinateSystem, 1, 1),
        (Owner::JointOrigin, 5, 0),
        (Owner::JointOrigin, 2, 2),
        (Owner::JointOriginWithoutValues, 0, 0),
        (Owner::JointOriginWithoutValues, 5, 0),
        (Owner::JointOriginWithoutValues, 2, 2),
    ] {
        let placement = Placement {
            owner,
            inputs,
            flip,
            matrix: AXES,
        };
        assert!(frame(placement).is_none(), "{inputs} inputs, byte {flip}");
    }
}

#[test]
fn a_joint_origin_carrier_with_the_identity_marker_states_the_identity_frame() {
    for archive in [
        &include_bytes!("../../../../corpus/f3d/component_insert_moved_by_joint.f3z")[..],
        &include_bytes!("../../../../corpus/f3d/occurrence_carriers_gating_attributes.f3z")[..],
    ] {
        let result = decode(archive.to_vec());
        let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
        assert!(validation.is_ok(), "{validation:#?}");
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, result.ir()).unwrap()
        });
        assert!(findings.is_empty(), "{findings:#?}");
        let charges = |code: F3dLossCode| {
            let mut losses = result.report().losses.iter();
            losses.any(|loss| loss.code == code.kind())
        };
        assert!(charges(F3dLossCode::CoordinateSystemConstructionNative));
        assert!(!charges(F3dLossCode::CoordinateSystemFrameUnresolved));
        let frames = result
            .ir()
            .design
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Datum(datum) => match &datum.element {
                    DatumElement::Frame(frame) => frame.resolved.clone(),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>();
        let [frame] = frames.as_slice() else {
            panic!("one solved frame datum, found {}", frames.len());
        };
        assert_frame(
            Some(frame.clone()),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        let ir = wire(result.ir());
        let origin = rows(&ir["design"]["features"])
            .iter()
            .find(|feature| {
                feature["definition"]["operation"]["value"]["element"]["kind"] == "frame"
            })
            .expect("the origin");
        let owned = rows(&ir["design"]["parameters"])
            .iter()
            .filter(|parameter| parameter["owner"]["value"] == origin["id"])
            .map(|parameter| {
                (
                    parameter["name"].as_str(),
                    parameter["value"]["value"].as_f64(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            owned,
            ["d87", "d88", "d89", "d90"].map(|name| (Some(name), Some(0.0)))
        );
        let options = operation(origin, "datum")["native_options"]
            .as_object()
            .expect("the options");
        assert!(options
            .values()
            .all(|option| option["value"]["kind"] != "parameter"));
    }
}
