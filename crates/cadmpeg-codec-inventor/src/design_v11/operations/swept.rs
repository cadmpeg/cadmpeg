// SPDX-License-Identifier: Apache-2.0
//! Swept operation operands and limits.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, InputReference, InputRole, PlaneValue,
    Relation, Subject,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SolidOutput};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FiniteNonzeroSquaredNormVector3, FinitePoint3};

use crate::feature::operation::{BodyBoolean, PlaneSource};

use super::{selections, Projected};

pub(super) fn direction(
    value: FiniteNonzeroSquaredNormVector3,
) -> Projected<Construction<kinds::Direction>> {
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
    value: FiniteNonzeroSquaredNormVector3,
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
    value: crate::feature::operation::PlaneFrame,
    native: &str,
    source: Option<PlaneSource>,
) -> Projected<Construction<kinds::Plane>> {
    Ok(Construction {
        inputs: vec![reference(selections::selection(vec![selections::named(
            native, None,
        )?])?)],
        mode: source.map(|source| {
            source_mode(match source {
                PlaneSource::WorkPlane => {
                    cadmpeg_core::nonblank_literal!("work_plane")
                }
                PlaneSource::WorkPoint => {
                    cadmpeg_core::nonblank_literal!("work_point")
                }
                PlaneSource::FaceSurface => {
                    cadmpeg_core::nonblank_literal!("face_surface")
                }
            })
        }),
        resolved: Some(PlaneValue {
            origin: value.origin,
            normal: UnitVector3::normalized_nonzero(value.normal.into())
                .ok_or("the plane normal is degenerate")?,
            x_axis: UnitVector3::normalized_nonzero(value.u_axis.into())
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

fn boolean(op: BodyBoolean) -> Boolean {
    let apply = |op| Boolean::Apply {
        op,
        targets: Some(cadmpeg_ir::design::options::Targets::unread(
            cadmpeg_ir::design::selection::Anchor::Input,
        )),
    };
    match op {
        BodyBoolean::NewBody => Boolean::NewBody,
        BodyBoolean::Join => apply(BooleanOp::Join),
        BodyBoolean::Cut => apply(BooleanOp::Cut),
        BodyBoolean::Intersect => apply(BooleanOp::Intersect),
    }
}

pub(super) fn output(op: BodyBoolean, solid: Option<bool>) -> SolidOutput {
    SolidOutput {
        body: solid.map(|value| {
            if value {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }
        }),
        boolean: Some(boolean(op)),
    }
}
