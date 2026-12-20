// SPDX-License-Identifier: Apache-2.0
//! Linear and circular Part Studio patterns.

use super::{
    axis_construction, bound, features, pick, picks, selection, Angle, BTreeMap, Construction,
    Context, FeatureOperation, FiniteVector3, Length, NativeOptions, PickTarget, Reading, Source,
    UnitVector3, Value, FULL_TURN_TOLERANCE_RAD,
};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternMethod, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, InstanceOrientation, LinearLayout, LinearRun, PatternLayout, PatternRun,
    RunSides, Spacing,
};

pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let seeds = match source
        .tag("patternType")
        .ok_or_else(|| super::Refusal::form("patternType is absent"))?
    {
        "PART" => {
            match source.tag("operationType").ok_or_else(|| super::Refusal::form("operationType is absent"))? {
                "NEW" => {},
                "ADD" if source.kind() == Some("circularPattern") && empty_merge_scope(source) => {
                    source.usage.account(&["defaultScope", "booleanScope"]);
                }
                "ADD" => return Err("PART ADD requires a merge scope that PatternSeeds::Bodies cannot state".into()),
                "REMOVE" => return Err("PART REMOVE requires a cut that PatternSeeds::Bodies cannot state".into()),
                "INTERSECT" => return Err("PART INTERSECT requires an intersection that PatternSeeds::Bodies cannot state".into()),
                _ => return Err("unknown part pattern operationType".into()),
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
            if source.kind() == Some("circularPattern")
                && crate::reader::rows(source.record, "parameters")?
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
            first,
            second,
            seed_only: None,
        })
    } else {
        let axis = features::load(context.topology, source.ordinal, source.record)?
            .axis(source.record, "axis")?;
        source.usage.account(&["axis"]);
        let angle = source.quantity("angle", Angle::new)?;
        features::parameter(source.record, "equalSpace")
            .map_err(|_| super::Refusal::form("equalSpace is absent"))?;
        let equal = source.flag("equalSpace")?;
        let count = count(source, "instanceCount")?;
        let centered = source.flag("isCentered")?;
        if centered {
            return Err(super::Refusal::form(
                "centered pattern count and extent are unresolved",
            ));
        }
        let spacing = if equal
            && (angle.get().abs() - std::f64::consts::TAU).abs() <= FULL_TURN_TOLERANCE_RAD
        {
            Spacing::Fit {
                count: Some(bound(context.owned(source, "Count"), count)),
            }
        } else if equal {
            Spacing::Span {
                count: Some(bound(context.owned(source, "Count"), count)),
                span: Some(bound(context.owned(source, "Angle"), angle)),
            }
        } else {
            Spacing::Pitch {
                count: Some(bound(context.owned(source, "Count"), count)),
                pitch: Some(bound(context.owned(source, "Angle"), angle)),
            }
        };
        PatternLayout::Circular(CircularLayout {
            axis: {
                let mut construction = axis_construction(&axis)?;
                construction.inputs = inputs(source, "axis", "oppositeDirection")?;
                construction
            },
            angular: run(spacing, centered),
            radial: None,
            orientation: Some(InstanceOrientation::Follow),
        })
    };
    Ok(FeatureOperation::Pattern(Box::new(Pattern {
        seeds,
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

/// Whether the feature states that no body is in its merge scope, so that an
/// ADD merges nothing and the instances stay separate bodies.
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

fn run<Q>(spacing: Spacing<Q>, _centered: bool) -> PatternRun<Q> {
    PatternRun {
        spacing,
        sides: Some(RunSides::One),
        seed: None,
        increments: Vec::new(),
    }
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
    let axis = features::load(context.topology, source.ordinal, source.record)?
        .axis(source.record, direction)
        .map_err(|refusal| {
            super::Refusal::new(
                refusal.cause,
                format!(
                    "{direction} pick does not resolve to a direction: {}",
                    refusal.reason
                ),
            )
        })?;
    source.usage.account(&[direction]);
    let resolved = FiniteVector3::new(axis.direction.into())
        .and_then(UnitVector3::normalized_nonzero)
        .ok_or("pattern direction is degenerate")?;
    let inputs = inputs(source, direction, opposite)?;
    if source.flag(centered)? {
        return Err(super::Refusal::form(
            "centered pattern count and extent are unresolved",
        ));
    }
    let direction = Construction {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(resolved),
        resolved_in: BTreeMap::new(),
    };
    let pitch = source.quantity(distance, Length::new)?;
    let count = count(source, instances)?;
    Ok(LinearRun {
        direction,
        run: run(
            Spacing::Pitch {
                count: Some(bound(
                    context.owned(source, if second { "SecondCount" } else { "Count" }),
                    count,
                )),
                pitch: Some(bound(
                    context.owned(source, if second { "SecondDistance" } else { "Distance" }),
                    pitch,
                )),
            },
            source.flag(centered)?,
        ),
    })
}

fn inputs(
    source: &Source<'_>,
    key: &'static str,
    opposite: &'static str,
) -> Reading<Vec<super::ConstructionInput>> {
    Ok(vec![super::ConstructionInput {
        role: None,
        reference: Some(super::InputReference::Picks(picks::selected(source, key)?)),
        value: None,
        reversed: Some(source.flag(opposite)?),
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
        selected.push(pick(PickTarget::FeatureResult(id)));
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
