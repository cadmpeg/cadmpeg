// SPDX-License-Identifier: Apache-2.0
//! The geometry of a helix on a cylindrical face.

use serde_json::Value;

use super::features;
use super::refusal::Reading;
use super::topology::{self, Inputs};

/// The assumption a helix on a cylindrical face states: the face fixes the radius and the
/// axial extent, and the stored data does not give the advance direction or the
/// zero-angle direction.
pub(super) const FACE_FRAME_ASSUMED: &str = "a helix on a cylindrical face advances along the stored face axis through the whole axial extent of the face, and its zero angle lies along the cross product of the lowest-magnitude world axis with the face axis";

/// A helix whose axis and radius come from a cylindrical face, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FaceHelix {
    /// The start of the axis.
    pub(super) origin: [f64; 3],
    /// The advance direction.
    pub(super) z: [f64; 3],
    /// The direction of zero angle.
    pub(super) x: [f64; 3],
    pub(super) radius: f64,
    pub(super) height: f64,
}

/// The helix that the cylindrical face of `record`'s `entities` fixes.
pub(super) fn on_face(
    record: &Value,
    ordinal: usize,
    inputs: &Inputs<'_>,
    reverse: bool,
) -> Reading<FaceHelix> {
    let cylinder = features::load(inputs, ordinal, record)?.cylinder(record, "entities")?;
    let sign = if reverse { -1.0 } else { 1.0 };
    let z = cylinder.axis.map(|n| sign * n);
    let start = if reverse {
        -cylinder.high
    } else {
        cylinder.low
    };
    let origin = std::array::from_fn(|i| cylinder.origin[i] + start * z[i]);
    Ok(FaceHelix {
        origin,
        z,
        x: reference(cylinder.axis)?,
        radius: cylinder.radius,
        height: cylinder.high - cylinder.low,
    })
}

/// The direction perpendicular to `axis` that the face's zero angle takes.
fn reference(axis: [f64; 3]) -> Reading<[f64; 3]> {
    let mut lowest = 0;
    for i in 1..3 {
        if axis[i].abs() < axis[lowest].abs() {
            lowest = i;
        }
    }
    let mut world = [0.0; 3];
    world[lowest] = 1.0;
    Ok(topology::unit(topology::cross(world, axis))?)
}

impl FaceHelix {
    pub(super) fn start(&self) -> [f64; 3] {
        std::array::from_fn(|i| self.origin[i] + self.radius * self.x[i])
    }

    /// The end point and the unit tangent there, for `turns` turns. A right-hand helix turns
    /// counterclockwise about `z` as it advances.
    pub(super) fn end(&self, turns: f64, right: bool) -> Reading<([f64; 3], [f64; 3])> {
        let sweep = std::f64::consts::TAU * turns * if right { 1.0 } else { -1.0 };
        let y = topology::cross(self.z, self.x);
        let (sin, cos) = sweep.sin_cos();
        let point = std::array::from_fn(|i| {
            self.origin[i] + self.radius * (cos * self.x[i] + sin * y[i]) + self.height * self.z[i]
        });
        let rate = sweep * self.radius;
        let tangent = std::array::from_fn(|i| {
            rate * (-sin * self.x[i] + cos * y[i]) + self.height * self.z[i]
        });
        Ok((point, topology::unit(tangent)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn the_zero_angle_direction_is_perpendicular_to_the_axis() {
        for axis in [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.6, 0.0, 0.8],
        ] {
            let x = reference(axis).unwrap();
            assert!(x.iter().zip(axis).map(|(a, b)| a * b).sum::<f64>().abs() < 1e-12);
            assert!((x.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn a_whole_turn_ends_above_the_start_with_the_tangent_of_the_rise_over_the_circumference() {
        let helix = FaceHelix {
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
            radius: 2.0,
            height: 10.0,
        };
        let (end, tangent) = helix.end(1.0, true).unwrap();
        assert!(close(end, [2.0, 0.0, 10.0]));
        let circumference = std::f64::consts::TAU * 2.0;
        let length = circumference.hypot(10.0);
        assert!(close(tangent, [0.0, circumference / length, 10.0 / length]));
        let (_, left) = helix.end(1.0, false).unwrap();
        assert!(close(left, [0.0, -circumference / length, 10.0 / length]));
    }

    #[test]
    fn a_half_turn_ends_opposite_the_start() {
        let helix = FaceHelix {
            origin: [1.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
            radius: 1.0,
            height: 1.0,
        };
        let (end, _) = helix.end(0.5, true).unwrap();
        assert!(close(end, [0.0, 1.0, 1.0]));
        assert!(close(helix.start(), [2.0, 1.0, 0.0]));
    }
}
