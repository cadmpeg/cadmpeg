// SPDX-License-Identifier: Apache-2.0
//! Pattern seeds, runs, and omissions.

use std::collections::BTreeMap;

use crate::feature::maps::BodyOperand;
use crate::feature::operation::{PatternLaw, Seed};
use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::{
    body as new,
    shared::{
        CircularLayout, LinearLayout, LinearRun, MirrorLayout, PatternLayout, PatternRun, RunSides,
        Spacing,
    },
};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};

use super::super::{selections, swept, Projected};

fn plane(origin: FinitePoint3, normal: NonzeroVector3) -> Projected<Construction<kinds::Plane>> {
    let normal = swept::direction(normal)?
        .resolved
        .ok_or("the mirror normal is absent")?;
    let n = normal.as_raw();
    let basis = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if n.y.abs() <= n.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    Ok(Construction {
        resolved: Some(PlaneValue {
            origin,
            normal,
            x_axis: UnitVector3::normalized(n.cross(basis))
                .ok_or("the mirror frame is degenerate")?,
        }),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::default(),
    })
}

/// One run of a linear pattern. A whole-length run states the distance from its
/// first instance to its last, so its instances split that distance evenly.
fn run(
    spacing: cadmpeg_ir::scalar::PositiveLength,
    count: u32,
    symmetric: bool,
    whole_length: bool,
) -> Projected<PatternRun<Length>> {
    if symmetric {
        return Err("the alternating symmetric pattern indices have no equivalent v11 run");
    }
    let count = Some(Dimension::Literal(count));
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
    Ok(PatternRun {
        spacing,
        sides: Some(RunSides::One),
        seed: None,
        increments: Vec::new(),
    })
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
                        Seed::Feature(id) => Ok(selections::picked(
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
    let mut bound_count = None;
    let mut second_count = None;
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
            bound_count = count_parameter.as_ref();
            second_count = second
                .as_ref()
                .and_then(|axis| axis.count_parameter.as_ref());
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
                    run: run(*spacing, *count, *symmetric, *whole_length)?,
                },
                second: second
                    .as_ref()
                    .map(|value| -> Projected<_> {
                        Ok(LinearRun {
                            direction: swept::direction(value.direction)?,
                            run: run(
                                value.spacing,
                                value.count,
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
            let spacing = if *step {
                Spacing::Pitch {
                    count: Some(Dimension::Literal(*count)),
                    pitch: Some(Dimension::Literal(*angle)),
                }
            } else if crate::feature::circpat::is_whole_turn(*angle) {
                Spacing::Fit {
                    count: Some(Dimension::Literal(*count)),
                }
            } else {
                Spacing::Span {
                    count: Some(Dimension::Literal(*count)),
                    span: Some(Dimension::Literal(*angle)),
                }
            };
            PatternLayout::Circular(CircularLayout {
                axis: swept::axis(*origin, *direction)?,
                angular: PatternRun {
                    spacing,
                    sides: Some(RunSides::One),
                    seed: None,
                    increments: Vec::new(),
                },
                radial: None,
                orientation: None,
            })
        }
        PatternLaw::Mirror { origin, normal } => PatternLayout::Mirror(MirrorLayout {
            plane: plane(*origin, *normal)?,
            stitch_tolerance: None,
        }),
    };
    let mut native_options = BTreeMap::default();
    for (key, parameter) in [
        (
            cadmpeg_ir::codec_name!("inventor:count-parameter"),
            bound_count,
        ),
        (
            cadmpeg_ir::codec_name!("inventor:count-parameter-2"),
            second_count,
        ),
    ] {
        if let Some(parameter) = parameter {
            native_options.insert(
                key,
                cadmpeg_ir::design::options::NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(parameter.as_str())
                        .ok_or("the count parameter has no identity")?,
                )),
            );
        }
    }
    Ok(new::Pattern {
        seeds,
        layout,
        instances: new::PatternInstances::Implicit(overrides),
        native_options,
        source_settings: BTreeMap::default(),
    })
}

/// Bodies mirrored across a plane. The record does not say whether the source
/// stays, so the pattern states no join. `named` is the plane's own record,
/// where it has one.
pub(in crate::design_v11::operations) fn mirrored_bodies(
    source: &BodyOperand,
    origin: FinitePoint3,
    normal: UnitVector3,
    named: Option<&str>,
) -> Projected<new::Pattern> {
    let mut plane = plane(origin, NonzeroVector3::from(normal))?;
    if let Some(named) = named {
        plane
            .inputs
            .push(ConstructionInput::coincident(selections::selection(vec![
                selections::named(named, None)?,
            ])?));
    }
    Ok(new::Pattern {
        seeds: new::PatternSeeds::Bodies {
            bodies: selections::set(selections::state_body(Some(source))?)?,
            join: None,
        },
        layout: PatternLayout::Mirror(MirrorLayout {
            plane,
            stitch_tolerance: None,
        }),
        instances: new::PatternInstances::Implicit(Vec::new()),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })
}
