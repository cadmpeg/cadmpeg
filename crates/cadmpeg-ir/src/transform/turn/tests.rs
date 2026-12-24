// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::math::{Point3, Vector3};
use crate::transform::{Transform, Turn};
use crate::units::{ProperRigidTransform, UnitVector3};

const EPS_ROUNDING: f64 = 1.0e-15;

fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
    UnitVector3::normalized(Vector3::new(x, y, z)).expect("a direction")
}

fn apart(left: Transform, right: Transform) -> f64 {
    left.affine_rows()
        .iter()
        .flatten()
        .zip(right.affine_rows().iter().flatten())
        .map(|(left, right)| (left - right).abs())
        .fold(0.0, f64::max)
}

#[test]
fn a_quarter_turn_about_z_carries_x_to_y() {
    let turn = Turn::new(UnitVector3::Z_AXIS, FRAC_PI_2);
    let turned = turn.vector(Vector3::new(2.0, 0.0, 5.0));
    assert!((turned - Vector3::new(0.0, 2.0, 5.0)).norm() <= EPS_ROUNDING);
}

#[test]
fn a_third_of_a_turn_about_the_diagonal_permutes_the_axes() {
    let turn = Turn::new(unit(1.0, 1.0, 1.0), TAU / 3.0);
    let turned = turn.vector(Vector3::new(1.0, 2.0, 3.0));
    assert!((turned - Vector3::new(3.0, 1.0, 2.0)).norm() <= 4.0 * EPS_ROUNDING);
}

#[test]
fn a_point_turns_about_the_line_through_the_origin_of_the_turn() {
    let origin = Point3::new(10.0, 0.0, 3.0);
    let turn = Turn::new(UnitVector3::Z_AXIS, FRAC_PI_2);
    let point = Point3::new(12.0, 0.0, -1.0);
    let expected = Point3::new(10.0, 2.0, -1.0);
    assert!(turn.point(origin, point).distance(expected) <= 4.0 * EPS_ROUNDING);
    let placed = turn
        .transform(origin)
        .expect("a finite turn")
        .apply_point(point)
        .expect("a finite point");
    assert!(placed.distance(expected) <= 4.0 * EPS_ROUNDING);
}

#[test]
fn a_direction_within_the_unit_tolerance_turns_without_a_change_of_length() {
    let long = UnitVector3::new(Vector3::new(0.0, 0.0, 1.0 + 9.0e-10)).expect("within 1e-9");
    let along = Vector3::new(0.0, 0.0, 1.0e3);
    let turned = Turn::new(long, 2.0).vector(along);
    assert!((turned - along).norm() <= 1.0e-12);
}

#[test]
fn a_turn_by_an_angle_that_is_not_finite_has_no_transform() {
    let turn = Turn::new(UnitVector3::Z_AXIS, f64::INFINITY);
    assert!(turn.transform(Point3::new(0.0, 0.0, 0.0)).is_none());
}

/// Rotations on each branch of the quaternion: a small turn, turns near a half
/// turn about each axis, and a turn in between.
fn rotations() -> Vec<(UnitVector3, f64)> {
    vec![
        (unit(1.0, 2.0, 3.0), 0.3),
        (unit(5.0, 1.0, -2.0), 3.0),
        (unit(-1.0, 5.0, 2.0), 3.0),
        (unit(1.0, -2.0, 5.0), 3.0),
        (unit(-3.0, -1.0, -2.0), 2.2),
    ]
}

#[test]
fn a_quaternion_states_half_the_angle_about_the_axis() {
    for (axis, angle) in rotations() {
        let rigid = Turn::new(axis, angle)
            .transform(Point3::new(0.0, 0.0, 0.0))
            .expect("a rotation");
        let axis = axis.as_raw().scale((0.5 * angle).sin());
        let expected = [(0.5 * angle).cos(), axis.x, axis.y, axis.z];
        let quaternion = rigid.quaternion();
        // The two signs state one rotation.
        let sign = expected
            .iter()
            .zip(quaternion)
            .map(|(left, right)| left * right)
            .sum::<f64>()
            .signum();
        for (value, expected) in quaternion.iter().zip(expected) {
            assert!((value * sign - expected).abs() <= EPS_ROUNDING);
        }
        let rebuilt = ProperRigidTransform::from_quaternion(quaternion).expect("a quaternion");
        assert!(apart(*rebuilt, *rigid) <= 2.0 * EPS_ROUNDING);
    }
}

#[test]
fn a_quaternion_of_any_length_states_its_rotation() {
    // (1, 2, 3, 4): the matrix of the unit quaternion, times 15.
    let expected = [[-10.0, 2.0, 11.0], [10.0, -5.0, 10.0], [5.0, 14.0, 2.0]];
    for scale in [1.0, 1.0e-200, 1.0e200] {
        let rigid = ProperRigidTransform::from_quaternion([1.0, 2.0, 3.0, 4.0].map(|v| v * scale))
            .expect("a nonzero quaternion");
        for (row, expected) in rigid.affine_rows().iter().zip(expected) {
            for (value, expected) in row.iter().zip(expected) {
                assert!((value - expected / 15.0).abs() <= EPS_ROUNDING);
            }
        }
    }
    assert!(ProperRigidTransform::from_quaternion([0.0; 4]).is_none());
    assert!(ProperRigidTransform::from_quaternion([1.0, f64::NAN, 0.0, 0.0]).is_none());
    assert!(ProperRigidTransform::from_quaternion([f64::INFINITY, 0.0, 0.0, 0.0]).is_none());
}

#[test]
fn the_axis_and_the_angle_rebuild_the_rotation() {
    for (axis, angle) in rotations() {
        let rigid = Turn::new(axis, angle)
            .transform(Point3::new(0.0, 0.0, 0.0))
            .expect("a rotation");
        let (stated, turned) = rigid.axis_angle().expect("a turn");
        assert!((turned.get() - angle).abs() <= 4.0 * EPS_ROUNDING);
        assert!((*stated.as_raw() - *axis.as_raw()).norm() <= 4.0 * EPS_ROUNDING);
    }
}

#[test]
fn the_axis_of_a_half_turn_has_a_positive_largest_component() {
    for axis in [
        unit(-5.0, 1.0, 2.0),
        unit(1.0, -5.0, 2.0),
        unit(1.0, 2.0, -5.0),
    ] {
        // A half turn is `2 a aᵀ − I`.
        let raw = *axis.as_raw();
        let a = [raw.x, raw.y, raw.z];
        let rows = std::array::from_fn(|row| {
            let [x, y, z] = std::array::from_fn(|column| {
                2.0 * a[row] * a[column] - if row == column { 1.0 } else { 0.0 }
            });
            [x, y, z, 0.0]
        });
        let exact = ProperRigidTransform::new(Transform::affine(rows).expect("finite"))
            .expect("a half turn");
        let about = |angle| {
            Turn::new(axis, angle)
                .transform(Point3::new(0.0, 0.0, 0.0))
                .expect("a half turn")
        };
        for rigid in [exact, about(PI), about(-PI)] {
            let (stated, angle) = rigid.axis_angle().expect("a turn");
            assert!((angle.get() - PI).abs() <= EPS_ROUNDING);
            assert!((*stated.as_raw() + raw).norm() <= EPS_ROUNDING);
        }
    }
}

#[test]
fn the_rounding_of_a_matrix_is_no_turn() {
    let about = |angle| {
        Turn::new(unit(1.0, 2.0, 3.0), angle)
            .transform(Point3::new(1.0, 2.0, 3.0))
            .expect("a rotation")
            .axis_angle()
    };
    assert_eq!(about(0.0), None);
    assert_eq!(about(1.0e-15), None);
    for small in [1.0e-12, 1.0e-9] {
        let (_, angle) = about(small).expect("a small turn");
        assert!((angle.get() - small).abs() <= 1.0e-15);
    }
}
