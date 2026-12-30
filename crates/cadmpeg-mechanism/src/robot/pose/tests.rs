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
