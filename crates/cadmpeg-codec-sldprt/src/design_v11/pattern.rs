// SPDX-License-Identifier: Apache-2.0
//! Feature-pattern seeds and layouts (sldprt.md §2.3).

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::{AxisValue, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{CircularLayout, PatternLayout, PatternRun, Spacing};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::features as v10;
use cadmpeg_ir::features::patterns::{PatternSeed, PatternTransform};
use cadmpeg_ir::features::{FeatureDefinition, FeatureId};
use cadmpeg_ir::units::UnitVector3;

use super::sketch::{pick, selection};
use super::swept::{self, Context};
use crate::resolved_features::walked_patterns::EPS_FULL_TURN_RAD;

/// Project each decoded feature-pattern roster and its layout.
pub(super) fn project(features: &mut [Feature], context: &Context<'_>) {
    swept::walk(features, OperationFamily::Pattern, |feature, _| {
        if let Ok(pattern) = projected_pattern(&feature.id, context) {
            feature.definition.operation = FeatureOperation::Pattern(Box::new(pattern));
        }
    });
}

fn projected_pattern(id: &FeatureId, context: &Context<'_>) -> Result<Pattern, &'static str> {
    let source = context
        .model
        .features
        .iter()
        .find(|candidate| &candidate.id == id)
        .ok_or("the pattern has no decoded record")?;
    let FeatureDefinition::Operation(v10::FeatureOperation::Pattern { seeds, pattern }) =
        source.evaluation.definition()
    else {
        return Err("the pattern's decoded record is no pattern");
    };
    let picks = seeds
        .iter()
        .map(|seed| match seed {
            PatternSeed::Feature(feature) => Ok(pick(PickTarget::FeatureResult(feature.clone()))),
            PatternSeed::Native(name) => {
                let mut selected = pick(PickTarget::Native { within: None });
                selected.native = Some(cadmpeg_ir::design::names::NativeName {
                    codec: cadmpeg_ir::codec_id!("sldprt"),
                    value: cadmpeg_ir::design::names::NativeNameValue::Text(
                        cadmpeg_core::text::NonBlankString::new(name.clone())
                            .ok_or("empty native seed")?,
                    ),
                });
                Ok(selected)
            }
            _ => Err("a seed of the pattern is not a feature"),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if picks.is_empty() {
        return Err("the pattern has no seed");
    }
    let layout = layout(pattern.definition())?;
    Ok(Pattern {
        seeds: PatternSeeds::Features {
            features: selection(picks)?,
            method: None,
        },
        layout,
        instances: PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })
}

fn resolved<K: cadmpeg_ir::design::construction::ConstructionKind>(
    value: K::Value,
) -> Construction<K> {
    Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(value),
        resolved_in: BTreeMap::new(),
    }
}

fn linear_run(
    direction: cadmpeg_ir::features::geometry::FeatureDirection3,
    spacing: cadmpeg_ir::scalar::PositiveLength,
    count: u32,
) -> Result<cadmpeg_ir::design::ops::shared::LinearRun, &'static str> {
    Ok(cadmpeg_ir::design::ops::shared::LinearRun {
        direction: resolved(
            UnitVector3::normalized_nonzero(direction.into())
                .ok_or("degenerate pattern direction")?,
        ),
        run: PatternRun {
            spacing: Spacing::Pitch {
                count: Some(Dimension::Literal(count)),
                pitch: Some(Dimension::Literal(
                    cadmpeg_ir::scalar::Length::new(spacing.get()).ok_or("invalid spacing")?,
                )),
            },
            sides: None,
            seed: None,
            increments: Vec::new(),
        },
    })
}

fn layout(transform: &PatternTransform) -> Result<PatternLayout, &'static str> {
    use cadmpeg_ir::design::construction::PlaneValue;
    use cadmpeg_ir::design::ops::shared::{LinearLayout, MirrorLayout};
    use cadmpeg_ir::math::Vector3;
    match transform {
        PatternTransform::Circular {
            axis_origin,
            axis_dir,
            angle,
            count,
        } => {
            if (angle.get() - TAU).abs() > EPS_FULL_TURN_RAD {
                return Err("partial circular pattern");
            }
            Ok(PatternLayout::Circular(CircularLayout {
                axis: resolved(AxisValue {
                    origin: *axis_origin,
                    direction: UnitVector3::normalized_nonzero((*axis_dir).into())
                        .ok_or("degenerate axis")?,
                }),
                angular: PatternRun {
                    spacing: Spacing::Fit {
                        count: Some(Dimension::Literal(*count)),
                    },
                    sides: None,
                    seed: None,
                    increments: Vec::new(),
                },
                radial: None,
                orientation: None,
            }))
        }
        PatternTransform::Linear {
            direction: Some(direction),
            spacing,
            count,
            second,
            omitted_instances,
            symmetric,
        } if omitted_instances.is_empty() && !symmetric => {
            let second = second
                .as_ref()
                .map(|second| {
                    if second.symmetric {
                        return Err("symmetric second run");
                    }
                    linear_run(second.direction, second.spacing, second.count)
                })
                .transpose()?;
            Ok(PatternLayout::Linear(LinearLayout {
                first: linear_run(*direction, *spacing, *count)?,
                second,
                seed_only: None,
            }))
        }
        PatternTransform::Mirror {
            plane_origin,
            plane_normal,
        } => {
            let normal = UnitVector3::normalized_nonzero((*plane_normal).into())
                .ok_or("degenerate plane")?;
            let raw = Vector3::from(normal);
            let basis = if raw.x.abs() < raw.y.abs() {
                Vector3::new(1.0, 0.0, 0.0)
            } else {
                Vector3::new(0.0, 1.0, 0.0)
            };
            let x_axis = cadmpeg_ir::features::geometry::FiniteVector3::new(raw.cross(basis))
                .and_then(UnitVector3::normalized_nonzero)
                .ok_or("degenerate plane frame")?;
            Ok(PatternLayout::Mirror(MirrorLayout {
                plane: resolved(PlaneValue {
                    origin: *plane_origin,
                    normal,
                    x_axis,
                }),
                stitch_tolerance: None,
            }))
        }
        PatternTransform::Linear { .. }
        | PatternTransform::Unresolved {
            form:
                Some(
                    cadmpeg_ir::features::patterns::PatternForm::Linear
                    | cadmpeg_ir::features::patterns::PatternForm::Mirror,
                ),
        } => Ok(PatternLayout::Native(cadmpeg_core::nonblank_literal!(
            "sldprt:pattern-layout"
        ))),
        _ => Err("unsupported pattern layout"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveLength;

    #[test]
    fn linear_pitch_and_count_follow_the_decoded_transform() {
        let transform = PatternTransform::Linear {
            direction: Some(FeatureDirection3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()),
            spacing: PositiveLength::new(10.0).unwrap(),
            count: 3,
            second: None,
            omitted_instances: Vec::new(),
            symmetric: false,
        };
        let PatternLayout::Linear(linear) = layout(&transform).unwrap() else {
            panic!("linear layout");
        };
        let Spacing::Pitch { count, pitch } = linear.first.run.spacing else {
            panic!("pitch spacing");
        };
        assert_eq!(count, Some(Dimension::Literal(3)));
        assert_eq!(
            pitch,
            Some(Dimension::Literal(
                cadmpeg_ir::scalar::Length::new(10.0).unwrap()
            ))
        );
        assert!(linear.second.is_none());
    }

    #[test]
    fn mirror_plane_keeps_the_decoded_origin_and_normal() {
        let origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let transform = PatternTransform::Mirror {
            plane_origin: origin,
            plane_normal: FeatureDirection3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        };
        let PatternLayout::Mirror(mirror) = layout(&transform).unwrap() else {
            panic!("mirror layout");
        };
        let plane = mirror.plane.resolved.unwrap();
        assert_eq!(plane.origin, origin);
        assert_eq!(Vector3::from(plane.normal), Vector3::new(0.0, 1.0, 0.0));
        assert_eq!(
            Vector3::from(plane.normal).dot(Vector3::from(plane.x_axis)),
            0.0
        );
    }
}
