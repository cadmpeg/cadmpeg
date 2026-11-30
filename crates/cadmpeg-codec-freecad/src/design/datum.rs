// SPDX-License-Identifier: Apache-2.0
//! Datums as their properties store them.
//!
//! [`ReadDatum::arena`] is the feature-arena copy. The design statement
//! matches this record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::{
    FeatureCoordinateFrame, FeatureDatumPlaneFrame, FeatureDirection3, FinitePoint3,
};
use cadmpeg_ir::features::FeatureOperation;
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

/// One datum, at its placement.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadDatum {
    pub(super) element: ReadElement,
    pub(super) origin: Point3,
    pub(super) x_axis: Vector3,
    pub(super) y_axis: Vector3,
    pub(super) z_axis: Vector3,
    /// The size of the display of a plane or a line, where it is stored.
    pub(super) length: Option<Length>,
    pub(super) width: Option<Length>,
    pub(super) resize_mode: Option<u64>,
}

impl ReadDatum {
    /// The feature-arena copy. `None` where the arena refuses the frame.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(match self.element {
            ReadElement::Plane => FeatureOperation::DatumPlane {
                frame: FeatureDatumPlaneFrame::new(self.origin, self.z_axis, self.x_axis)?,
            },
            ReadElement::Line => FeatureOperation::datum_axis(
                FinitePoint3::new(self.origin)?,
                FeatureDirection3::new(self.z_axis)?,
            ),
            ReadElement::Point => FeatureOperation::DatumPoint {
                position: FinitePoint3::new(self.origin)?,
                construction: None,
            },
            ReadElement::Frame => FeatureOperation::DatumCoordinateSystem {
                frame: FeatureCoordinateFrame::new(
                    self.origin,
                    self.x_axis,
                    self.y_axis,
                    self.z_axis,
                )?,
            },
        })
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadDatum>, CodecError> {
    let (origin, z_axis, x_axis, y_axis) = required!(super::placement_frame(properties));
    let element = match kind {
        "PartDesign::Plane" => ReadElement::Plane,
        "PartDesign::Line" => ReadElement::Line,
        "PartDesign::Point" => ReadElement::Point,
        "PartDesign::CoordinateSystem" => ReadElement::Frame,
        _ => return Ok(None),
    };
    let length = |name: &str| -> Result<_, CodecError> {
        Ok(super::scalar_named(ctx, properties, name)?.map(Length::from_assigned_real))
    };
    Ok(Some(ReadDatum {
        element,
        origin,
        x_axis,
        y_axis,
        z_axis,
        length: length("Length")?,
        width: length("Width")?,
        resize_mode: super::integer_property(ctx, properties, "ResizeMode")?,
    }))
}
