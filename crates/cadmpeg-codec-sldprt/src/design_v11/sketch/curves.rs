// SPDX-License-Identifier: Apache-2.0
//! The ends of the curve a sketch entity states, and the frame of a sketch.

use cadmpeg_ir::design::construction::FrameValue;

use crate::design_read::sketches::{SketchGeometry, SketchPlacement};

pub(in crate::design_v11) fn frame(placement: SketchPlacement) -> Option<FrameValue> {
    let (origin, normal, u_axis) = placement.resolved()?;
    FrameValue::from_normal_and_u_axis(origin, normal, u_axis)
}

pub(super) fn ends(geometry: &SketchGeometry) -> Option<[[f64; 2]; 2]> {
    Some(geometry.ends()?.map(<[f64; 2]>::from))
}
