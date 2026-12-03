// SPDX-License-Identifier: Apache-2.0
//! Linear and circular Part Studio patterns.

use super::{
    axis_construction, features, pick, picks, selection, Angle, BTreeMap, Construction, Context,
    Dimension, FeatureOperation, FiniteVector3, Length, NativeOptions, PickTarget, Reading, Source,
    SymmetricMeasure, UnitVector3, Value, FULL_TURN_TOLERANCE_RAD,
};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternMethod, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, InstanceOrientation, LinearLayout, LinearRun, PatternLayout, PatternRun,
    RunSides, Spacing,
};

pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    let seeds = match source.tag("patternType").unwrap_or("PART") {
        "PART" => {
            match source.tag("operationType").unwrap_or("NEW") {
                "NEW" => {},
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
            PatternSeeds::Faces(picks::selected(source, key)?)
        }
        "FEATURE" => {
            let parameter = features::parameter(source.record, "instanceFunction")?;
            let ids = crate::reader::rows(parameter, "featureIds")?;
            let mut selected = Vec::new();
            for id in ids {
                let native = id
                    .as_str()
                    .ok_or("instanceFunction has a non-string feature id")?;
                let id =
                    cadmpeg_ir::features::FeatureId::mint(crate::reader::id("feature", native))
                        .map_err(|_| "instanceFunction has an invalid feature id")?;
                if !context.preceding.contains(id.as_str()) {
                    return Err(
                        "instanceFunction selects a feature outside the preceding timeline".into(),
                    );
                }
                selected.push(pick(PickTarget::FeatureResult(id)));
            }
            source.usage.account(&["instanceFunction"]);
            let method = if source.flag("reapplyFeatures")? {
                return Err(
                    "reapplyFeatures requires an instance evaluation order that is not stated"
                        .into(),
                );
            } else {
                PatternMethod::Identical
            };
            PatternSeeds::Features {
                features: selection(selected)?,
                method: Some(method),
            }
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
        let mut axis = features::load(context.topology, source.ordinal, source.record)?
            .axis(source.record, "axis")?;
        source.usage.account(&["axis"]);
        let mut angle = source.quantity("angle", Angle::new)?;
        if source.flag("oppositeDirection")? {
            angle = Angle::new(-angle.get()).ok_or("pattern angle is not finite")?;
        }
        let equal = if crate::reader::rows(source.record, "parameters")?
            .iter()
            .any(|row| row.get("parameterId").and_then(Value::as_str) == Some("equalSpace"))
        {
            source.flag("equalSpace")?
        } else {
            true
        };
        let count = count(source, "instanceCount")?;
        let centered = source.flag("isCentered")?;
        let spacing = if equal
            && (angle.get().abs() - std::f64::consts::TAU).abs() <= FULL_TURN_TOLERANCE_RAD
        {
            if centered {
                return Err("a centered full-turn pattern has unresolved seed placement".into());
            }
            if angle.get() < 0.0 {
                axis.direction = axis.direction.map(|v| -v);
            }
            Spacing::Fit {
                count: Some(Dimension::Literal(count)),
            }
        } else if equal {
            Spacing::Span {
                count: Some(Dimension::Literal(count)),
                span: Some(Dimension::Literal(angle)),
            }
        } else {
            Spacing::Pitch {
                count: Some(Dimension::Literal(count)),
                pitch: Some(Dimension::Literal(angle)),
            }
        };
        PatternLayout::Circular(CircularLayout {
            axis: axis_construction(&axis)?,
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

fn count(source: &Source<'_>, key: &'static str) -> Reading<u32> {
    source.quantity(key, |n| {
        (n >= 1.0 && n.fract() == 0.0)
            .then(|| cadmpeg_core::convert::truncate_f64_to_u32(n))
            .flatten()
    })
}

fn run<Q>(spacing: Spacing<Q>, centered: bool) -> PatternRun<Q> {
    PatternRun {
        spacing,
        sides: Some(if centered {
            RunSides::Symmetric {
                count: Some(SymmetricMeasure::PerSide),
                extent: Some(SymmetricMeasure::PerSide),
            }
        } else {
            RunSides::One
        }),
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
            "direction",
            "distance",
            "instanceCount",
            "oppositeDirection",
            "isCentered",
        )
    };
    let axis = features::load(context.topology, source.ordinal, source.record)?
        .axis(source.record, direction)?;
    source.usage.account(&[direction]);
    let mut vector = axis.direction;
    if source.flag(opposite)? {
        vector = vector.map(|v| -v);
    }
    let resolved = FiniteVector3::new(vector.into())
        .and_then(UnitVector3::normalized_nonzero)
        .ok_or("pattern direction is degenerate")?;
    let direction = Construction {
        inputs: picks::support(source, direction)?,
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
                count: Some(Dimension::Literal(count)),
                pitch: Some(Dimension::Literal(pitch)),
            },
            source.flag(centered)?,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_run_counts_each_side() {
        let run = run::<Length>(
            Spacing::Pitch {
                count: Some(Dimension::Literal(3)),
                pitch: Some(Dimension::Literal(Length::new(8.0).unwrap())),
            },
            true,
        );
        assert!(matches!(
            run.sides,
            Some(RunSides::Symmetric {
                count: Some(SymmetricMeasure::PerSide),
                extent: Some(SymmetricMeasure::PerSide),
            })
        ));
        assert!(run.seed.is_none());
    }
}
