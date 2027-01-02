// SPDX-License-Identifier: Apache-2.0
//! Extrudes, revolves, and sweeps along a path.
//!
//! A resolved travel is stated against the sketch's frame where possible,
//! and as a model-space vector when that frame is unread.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeOrigin, Revolve, SpineLimits, Sweep, SweepControls,
    SweepSection,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, SolidOutput, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroLength};

use crate::decode::operation::{self, Effect, ExtrudeExtent, Travel};

use super::{selections, Projected, Stated};

fn output(effect: Effect, solid: Option<BodyForm>) -> SolidOutput {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(Targets::unread(Anchor::Input)),
    };
    SolidOutput {
        body: solid,
        boolean: match effect {
            Effect::NewBody => Some(Boolean::NewBody),
            Effect::Join => Some(apply(BooleanOp::Join)),
            Effect::Cut => Some(apply(BooleanOp::Cut)),
            Effect::Unread => None,
        },
        ..SolidOutput::new()
    }
}

pub(super) fn amount(value: NonZeroLength) -> Option<Dimension<Length>> {
    Length::new(value.get()).map(Dimension::Literal)
}

fn span(value: ExtrudeExtent) -> Option<Span<Length>> {
    Some(match value {
        ExtrudeExtent::ThroughAll => Span::one_side(Limit::ThroughAll),
        ExtrudeExtent::OneSided(length) => Span::one_side(Limit::Amount(amount(length)?)),
        ExtrudeExtent::TwoSided { first, second } => Span::between(
            Limit::Amount(amount(second)?),
            Limit::Amount(amount(first)?),
        ),
        ExtrudeExtent::Symmetric(total) => Span::symmetric(amount(total)?, SymmetricMeasure::Total),
    })
}

fn direction(value: Travel, holder: &FeatureId, stated: &Stated<'_>) -> Option<ExtrudeDirection> {
    let Travel::Vector(vector) = value else {
        return None;
    };
    let travel = UnitVector3::normalized_nonzero(vector.into())?;
    let along = || ExtrudeDirection::Along {
        direction: Box::new(selections::unread_construction(Some(travel))),
        lengths_along_normal: None,
    };
    Some(match stated.profile_frame(holder) {
        Some(frame) => ExtrudeDirection::reversal_against_normal(travel, frame.z_axis).map_or_else(
            along,
            |reversed| ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            },
        ),
        None => along(),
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
    let origin = value
        .measured_from_section
        .then_some(ExtrudeOrigin::ProfilePlane);
    let output = output(value.effect, value.solid.clone());
    Projected {
        partial: super::super::super::coverage::extrude_incomplete(value)
            || direction.is_none()
            || span.is_none()
            || origin.is_none()
            || output.body.is_none()
            || output.boolean.is_none(),
        operation: FeatureOperation::Extrude(Box::new(Extrude {
            direction,
            origin,
            span,
            native_options,
            ..Extrude::new(selections::profile(&value.profile, holder, stated), output)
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
    let span = value.angle.and_then(|angle| match angle {
        operation::RevolveAngle::OneSided(angle) => Some(Span::one_side(Limit::Amount(
            Dimension::Literal(Angle::new(angle.get())?),
        ))),
        operation::RevolveAngle::Symmetric(angle) => Some(Span::symmetric(
            Dimension::Literal(Angle::new(angle.get())?),
            SymmetricMeasure::Total,
        )),
    });
    let output = output(value.effect, value.solid.clone());
    Projected {
        partial: super::super::super::coverage::revolve_incomplete(value)
            || axis.is_none()
            || span.is_none()
            || output.body.is_none()
            || output.boolean.is_none(),
        operation: FeatureOperation::Revolve(Box::new(Revolve {
            axis,
            span,
            native_options,
            ..Revolve::new(selections::profile(&value.profile, holder, stated), output)
        })),
    }
}

fn path(
    value: &operation::SweepPath,
    holder: &FeatureId,
    stated: &Stated<'_>,
) -> Option<OrderedSelection> {
    let owner = stated.owners.owner(&value.sketch)?;
    (owner == holder || stated.names.precedes(owner, holder)).then_some(())?;
    selections::named(match &value.curves {
        Some(curves) => curves
            .iter()
            .map(|curve| Picked::new(PickTarget::SketchEntity(curve.clone())))
            .collect(),
        None => vec![Picked::new(PickTarget::Sketch(value.sketch.clone()))],
    })
}

pub(super) fn sweep(
    value: &operation::Sweep,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let path = value
        .path
        .as_ref()
        .and_then(|value| path(value, holder, stated))
        .unwrap_or_else(selections::unread);
    Projected {
        partial: true,
        operation: FeatureOperation::Sweep(Box::new(Sweep {
            native_options,
            ..Sweep::new(
                SweepSection::Profile(selections::profile(&value.profile, holder, stated)),
                path,
                SweepControls::new(),
                SpineLimits::new(),
                output(value.effect, value.solid.clone()),
            )
        })),
    }
}
