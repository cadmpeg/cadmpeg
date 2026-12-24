// SPDX-License-Identifier: Apache-2.0
//! Sheet operations and retained surface controls.
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::ops::surface::{Extend, ExtendLimit, ExtendMethod};
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOptions, SheetOutput, Solidify, Targets,
};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::scalar::Length;

use super::{bound, picks, signed, targets, Context, Fallback, Source};
use crate::loss::OnshapeLossCode;
use crate::reader::features;
use crate::reader::refusal::Reading;

pub(super) fn boolean(source: &Source<'_>) -> Reading<Boolean> {
    match source.tag("surfaceOperationType") {
        Some("NEW") => {
            source
                .usage
                .account(&["defaultSurfaceScope", "booleanSurfaceScope"]);
            Ok(Boolean::NewBody)
        }
        Some("ADD") => {
            flag(source, "defaultSurfaceScope")?;
            Ok(Boolean::Apply {
                op: BooleanOp::Sew,
                targets: Some(targets(
                    source,
                    "defaultSurfaceScope",
                    "booleanSurfaceScope",
                )?),
            })
        }
        _ => Err("surfaceOperationType is outside NEW and ADD".into()),
    }
}

fn output(boolean: Boolean) -> SheetOutput {
    SheetOutput {
        solid: Some(Solidify::Sheet),
        boolean: Some(boolean),
    }
}

pub(super) fn offset(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let reversed = flag(source, "oppositeDirection")?;
    let distance = signed(
        source,
        "offset",
        context.owned(source, "OffsetDistance"),
        || {
            source.quantity_value("offset", |value| {
                Length::new(if reversed { -value } else { value })
            })
        },
        reversed,
    )?;
    Ok(FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            faces: picks::selected_in(
                source,
                "surfacesAndFaces",
                context.state(source).as_deref(),
            )?,
            distance: Some(distance),
        }],
        result: OffsetResult::Copy(output(Boolean::NewBody)),
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

pub(super) fn extend(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    if flag(source, "oppositeDirection")? || flag(source, "maintainCurvature")? {
        return Err(
            "extension reversal or curvature continuation has no admitted sheet extension form"
                .into(),
        );
    }
    if source.tag("endCondition") != Some("BLIND") {
        return Err("extension target and target offset have no admitted limit form".into());
    }
    source.usage.account(&[
        "targetPart",
        "targetFace",
        "targetVertex",
        "hasOffset",
        "offset",
        "offsetOppositeDirection",
    ]);
    let distance = source.quantity("extendDistance", Length::new)?;
    if distance.get() <= 0.0 {
        return Err("extendDistance must be positive".into());
    }
    let tangent = flag(source, "tangentPropagation")?;
    let ids = picks::references(source, "entities")?;
    let seeds = picks::edge_picks(source, "entities", &ids, None)?;
    Ok(FeatureOperation::Extend(Box::new(Extend {
        edges: picks::blend(seeds, tangent, Vec::new())?,
        limit: Some(ExtendLimit::Distance(bound(
            context.owned(source, "ExtendDistance"),
            distance,
        ))),
        method: Some(ExtendMethod::Tangent),
        output: Some(output(Boolean::Apply {
            op: BooleanOp::Sew,
            targets: Some(Targets::unread(Anchor::Input)),
        })),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

fn flag(source: &Source<'_>, key: &'static str) -> Reading<bool> {
    let value = features::required_boolean(source.record, key)?;
    source.usage.account(&[key]);
    Ok(value)
}

pub(super) fn native(source: &Source<'_>) -> Fallback {
    let reason = match source.kind() {
        Some("fill") => "fill edge groups do not state boundary traversal and support-side conditions",
        Some("boundarySurface") => "the two boundary profile arrays have no admitted CADIR surface network form",
        _ => "ruled surface station frames, corner treatment and vertex overrides have no admitted line-section form",
    };
    let code = match source.kind() {
        Some("fill") => OnshapeLossCode::FillBoundaryUnresolved,
        Some("boundarySurface") => OnshapeLossCode::BoundaryNetworkUnsupported,
        _ => OnshapeLossCode::RuledFrameUnsupported,
    };
    Fallback {
        operation: super::family_operation(source, source.kind().and_then(super::family)),
        refusal: Some(Box::new((reason.into(), code))),
    }
}
