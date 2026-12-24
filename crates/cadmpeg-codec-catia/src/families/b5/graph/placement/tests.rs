// SPDX-License-Identifier: Apache-2.0

use super::SurfacePlacement;
use crate::families::b5::graph::{B5Profile, B5Record, B5Surface};
use crate::test_support::test_b5;

/// A quarter turn about the model X axis and a translation.
const FRAME: [f64; 12] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 10.0, 20.0, 30.0,
];

fn placement_record(bounds: [f64; 4], frame: [f64; 12]) -> B5Record {
    let mut payload = vec![0x81, 0x85];
    for value in bounds {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05; 4]);
    for value in frame {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x3d,
        object_id: 9,
        payload,
    }
}

fn near(left: [f64; 3], right: [f64; 3]) -> bool {
    left.iter().zip(right).all(|(a, b)| (a - b).abs() < 1e-12)
}

fn cylinder() -> B5Surface {
    B5Surface::Cylinder {
        origin: test_b5::point([1.0, 2.0, 3.0]),
        frame: test_b5::frame([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        radius: test_b5::positive_length(4.0),
        u_range: test_b5::increasing([0.0, 5.0]),
        v_range: test_b5::increasing([-1.0, 1.0]),
        angular_scale: test_b5::finite(4.0),
        chart_origin: test_b5::finite(0.0),
    }
}

#[test]
fn a_placed_cylinder_moves_its_axis_and_keeps_its_chart() {
    let placement = SurfacePlacement::parse(&placement_record([0.0, -1.0, 5.0, 1.0], FRAME))
        .expect("placement record");
    assert_eq!(placement.source, 5);
    let Some(B5Surface::Cylinder {
        origin,
        frame,
        radius,
        u_range,
        v_range,
        ..
    }) = placement.surface(&cylinder(), 9)
    else {
        panic!("placed cylinder");
    };
    let origin = origin.get();
    assert!(near([origin.x, origin.y, origin.z], [11.0, 17.0, 32.0]));
    let axis = *frame.axis().as_raw();
    let reference = *frame.reference().as_raw();
    assert!(near([axis.x, axis.y, axis.z], [0.0, -1.0, 0.0]));
    assert!(near(
        [reference.x, reference.y, reference.z],
        [0.0, 0.0, 1.0]
    ));
    assert_eq!(radius.get(), 4.0);
    assert_eq!(u_range.endpoints(), [0.0, 5.0]);
    assert_eq!(v_range.endpoints(), [-1.0, 1.0]);

    let other_bounds = SurfacePlacement::parse(&placement_record([0.0, -1.0, 4.0, 1.0], FRAME))
        .expect("placement record");
    assert!(other_bounds.surface(&cylinder(), 9).is_none());
}

#[test]
fn a_placed_profile_moves_with_its_revolution() {
    let placement = SurfacePlacement::parse(&placement_record([0.0, 0.0, 1.0, 2.0], FRAME))
        .expect("placement record");
    let source = B5Surface::Revolution {
        profile_curve: 3,
        axis_origin: test_b5::point([0.0, 1.0, 0.0]),
        axis_direction: test_b5::unit([0.0, 1.0, 0.0]),
        profile_range: test_b5::increasing([0.0, 1.0]),
        angular_range: test_b5::increasing([0.0, 2.0]),
        angular_scale: test_b5::positive(1.0),
    };
    let Some(B5Surface::Revolution {
        profile_curve,
        axis_origin,
        axis_direction,
        ..
    }) = placement.surface(&source, 9)
    else {
        panic!("placed revolution");
    };
    assert_eq!(profile_curve, 9);
    let origin = axis_origin.get();
    let axis = *axis_direction.as_raw();
    assert!(near([origin.x, origin.y, origin.z], [10.0, 20.0, 31.0]));
    assert!(near([axis.x, axis.y, axis.z], [0.0, 0.0, 1.0]));

    let Some(B5Profile::Line {
        point, direction, ..
    }) = placement.profile(&B5Profile::Line {
        point: test_b5::point([0.0, 0.0, 2.0]),
        direction: test_b5::exact_unit([0.0, 0.0, 1.0]),
        parameter_range: test_b5::increasing([0.0, 1.0]),
    })
    else {
        panic!("placed line profile");
    };
    let point = point.get();
    assert!(near([point.x, point.y, point.z], [10.0, 18.0, 30.0]));
    assert!(near(direction.get(), [0.0, -1.0, 0.0]));
}

#[test]
fn a_placement_requires_a_right_handed_orthonormal_frame() {
    let bounds = [0.0, -1.0, 5.0, 1.0];
    let mut mirrored = FRAME;
    mirrored[3..6].copy_from_slice(&[0.0, 0.0, -1.0]);
    assert!(SurfacePlacement::parse(&placement_record(bounds, mirrored)).is_none());
    let mut scaled = FRAME;
    scaled[0] = 1.5;
    assert!(SurfacePlacement::parse(&placement_record(bounds, scaled)).is_none());
    let mut trailing = placement_record(bounds, FRAME);
    trailing.payload.push(0);
    assert!(SurfacePlacement::parse(&trailing).is_none());
}
