// SPDX-License-Identifier: Apache-2.0
//! The canonical values that an item budget keeps between evaluations: canal
//! frames and columns, foot grids and placements. Their behaviour lives in
//! `canonical`.

use std::sync::Arc;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

use crate::report::PlacementClass;

pub(crate) type FootGrid = Arc<[([f64; 2], Option<Point3>)]>;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub(crate) centre: Point3,
    pub(crate) axis: Vector3,
    pub(crate) start: Vector3,
    pub(crate) across: Vector3,
    pub(crate) beta: f64,
    pub(crate) seeds: [Option<[f64; 2]>; 2],
}

pub(crate) type CanalFrame = Frame;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Rates {
    pub(crate) centre: Vector3,
    pub(crate) start: Vector3,
    pub(crate) axis: Vector3,
    pub(crate) beta: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct CanalColumn {
    pub(crate) centre: Frame,
    pub(crate) rates: Rates,
    pub(crate) across_rate: Vector3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    pub(crate) transform: Transform,
    pub(crate) inverse: Option<Transform>,
    pub(crate) class: PlacementClass,
    pub(crate) scale: f64,
    pub(crate) deviation: f64,
    pub(crate) reflection: bool,
}
