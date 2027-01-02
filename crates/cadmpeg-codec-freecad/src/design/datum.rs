// SPDX-License-Identifier: Apache-2.0
//! Datums as their properties store them.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;

use super::PropertyRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadElement {
    Plane,
    Line,
    Point,
    Frame,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadDatum {
    pub(super) element: ReadElement,
    pub(super) origin: Point3,
    pub(super) x_axis: Vector3,
    pub(super) y_axis: Vector3,
    pub(super) z_axis: Vector3,
    pub(super) length: Option<Length>,
    pub(super) width: Option<Length>,
    pub(super) resize_mode: Option<u64>,
}

pub(super) fn read(kind: &str, properties: &[&PropertyRecord]) -> Option<ReadDatum> {
    let (origin, z_axis, x_axis, y_axis) = super::placement_frame(properties)?;
    let element = match kind {
        "PartDesign::Plane" => ReadElement::Plane,
        "PartDesign::Line" => ReadElement::Line,
        "PartDesign::Point" => ReadElement::Point,
        "PartDesign::CoordinateSystem" => ReadElement::Frame,
        _ => return None,
    };
    let length = |name: &str| super::scalar_named(properties, name).map(Length::from_assigned_real);
    Some(ReadDatum {
        element,
        origin,
        x_axis,
        y_axis,
        z_axis,
        length: length("Length"),
        width: length("Width"),
        resize_mode: crate::enumeration::Enumeration::named(properties, "ResizeMode")
            .and_then(|mode| u64::try_from(mode.index?).ok()),
    })
}
