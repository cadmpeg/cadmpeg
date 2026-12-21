// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;

use super::{circle_from_payload, line_from_payload, point_from_payload};

fn packet(layout: u8, values: &[f64]) -> Vec<u8> {
    let mut bytes = vec![
        0x89,
        0x80,
        0xe8,
        0xe4,
        0x07,
        0x37,
        layout.checked_add(0x80).expect("layout atom"),
        0x81,
    ];
    for value in values {
        if *value == 0.0 {
            bytes.push(0xe8);
        } else if *value == 1.0 {
            bytes.push(0xe7);
        } else if *value == -1.0 {
            bytes.push(0xe9);
        } else {
            bytes.push(0xe6);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.push(0xfe);
    bytes
}

fn prefixed(packet: Vec<u8>) -> Vec<u8> {
    let mut bytes = vec![0x7f, 0xd5, 0x3f];
    bytes.extend(packet);
    bytes.push(0x80);
    bytes
}

#[test]
fn a_prefixed_point_packet_gives_local_coordinates() {
    let curve = point_from_payload(&prefixed(packet(3, &[1.5, -2.0]))).expect("point");
    assert_eq!(
        curve,
        PlanarCurve::Point(cadmpeg_ir::units::FinitePoint2::new(Point2::new(1.5, -2.0)).unwrap())
    );
}

#[test]
fn a_decreasing_line_packet_gives_the_evaluated_endpoints() {
    let curve = line_from_payload(&prefixed(packet(8, &[0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0])))
        .expect("line");
    assert_eq!(
        curve,
        PlanarCurve::Line {
            start: cadmpeg_ir::units::FinitePoint2::new(Point2::new(4.0, 0.0)).unwrap(),
            end: cadmpeg_ir::units::FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
        }
    );
}

#[test]
fn a_circle_packet_adds_the_rotation_to_the_arc_angles() {
    let curve = circle_from_payload(&prefixed(packet(
        8,
        &[
            8.0,
            16.0,
            std::f64::consts::PI,
            2.0,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
            1.0,
        ],
    )))
    .expect("arc");
    let PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    } = curve
    else {
        panic!("arc");
    };
    assert_eq!(center.get(), Point2::new(8.0, 16.0));
    assert_eq!(radius.get(), 2.0);
    assert!((start.get() - 1.5 * std::f64::consts::PI).abs() <= 1.0e-12);
    assert!((end.get() - 2.0 * std::f64::consts::PI).abs() <= 1.0e-12);
}

#[test]
fn a_full_turn_circle_packet_is_a_circle() {
    let curve = circle_from_payload(&prefixed(packet(
        8,
        &[0.0, 0.0, 0.0, 5.0, 0.0, std::f64::consts::TAU, 1.0],
    )))
    .expect("circle");
    assert!(matches!(curve, PlanarCurve::Circle { .. }));
}

#[test]
fn two_packets_of_the_same_layout_stay_unread() {
    let mut payload = packet(3, &[1.0, 2.0]);
    payload.extend(packet(3, &[3.0, 4.0]));
    assert!(point_from_payload(&payload).is_none());
}
