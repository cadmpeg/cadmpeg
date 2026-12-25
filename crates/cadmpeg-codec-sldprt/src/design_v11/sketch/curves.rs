// SPDX-License-Identifier: Apache-2.0
//! The ends of the curve a sketch entity states, and the frame of a sketch.

use cadmpeg_ir::design::construction::FrameValue;

use crate::design_read::sketches::{SketchGeometry, SketchPlacement};

/// The frame of `placement`, right-handed and of unit axes.
pub(super) fn frame(placement: SketchPlacement) -> Option<FrameValue> {
    let (origin, normal, u_axis) = placement.resolved()?;
    FrameValue::from_normal_and_u_axis(origin, normal, u_axis)
}

/// The ends of the curve of `geometry`, where it has two.
pub(super) fn ends(geometry: &SketchGeometry) -> Option<[[f64; 2]; 2]> {
    let ends = geometry.planar_curve()?.ends()?;
    Some(ends.map(|end| [end.u, end.v]))
}
