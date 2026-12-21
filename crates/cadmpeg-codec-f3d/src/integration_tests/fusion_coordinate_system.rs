// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose timeline holds a User Coordinate System or a
//! Joint Origin.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;

use super::decode;

/// The solved frame of the one frame datum of a save.
fn coordinate_system(bytes: &[u8]) -> FrameValue {
    let result = decode(bytes.to_vec());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let frames = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Datum(datum) => match &datum.element {
                DatumElement::Frame(frame) => Some(frame.resolved.clone().expect("a solved frame")),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    let [frame] = frames.as_slice() else {
        panic!("one frame datum: {frames:?}")
    };
    frame.clone()
}

fn close(actual: [f64; 3], expected: [f64; 3]) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() < 1e-9, "{actual} {expected}");
    }
}

#[test]
fn offsets_move_the_origin_from_the_picked_vertex() {
    let frame = coordinate_system(include_bytes!(
        "../../../../corpus/f3d/coordinate_system_offset.f3d"
    ));
    let origin = frame.origin.get();
    close([origin.x, origin.y, origin.z], [41.0, 32.0, 13.0]);
    let (x, z) = (frame.x_axis.as_raw(), frame.z_axis.as_raw());
    close([x.x, x.y, x.z], [1.0, 0.0, 0.0]);
    close([z.x, z.y, z.z], [0.0, 0.0, 1.0]);
}

/// The axes are the columns of `Rx(10°) · Ry(20°) · Rz(30°)`.
#[test]
fn angles_turn_the_axes_about_x_then_y_then_z() {
    let frame = coordinate_system(include_bytes!(
        "../../../../corpus/f3d/coordinate_system_angles.f3d"
    ));
    let origin = frame.origin.get();
    close([origin.x, origin.y, origin.z], [40.0, 30.0, 10.0]);
    let (sin_x, cos_x) = 10f64.to_radians().sin_cos();
    let (sin_y, cos_y) = 20f64.to_radians().sin_cos();
    let (sin_z, cos_z) = 30f64.to_radians().sin_cos();
    let x = frame.x_axis.as_raw();
    close(
        [x.x, x.y, x.z],
        [
            cos_y * cos_z,
            cos_x * sin_z + sin_x * sin_y * cos_z,
            sin_x * sin_z - cos_x * sin_y * cos_z,
        ],
    );
    let z = frame.z_axis.as_raw();
    close([z.x, z.y, z.z], [sin_y, -sin_x * cos_y, cos_x * cos_y]);
}

/// The face frame at (20, 15, 10) mm turns by 30 degrees about z, then by 180
/// degrees about its x axis. The offsets 1, 2 and 3 mm run along the turned
/// axes.
#[test]
fn a_flipped_joint_origin_keeps_its_solved_frame() {
    let frame = coordinate_system(include_bytes!(
        "../../../../corpus/f3d/joint_origin_flipped.f3d"
    ));
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let origin = frame.origin.get();
    close(
        [origin.x, origin.y, origin.z],
        [20.0 + cos + 2.0 * sin, 15.0 + sin - 2.0 * cos, 10.0 - 3.0],
    );
    let (x, z) = (frame.x_axis.as_raw(), frame.z_axis.as_raw());
    close([x.x, x.y, x.z], [cos, sin, 0.0]);
    close([z.x, z.y, z.z], [0.0, 0.0, -1.0]);
}
