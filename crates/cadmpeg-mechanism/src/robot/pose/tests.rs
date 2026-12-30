// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::math::portable::Portable;

use super::Pose;

/// The quaternion of the turns by `roll`, `pitch`, and `yaw` about the fixed
/// axes x, y, and z, in this order.
fn turned([roll, pitch, yaw]: [f64; 3]) -> Pose {
    let half = |angle: f64| (angle / 2.0).portable_sin_cos();
    let ([sr, cr], [sp, cp], [sy, cy]) = (
        <[f64; 2]>::from(half(roll)),
        <[f64; 2]>::from(half(pitch)),
        <[f64; 2]>::from(half(yaw)),
    );
    Pose {
        rotation: [
            cr * cp * cy + sr * sp * sy,
            sr * cp * cy - cr * sp * sy,
            cr * sp * cy + sr * cp * sy,
            cr * cp * sy - sr * sp * cy,
        ],
        ..Pose::default()
    }
}

#[test]
fn a_place_in_another_is_undone_by_the_inverse() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let outer = Pose {
        position: [1.0, 2.0, 3.0],
        ..turned([0.0, 0.0, quarter])
    };
    let inner = Pose {
        position: [5.0, 0.0, 0.5],
        ..turned([0.3, -0.7, 2.0])
    };
    let close = |found: &Pose, stated: &Pose| {
        let own = found.position.into_iter().chain(found.rotation);
        let stated = stated.position.into_iter().chain(stated.rotation);
        own.zip(stated).all(|(a, b)| (a - b).abs() < 1e-12)
    };
    let both = outer.then(&inner);
    // The quarter turn takes x to y.
    let there = Pose {
        position: [1.0, 7.0, 3.5],
        ..both
    };
    assert!(close(&both, &there), "{both:?}");
    // Turns about the fixed z add to the yaw, which is applied last.
    let yawed = turned([0.3, -0.7, 2.0 + quarter]);
    let yawed = Pose {
        position: both.position,
        ..yawed
    };
    assert!(close(&both, &yawed), "{both:?}");
    assert!(close(&outer.inverse().then(&both), &inner));
    assert!(close(&outer.then(&outer.inverse()), &Pose::default()));
}

#[test]
fn the_angles_of_a_pose_make_its_rotation() {
    let right = std::f64::consts::FRAC_PI_2;
    for angles in [
        [0.0; 3],
        [0.3, -0.7, 2.0],
        [-3.0, 1.2, -1.0],
        [0.4, right, 0.9],
        [0.4, -right, 0.9],
        [2.5, right, -2.0],
    ] {
        let pose = turned(angles);
        let found = turned(pose.roll_pitch_yaw());
        // A rotation has two quaternions.
        let along: f64 = pose
            .rotation
            .iter()
            .zip(found.rotation)
            .map(|(a, b)| a * b)
            .sum();
        assert!((along.abs() - 1.0).abs() < 1e-12, "{angles:?}: {along}");
    }
}
