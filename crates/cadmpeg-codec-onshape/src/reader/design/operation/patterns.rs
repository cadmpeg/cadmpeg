// SPDX-License-Identifier: Apache-2.0
//! Linear and circular Part Studio patterns.

use super::{
    axis_construction, bound, features, kinds, picks, selection, Angle, Construction, Context,
    Dimension, FeatureOperation, FiniteVector3, Length, PickTarget, Reading, Source, UnitVector3,
    Value,
};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternMethod, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, InstanceOrientation, LinearLayout, LinearRun, PatternLayout, PatternRun,
    RunSides, Spacing,
};
use cadmpeg_ir::design::selection::Picked;

pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let seeds = match source
        .tag("patternType")
        .ok_or_else(|| absent("patternType"))?
    {
        "PART" => {
            use cadmpeg_ir::design::options::BooleanOp;
            source
                .tag("operationType")
                .ok_or_else(|| absent("operationType"))?;
            match features::operation(source.record)? {
                None => {}
                Some(BooleanOp::Join) if empty_merge_scope(source) => {
                    source.usage.account(&["defaultScope", "booleanScope"]);
                }
                Some(op) => return Err(match op {
                    BooleanOp::Join => "PART ADD requires a merge scope that PatternSeeds::Bodies cannot state",
                    BooleanOp::Cut => "PART REMOVE requires a cut that PatternSeeds::Bodies cannot state",
                    BooleanOp::Intersect => "PART INTERSECT requires an intersection that PatternSeeds::Bodies cannot state",
                    _ => "unknown part pattern operationType",
                }.into()),
            }
            PatternSeeds::Bodies {
                bodies: picks::selected(source, "entities")?,
                join: Some(false),
            }
        }
        "FACE" => {
            let key = if crate::reader::rows(source.record, "parameters")?
                .iter()
                .any(|row| row.get("parameterId").and_then(Value::as_str) == Some("faces"))
            {
                "faces"
            } else {
                "entities"
            };
            PatternSeeds::Faces(picks::selected_in(
                source,
                key,
                context.state(source).as_deref(),
            )?)
        }
        "FEATURE" => {
            let seeds = feature_seeds(source, context)?;
            if crate::reader::rows(source.record, "parameters")?
                .iter()
                .any(|row| {
                    row.get("parameterId").and_then(Value::as_str) == Some("fullFeaturePattern")
                })
                && source.peek_flag("fullFeaturePattern")?
            {
                source.usage.account(&["fullFeaturePattern"]);
            }
            seeds
        }
        _ => return Err("unknown patternType".into()),
    };
    let layout = if source.kind() == Some("linearPattern") {
        let first = linear(source, context, false)?;
        let second = if source.flag("hasSecondDir")? {
            Some(linear(source, context, true)?)
        } else {
            None
        };
        PatternLayout::Linear(LinearLayout {
            seed_only: second.as_ref().map(|_| Dimension::Literal(false)),
            second,
            ..LinearLayout::new(first)
        })
    } else {
        let axis = features::load(context.topology, source.ordinal, source.record)?
            .axis(source.record, "axis")?;
        source.usage.account(&["axis"]);
        let angle = source.quantity("angle", Angle::new)?;
        let equal = source.required_flag("equalSpace")?;
        let count = count(source, "instanceCount")?;
        if source.flag("isCentered")? {
            return Err(super::Refusal::new(
                super::Cause::CenteredPattern,
                "centered pattern count and extent are unresolved",
            ));
        }
        let count = Some(bound(source.owned_parameter("Count"), count));
        let angle = Some(bound(source.owned_parameter("Angle"), angle));
        let spacing = if equal {
            Spacing::Span { count, span: angle }
        } else {
            Spacing::Pitch {
                count,
                pitch: angle,
            }
        };
        let mut axis = axis_construction(&axis)?;
        axis.inputs = inputs(source, "axis")?;
        if source.flag("oppositeDirection")? {
            axis = axis.flipped(Dimension::Literal(true));
        }
        PatternLayout::Circular(CircularLayout {
            orientation: Some(InstanceOrientation::Follow),
            ..CircularLayout::new(axis, PatternRun::new(spacing, Some(RunSides::One)))
        })
    };
    Ok(FeatureOperation::Pattern(Box::new(Pattern::new(
        seeds,
        layout,
        PatternInstances::Implicit(Vec::new()),
    ))))
}

fn absent(key: &str) -> super::Refusal {
    super::Refusal::new(super::Cause::Absent, format!("{key} is absent"))
}

fn empty_merge_scope(source: &Source<'_>) -> bool {
    features::parameter(source.record, "defaultScope")
        .is_ok_and(|row| row.get("value").and_then(Value::as_bool) == Some(false))
        && features::parameter(source.record, "booleanScope").is_ok_and(|row| {
            row.get("queries")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        })
}

fn count(source: &Source<'_>, key: &'static str) -> Reading<u32> {
    source.quantity(key, |n| {
        (n >= 1.0 && n.fract() == 0.0)
            .then(|| cadmpeg_core::convert::truncate_f64_to_u32(n))
            .flatten()
    })
}

fn linear(source: &Source<'_>, context: &Context<'_, '_>, second: bool) -> Reading<LinearRun> {
    let (direction, distance, instances, opposite, centered) = if second {
        (
            "directionTwo",
            "distanceTwo",
            "instanceCountTwo",
            "oppositeDirectionTwo",
            "isCenteredTwo",
        )
    } else {
        (
            if crate::reader::rows(source.record, "parameters")?
                .iter()
                .any(|row| row.get("parameterId").and_then(Value::as_str) == Some("directionOne"))
            {
                "directionOne"
            } else {
                "direction"
            },
            "distance",
            "instanceCount",
            "oppositeDirection",
            "isCentered",
        )
    };
    let resolved = linear_direction(source, context, direction)?;
    source.usage.account(&[direction]);
    let mut direction =
        Construction::<kinds::Direction>::new(inputs(source, direction)?, Some(resolved));
    if source.flag(opposite)? {
        direction = direction.flipped(Dimension::Literal(true));
    }
    if source.flag(centered)? {
        return Err(super::Refusal::new(
            super::Cause::CenteredPattern,
            "centered pattern count and extent are unresolved",
        ));
    }
    let pitch = source.quantity(distance, Length::new)?;
    let count = count(source, instances)?;
    Ok(LinearRun {
        direction,
        run: PatternRun::new(
            Spacing::Pitch {
                count: Some(bound(
                    source.owned_parameter(if second { "SecondCount" } else { "Count" }),
                    count,
                )),
                pitch: Some(bound(
                    source.owned_parameter(if second { "SecondDistance" } else { "Distance" }),
                    pitch,
                )),
            },
            Some(RunSides::One),
        ),
    })
}

fn linear_direction(
    source: &Source<'_>,
    context: &Context<'_, '_>,
    key: &'static str,
) -> Reading<UnitVector3> {
    let plane = crate::reader::sketch::plane_frame(
        features::queries(source.record, key)?,
        &|_| Err("pattern plane face has no resolved normal".into()),
        &|id| context.earlier_plane(source, id),
    );
    let direction = if let Ok(plane) = plane {
        plane.normal
    } else {
        features::load(context.topology, source.ordinal, source.record)?
            .axis(source.record, key)
            .map_err(|refusal| {
                super::Refusal::new(
                    refusal.cause,
                    format!(
                        "{key} pick does not resolve to a direction: {}",
                        refusal.reason
                    ),
                )
            })?
            .direction
    };
    FiniteVector3::new(direction.into())
        .and_then(UnitVector3::normalized_nonzero)
        .ok_or_else(|| "pattern direction is degenerate".into())
}

fn inputs(source: &Source<'_>, key: &'static str) -> Reading<Vec<super::ConstructionInput>> {
    Ok(vec![super::ConstructionInput {
        reference: Some(super::InputReference::Picks(picks::selected(source, key)?)),
        ..super::ConstructionInput::new()
    }])
}

pub(super) fn feature_seeds(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<PatternSeeds> {
    let parameter = features::parameter(source.record, "instanceFunction")?;
    let ids = crate::reader::rows(parameter, "featureIds")?;
    let mut selected = Vec::new();
    for id in ids {
        let native = id
            .as_str()
            .ok_or("instanceFunction has a non-string feature id")?;
        let id = cadmpeg_ir::design::ids::FeatureId::mint(crate::reader::id("feature", native))
            .map_err(|_| "instanceFunction has an invalid feature id")?;
        if !context.seeds.contains(id.as_str()) {
            return Err(format!(
                "instanceFunction seed {native} is outside the preceding timeline"
            )
            .into());
        }
        selected.push(Picked::new(PickTarget::FeatureResult(id)));
    }
    source.usage.account(&["instanceFunction"]);
    let method = if source.flag("reapplyFeatures")? {
        return Err(
            "reapplyFeatures requires an instance evaluation order that is not stated".into(),
        );
    } else {
        PatternMethod::Identical
    };
    Ok(PatternSeeds::Features {
        features: selection(selected)?,
        method: Some(method),
    })
}
