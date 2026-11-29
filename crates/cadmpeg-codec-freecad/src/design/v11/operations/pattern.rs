// SPDX-License-Identifier: Apache-2.0
//! Typed patterns projected from decoded `FreeCAD` operations.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    dimension, kinds, unread, Anchor, AxisValue, Construction, ConstructionInput, Context,
    Dimension, Feature, FeatureOperation, FreecadLossCode, InputReference, Length, LossNote,
    OldOperation, PickTarget, Picked, UnitVector3,
};
use cadmpeg_ir::design::ops::shared::{PatternRun, Spacing};
use cadmpeg_ir::design::selection::{Members, Picks, Selection};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::scalar::Angle;

fn run<Q>(spacing: Spacing<Q>) -> PatternRun<Q> {
    PatternRun {
        spacing,
        sides: None,
        seed: None,
        increments: Vec::new(),
    }
}

pub(super) fn project(
    feature: &Feature,
    value: &OldOperation,
    context: &Context<'_>,
    ordered: bool,
    losses: &mut Vec<LossNote>,
) -> Option<FeatureOperation> {
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::features::patterns::PatternSeed;
    let OldOperation::Pattern { seeds, pattern } = value else {
        return None;
    };
    let anchor = if ordered {
        Anchor::Input
    } else {
        Anchor::Current
    };
    let mut seen = BTreeSet::new();
    let mut picks = Vec::new();
    for seed in seeds {
        let PatternSeed::Feature(id) = seed else {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: pattern seed has no complete design projection",
                feature.id
            )));
            return None;
        };
        if !context.stated_features.contains(id) || !seen.insert(id.clone()) {
            losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                "{}: pattern seed has no complete design projection",
                feature.id
            )));
            return None;
        }
        picks.push(Picked {
            target: PickTarget::FeatureResult(id.clone()),
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
        });
    }
    if picks.is_empty() {
        losses.push(
            FreecadLossCode::FeatureOperandNotTransferred
                .note(format!("{}: pattern seeds are unresolved", feature.id)),
        );
        return None;
    }
    let first_seed = picks[0].clone();
    let features = Selection {
        at: anchor.clone(),
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    };
    let mut dropped = Vec::new();
    let layout = pattern_layout(
        pattern.definition(),
        feature,
        context,
        "",
        &anchor,
        &first_seed,
        &mut dropped,
    )?;
    for item in dropped {
        losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
            "{}: {item} has no complete design projection",
            feature.id
        )));
    }
    Some(FeatureOperation::Pattern(Box::new(Pattern {
        seeds: PatternSeeds::Features {
            features,
            method: None,
        },
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

fn pattern_layout<C: cadmpeg_ir::features::patterns::CompositeStages>(
    value: &cadmpeg_ir::features::patterns::PatternTransform<C>,
    feature: &Feature,
    context: &Context<'_>,
    suffix: &str,
    anchor: &Anchor,
    first_seed: &Picked,
    dropped: &mut Vec<&'static str>,
) -> Option<cadmpeg_ir::design::ops::shared::PatternLayout> {
    use cadmpeg_ir::design::ops::shared::{
        CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, Locus,
        MirrorLayout, PatternLayout, ScaleLayout,
    };
    use cadmpeg_ir::features::patterns::{PatternScaleCenter, PatternTransform as Old};
    let property = |name: &str| {
        feature
            .native_ref
            .as_deref()
            .and_then(|owner| context.source.property(owner, &format!("{name}{suffix}")))
    };
    let mode = property("Mode")
        .and_then(|p| p.values().iter().find(|v| v.tag == "Integer"))
        .and_then(|v| v.attributes.get("value"))
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    let bind = feature.source_tag.as_deref() != Some("PartDesign::MultiTransform");
    let direction = |v: Option<cadmpeg_ir::features::geometry::FeatureDirection3>| Construction::<
        kinds::Direction,
    > {
        inputs: if v.is_none() {
            vec![ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(unread(
                    feature
                        .native_ref
                        .as_deref()
                        .and_then(|owner| {
                            context
                                .source
                                .property(owner, &format!("Direction{suffix}"))
                        })
                        .map(|p| p.id.as_str()),
                    anchor,
                ))),
                value: None,
                reversed: None,
            }]
        } else {
            Vec::new()
        },
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: v.and_then(|v| UnitVector3::normalized_nonzero(v.into())),
        resolved_in: BTreeMap::new(),
    };
    let axis = |origin, vector: cadmpeg_ir::features::geometry::FeatureDirection3| {
        Some(Construction::<kinds::Axis> {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(AxisValue {
                origin,
                direction: UnitVector3::normalized_nonzero(vector.into())?,
            }),
            resolved_in: BTreeMap::new(),
        })
    };
    match value {
        Old::Linear {
            direction: d,
            spacing,
            count,
            second,
            omitted_instances,
            symmetric,
        } => {
            if !omitted_instances.is_empty() || second.is_some() || *symmetric {
                return None;
            }
            if d.is_none() {
                dropped.push("pattern direction");
            }
            let count_value = if bind {
                dimension(
                    feature,
                    context.parameters,
                    &format!("Occurrences{suffix}"),
                    *count,
                    f64::from(*count),
                )
            } else {
                Dimension::Literal(*count)
            };
            let total = Length::new(spacing.get() * f64::from(count.saturating_sub(1)))?;
            let total = dimension(
                feature,
                context.parameters,
                &format!("Length{suffix}"),
                total,
                total.get(),
            );
            let spacing =
                if bind && mode == 0 && *count > 1 && matches!(total, Dimension::Parameter(_)) {
                    Spacing::Span {
                        count: count_value,
                        span: total,
                    }
                } else {
                    let pitch: Length = (*spacing).into();
                    let offset = dimension(
                        feature,
                        context.parameters,
                        &format!("Offset{suffix}"),
                        pitch,
                        pitch.get(),
                    );
                    if bind
                        && mode == 1
                        && (property("Spacings").is_some() || property("SpacingPattern").is_some())
                        && matches!(offset, Dimension::Parameter(_))
                    {
                        dropped.push("pattern spacing parameter relationship");
                    }
                    Spacing::Pitch {
                        count: count_value,
                        pitch: if bind
                            && mode == 1
                            && property("Spacings").is_none()
                            && property("SpacingPattern").is_none()
                        {
                            offset
                        } else {
                            Dimension::Literal(pitch)
                        },
                    }
                };
            let first = LinearRun {
                direction: direction(*d),
                run: run(spacing),
            };
            Some(PatternLayout::Linear(LinearLayout {
                first,
                second: None,
                seed_only: None,
            }))
        }
        Old::LinearOffsets {
            direction: d,
            offsets,
        } => {
            if d.is_none() {
                dropped.push("pattern direction");
            }
            let intervals = offsets
                .windows(2)
                .map(|pair| Length::new(pair[1].get() - pair[0].get()).map(Dimension::Literal))
                .collect::<Option<Vec<_>>>()?;
            if bind && intervals.iter().any(|interval| matches!(interval, Dimension::Literal(value) if matches!(dimension(feature, context.parameters, &format!("Offset{suffix}"), *value, value.get()), Dimension::Parameter(_)))) {
                dropped.push("pattern spacing parameter relationship");
            }
            Some(PatternLayout::Linear(LinearLayout {
                first: LinearRun {
                    direction: direction(*d),
                    run: run(Spacing::List(intervals)),
                },
                second: None,
                seed_only: None,
            }))
        }
        Old::Circular {
            axis_origin,
            axis_dir,
            angle,
            count,
        } => Some(PatternLayout::Circular(CircularLayout {
            axis: axis(*axis_origin, *axis_dir)?,
            angular: run(Spacing::Span {
                count: if bind {
                    dimension(
                        feature,
                        context.parameters,
                        &format!("Occurrences{suffix}"),
                        *count,
                        f64::from(*count),
                    )
                } else {
                    Dimension::Literal(*count)
                },
                span: if bind && mode == 0 {
                    dimension(
                        feature,
                        context.parameters,
                        &format!("Angle{suffix}"),
                        Angle::from(*angle),
                        angle.get(),
                    )
                } else {
                    Dimension::Literal(Angle::from(*angle))
                },
            }),
            radial: None,
            orientation: Some(InstanceOrientation::Follow),
        })),
        Old::CircularAngles {
            axis_origin,
            axis_dir,
            angles,
        } => {
            let intervals = angles
                .windows(2)
                .map(|pair| Angle::new(pair[1].get() - pair[0].get()).map(Dimension::Literal))
                .collect::<Option<Vec<_>>>()?;
            if bind && intervals.iter().any(|interval| matches!(interval, Dimension::Literal(value) if matches!(dimension(feature, context.parameters, &format!("Offset{suffix}"), *value, value.get()), Dimension::Parameter(_)))) {
                dropped.push("pattern spacing parameter relationship");
            }
            Some(PatternLayout::Circular(CircularLayout {
                axis: Construction::<kinds::Axis> {
                    inputs: Vec::new(),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: Some(AxisValue {
                        origin: *axis_origin,
                        direction: *axis_dir,
                    }),
                    resolved_in: BTreeMap::new(),
                },
                angular: run(Spacing::List(intervals)),
                radial: None,
                orientation: Some(InstanceOrientation::Follow),
            }))
        }
        Old::Mirror {
            plane_origin,
            plane_normal,
        } => {
            use cadmpeg_ir::design::construction::{AnyConstruction, InputRole, Relation, Subject};
            let normal = UnitVector3::normalized_nonzero((*plane_normal).into())?;
            let point = Construction::<kinds::Point> {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(*plane_origin),
                resolved_in: BTreeMap::new(),
            };
            let normal = Construction::<kinds::Direction> {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(normal),
                resolved_in: BTreeMap::new(),
            };
            let plane = Construction::<kinds::Plane> {
                inputs: vec![
                    ConstructionInput {
                        role: Some(InputRole {
                            subject: Subject::Origin,
                            relation: Relation::Coincident,
                        }),
                        reference: Some(InputReference::Built(Box::new(AnyConstruction::Point(
                            point,
                        )))),
                        value: None,
                        reversed: None,
                    },
                    ConstructionInput {
                        role: Some(InputRole {
                            subject: Subject::Whole,
                            relation: Relation::Perpendicular,
                        }),
                        reference: Some(InputReference::Built(Box::new(
                            AnyConstruction::Direction(normal),
                        ))),
                        value: None,
                        reversed: None,
                    },
                ],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            };
            Some(PatternLayout::Mirror(MirrorLayout {
                plane,
                stitch_tolerance: None,
            }))
        }
        Old::MirrorReference {
            plane: FaceSelection::Native(name),
        } => {
            let plane = Construction::<kinds::Plane> {
                inputs: vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(unread(Some(name), anchor))),
                    value: None,
                    reversed: None,
                }],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            };
            Some(PatternLayout::Mirror(MirrorLayout {
                plane,
                stitch_tolerance: None,
            }))
        }
        Old::Scale {
            center,
            final_factor,
            count,
        } => {
            let center = match center {
                PatternScaleCenter::FirstSeedCentroid => {
                    use cadmpeg_ir::design::construction::{InputRole, Relation, Subject};
                    let selection = Selection {
                        at: anchor.clone(),
                        picks: Picks::Named(Members::new(vec![first_seed.clone()]).ok()?),
                        native: None,
                    };
                    Locus::Point(Box::new(Construction::<kinds::Point> {
                        inputs: vec![ConstructionInput {
                            role: Some(InputRole {
                                subject: Subject::Whole,
                                relation: Relation::Centroid,
                            }),
                            reference: Some(InputReference::Picks(selection)),
                            value: None,
                            reversed: None,
                        }],
                        after: Vec::new(),
                        solution: None,
                        mode: None,
                        resolved: None,
                        resolved_in: BTreeMap::new(),
                    }))
                }
                PatternScaleCenter::Point(_) | PatternScaleCenter::Native(_) => return None,
            };
            Some(PatternLayout::Scale(ScaleLayout {
                factor: if bind {
                    dimension(
                        feature,
                        context.parameters,
                        "Factor",
                        *final_factor,
                        final_factor.get(),
                    )
                } else {
                    Dimension::Literal(*final_factor)
                },
                count: if bind {
                    dimension(
                        feature,
                        context.parameters,
                        "Occurrences",
                        *count,
                        f64::from(*count),
                    )
                } else {
                    Dimension::Literal(*count)
                },
                center,
            }))
        }
        Old::Composite { stages } => {
            if !bind {
                dropped.push("composite stage parameter relationships");
            }
            let mut result = Vec::new();
            for (index, stage) in stages.stages().iter().enumerate() {
                let suffix = if feature.source_tag.as_deref() == Some("PartDesign::LinearPattern")
                    && index == 1
                {
                    "2"
                } else {
                    suffix
                };
                let stage = match pattern_layout(
                    stage.pattern.definition(),
                    feature,
                    context,
                    suffix,
                    anchor,
                    first_seed,
                    dropped,
                )? {
                    PatternLayout::Linear(value) => CompositeStage::Linear(value),
                    PatternLayout::Circular(value) => CompositeStage::Circular(value),
                    PatternLayout::Mirror(value) => CompositeStage::Mirror(value),
                    PatternLayout::Scale(value) => CompositeStage::Scale(value),
                    _ => return None,
                };
                result.push(stage);
            }
            Some(PatternLayout::Composite(result))
        }
        _ => None,
    }
}
