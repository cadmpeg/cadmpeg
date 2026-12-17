// SPDX-License-Identifier: Apache-2.0
//! In-place face offsets and rigid face motion.

use super::{
    axis_construction, features, picks, signed, Angle, Construction, Context, FeatureOperation,
    Length, NativeOptions, Reading, Source,
};
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use std::collections::BTreeMap;

pub(super) fn move_face(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<FeatureOperation> {
    if source.tag("outputType").unwrap_or("MOVE") != "MOVE" {
        return Err("outputType CREATE makes new surfaces rather than moving input faces".into());
    }
    let mode = source.tag("moveFaceType").unwrap_or("OFFSET");
    if mode != "ROTATE" && source.tag("limitType").unwrap_or("BLIND") != "BLIND" {
        return Err("limitType UP_TO_ENTITY needs a face-motion limit absent from CADIR".into());
    }
    let reverse = if features::parameter(source.record, "oppositeDirection").is_ok() {
        source.flag("oppositeDirection")?
    } else {
        false
    };
    let faces = picks::selected_in(source, "moveFaces", context.state(source).as_deref())?;
    source.usage.account(&[
        "surfacesAndFaces",
        "limitEntity",
        "limitQuery",
        "hasOffset",
        "offset",
        "oppositeOffsetDirection",
    ]);
    if mode == "OFFSET" {
        let distance = signed(
            source,
            "offsetDistance",
            context.owned(source, "OffsetDistance"),
            || source.quantity_value("offsetDistance", |v| Length::new(signed_value(v, reverse))),
            reverse,
        )?;
        source
            .usage
            .account(&["direction", "axis", "translationDistance", "angle"]);
        return Ok(FeatureOperation::Offset(Box::new(Offset {
            sets: vec![OffsetSet {
                faces,
                distance: Some(distance),
            }],
            result: OffsetResult::Move {},
            join: None,
            face_meeting: None,
            native_options: source.unread(),
            source_settings: NativeOptions::new(),
        })));
    }
    let key = match mode {
        "TRANSLATE" => "direction",
        "ROTATE" => "axis",
        _ => return Err("moveFaceType does not name OFFSET, TRANSLATE, or ROTATE".into()),
    };
    let axis = features::load(context.topology, source.ordinal, source.record)?
        .axis(source.record, key)?;
    let step = if mode == "ROTATE" {
        source.usage.account(&[
            "direction",
            "translationDistance",
            "offsetDistance",
            "limitType",
        ]);
        TransformStep::Rotate {
            axis: axis_construction(&axis)?,
            angle: Some(signed(
                source,
                "angle",
                context.owned(source, "Angle"),
                || source.quantity_value("angle", |v| Angle::new(signed_value(v, reverse))),
                reverse,
            )?),
        }
    } else {
        source.usage.account(&["axis", "angle", "offsetDistance"]);
        TransformStep::Translate {
            direction: Construction {
                resolved: axis_construction(&axis)?.resolved.map(|a| a.direction),
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: BTreeMap::new(),
            },
            distance: Some(signed(
                source,
                "translationDistance",
                context.owned(source, "TranslationDistance"),
                || {
                    source.quantity_value("translationDistance", |v| {
                        Length::new(signed_value(v, reverse))
                    })
                },
                reverse,
            )?),
        }
    };
    source.usage.account(&[key]);
    Ok(FeatureOperation::MoveFaces(Box::new(MoveFaces {
        faces,
        transformation: Transformation {
            steps: vec![step],
            resolved: None,
        },
        native_options: source.unread(),
        source_settings: NativeOptions::new(),
    })))
}

fn signed_value(value: f64, reverse: bool) -> f64 {
    if reverse {
        -value
    } else {
        value
    }
}
