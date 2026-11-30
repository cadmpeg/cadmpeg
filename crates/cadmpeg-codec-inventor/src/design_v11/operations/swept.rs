// SPDX-License-Identifier: Apache-2.0
//! Swept operation operands and limits.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, InputReference, InputRole, PlaneValue,
    Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SolidOutput,
};
use cadmpeg_ir::features::geometry::{FeatureDirection3, FeatureSupportPlaneFrame, FinitePoint3};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::UnitVector3;

use super::{selections, Projected};

pub(super) fn direction(value: FeatureDirection3) -> Projected<Construction<kinds::Direction>> {
    Ok(Construction {
        resolved: Some(
            UnitVector3::normalized_nonzero(value.into()).ok_or("the direction is degenerate")?,
        ),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::default(),
    })
}

pub(super) fn axis(
    origin: FinitePoint3,
    value: FeatureDirection3,
) -> Projected<Construction<kinds::Axis>> {
    Ok(Construction {
        resolved: Some(AxisValue {
            origin,
            direction: direction(value)?.resolved.ok_or("the axis is degenerate")?,
        }),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::default(),
    })
}

pub(super) fn reference(
    reference: cadmpeg_ir::design::selection::OrderedSelection,
) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(reference)),
        value: None,
        reversed: None,
    }
}

pub(super) fn datum_plane(id: &FeatureId) -> Projected<Construction<kinds::Plane>> {
    Ok(Construction {
        inputs: vec![reference(selections::selection(vec![selections::picked(
            cadmpeg_ir::design::selection::PickTarget::Datum {
                feature: id.clone(),
                part: None,
            },
        )])?)],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::default(),
    })
}

pub(super) fn plane(
    value: FeatureSupportPlaneFrame,
    native: &str,
    source: Option<cadmpeg_ir::features::extents::PlaneTargetSource>,
) -> Projected<Construction<kinds::Plane>> {
    Ok(Construction {
        inputs: vec![reference(selections::selection(vec![selections::named(
            native, None,
        )?])?)],
        mode: source.map(|source| {
            source_mode(match source {
                cadmpeg_ir::features::extents::PlaneTargetSource::WorkPlane => {
                    cadmpeg_core::nonblank_literal!("work_plane")
                }
                cadmpeg_ir::features::extents::PlaneTargetSource::WorkPoint => {
                    cadmpeg_core::nonblank_literal!("work_point")
                }
                cadmpeg_ir::features::extents::PlaneTargetSource::FaceSurface => {
                    cadmpeg_core::nonblank_literal!("face_surface")
                }
            })
        }),
        resolved: Some(PlaneValue {
            origin: value.origin(),
            normal: UnitVector3::normalized_nonzero(value.normal().into())
                .ok_or("the plane normal is degenerate")?,
            x_axis: UnitVector3::normalized_nonzero(value.u_axis().into())
                .ok_or("the plane x axis is degenerate")?,
        }),
        after: Vec::new(),
        solution: None,
        resolved_in: BTreeMap::default(),
    })
}

fn source_mode(
    method: cadmpeg_core::text::NonBlankString,
) -> cadmpeg_ir::design::construction::SourceMode {
    cadmpeg_ir::design::construction::SourceMode {
        codec: cadmpeg_ir::codec_id!("inventor"),
        method: cadmpeg_ir::design::names::NativeNameValue::Text(method),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }
}

pub(super) fn boolean(op: cadmpeg_ir::features::operation_settings::BooleanOp) -> Option<Boolean> {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(cadmpeg_ir::design::options::Targets::unread(
            cadmpeg_ir::design::selection::Anchor::Input,
        )),
    };
    Some(match op {
        cadmpeg_ir::features::operation_settings::BooleanOp::NewBody => Boolean::NewBody,
        cadmpeg_ir::features::operation_settings::BooleanOp::Unresolved => return None,
        cadmpeg_ir::features::operation_settings::BooleanOp::Join => apply(BooleanOp::Join),
        cadmpeg_ir::features::operation_settings::BooleanOp::Cut => apply(BooleanOp::Cut),
        cadmpeg_ir::features::operation_settings::BooleanOp::Intersect => {
            apply(BooleanOp::Intersect)
        }
    })
}

pub(super) fn output(
    op: cadmpeg_ir::features::operation_settings::BooleanOp,
    solid: Option<bool>,
) -> SolidOutput {
    SolidOutput {
        body: solid.map(|value| {
            if value {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }
        }),
        boolean: boolean(op),
    }
}

pub(super) fn linear(
    value: &cadmpeg_ir::features::extents::LinearTermination,
) -> Projected<Limit<Length>> {
    Ok(match value {
        cadmpeg_ir::features::extents::LinearTermination::Blind { length } => Limit::Amount(
            Dimension::Literal(Length::new(length.get()).ok_or("the length is invalid")?),
        ),
        cadmpeg_ir::features::extents::LinearTermination::Unresolved {} => Limit::Unread,
        cadmpeg_ir::features::extents::LinearTermination::ThroughAll {} => Limit::ThroughAll,
        cadmpeg_ir::features::extents::LinearTermination::ToFirst {} => Limit::Next,
        cadmpeg_ir::features::extents::LinearTermination::ThroughNext {} => {
            return Err("the next-material exit has no equivalent first-face limit")
        }
        cadmpeg_ir::features::extents::LinearTermination::ToLast {} => Limit::Last,
        cadmpeg_ir::features::extents::LinearTermination::ToPlane {
            plane: value,
            native,
            source,
        } => Limit::ToPlane(plane(*value, native.as_str(), *source)?),
        cadmpeg_ir::features::extents::LinearTermination::ToFace { face, offset }
            if offset.is_none_or(|value| value.get() == 0.0) =>
        {
            Limit::ToGeometry {
                target: selections::face(face)?,
                offset: offset.map(|value| {
                    cadmpeg_ir::design::options::LimitOffset::Distance(Dimension::Literal(value))
                }),
                extend: None,
                far: None,
            }
        }
        _ => return Err("the linear termination has operands outside the v11 limit contract"),
    })
}

pub(super) fn setting(
    settings: &mut NativeOptions,
    name: cadmpeg_ir::design::names::CodecName,
    value: Option<bool>,
) {
    if let Some(value) = value {
        settings.insert(name, NativeOption::Bool(Dimension::Literal(value)));
    }
}
