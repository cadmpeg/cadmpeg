// SPDX-License-Identifier: Apache-2.0
//! A design history for solids whose walls run along one direction.
//!
//! The flat faces across that direction cut a solid into layers, and the walls
//! give the exact outline of each layer. The widest outline becomes an
//! extrusion, and each opening and each narrower outline becomes a cut from the
//! level where it ends. The features rebuild the solid exactly. A document gets
//! a history only where all of its bodies have this form.

mod emit;
mod layers;
mod outline;
#[cfg(test)]
mod tests;

pub(crate) use emit::state;

use cadmpeg_ir::math::array::cross;

use crate::brep::perpendicular;

/// The sweep direction of a part, and the axes of its sketches.
#[derive(Debug, Clone, Copy)]
pub(super) struct Frame {
    x: [f64; 3],
    y: [f64; 3],
    z: [f64; 3],
}

impl Frame {
    fn along(z: [f64; 3]) -> Self {
        let x = perpendicular(z);
        Self {
            x,
            y: cross(z, x),
            z,
        }
    }
}

/// One closed outline of a layer with the material on its left.
type Outline = Vec<outline::Segment>;

/// One extrusion or cut.
#[derive(Debug, Clone)]
pub(super) struct Sweep {
    outlines: Vec<Outline>,
    /// Height of the sketch plane.
    level: f64,
    /// Length along the direction, negative against it.
    length: f64,
    cut: bool,
}

/// The features of one body: an extrusion and the cuts after it.
#[derive(Debug, Clone)]
pub(super) struct Part {
    frame: Frame,
    sweeps: Vec<Sweep>,
}
