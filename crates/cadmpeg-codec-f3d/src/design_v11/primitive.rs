// SPDX-License-Identifier: Apache-2.0
//! Solid primitives in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{BodyForm, NativeOptions, Targets};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::UnitVector3;

use super::body::{construction, input, output, Source, MM_PER_CM};
use crate::design::datum::Frame;
use crate::design::primitive::{self, Shape, Size};

pub(super) fn primitive(source: &mut Source<'_>) -> Option<FeatureOperation> {
    let stored = primitive::read(
        source.scope,
        source.read.index.placements,
        &mut source.assumed,
    )?;
    let mut size = |size: Size, operand| {
        let value = size.value * MM_PER_CM;
        let length = PositiveLength::new(value)
            .map(|length| source.owned(length, value, Quantity::LENGTH, size.record));
        if length.is_none() {
            source.unstated(operand);
        }
        length
    };
    let shape = match stored.shape {
        Shape::Box([x, y, z]) => PrimitiveShape::Box {
            size: [
                size(x, "the length"),
                size(y, "the width"),
                size(z, "the height"),
            ],
        },
        Shape::Cylinder { diameter, height } => PrimitiveShape::Cylinder {
            radius: size(diameter, "the diameter").map(RadialDimension::Diameter),
            height: size(height, "the height"),
            angle: None,
        },
        Shape::Sphere { diameter } => PrimitiveShape::Sphere {
            radius: size(diameter, "the diameter").map(RadialDimension::Diameter),
            latitudes: None,
            longitude: None,
        },
        Shape::Torus { major, minor } => PrimitiveShape::Torus {
            radii: [
                size(major, "the diameter").map(RadialDimension::Diameter),
                size(minor, "the diameter of the tube").map(RadialDimension::Diameter),
            ],
            latitudes: None,
            longitude: None,
        },
    };
    let resolved = stored
        .frame
        .and_then(|frame| Frame::from(frame).coordinate_system());
    let reference = match (stored.placement, &resolved) {
        (Some(record), _) => Some(source.records([record], "the placement")),
        (None, Some(_)) => None,
        (None, None) => Some(source.unread("the placement")),
    };
    let placement = match (reference, resolved) {
        (None, Some(frame)) if is_identity(&frame) => None,
        (reference, resolved) => Some(construction(
            reference
                .map(|reference| input(reference, None))
                .into_iter()
                .collect(),
            resolved,
        )),
    };
    Some(FeatureOperation::Primitive(Box::new(Primitive {
        shape,
        placement,
        output: output(
            stored.operation,
            Some(BodyForm::Solid),
            Targets::unread(Anchor::Input),
        ),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

/// Whether `frame` is the model frame, which a primitive with no stored
/// placement record states by leaving its placement absent.
fn is_identity(frame: &FrameValue) -> bool {
    let origin = frame.origin.get();
    origin.x == 0.0
        && origin.y == 0.0
        && origin.z == 0.0
        && frame.x_axis == UnitVector3::X_AXIS
        && frame.y_axis == UnitVector3::Y_AXIS
        && frame.z_axis == UnitVector3::Z_AXIS
}

#[cfg(test)]
mod tests;
