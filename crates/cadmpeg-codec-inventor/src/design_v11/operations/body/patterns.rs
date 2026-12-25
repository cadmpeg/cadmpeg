// SPDX-License-Identifier: Apache-2.0
//! Pattern seeds, runs, and omissions.

use std::collections::BTreeMap;

use crate::feature::maps::BodyOperand;
use crate::feature::operation::{MirrorPlane, PatternLaw, Seed};
use cadmpeg_ir::design::construction::{Construction, ConstructionInput, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::{
    body as new,
    shared::{
        CircularLayout, LinearLayout, LinearRun, MirrorLayout, PatternLayout, PatternRun, RunSides,
        Spacing,
    },
};
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::reference::ReferenceRule;

use super::super::{selections, swept, Projected};

/// The plane of a mirror: its value, coincident with the plane record.
fn mirror(plane: &MirrorPlane) -> Projected<PatternLayout> {
    let record = selections::named(&plane.record, None)?;
    Ok(PatternLayout::Mirror(MirrorLayout {
        plane: Construction::new(
            vec![ConstructionInput::coincident(selections::selection(vec![
                record,
            ])?)],
            Some(PlaneValue {
                origin: plane.origin,
                normal: plane.normal,
                x_axis: ReferenceRule::INVENTOR_MIRROR.direction(plane.normal),
            }),
        ),
        stitch_tolerance: None,
    }))
}

/// The instance count of a run. A count that a parameter drives binds that
/// parameter.
fn count_dimension(count: u32, parameter: Option<&ParameterId>) -> Dimension<u32> {
    parameter.map_or(Dimension::Literal(count), |parameter| {
        Dimension::Parameter(parameter.clone())
    })
}

/// One run of a linear pattern. A whole-length run states the distance from its
/// first instance to its last, so its instances split that distance evenly.
fn run(
    spacing: cadmpeg_ir::scalar::PositiveLength,
    count: u32,
    count_parameter: Option<&ParameterId>,
    symmetric: bool,
    whole_length: bool,
) -> Projected<PatternRun<Length>> {
    if symmetric {
        return Err("the alternating symmetric pattern indices have no equivalent v11 run");
    }
    let count = Some(count_dimension(count, count_parameter));
    let distance = Some(Dimension::Literal(
        Length::new(spacing.get()).ok_or("the pattern spacing is invalid")?,
    ));
    let spacing = if whole_length {
        Spacing::Span {
            count,
            span: distance,
        }
    } else {
        Spacing::Pitch {
            count,
            pitch: distance,
        }
    };
    Ok(PatternRun::new(spacing, Some(RunSides::One)))
}

pub(in crate::design_v11::operations) fn from_record(
    seeds: &[Seed],
    law: &PatternLaw,
) -> Projected<new::Pattern> {
    let seeds = if seeds.iter().all(|seed| matches!(seed, Seed::Feature(_))) {
        new::PatternSeeds::Features {
            features: selections::selection(
                seeds
                    .iter()
                    .map(|seed| match seed {
                        Seed::Feature(id) => Ok(Picked::new(
                            cadmpeg_ir::design::selection::PickTarget::FeatureResult(id.clone()),
                        )),
                        Seed::Bodies(_) => Err("the pattern mixes seed kinds"),
                    })
                    .collect::<Projected<_>>()?,
            )?,
            method: None,
        }
    } else if let [Seed::Bodies(bodies)] = seeds {
        new::PatternSeeds::Bodies {
            bodies: selections::set(selections::state_body(Some(bodies))?)?,
            join: None,
        }
    } else {
        return Err("the pattern mixes seed kinds or has untyped seeds");
    };
    let mut overrides = Vec::new();
    let layout = match law {
        PatternLaw::Linear {
            direction,
            spacing,
            count,
            count_parameter,
            second,
            omitted,
            symmetric,
            whole_length,
        } => {
            for index in omitted {
                overrides.push(new::InstanceOverride {
                    index: InstanceIndex(
                        index
                            .iter()
                            .map(|value| {
                                i32::try_from(*value)
                                    .map_err(|_| "the pattern index is outside the v11 range")
                            })
                            .collect::<Projected<_>>()?,
                    ),
                    change: new::InstanceChange::Skipped,
                });
            }
            PatternLayout::Linear(LinearLayout {
                first: LinearRun {
                    direction: swept::direction(
                        direction.ok_or("the pattern direction is absent")?,
                    )?,
                    run: run(
                        *spacing,
                        *count,
                        count_parameter.as_ref(),
                        *symmetric,
                        *whole_length,
                    )?,
                },
                second: second
                    .as_ref()
                    .map(|value| -> Projected<_> {
                        Ok(LinearRun {
                            direction: swept::direction(value.direction)?,
                            run: run(
                                value.spacing,
                                value.count,
                                value.count_parameter.as_ref(),
                                value.symmetric,
                                value.whole_length,
                            )?,
                        })
                    })
                    .transpose()?,
                seed_only: second.as_ref().map(|_| Dimension::Literal(false)),
            })
        }
        PatternLaw::Circular {
            origin,
            direction,
            angle,
            count,
            count_parameter,
            step,
            omitted,
        } => {
            for index in omitted {
                overrides.push(new::InstanceOverride {
                    index: InstanceIndex(vec![i32::try_from(*index)
                        .map_err(|_| "the pattern index is outside the v11 range")?]),
                    change: new::InstanceChange::Skipped,
                });
            }
            let count = Some(count_dimension(*count, count_parameter.as_ref()));
            let spacing = if *step {
                Spacing::Pitch {
                    count,
                    pitch: Some(Dimension::Literal(*angle)),
                }
            } else {
                Spacing::Span {
                    count,
                    span: Some(Dimension::Literal(*angle)),
                }
            };
            PatternLayout::Circular(CircularLayout {
                axis: swept::axis(*origin, *direction)?,
                angular: PatternRun::new(spacing, Some(RunSides::One)),
                radial: None,
                orientation: None,
            })
        }
        PatternLaw::Mirror(plane) => mirror(plane)?,
    };
    Ok(new::Pattern {
        seeds,
        layout,
        instances: new::PatternInstances::Implicit(overrides),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })
}

/// Bodies mirrored across a plane. The record does not say whether the source
/// stays, so the pattern states no join.
pub(in crate::design_v11::operations) fn mirrored_bodies(
    source: &BodyOperand,
    plane: &MirrorPlane,
) -> Projected<new::Pattern> {
    Ok(new::Pattern {
        seeds: new::PatternSeeds::Bodies {
            bodies: selections::set(selections::state_body(Some(source))?)?,
            join: None,
        },
        layout: mirror(plane)?,
        instances: new::PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })
}
