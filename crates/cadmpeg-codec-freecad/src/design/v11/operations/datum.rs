// SPDX-License-Identifier: Apache-2.0
//! Datums stated from the records their properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    ConstructionKind, InputRole, PlaneValue, Relation, Subject,
};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Picked, PrincipalEntity};
use cadmpeg_ir::units::FinitePoint3;

use crate::design::datum::{ReadDatum, ReadElement};
use crate::loss::FreecadLossCode;

use super::super::sketches::{attachment, leading_offset, Attached};
use super::{
    kinds, unread, AxisValue, Construction, ConstructionInput, Dimension, FeatureOperation,
    FrameValue, InputReference, LossNote, NativeOption, PickTarget, Picks, Stating, UnitVector3,
};

pub(super) fn state(
    read: &ReadDatum,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut source_settings = NativeOptions::new();
    let mut frame = attachment(
        stating.context.scope,
        stating.context.targets,
        &Attached {
            feature: stating.feature,
            object: Some(stating.object),
            label: format!("feature {}", stating.feature),
            sketch: false,
            frame_datum: read.element == ReadElement::Frame,
            frame: None,
        },
        &mut source_settings,
        losses,
    );
    if restates_principal(&frame) {
        for input in &mut frame.inputs {
            input.role = None;
        }
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "feature {} is a datum with no offset on a principal entity, which it would restate; \
             its support input has no role",
            stating.feature
        )));
    }
    let origin = FinitePoint3::new(read.origin);
    let axis = UnitVector3::normalized;
    let element = match read.element {
        ReadElement::Plane => {
            roles_of_a_plane(&mut frame, stating, losses);
            leading_offset(&mut frame, stating.context.targets);
            let resolved = origin.zip(axis(read.z_axis)).zip(axis(read.x_axis));
            DatumElement::Plane(of_kind(
                frame,
                resolved.map(|((origin, normal), x_axis)| PlaneValue {
                    origin,
                    normal,
                    x_axis,
                }),
                stating,
            ))
        }
        ReadElement::Line => {
            if stating
                .context
                .scope
                .source
                .property(stating.object, "MapMode")
                .and_then(crate::attachment::map_mode_name)
                != Some("TwoPointLine")
            {
                no_roles(&mut frame, stating, losses);
            }
            let resolved = origin.zip(axis(read.z_axis));
            DatumElement::Axis(of_kind(
                frame,
                resolved.map(|(origin, direction)| AxisValue { origin, direction }),
                stating,
            ))
        }
        ReadElement::Point => {
            no_roles(&mut frame, stating, losses);
            DatumElement::Points(vec![of_kind(frame, origin, stating)])
        }
        ReadElement::Frame => {
            leading_offset(&mut frame, stating.context.targets);
            let axes = axis(read.x_axis)
                .zip(axis(read.y_axis))
                .zip(axis(read.z_axis));
            let resolved = origin
                .zip(axes)
                .map(|(origin, ((x_axis, y_axis), z_axis))| FrameValue {
                    origin,
                    x_axis,
                    y_axis,
                    z_axis,
                });
            DatumElement::Frame(of_kind(frame, resolved, stating))
        }
    };
    for (key, size) in [
        (cadmpeg_ir::codec_name!("fcstd:Length"), read.length),
        (cadmpeg_ir::codec_name!("fcstd:Width"), read.width),
    ] {
        if let Some(size) = size {
            let name = key.as_str().trim_start_matches("fcstd:").to_owned();
            let size = stating.dimension(&name, size, size.get());
            source_settings.insert(key, NativeOption::Length(size));
        }
    }
    if let Some(mode) = read.resize_mode.and_then(|mode| i64::try_from(mode).ok()) {
        source_settings.insert(
            cadmpeg_ir::codec_name!("fcstd:ResizeMode"),
            NativeOption::Integer(Dimension::Literal(mode)),
        );
    }
    let operation = FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options: NativeOptions::new(),
        source_settings,
    }));
    (operation, false)
}

pub(super) fn of_kind<K: ConstructionKind>(
    frame: Construction<kinds::Frame>,
    resolved: Option<K::Value>,
    stating: &Stating<'_>,
) -> Construction<K> {
    let mut inputs = frame.inputs;
    if inputs.is_empty() && frame.after.is_empty() && resolved.is_none() {
        inputs.push(ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(unread(None, &stating.anchor))),
            value: None,
            reversed: None,
        });
    }
    Construction {
        inputs,
        after: frame.after,
        solution: frame.solution,
        mode: frame.mode,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

/// Whether a datum is one principal axis or plane with no later step. Every other
/// pick of that entity would have to name the datum.
fn restates_principal(frame: &Construction<kinds::Frame>) -> bool {
    let [input] = frame.inputs.as_slice() else {
        return false;
    };
    let whole = InputRole {
        subject: Subject::Whole,
        relation: Relation::Coincident,
    };
    if !frame.after.is_empty() || input.role != Some(whole) {
        return false;
    }
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return false;
    };
    let Picks::Named(picks) = &selection.picks else {
        return false;
    };
    let [Picked {
        target: PickTarget::Principal { entity, .. },
        ..
    }] = picks.as_slice()
    else {
        return false;
    };
    matches!(
        entity,
        PrincipalEntity::XAxis
            | PrincipalEntity::YAxis
            | PrincipalEntity::ZAxis
            | PrincipalEntity::XyPlane
            | PrincipalEntity::XzPlane
            | PrincipalEntity::YzPlane
    )
}

fn no_roles(
    frame: &mut Construction<kinds::Frame>,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) {
    let roles = frame
        .inputs
        .iter_mut()
        .filter_map(|input| input.role.take())
        .count();
    if roles > 0 {
        stating.note(&["attachment mode"], losses);
    }
}

fn roles_of_a_plane(
    frame: &mut Construction<kinds::Frame>,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) {
    let mut dropped = false;
    for input in &mut frame.inputs {
        let Some(InputReference::Picks(selection)) = &input.reference else {
            continue;
        };
        let Picks::Named(picks) = &selection.picks else {
            continue;
        };
        if picks.as_slice().iter().any(|pick| {
            matches!(
                &pick.target,
                PickTarget::Datum { feature, .. } if stating.context.is_frame(feature)
            )
        }) {
            dropped |= input.role.take().is_some();
        }
    }
    if dropped {
        stating.note(&["attachment mode"], losses);
    }
}
