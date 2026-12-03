// SPDX-License-Identifier: Apache-2.0
//! Extrudes and revolves.
//!
//! A Creo extrude travels along its section's normal and spans from the
//! section plane. The record states the travel as a model-space vector, which
//! is the section normal or its reverse; it is stated here against the
//! sketch's frame, and as that vector where the frame is not read or the
//! vector does not lie along its normal.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin, Revolve};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, SolidOutput, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroLength};
use cadmpeg_ir::units::UnitVector3;

use crate::decode::operation::{self, Effect, ExtrudeExtent, Travel};

use super::{selections, Projected, Stated};

/// The largest departure from ±1 of the cosine between the travel and the
/// section normal at which the travel is the section normal.
const PARALLEL: f64 = 1e-9;

fn output(effect: Effect, solid: Option<bool>) -> SolidOutput {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(Targets::unread(Anchor::Input)),
    };
    SolidOutput {
        body: solid.map(|solid| {
            if solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }
        }),
        boolean: match effect {
            Effect::NewBody => Some(Boolean::NewBody),
            Effect::Join => Some(apply(BooleanOp::Join)),
            Effect::Cut => Some(apply(BooleanOp::Cut)),
            Effect::Unread => None,
        },
    }
}

pub(super) fn amount(value: NonZeroLength) -> Option<Dimension<Length>> {
    Length::new(value.get()).map(Dimension::Literal)
}

fn span(value: ExtrudeExtent) -> Option<Span<Length>> {
    Some(match value {
        ExtrudeExtent::OneSided(length) => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(amount(length)?)),
        },
        ExtrudeExtent::TwoSided { first, second } => Span::Between {
            start: Box::new(Limit::Amount(amount(second)?)),
            end: Box::new(Limit::Amount(amount(first)?)),
        },
        ExtrudeExtent::Symmetric(total) => Span::Symmetric {
            amount: Some(amount(total)?),
            measure: Some(SymmetricMeasure::Total),
        },
    })
}

/// The travel's sense against the section's normal, where the travel lies
/// along it, and otherwise the travel's vector.
fn direction(value: Travel, holder: &FeatureId, stated: &Stated<'_>) -> Option<ExtrudeDirection> {
    let Travel::Vector(vector) = value else {
        return None;
    };
    let travel = UnitVector3::normalized_nonzero(vector.into())?;
    let reversed = stated.profile_frame(holder).and_then(|frame| {
        let cosine = Vector3::from(travel).dot(Vector3::from(frame.z_axis));
        ((cosine.abs() - 1.0).abs() <= PARALLEL).then_some(cosine < 0.0)
    });
    Some(match reversed {
        Some(reversed) => ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(reversed)),
        },
        None => ExtrudeDirection::Along {
            direction: Box::new(selections::unread_construction(Some(travel))),
            lengths_along_normal: None,
        },
    })
}

pub(super) fn extrude(
    value: &operation::Extrude,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let direction = direction(value.travel, holder, stated);
    let span = value.extent.and_then(span);
    let output = output(value.effect, value.solid);
    Projected {
        partial: direction.is_none()
            || span.is_none()
            || output.body.is_none()
            || output.boolean.is_none(),
        operation: FeatureOperation::Extrude(Box::new(Extrude {
            profile: selections::profile(&value.profile, holder, stated),
            loops: None,
            direction,
            origin: span.is_some().then_some(ExtrudeOrigin::ProfilePlane),
            span,
            draft: None,
            fit: None,
            outside: None,
            sheet_cut: None,
            output,
            native_options,
            source_settings: NativeOptions::new(),
        })),
    }
}

pub(super) fn revolve(
    value: &operation::Revolve,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let axis = value.axis.and_then(|axis| {
        Some(selections::unread_construction(Some(AxisValue {
            origin: axis.origin,
            direction: UnitVector3::normalized_nonzero(axis.direction.into())?,
        })))
    });
    let span = value.angle.and_then(|angle| {
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(Angle::new(angle.get())?))),
        })
    });
    let output = output(value.effect, value.solid);
    Projected {
        partial: axis.is_none()
            || span.is_none()
            || output.body.is_none()
            || output.boolean.is_none(),
        operation: FeatureOperation::Revolve(Box::new(Revolve {
            profile: selections::profile(&value.profile, holder, stated),
            loops: None,
            axis,
            span,
            fit: None,
            output,
            native_options,
            source_settings: NativeOptions::new(),
        })),
    }
}
