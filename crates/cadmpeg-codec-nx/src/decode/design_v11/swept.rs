// SPDX-License-Identifier: Apache-2.0
//! Projection of swept feature operands.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, InputReference,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, Revolve};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SolidOutput, SymmetricMeasure};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::features::extents::{
    AngularTermination, ExtrudeDirection, ExtrudeExtent, ExtrudeStart, LinearTermination,
};
use cadmpeg_ir::features::operation_settings::BooleanOp as LegacyBoolean;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::revolve::RevolveExtent;
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::units::UnitVector3;

pub(super) fn extrude(value: &LegacyOperation) -> Option<FeatureOperation> {
    let LegacyOperation::Extrude {
        profile: ProfileRef::Planar(profile),
        direction: ExtrudeDirection::Unresolved {},
        start: ExtrudeStart::Unresolved {},
        extent: ExtrudeExtent::OneSided { side },
        op,
        solid,
        face_maker: None,
        inner_wire_taper: None,
        length_along_profile_normal: None,
        allow_multi_profile_faces: None,
    } = value
    else {
        return None;
    };
    if !matches!(side.termination, LinearTermination::Unresolved {}) || side.draft.is_some() {
        return None;
    }
    let native = match profile {
        PlanarProfileRef::Native(native) => Some(vec![native.clone()].try_into().ok()?),
        PlanarProfileRef::Unresolved(_) => None,
        _ => return None,
    };
    let boolean = match op {
        LegacyBoolean::Unresolved => None,
        LegacyBoolean::NewBody => Some(Boolean::NewBody),
        LegacyBoolean::Join | LegacyBoolean::Cut | LegacyBoolean::Intersect => return None,
    };
    if native.is_none() && solid.is_none() && boolean.is_none() {
        return None;
    }
    Some(FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: solid.map(|solid| {
                if solid {
                    BodyForm::Solid
                } else {
                    BodyForm::Sheet
                }
            }),
            boolean,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

fn angular(value: &AngularTermination) -> Option<Limit<Angle>> {
    Some(match value {
        AngularTermination::Angle { angle } => {
            Limit::Amount(Dimension::Literal(Angle::new(angle.get())?))
        }
        AngularTermination::ThroughAll {} => Limit::ThroughAll,
        AngularTermination::ToFirst {} => Limit::Next,
        AngularTermination::ToLast {} => Limit::Last,
        _ => return None,
    })
}

fn revolve_span(extent: &RevolveExtent) -> Option<Span<Angle>> {
    Some(match extent {
        RevolveExtent::OneSided { termination } => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(angular(termination)?),
        },
        RevolveExtent::TwoSided { first, second } => Span::Between {
            start: Box::new(angular(second)?),
            end: Box::new(angular(first)?),
        },
        RevolveExtent::Symmetric { termination } => {
            let Limit::Amount(amount) = angular(termination)? else {
                return None;
            };
            Span::Symmetric {
                amount,
                measure: Some(SymmetricMeasure::Total),
            }
        }
    })
}

pub(super) fn revolve(value: &LegacyOperation) -> Option<FeatureOperation> {
    let LegacyOperation::Revolve { construction, op } = value else {
        return None;
    };
    if construction.face_maker().is_some()
        || construction.fuse_order().is_some()
        || construction.allow_multi_profile_faces().is_some()
    {
        return None;
    }
    let native = match construction.profile() {
        Some(PlanarProfileRef::Native(native)) => Some(vec![native.clone()].try_into().ok()?),
        Some(PlanarProfileRef::Unresolved(_)) | None => None,
        _ => return None,
    };
    let axis = match construction.axis() {
        Some(axis) if axis.reference.is_none() => Some(Construction::<kinds::Axis> {
            inputs: vec![ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native: None,
                })),
                value: None,
                reversed: None,
            }],
            resolved: Some(AxisValue {
                origin: axis.origin,
                direction: UnitVector3::normalized_nonzero(axis.direction.into())?,
            }),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved_in: BTreeMap::new(),
        }),
        Some(_) => return None,
        None => None,
    };
    let span = match construction.extent() {
        Some(extent) => Some(revolve_span(extent)?),
        None => None,
    };
    let boolean = match op {
        LegacyBoolean::Unresolved => None,
        LegacyBoolean::NewBody => Some(Boolean::NewBody),
        LegacyBoolean::Join | LegacyBoolean::Cut | LegacyBoolean::Intersect => return None,
    };
    let body = construction.solid().map(|solid| {
        if solid {
            BodyForm::Solid
        } else {
            BodyForm::Sheet
        }
    });
    if native.is_none() && axis.is_none() && span.is_none() && body.is_none() && boolean.is_none() {
        return None;
    }
    Some(FeatureOperation::Revolve(Box::new(Revolve {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native,
        },
        loops: None,
        axis,
        span,
        fit: None,
        output: SolidOutput { body, boolean },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
