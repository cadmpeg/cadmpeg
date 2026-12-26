// SPDX-License-Identifier: Apache-2.0
//! Lower operations on bodies.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
use cadmpeg_ir::design::ops::shared::{InstanceOrientation, LinearRun, PatternLayout, Spacing};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, Selection};
use cadmpeg_ir::scalar::Angle;
use serde_json::Value;

use super::expr::{is_full_turn, pitch_total};
use super::lower::Lineage;
use super::planes::{fixed, has_native_options};

fn refuse() -> CodecError {
    CodecError::NotImplemented("SolidCraft body operation has unsupported inputs or options".into())
}

pub(super) fn bodies(
    lineage: &Lineage,
    selection: &cadmpeg_ir::design::selection::SetSelection,
) -> Result<Vec<String>, CodecError> {
    if selection.at != Anchor::Input {
        return Err(refuse());
    }
    let Picks::Named(picks) = &selection.picks else {
        return Err(refuse());
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| {
            if pick.context.is_some() || pick.domain.is_some() {
                return Err(refuse());
            }
            let sole_candidate = picks.as_slice().len() == 1
                && pick.resolved.is_none()
                && matches!(pick.target, PickTarget::Native { within: None });
            super::extrude::resolve_body(lineage, pick, sole_candidate)?
                .filter(|body| lineage.active_bodies.contains(body))
                .cloned()
                .ok_or_else(refuse)
        })
        .collect()
}

struct LoweredSeeds {
    bodies: Vec<String>,
    features: Vec<u64>,
    seed_features: Vec<FeatureId>,
    join: bool,
}

fn seeds(
    ir: &cadmpeg_ir::document::CadIr,
    lineage: &Lineage,
    seeds: &cadmpeg_ir::design::ops::body::PatternSeeds,
    pattern_id: u64,
) -> Result<LoweredSeeds, CodecError> {
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    match seeds {
        PatternSeeds::Bodies {
            bodies: selection,
            join,
        } => {
            let names = bodies(lineage, selection)?;
            if names.is_empty() {
                return Err(refuse());
            }
            Ok(LoweredSeeds {
                bodies: names,
                features: vec![],
                seed_features: vec![],
                join: join.unwrap_or(false),
            })
        }
        PatternSeeds::Features { features, method } if features.at == Anchor::Input => {
            let Picks::Named(picks) = &features.picks else {
                return Err(refuse());
            };
            let mut ids = Vec::new();
            let mut replays = Vec::new();
            let mut seed_ids = Vec::new();
            for pick in picks.as_slice() {
                if pick.context.is_some() || pick.domain.is_some() {
                    return Err(refuse());
                }
                let PickTarget::FeatureResult(feature) = &pick.target else {
                    return Err(refuse());
                };
                lineage.require_feature(feature)?;
                let written = lineage
                    .features
                    .get(feature)
                    .copied()
                    .filter(|target| *target < pattern_id)
                    .ok_or_else(refuse)?;
                let operation = ir
                    .design
                    .features
                    .iter()
                    .find(|item| &item.id == feature)
                    .map(|item| &item.definition.operation)
                    .ok_or_else(refuse)?;
                replays.push(crate::seed_replay::seed_replay(operation));
                ids.push(written);
                seed_ids.push(feature.clone());
            }
            if ids.is_empty() || !crate::seed_replay::admits_method(method.as_ref(), &replays) {
                return Err(refuse());
            }
            Ok(LoweredSeeds {
                bodies: vec![],
                features: ids,
                seed_features: seed_ids,
                join: false,
            })
        }
        _ => Err(refuse()),
    }
}

fn run_supported<Q>(run: &cadmpeg_ir::design::ops::shared::PatternRun<Q>) -> bool {
    use cadmpeg_ir::design::ops::shared::RunSides;
    matches!(run.sides, None | Some(RunSides::One))
        && run.seed.is_none()
        && run.increments.is_empty()
}

fn inactive_linear(linear: &LinearRun) -> bool {
    let direction = &linear.direction;
    direction.resolved.is_none()
        && direction.resolved_in.is_empty()
        && direction.after.is_empty()
        && direction.solution.is_none()
        && matches!(
            direction.inputs.as_slice(),
            [] | [ConstructionInput {
                reference: Some(InputReference::Picks(Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native: None,
                })),
                role: None,
                value: None,
                reversed: None,
            }]
        )
        && matches!(
            &linear.run.spacing,
            Spacing::Pitch {
                count: Some(Dimension::Literal(1)),
                pitch: Some(Dimension::Literal(distance)),
            } | Spacing::Span {
                count: Some(Dimension::Literal(1)),
                span: Some(Dimension::Literal(distance)),
            } if distance.get() == 0.0
        )
}

/// Whether a parameter gives `dimension`.
fn bound<T>(dimension: &Dimension<T>) -> bool {
    !matches!(dimension, Dimension::Literal(_))
}

pub(super) fn pattern(
    ir: &cadmpeg_ir::document::CadIr,
    lineage: &mut Lineage,
    pattern: &cadmpeg_ir::design::ops::body::Pattern,
    id: u64,
    feature: &FeatureId,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::body::PatternInstances;
    if !pattern.native_options.is_empty()
        || !matches!(&pattern.instances, PatternInstances::Implicit(items) if items.is_empty())
    {
        return Err(refuse());
    }
    let LoweredSeeds {
        bodies,
        features,
        seed_features,
        join,
    } = seeds(ir, lineage, &pattern.seeds, id)?;
    let count = |value| super::expr::dimension(value, &lineage.parameters, f64::from, "");
    let length = |value| {
        super::expr::dimension(
            value,
            &lineage.parameters,
            |v: cadmpeg_ir::scalar::Length| v.get(),
            " mm",
        )
    };
    let record = match &pattern.layout {
        PatternLayout::Linear(layout)
            if matches!(
                layout.seed_only,
                None | Some(cadmpeg_ir::design::dimension::Dimension::Literal(false))
            ) =>
        {
            let mut output = json!({"type":"rectangular"});
            for (index, linear) in std::iter::once(&layout.first)
                .chain(layout.second.as_ref())
                .enumerate()
            {
                if !run_supported(&linear.run) || has_native_options(&linear.direction) {
                    return Err(refuse());
                }
                if index == 1 && inactive_linear(linear) {
                    continue;
                }
                let direction = linear.direction.resolved.ok_or_else(refuse)?;
                let dir = cadmpeg_ir::math::Vector3::from(direction);
                let n = index + 1;
                output[format!("dir{n}")] = json!([dir.x, dir.y, dir.z]);
                match &linear.run.spacing {
                    Spacing::Pitch { count: c, pitch } => {
                        output[format!("count{n}")] = json!(count(c.as_ref())?);
                        output[format!("spacing{n}")] = json!(length(pitch.as_ref())?);
                    }
                    Spacing::Span { count: c, span } => {
                        output[format!("count{n}")] = json!(count(c.as_ref())?);
                        output[format!("spacing{n}")] = json!("0 mm");
                        output[format!("distance{n}")] = json!("count_extent");
                        output[format!("extent{n}")] = json!(length(span.as_ref())?);
                    }
                    _ => return Err(refuse()),
                }
            }
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"pattern","features":features,"bodies":bodies,"join":join,"pattern":output})
        }
        PatternLayout::Circular(layout)
            if layout.radial.is_none()
                && matches!(layout.orientation, None | Some(InstanceOrientation::Follow))
                && !has_native_options(&layout.axis)
                && run_supported(&layout.angular) =>
        {
            let axis = layout.axis.resolved.as_ref().ok_or_else(refuse)?;
            let origin = axis.origin.get();
            let direction = cadmpeg_ir::math::Vector3::from(axis.direction);
            let total = |angle: f64| {
                if is_full_turn(angle) {
                    format!("{} deg", 360.0_f64.copysign(angle))
                } else {
                    format!("{angle} rad")
                }
            };
            let angle =
                |value| super::expr::dimension(value, &lineage.parameters, Angle::get, " rad");
            let (c, angle) = match &layout.angular.spacing {
                Spacing::Fit { count: c } => (count(c.as_ref())?, "360 deg".to_owned()),
                Spacing::Span {
                    count: c,
                    span: Some(cadmpeg_ir::design::dimension::Dimension::Literal(span)),
                } => (count(c.as_ref())?, total(span.get())),
                Spacing::Span { count: c, span } => (count(c.as_ref())?, angle(span.as_ref())?),
                Spacing::Pitch {
                    count: Some(c),
                    pitch: Some(p),
                } => {
                    let copies = ir.dimension_value(c).ok().flatten().ok_or_else(refuse)?;
                    let step = ir.dimension_value(p).ok().flatten().ok_or_else(refuse)?;
                    if copies < 2 {
                        return Err(refuse());
                    }
                    let quantity = count(Some(c))?;
                    let (sum, expression) = pitch_total(
                        (copies, bound(c).then_some(quantity.as_str())),
                        (
                            step.get(),
                            bound(p).then(|| angle(Some(p))).transpose()?,
                        ),
                    )
                    .ok_or_else(|| {
                        CodecError::NotImplemented(
                            "SolidCraft circular pattern spreads a full turn evenly and places no instance on its seed".into(),
                        )
                    })?;
                    (quantity, expression.unwrap_or_else(|| total(sum)))
                }
                _ => return Err(refuse()),
            };
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"pattern","features":features,"bodies":bodies,"join":join,"pattern":{"type":"circular","origin":[origin.x,origin.y,origin.z],"axis":[direction.x,direction.y,direction.z],"count":c,"angle":angle}})
        }
        PatternLayout::Mirror(layout) if layout.stitch_tolerance.is_none() => {
            let plane = super::planes::mirror_plane_ref(ir, &layout.plane, lineage, name)?;
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"mirror","features":features,"bodies":bodies,"combine":join,"plane":plane})
        }
        _ => return Err(refuse()),
    };
    if !suppressed {
        note_pattern_effect(lineage, feature, &bodies, &seed_features, join);
    }
    Ok(record)
}

fn note_pattern_effect(
    lineage: &mut Lineage,
    feature: &FeatureId,
    bodies: &[String],
    seed_features: &[FeatureId],
    join: bool,
) {
    lineage.unavailable_features.insert(feature.clone());
    for seed in seed_features {
        if lineage.body_counter.is_maker(seed) {
            continue;
        }
        if let Some(targets) = lineage.feature_targets.get(seed).cloned() {
            for body in targets {
                lineage.seal_body(&body);
            }
        } else {
            let active = lineage.active_bodies.clone();
            for body in active {
                lineage.seal_body(&body);
            }
        }
    }
    if !bodies.is_empty() && join {
        for body in bodies {
            lineage.seal_body(body);
        }
    }
    lineage
        .body_counter
        .step_pattern(false, !bodies.is_empty(), seed_features);
}

pub(super) fn scale(
    lineage: &Lineage,
    transform: &cadmpeg_ir::design::ops::body::TransformBodies,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformMode, TransformStep};
    use cadmpeg_ir::design::ops::shared::Locus;
    if !matches!(transform.mode, Some(TransformMode::Move)) || !transform.native_options.is_empty()
    {
        return Err(refuse());
    }
    let [TransformStep::Scale {
        center,
        factors: Some(factors),
    }] = transform.transformation.steps.as_slice()
    else {
        return Err(refuse());
    };
    let bodies = bodies(lineage, &transform.bodies)?;
    if bodies.is_empty() {
        return Err(refuse());
    }
    let dim = |v| {
        super::expr::dimension(
            v,
            &lineage.parameters,
            |v: cadmpeg_ir::scalar::NonZeroReal| v.get(),
            "",
        )
    };
    let mut output = json!({"id":id,"name":name,"suppressed":suppressed,"type":"scale","bodies":bodies,"factor":"1"});
    match factors {
        ScaleFactors::Uniform(value) => output["factor"] = json!(dim(Some(value))?),
        ScaleFactors::PerAxis {
            factors,
            frame: None,
        } => {
            output["factors"] = json!([
                dim(factors[0].as_ref())?,
                dim(factors[1].as_ref())?,
                dim(factors[2].as_ref())?
            ]);
        }
        ScaleFactors::PerAxis { .. } => return Err(refuse()),
    }
    match center {
        None => {}
        Some(Locus::Point(point)) if fixed(point) => {
            let p = point.resolved.as_ref().ok_or_else(refuse)?.get();
            output["origin"] = json!([p.x, p.y, p.z]);
        }
        Some(_) => return Err(refuse()),
    }
    Ok(output)
}

pub(super) fn remove(
    lineage: &mut Lineage,
    delete: &DeleteBodies,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    let refuse = || {
        CodecError::NotImplemented("SolidCraft remove has unsupported selection or options".into())
    };
    if delete.retain != Some(Retention::DeleteSelected) || !delete.native_options.is_empty() {
        return Err(refuse());
    }
    let bodies = bodies(lineage, &delete.bodies)?;
    if bodies.is_empty() {
        return Err(refuse());
    }
    if !suppressed {
        lineage.active_bodies.retain(|body| !bodies.contains(body));
        lineage
            .feature_bodies
            .retain(|_, body| !bodies.contains(body));
        lineage.body_ids.retain(|_, body| !bodies.contains(body));
    }
    Ok(
        json!({"id": id, "name": name, "suppressed": suppressed, "type": "remove", "bodies": bodies}),
    )
}

pub(super) fn motion(
    lineage: &mut Lineage,
    transform: &cadmpeg_ir::design::ops::body::TransformBodies,
    id: u64,
    feature: &FeatureId,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::body::{TransformMode, TransformStep};
    if !transform.native_options.is_empty() {
        return Err(refuse());
    }
    let copy = match &transform.mode {
        Some(TransformMode::Move) => false,
        Some(TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            divisions: None,
        }) => true,
        _ => return Err(refuse()),
    };
    let selected = bodies(lineage, &transform.bodies)?;
    if selected.is_empty() {
        return Err(refuse());
    }
    let mut output = json!({"id":id,"name":name,"suppressed":suppressed,"type":"move","bodies":selected,"copy":copy});
    let mut steps = transform.transformation.steps.as_slice();
    if let Some(TransformStep::Rotate { axis, angle }) = steps.first() {
        if !fixed(axis) {
            return Err(refuse());
        }
        let axis = axis.resolved.as_ref().ok_or_else(refuse)?;
        let origin = axis.origin.get();
        let direction = cadmpeg_ir::math::Vector3::from(axis.direction);
        output["rotate_axis"] = json!([direction.x, direction.y, direction.z]);
        output["origin"] = json!([origin.x, origin.y, origin.z]);
        output["angle"] = json!(super::expr::dimension(
            angle.as_ref(),
            &lineage.parameters,
            cadmpeg_ir::scalar::Angle::get,
            " rad"
        )?);
        steps = &steps[1..];
    }
    let length = |v| {
        super::expr::dimension(
            v,
            &lineage.parameters,
            cadmpeg_ir::scalar::Length::get,
            " mm",
        )
    };
    output["translate"] = match steps {
        [TransformStep::Components { frame: None, delta }] => json!([
            length(delta[0].as_ref())?,
            length(delta[1].as_ref())?,
            length(delta[2].as_ref())?
        ]),
        [] if output.get("angle").is_some() => json!(["0 mm", "0 mm", "0 mm"]),
        _ => return Err(refuse()),
    };
    if !suppressed {
        lineage.unavailable_features.insert(feature.clone());
        for body in &selected {
            lineage.seal_body(body);
        }
        lineage.body_counter.step_untracked(false, copy);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::shared::{LinearLayout, PatternRun};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{Members, PickDomain, Picked};
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::units::UnitVector3;
    use cadmpeg_test_support::design;

    fn deletion() -> DeleteBodies {
        DeleteBodies {
            bodies: Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![Picked::new(PickTarget::Native { within: None })]).unwrap(),
                ),
                native: None,
            },
            retain: Some(Retention::DeleteSelected),
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn remove_updates_active_bodies_only_when_unsuppressed() {
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into()],
            ..Default::default()
        };
        let record = remove(&mut lineage, &deletion(), 2, "Remove", true).unwrap();
        assert_eq!(record["bodies"], json!(["Body1"]));
        assert_eq!(lineage.active_bodies, ["Body1"]);
        remove(&mut lineage, &deletion(), 2, "Remove", false).unwrap();
        assert!(lineage.active_bodies.is_empty());
        assert!(matches!(
            remove(&mut lineage, &deletion(), 3, "Remove", false),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn typed_body_picks_ignore_source_names_and_settings_but_not_options_or_domains() {
        let seed = design::feature_id("Box");
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into(), "Body2".into()],
            feature_bodies: [(seed.clone(), "Body2".into())].into(),
            ..Default::default()
        };
        let mut delete = deletion();
        delete.bodies = design::picked(PickTarget::FeatureResult(seed));
        let expected = remove(&mut lineage, &delete, 3, "Remove", true).unwrap();
        assert_eq!(expected["bodies"], json!(["Body2"]));
        delete.source_settings.insert(
            cadmpeg_ir::codec_name!("test:display"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        delete.bodies.native = Some(vec!["group".to_owned()].try_into().unwrap());
        let Picks::Named(picks) = &delete.bodies.picks else {
            panic!()
        };
        let mut pick = picks.as_slice()[0].clone();
        pick.native = Some(NativeName {
            codec: cadmpeg_ir::codec_id!("test"),
            value: NativeNameValue::Integers(vec![1]),
        });
        delete.bodies.picks = Picks::Named(Members::new(vec![pick.clone()]).unwrap());
        assert_eq!(
            remove(&mut lineage, &delete, 3, "Remove", true).unwrap(),
            expected
        );
        delete.native_options = std::mem::take(&mut delete.source_settings);
        assert!(remove(&mut lineage, &delete, 3, "Remove", false).is_err());
        delete.native_options.clear();
        pick.domain = Some(PickDomain::Limits {
            start: None,
            end: None,
        });
        delete.bodies.picks = Picks::Named(Members::new(vec![pick]).unwrap());
        assert!(remove(&mut lineage, &delete, 3, "Remove", false).is_err());
        assert_eq!(lineage.active_bodies, ["Body1", "Body2"]);
    }

    #[test]
    fn unresolved_second_axis_cannot_drop_a_bound_zero_pitch() {
        let mut ir = design::cube();
        let pitch = design::push_length::<Length>(&mut ir, "Pattern", "pitch", 0.0);
        let Dimension::Parameter(id) = &pitch else {
            panic!()
        };
        let seed = design::feature_id("Box");
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into()],
            feature_bodies: [(seed.clone(), "Body1".into())].into(),
            parameters: [(id.clone(), "pitch".into())].into(),
            ..Default::default()
        };
        let axis = |resolved, count, pitch| LinearRun {
            direction: Construction {
                inputs: vec![],
                after: vec![],
                solution: None,
                mode: None,
                resolved,
                resolved_in: std::collections::BTreeMap::new(),
            },
            run: PatternRun {
                spacing: Spacing::Pitch {
                    count: Some(Dimension::Literal(count)),
                    pitch: Some(pitch),
                },
                sides: None,
                seed: None,
                increments: vec![],
            },
        };
        let feature = design::feature_id("Pattern");
        let mut write = |second| {
            let value = Pattern {
                seeds: PatternSeeds::Bodies {
                    bodies: design::picked(PickTarget::FeatureResult(seed.clone())),
                    join: Some(false),
                },
                layout: PatternLayout::Linear(LinearLayout {
                    first: axis(
                        Some(UnitVector3::X_AXIS),
                        2,
                        Dimension::Literal(Length::new(5.0).unwrap()),
                    ),
                    second: Some(second),
                    seed_only: None,
                }),
                instances: PatternInstances::Implicit(vec![]),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            };
            pattern(&ir, &mut lineage, &value, 2, &feature, "Pattern", true)
        };
        let mut placeholder = axis(None, 1, Dimension::Literal(Length::ZERO));
        placeholder.direction.inputs.push(ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            })),
            value: None,
            reversed: None,
        });
        assert!(write(placeholder).unwrap()["pattern"].get("dir2").is_none());
        assert!(write(axis(None, 1, pitch.clone())).is_err());
        let output = write(axis(Some(UnitVector3::Y_AXIS), 1, pitch)).unwrap();
        assert_eq!(output["pattern"]["spacing2"], "pitch");
    }

    #[test]
    fn a_circular_pattern_writes_the_total_angle_of_its_spacing() {
        use cadmpeg_ir::design::construction::AxisValue;
        use cadmpeg_ir::design::ops::shared::CircularLayout;
        use cadmpeg_ir::units::FinitePoint3;
        use std::f64::consts::{FRAC_PI_2, TAU};

        let mut ir = design::cube();
        let bound = design::push_length::<Angle>(&mut ir, "Pattern", "turn", TAU);
        let half = design::push_length::<Angle>(&mut ir, "Pattern", "half", 0.5);
        let (Dimension::Parameter(id), Dimension::Parameter(half_id)) = (&bound, &half) else {
            panic!()
        };
        let seed = design::feature_id("Box");
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into()],
            feature_bodies: [(seed.clone(), "Body1".into())].into(),
            parameters: [
                (id.clone(), "turn".into()),
                (half_id.clone(), "half".into()),
            ]
            .into(),
            ..Default::default()
        };
        let feature = design::feature_id("Pattern");
        let mut write = |spacing, orientation| {
            let value = Pattern {
                seeds: PatternSeeds::Bodies {
                    bodies: design::picked(PickTarget::FeatureResult(seed.clone())),
                    join: Some(false),
                },
                layout: PatternLayout::Circular(CircularLayout {
                    axis: Construction::new(
                        Vec::new(),
                        Some(AxisValue {
                            origin: FinitePoint3::ZERO,
                            direction: UnitVector3::Z_AXIS,
                        }),
                    ),
                    angular: PatternRun::new(spacing, None),
                    radial: None,
                    orientation,
                }),
                instances: PatternInstances::Implicit(vec![]),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            };
            pattern(&ir, &mut lineage, &value, 2, &feature, "Pattern", true)
                .map(|record| record["pattern"]["angle"].clone())
        };
        let step = |count, angle: f64| Spacing::Pitch {
            count: Some(Dimension::Literal(count)),
            pitch: Some(Dimension::Literal(Angle::new(angle).unwrap())),
        };
        let span = |span| Spacing::Span {
            count: Some(Dimension::Literal(4)),
            span: Some(span),
        };
        assert_eq!(write(step(4, FRAC_PI_2), None).unwrap(), "360 deg");
        assert_eq!(write(step(4, -FRAC_PI_2), None).unwrap(), "-360 deg");
        assert_eq!(
            write(step(3, FRAC_PI_2), None).unwrap(),
            format!("{} rad", 2.0 * FRAC_PI_2)
        );
        assert_eq!(
            write(span(Dimension::Literal(Angle::FULL_TURN)), None).unwrap(),
            "360 deg"
        );
        assert_eq!(
            write(span(bound), Some(InstanceOrientation::Follow)).unwrap(),
            "turn"
        );
        let driven = Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            pitch: Some(half),
        };
        assert_eq!(write(driven, None).unwrap(), "(half) * (3 - 1)");
        for pitch in [FRAC_PI_2, -FRAC_PI_2] {
            assert!(write(step(5, pitch), None).is_err());
        }
        assert!(write(step(4, FRAC_PI_2), Some(InstanceOrientation::Fixed)).is_err());
    }

    #[test]
    fn unsuppressed_copy_move_invalidates_body_tracking() {
        use cadmpeg_ir::design::ops::body::{
            TransformBodies, TransformMode, TransformStep, Transformation,
        };
        let box_id = design::feature_id("Box1");
        let move_id = design::feature_id("CopyMove");
        let transform = TransformBodies {
            bodies: design::picked(PickTarget::FeatureResult(box_id.clone())),
            mode: Some(TransformMode::Copy {
                count: Some(Dimension::Literal(1)),
                divisions: None,
            }),
            transformation: Transformation {
                steps: vec![TransformStep::Components {
                    frame: None,
                    delta: [
                        Some(Dimension::Literal(Length::new(10.0).unwrap())),
                        Some(Dimension::Literal(Length::ZERO)),
                        Some(Dimension::Literal(Length::ZERO)),
                    ],
                }],
                resolved: None,
            },
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        };
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into(), "Body2".into()],
            feature_bodies: [(box_id, "Body1".into())].into(),
            ..Default::default()
        };
        motion(&mut lineage, &transform, 2, &move_id, "CopyMove", true).unwrap();
        lineage.active_bodies.retain(|body| body != "Body1");
        assert_eq!(
            lineage.sole_active_body().unwrap().map(String::as_str),
            Some("Body2"),
            "suppressed copy move must not invalidate body tracking"
        );

        lineage.active_bodies.insert(0, "Body1".into());
        motion(&mut lineage, &transform, 2, &move_id, "CopyMove", false).unwrap();
        lineage.active_bodies.retain(|body| body != "Body1");
        assert!(
            lineage.sole_active_body().is_err(),
            "unsuppressed copy move must mark bodies untracked"
        );
    }
}
