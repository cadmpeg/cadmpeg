// SPDX-License-Identifier: Apache-2.0
//! Coordinates and placement frames of the `STEP_DATA` feature model, in
//! millimetres.

pub(crate) type Vec2 = [f64; 2];
pub(crate) type Vec3 = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub(crate) origin: Vec3,
    pub(crate) x: Vec3,
    pub(crate) y: Vec3,
    pub(crate) z: Vec3,
}
