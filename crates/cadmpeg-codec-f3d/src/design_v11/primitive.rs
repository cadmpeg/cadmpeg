// SPDX-License-Identifier: Apache-2.0
//! Solid primitives in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::design::options::{BodyForm, NativeOption, NativeOptions};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;

use super::body::{input, output, Source, MM_PER_CM};
use crate::design::datum::Frame;
use crate::design::primitive::{self, Shape, Size};
use crate::records::feature::primitives::DesignTorusPosition;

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
        Shape::Torus { major, minor, .. } => PrimitiveShape::Torus {
            radii: [
                size(major, "the diameter").map(RadialDimension::Diameter),
                size(minor, "the diameter of the tube").map(RadialDimension::Diameter),
            ],
            latitudes: None,
            longitude: None,
        },
    };
    let [native_options, source_settings] = match stored.shape {
        Shape::Torus { position, .. } => torus_position(position),
        _ => [NativeOptions::new(), NativeOptions::new()],
    };
    // Both parameters of the torus give this diameter.
    if !source_settings.is_empty()
        && matches!(
            shape,
            PrimitiveShape::Torus {
                radii: [Some(_), _],
                ..
            }
        )
    {
        source.mark("value.shape.value.radii.0", Exactness::Derived);
    }
    let resolved = stored
        .frame
        .and_then(|frame| Frame::from(frame).coordinate_system(&source.read.tolerances));
    if stored.placement.is_some() && stored.frame.is_some() && resolved.is_none() {
        source.unstated("the placement frame");
    }
    let reference = match (stored.placement, &resolved) {
        (Some(record), _) => Some(source.records([record], "the placement")),
        (None, Some(_)) => None,
        (None, None) => Some(source.unread("the placement")),
    };
    let inputs: Vec<_> = reference
        .map(|reference| input(reference, None))
        .into_iter()
        .collect();
    // A frame stored as the identity with no placement record binds nothing:
    // the primitive has no placement (§6.3).
    let placement = (!inputs.is_empty() || !resolved.as_ref().is_some_and(FrameValue::is_identity))
        .then(|| Construction::new(inputs, resolved));
    let targets = super::extrude::targets(stored.operation, source);
    Some(FeatureOperation::Primitive(Box::new(Primitive {
        shape,
        placement,
        output: output(stored.operation, Some(BodyForm::Solid), targets),
        native_options,
        source_settings,
    })))
}

/// The options that state the circle that the major diameter of a torus
/// measures in the source: one with no known effect, and a setting.
fn torus_position(position: DesignTorusPosition) -> [NativeOptions; 2] {
    let name = cadmpeg_ir::codec_name!("f3d:torus_position");
    let text = |circle| {
        [
            NativeOptions::new(),
            NativeOptions::from([(name.clone(), NativeOption::Text(Dimension::Literal(circle)))]),
        ]
    };
    match position {
        DesignTorusPosition::OnCenter => [NativeOptions::new(), NativeOptions::new()],
        DesignTorusPosition::Outside => text(cadmpeg_core::nonblank_literal!("outside")),
        DesignTorusPosition::Inside => text(cadmpeg_core::nonblank_literal!("inside")),
        DesignTorusPosition::Unknown(code) => {
            let code = NativeOption::Integer(Dimension::Literal(i64::from(code)));
            [NativeOptions::from([(name, code)]), NativeOptions::new()]
        }
    }
}

#[cfg(test)]
mod tests;
