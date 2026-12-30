// SPDX-License-Identifier: Apache-2.0
//! In-place face offsets and rigid face motion.

use super::{
    axis_construction, features, picks, signed_angle, signed_length, Construction, Context,
    FeatureOperation, Reading, Source,
};
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};

pub(super) fn move_face(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<FeatureOperation> {
    if source.tag("outputType").unwrap_or("MOVE") != "MOVE" {
        return Err("outputType CREATE makes new surfaces rather than moving input faces".into());
    }
    source.tag("moveFaceType");
    if !source.quantity_active("angle") && source.tag("limitType").unwrap_or("BLIND") != "BLIND" {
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
    if source.quantity_active("offsetDistance") {
        let distance = signed_length(
            source,
            "offsetDistance",
            source.owned_parameter("OffsetDistance"),
            reverse,
        )?;
        source
            .usage
            .account(&["direction", "axis", "translationDistance", "angle"]);
        return Ok(FeatureOperation::Offset(Box::new(Offset {
            sets: vec![OffsetSet {
                distance: Some(distance),
                ..OffsetSet::new(faces)
            }],
            native_options: source.unread(),
            ..Offset::new(OffsetResult::Move {})
        })));
    }
    let key = if source.quantity_active("translationDistance") {
        "direction"
    } else if source.quantity_active("angle") {
        "axis"
    } else {
        return Err("moveFaceType does not name OFFSET, TRANSLATE, or ROTATE".into());
    };
    let axis = features::load(context.topology, source.ordinal, source.record)?
        .axis(source.record, key)?;
    let step = if source.quantity_active("angle") {
        source.usage.account(&[
            "direction",
            "translationDistance",
            "offsetDistance",
            "limitType",
        ]);
        TransformStep::Rotate {
            axis: axis_construction(&axis)?,
            angle: Some(signed_angle(
                source,
                "angle",
                source.owned_parameter("Angle"),
                reverse,
            )?),
        }
    } else {
        source.usage.account(&["axis", "angle", "offsetDistance"]);
        TransformStep::Translate {
            direction: Construction::new(
                Vec::new(),
                axis_construction(&axis)?.resolved.map(|a| a.direction),
            ),
            distance: Some(signed_length(
                source,
                "translationDistance",
                source.owned_parameter("TranslationDistance"),
                reverse,
            )?),
        }
    };
    source.usage.account(&[key]);
    Ok(FeatureOperation::MoveFaces(Box::new(MoveFaces {
        native_options: source.unread(),
        ..MoveFaces::new(
            faces,
            Transformation {
                steps: vec![step],
                ..Transformation::new()
            },
        )
    })))
}
