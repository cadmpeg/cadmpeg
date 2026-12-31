// SPDX-License-Identifier: Apache-2.0
//! Curve features.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature, EquationCoordinates};
use cadmpeg_ir::design::ops::swept::{Helix, HelixLaw, HelixShape, HelixStart};
use cadmpeg_ir::design::options::{Hand, NativeOptions};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use crate::decode::operation::{self, CoordinateFrame, HelixAxis};

use super::{selections, unresolved, Projected};

fn curve(definition: CurveDefinition, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Curve(Box::new(CurveFeature {
        native_options,
        ..CurveFeature::new(definition)
    }))
}

pub(super) fn intersection(options: NativeOptions) -> Projected {
    Projected::whole(curve(
        CurveDefinition::Intersection {
            first: selections::unread(),
            second: selections::unread(),
        },
        options,
    ))
}

pub(super) fn equation(
    frame: Option<&CoordinateFrame>,
    relation: Option<&str>,
    options: NativeOptions,
) -> Projected {
    match relation.and_then(NonBlankString::new) {
        Some(relation) => Projected::whole(curve(
            CurveDefinition::Equation {
                frame: selections::unread_construction(frame.map(CoordinateFrame::value)),
                coordinates: EquationCoordinates::Native(relation),
            },
            options,
        )),
        None => unresolved(OperationFamily::Curve, options),
    }
}

fn frame(axis: &HelixAxis) -> Option<FrameValue> {
    let HelixAxis::Placed {
        origin,
        direction,
        reference,
        pitch,
        ..
    } = axis
    else {
        return None;
    };
    let direction = UnitVector3::normalized_nonzero((*direction).into())?;
    let z_axis = if pitch.get() < 0.0 {
        direction.negated()
    } else {
        direction
    };
    FrameValue::from_axes(
        *origin,
        z_axis,
        UnitVector3::normalized_nonzero((*reference).into())?,
    )
}

pub(super) fn helix(value: &operation::Helix, options: NativeOptions) -> Projected {
    let (radius, rise) = match &value.axis {
        HelixAxis::Placed { radius, pitch, .. } => (*radius, pitch.get() * value.revolutions.get()),
        HelixAxis::Native { radius, rise, .. } => (*radius, rise.get()),
    };
    let falls = rise < 0.0;
    let height = PositiveLength::new(rise.abs());
    let angle = if falls {
        Angle::new(-value.start_angle.get())
    } else {
        Some(value.start_angle)
    };
    let hand = if value.clockwise == falls {
        Hand::Right
    } else {
        Hand::Left
    };
    let helix = Helix {
        start: Some(HelixStart::Radius {
            radius: Some(RadialDimension::Radius(Dimension::Literal(radius))),
            angle: angle.map(Dimension::Literal),
        }),
        hand: Some(Dimension::Literal(hand)),
        ..Helix::new(
            selections::unread_construction(frame(&value.axis)),
            HelixShape::Helix {
                law: Some(HelixLaw::HeightTurns {
                    height: height.map(Dimension::Literal),
                    turns: Some(Dimension::Literal(value.revolutions)),
                }),
                taper: None,
            },
        )
    };
    Projected {
        operation: curve(CurveDefinition::Helix(helix), options),
        partial: height.is_none() || angle.is_none(),
    }
}
