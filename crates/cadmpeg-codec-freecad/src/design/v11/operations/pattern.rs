// SPDX-License-Identifier: Apache-2.0
//! Typed patterns projected from decoded `FreeCAD` operations.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    dimension, kinds, unread, Anchor, AxisValue, Construction, ConstructionInput, Context,
    Dimension, Feature, FeatureOperation, FreecadLossCode, InputReference, Length, LossNote,
    OldOperation, PickTarget, Picked, UnitVector3,
};
use cadmpeg_ir::design::construction::{PlaneValue, PostStep};
use cadmpeg_ir::design::ops::shared::{PatternRun, Spacing};
use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{Members, Picks, Selection};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::scalar::Angle;

const OFFSET_MATCH_TOLERANCE: f64 = f64::EPSILON * 8.0;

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
        ("", None),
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
    location: (&str, Option<&str>),
    anchor: &Anchor,
    first_seed: &Picked,
    dropped: &mut Vec<&'static str>,
) -> Option<cadmpeg_ir::design::ops::shared::PatternLayout> {
    use cadmpeg_ir::design::ops::shared::{
        CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, Locus,
        MirrorLayout, PatternLayout, ScaleLayout,
    };
    use cadmpeg_ir::features::patterns::{PatternScaleCenter, PatternTransform as Old};
    let (suffix, stage_owner) = location;
    let property = |name: &str| {
        stage_owner
            .or(feature.native_ref.as_deref())
            .and_then(|owner| context.source.property(owner, &format!("{name}{suffix}")))
    };
    let mode = property("Mode")
        .and_then(|p| p.values().iter().find(|v| v.tag == "Integer"))
        .and_then(|v| v.attributes.get("value"))
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    let bind = feature.source_tag.as_deref() != Some("PartDesign::MultiTransform");
    let stored_parameter = |name: &str| {
        context.parameters.iter().find(|p| {
            matches!(&p.owner, Some(ParameterOwner::Feature(owner)) if owner == &feature.id)
                && p.name.as_ref().is_some_and(|n| n.as_str() == name)
                && matches!(p.value, Some(ParameterValue::Number(_)))
        })
    };
    let uses_offset = |number: f64| {
        stored_parameter(&format!("Offset{suffix}"))
            .and_then(|p| match p.value {
                Some(ParameterValue::Number(value)) => Some(value.get()),
                _ => None,
            })
            .is_some_and(|offset| {
                (offset - number).abs()
                    <= OFFSET_MATCH_TOLERANCE * offset.abs().max(number.abs()).max(1.0)
            })
    };
    let reversed = property("Reversed").is_some_and(|p| {
        p.values().iter().any(|v| {
            v.tag == "Bool"
                && v.attributes
                    .get("value")
                    .is_some_and(|v| v == "true" || v == "1")
        })
    });
    let after = || {
        if reversed {
            vec![PostStep::Flip(if bind {
                super::flag(
                    feature,
                    context.parameters,
                    &format!("Reversed{suffix}"),
                    true,
                )
            } else {
                Dimension::Literal(true)
            })]
        } else {
            Vec::new()
        }
    };
    let input = |name: &str| ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(unread(
            if bind {
                property(name).map(|p| p.id.as_str())
            } else {
                None
            },
            anchor,
        ))),
        value: None,
        reversed: None,
    };
    let direction = |v: Option<cadmpeg_ir::features::geometry::FeatureDirection3>| Construction::<
        kinds::Direction,
    > {
        inputs: if property("Direction").is_some_and(|p| p.type_name == "App::PropertyVector") {
            Vec::new()
        } else {
            vec![input("Direction")]
        },
        after: after(),
        solution: None,
        mode: None,
        resolved: v.and_then(|v| UnitVector3::normalized_nonzero(v.into())),
        resolved_in: BTreeMap::new(),
    };
    let axis = |origin, vector: cadmpeg_ir::features::geometry::FeatureDirection3| {
        Some(Construction::<kinds::Axis> {
            inputs: if property("Axis").is_some_and(|p| p.type_name == "App::PropertyVector") {
                Vec::new()
            } else {
                vec![input("Axis")]
            },
            after: after(),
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
            let total = Length::new(spacing.get() * f64::from(count.checked_sub(1)?))?;
            let total = if bind {
                stored_parameter(&format!("Length{suffix}"))
                    .map_or(Dimension::Literal(total), |p| {
                        Dimension::Parameter(p.id.clone())
                    })
            } else {
                Dimension::Literal(total)
            };
            let spacing = if bind && mode == 0 && *count > 1 {
                Spacing::Span {
                    count: Some(count_value),
                    span: Some(total),
                }
            } else {
                let pitch: Length = (*spacing).into();
                let offset = stored_parameter(&format!("Offset{suffix}"))
                    .map_or(Dimension::Literal(pitch), |p| {
                        Dimension::Parameter(p.id.clone())
                    });
                if bind
                    && mode == 1
                    && (property("Spacings").is_some() || property("SpacingPattern").is_some())
                    && uses_offset(pitch.get())
                {
                    dropped.push("pattern spacing parameter relationship");
                }
                Spacing::Pitch {
                    count: Some(count_value),
                    pitch: Some(
                        if bind
                            && mode == 1
                            && property("Spacings").is_none()
                            && property("SpacingPattern").is_none()
                        {
                            offset
                        } else {
                            Dimension::Literal(pitch)
                        },
                    ),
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
                .map(|pair| {
                    Length::new(pair[1].get() - pair[0].get())
                        .map(|interval| Some(Dimension::Literal(interval)))
                })
                .collect::<Option<Vec<_>>>()?;
            if bind && intervals.iter().any(|interval| matches!(interval, Some(Dimension::Literal(value)) if uses_offset(value.get()))) {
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
            angular: run({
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
                if bind
                    && mode == 1
                    && property("Spacings").is_none()
                    && property("SpacingPattern").is_none()
                    && *count > 1
                {
                    let pitch = Angle::new(angle.get() / f64::from(count.checked_sub(1)?))?;
                    Spacing::Pitch {
                        count: Some(count_value),
                        pitch: Some(
                            stored_parameter(&format!("Offset{suffix}"))
                                .map_or(Dimension::Literal(pitch), |p| {
                                    Dimension::Parameter(p.id.clone())
                                }),
                        ),
                    }
                } else {
                    if bind
                        && mode == 1
                        && *count > 1
                        && uses_offset(angle.get() / f64::from(count.checked_sub(1)?))
                    {
                        dropped.push("pattern spacing parameter relationship");
                    }
                    Spacing::Span {
                        count: Some(count_value),
                        span: Some(if bind && mode == 0 {
                            stored_parameter(&format!("Angle{suffix}"))
                                .map(|p| Dimension::Parameter(p.id.clone()))
                                .unwrap_or(Dimension::Literal(Angle::from(*angle)))
                        } else {
                            Dimension::Literal(Angle::from(*angle))
                        }),
                    }
                }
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
                .map(|pair| {
                    Angle::new(pair[1].get() - pair[0].get())
                        .map(|interval| Some(Dimension::Literal(interval)))
                })
                .collect::<Option<Vec<_>>>()?;
            if bind && intervals.iter().any(|interval| matches!(interval, Some(Dimension::Literal(value)) if uses_offset(value.get()))) {
                dropped.push("pattern spacing parameter relationship");
            }
            Some(PatternLayout::Circular(CircularLayout {
                axis: axis(*axis_origin, (*axis_dir).into())?,
                angular: run(Spacing::List(intervals)),
                radial: None,
                orientation: Some(InstanceOrientation::Follow),
            }))
        }
        Old::Mirror {
            plane_origin,
            plane_normal,
        } => {
            let resolved =
                UnitVector3::normalized_nonzero((*plane_normal).into()).and_then(|normal| {
                    let n = normal.as_raw();
                    let basis = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
                    } else if n.y.abs() <= n.z.abs() {
                        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
                    } else {
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
                    };
                    UnitVector3::normalized(n.cross(basis)).map(|x_axis| PlaneValue {
                        origin: *plane_origin,
                        normal,
                        x_axis,
                    })
                });
            if resolved.is_none() {
                dropped.push("mirror plane frame");
            }
            let plane = Construction::<kinds::Plane> {
                inputs: vec![input("MirrorPlane")],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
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
                    reference: Some(InputReference::Picks(unread(
                        if bind { Some(name) } else { None },
                        anchor,
                    ))),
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
                    Some(dimension(
                        feature,
                        context.parameters,
                        "Factor",
                        *final_factor,
                        final_factor.get(),
                    ))
                } else {
                    Some(Dimension::Literal(*final_factor))
                },
                count: if bind {
                    Some(dimension(
                        feature,
                        context.parameters,
                        "Occurrences",
                        *count,
                        f64::from(*count),
                    ))
                } else {
                    Some(Dimension::Literal(*count))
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
                    (
                        suffix,
                        if bind {
                            None
                        } else {
                            property("Transformations")
                                .and_then(|p| p.links().get(index))
                                .and_then(Option::as_ref)
                                .and_then(|link| link.object())
                        },
                    ),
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
