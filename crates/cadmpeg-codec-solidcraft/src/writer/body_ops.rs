// SPDX-License-Identifier: Apache-2.0
//! Lower operations on bodies.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{Combine, DeleteBodies, Retention};
use cadmpeg_ir::design::ops::shared::{
    InstanceOrientation, LinearRun, PatternLayout, PatternRun, RunSides, Spacing, ToolDisposition,
};
use cadmpeg_ir::design::options::{PathRef, SymmetricMeasure, Targets};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::{Angle, Length};
use serde_json::Value;

use super::expr::{parts_copies, pitch_total, turn_degrees};
use super::lower::Lineage;
use super::planes::{fixed, has_native_options};
use crate::history::{boolean_name, pattern_keys, rounded_turn, COUNT_EXTENT, RUN_FIELDS};

fn refuse(reason: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft body operation {reason}"))
}

pub(super) fn bodies<O: MemberOrder>(
    lineage: &Lineage,
    selection: &Selection<O>,
) -> Result<Vec<String>, CodecError> {
    if selection.at != Anchor::Input {
        return Err(refuse("picks bodies of another state than its input"));
    }
    let Picks::Named(picks) = &selection.picks else {
        return Err(refuse("has body picks that were not read"));
    };
    if picks.as_slice().is_empty() {
        return Err(refuse("names no body"));
    }
    picks
        .as_slice()
        .iter()
        .map(|pick| {
            if pick.context.is_some() || pick.domain.is_some() {
                return Err(refuse("picks a body in a context or a domain"));
            }
            let sole_candidate = picks.as_slice().len() == 1
                && pick.resolved.is_none()
                && matches!(pick.target, PickTarget::Native { within: None });
            super::extrude::resolve_body(lineage, pick, sole_candidate)?
                .filter(|body| lineage.active_bodies.contains(body))
                .cloned()
                .ok_or_else(|| refuse("picks a body that no written feature leaves"))
        })
        .collect()
}

/// The bodies that `targets` names. `None` where the source names none, so
/// that `SolidCraft` finds them itself.
pub(super) fn targets(
    lineage: &Lineage,
    targets: Option<&Targets>,
) -> Result<Option<Vec<String>>, CodecError> {
    match targets {
        None => Ok(None),
        Some(targets) if *targets == Targets::unread(Anchor::Input) => Ok(None),
        Some(Targets::Selected(selection)) => bodies(lineage, selection).map(Some),
        Some(Targets::All) => Err(refuse("targets every body")),
    }
}

struct LoweredSeeds {
    bodies: Vec<String>,
    features: Vec<u64>,
    seed_features: Vec<FeatureId>,
    join: bool,
}

fn seeds(
    ir: &CadIr,
    lineage: &Lineage,
    seeds: &cadmpeg_ir::design::ops::body::PatternSeeds,
    pattern_id: u64,
) -> Result<LoweredSeeds, CodecError> {
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    match seeds {
        PatternSeeds::Bodies {
            bodies: selection,
            join,
        } => Ok(LoweredSeeds {
            bodies: bodies(lineage, selection)?,
            features: vec![],
            seed_features: vec![],
            join: join.unwrap_or(false),
        }),
        PatternSeeds::Features { features, method } if features.at == Anchor::Input => {
            let Picks::Named(picks) = &features.picks else {
                return Err(refuse("has feature seeds that were not read"));
            };
            let mut ids = Vec::new();
            let mut replays = Vec::new();
            let mut seed_ids = Vec::new();
            for pick in picks.as_slice() {
                if pick.context.is_some() || pick.domain.is_some() {
                    return Err(refuse("picks a seed in a context or a domain"));
                }
                let PickTarget::FeatureResult(feature) = &pick.target else {
                    return Err(refuse("has a seed that is no feature result"));
                };
                lineage.require_feature(feature)?;
                let written = lineage
                    .features
                    .get(feature)
                    .copied()
                    .filter(|target| *target < pattern_id)
                    .ok_or_else(|| refuse("has a seed feature that is not written before it"))?;
                let operation = ir
                    .design
                    .features
                    .iter()
                    .find(|item| &item.id == feature)
                    .map(|item| &item.definition.operation)
                    .ok_or_else(|| refuse("has a seed feature that is missing"))?;
                replays.push(crate::seed_replay::seed_replay(operation));
                ids.push(written);
                seed_ids.push(feature.clone());
            }
            if !crate::seed_replay::admits_method(method.as_ref(), &replays) {
                return Err(refuse("replays its seeds by an unsupported method"));
            }
            Ok(LoweredSeeds {
                bodies: vec![],
                features: ids,
                seed_features: seed_ids,
                join: false,
            })
        }
        _ => Err(refuse("has unsupported seeds")),
    }
}

/// Whether the copies of `run` lie on both sides of the seed, where `centred`
/// is how the record counts and measures them there.
fn is_centred<Q>(
    run: &PatternRun<Q>,
    centred: [Option<SymmetricMeasure>; 2],
) -> Result<bool, CodecError> {
    if run.seed.is_some() || !run.increments.is_empty() {
        return Err(refuse("has a pattern run with a moved seed or increments"));
    }
    match run.sides {
        None | Some(RunSides::One) => Ok(false),
        Some(RunSides::Symmetric { count, extent }) if [count, extent] == centred => Ok(true),
        _ => Err(refuse("has a pattern run on unsupported sides")),
    }
}

/// The curves of the sketch that hold `path`, and its feature.
pub(super) fn path_curves(
    ir: &CadIr,
    lineage: &Lineage,
    path: &PathRef,
) -> Result<(u64, Vec<String>), CodecError> {
    let Picks::Named(picks) = &path.picks else {
        return Err(refuse("has a path that was not read"));
    };
    let (_, entities, id) = super::extrude::picked_sketch(ir, lineage, path).map_err(refuse)?;
    let curves = picks.as_slice().iter().map(|pick| match &pick.target {
        PickTarget::SketchEntity(entity) if pick.context.is_none() && pick.domain.is_none() => {
            let curve = entities
                .0
                .get(entity)
                .and_then(|entry| entry.curve_id.clone());
            curve.ok_or_else(|| refuse("has a path on a curve that is not written"))
        }
        _ => Err(refuse("has a path that is no chain of whole curves")),
    });
    Ok((id, curves.collect::<Result<_, _>>()?))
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
    ir: &CadIr,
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
        return Err(refuse("has pattern options or stated instances"));
    }
    let LoweredSeeds {
        bodies,
        features,
        seed_features,
        join,
    } = seeds(ir, lineage, &pattern.seeds, id)?;
    let count = |value| super::expr::dimension(value, &lineage.parameters, f64::from, "");
    let copies = |count: Option<&Dimension<u32>>| ir.dimension_value(count?).ok().flatten();
    let step = |copies, value: Option<&Dimension<Length>>| {
        let step = value.and_then(|value| ir.dimension_value(value).ok().flatten());
        if step.is_some_and(|step| !parts_copies(copies, step.get())) {
            return Err(refuse("has a pattern step that does not part its copies"));
        }
        super::expr::dimension(value, &lineage.parameters, Length::get, " mm")
    };
    let record = |layout: Value| json!({"id":id,"name":name,"suppressed":suppressed,"type":"pattern","features":features,"bodies":bodies,"join":join,"pattern":layout});
    let record = match &pattern.layout {
        PatternLayout::Linear(layout)
            if matches!(
                layout.seed_only,
                None | Some(cadmpeg_ir::design::dimension::Dimension::Literal(false))
            ) =>
        {
            let mut output = json!({"type": pattern_keys::RECTANGULAR});
            let runs = std::iter::once(&layout.first).chain(layout.second.as_ref());
            for (index, (linear, fields)) in runs.zip(&RUN_FIELDS).enumerate() {
                if has_native_options(&linear.direction) {
                    return Err(refuse("has a pattern direction with unsupported options"));
                }
                let per_side = [Some(SymmetricMeasure::PerSide), None];
                let centred = is_centred(&linear.run, per_side)?;
                if index == 1 && inactive_linear(linear) {
                    continue;
                }
                let direction = linear
                    .direction
                    .resolved
                    .ok_or_else(|| refuse("has an unresolved pattern direction"))?;
                let dir = cadmpeg_ir::math::Vector3::from(direction);
                output[fields.direction] = json!([dir.x, dir.y, dir.z]);
                if centred {
                    output[fields.alignment] = json!("center");
                }
                match &linear.run.spacing {
                    Spacing::Pitch { count: c, pitch } => {
                        output[fields.count] = json!(count(c.as_ref())?);
                        output[fields.spacing] = json!(step(copies(c.as_ref()), pitch.as_ref())?);
                    }
                    Spacing::Span { count: c, span } => {
                        output[fields.count] = json!(count(c.as_ref())?);
                        output[fields.spacing] = json!("0 mm");
                        output[fields.distance] = json!(COUNT_EXTENT);
                        let text = step(copies(c.as_ref()), span.as_ref())?;
                        let value = span
                            .as_ref()
                            .and_then(|span| ir.dimension_value(span).ok().flatten());
                        output[fields.extent] = json!(match value.map(Length::get) {
                            Some(value) if value < 0.0 => {
                                output[fields.direction] = json!([-dir.x, -dir.y, -dir.z]);
                                let parameter = span.as_ref().filter(|span| bound(span));
                                super::expr::positive_extent(value, parameter.map(|_| text))
                            }
                            _ => text,
                        });
                    }
                    _ => {
                        return Err(refuse(
                            "has a linear pattern without a count and a distance",
                        ))
                    }
                }
            }
            record(output)
        }
        PatternLayout::Circular(layout)
            if layout.radial.is_none()
                && matches!(layout.orientation, None | Some(InstanceOrientation::Follow))
                && !has_native_options(&layout.axis) =>
        {
            let total = Some(SymmetricMeasure::Total);
            let centred = is_centred(&layout.angular, [total, total])?;
            let axis = layout
                .axis
                .resolved
                .as_ref()
                .ok_or_else(|| refuse("has an unresolved pattern axis"))?;
            let origin = axis.origin.get();
            let direction = cadmpeg_ir::math::Vector3::from(axis.direction);
            let turn = |angle: f64| {
                turn_degrees(angle)
                    .ok_or_else(|| refuse("has a pattern angle that is no part of one turn"))
            };
            let total = |angle: f64| {
                let degrees = turn(rounded_turn(angle))?;
                Ok::<_, CodecError>(if degrees.abs() < 360.0 {
                    format!("{angle} rad")
                } else {
                    format!("{degrees} deg")
                })
            };
            let angle =
                |value| super::expr::dimension(value, &lineage.parameters, Angle::get, " rad");
            let (c, angle) = match &layout.angular.spacing {
                Spacing::Fit { count: c } => (count(c.as_ref())?, "360 deg".to_owned()),
                Spacing::Span {
                    count: c,
                    span: Some(cadmpeg_ir::design::dimension::Dimension::Literal(span)),
                } => (count(c.as_ref())?, total(span.get())?),
                Spacing::Span { count: c, span } => {
                    let value = span
                        .as_ref()
                        .and_then(|span| ir.dimension_value(span).ok()?);
                    value.map(|value| turn(value.get())).transpose()?;
                    (count(c.as_ref())?, angle(span.as_ref())?)
                }
                Spacing::Pitch {
                    count: Some(c),
                    pitch: Some(p),
                } => {
                    let step = ir.dimension_value(p).ok().flatten();
                    let (Some(copies), Some(step)) = (copies(Some(c)), step) else {
                        return Err(refuse("has a pattern count or step without a value"));
                    };
                    if copies < 2 {
                        return Err(refuse("has a pattern without a copy"));
                    }
                    let quantity = count(Some(c))?;
                    let (sum, expression) = pitch_total(
                        (copies, bound(c).then_some(quantity.as_str())),
                        (step.get(), bound(p).then(|| angle(Some(p))).transpose()?),
                    )
                    .ok_or_else(|| refuse("has a pattern with an instance on its seed"))?;
                    let angle = match expression {
                        Some(expression) => turn(sum).map(|_| expression)?,
                        None => total(sum)?,
                    };
                    (quantity, angle)
                }
                _ => {
                    return Err(refuse(
                        "has a circular pattern without a count and an angle",
                    ))
                }
            };
            let mut output = json!({"type": pattern_keys::CIRCULAR});
            output[pattern_keys::ORIGIN] = json!([origin.x, origin.y, origin.z]);
            output[pattern_keys::AXIS] = json!([direction.x, direction.y, direction.z]);
            output[pattern_keys::COUNT] = json!(c);
            output[pattern_keys::ANGLE] = json!(angle);
            if centred {
                output[pattern_keys::ALIGNMENT] = json!("center");
            }
            record(output)
        }
        PatternLayout::Path {
            path,
            run,
            orientation: None,
        } => {
            if is_centred(run, [None, None])? {
                return Err(refuse("has a path pattern on both sides of its seed"));
            }
            let (c, distance, extent) = match &run.spacing {
                Spacing::Pitch { count, pitch } => (count, pitch, false),
                Spacing::Span { count, span } => (count, span, true),
                _ => return Err(refuse("has a path pattern without a count and a distance")),
            };
            let value = distance
                .as_ref()
                .and_then(|value| ir.dimension_value(value).ok()?);
            if value.is_some_and(|value| value.get() < 0.0) {
                return Err(refuse("has a path pattern against its path"));
            }
            let (sketch, curves) = path_curves(ir, lineage, path)?;
            let mut output = json!({"type": pattern_keys::PATH, "path_sketch": sketch, "path": curves, "spacing": step(copies(c.as_ref()), distance.as_ref())?, "extent": extent});
            output[pattern_keys::COUNT] = json!(count(c.as_ref())?);
            record(output)
        }
        PatternLayout::Mirror(layout) if layout.stitch_tolerance.is_none() => {
            let plane = super::planes::mirror_plane_ref(ir, &layout.plane, lineage, name)?;
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"mirror","features":features,"bodies":bodies,"combine":join,"plane":plane})
        }
        _ => return Err(refuse("has an unsupported pattern layout")),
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
        .step_pattern(!bodies.is_empty(), seed_features);
}

/// Records that `feature` puts the faces of `bodies` elsewhere.
fn moved(lineage: &mut Lineage, feature: &FeatureId, bodies: &[String]) {
    lineage.unavailable_features.insert(feature.clone());
    for body in bodies {
        lineage.seal_body(body);
    }
}

pub(super) fn combine(
    lineage: &mut Lineage,
    combine: &Combine,
    id: u64,
    feature: &FeatureId,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    if combine.new_component.is_some() || !combine.native_options.is_empty() {
        return Err(refuse("has unsupported combine options"));
    }
    let target = combine.target.as_ref();
    let target = bodies(lineage, target.ok_or_else(|| refuse("has no target"))?)?;
    let [target] = target.as_slice() else {
        return Err(refuse("combines into more than one target"));
    };
    let tools = bodies(lineage, &combine.tools)?;
    let operation = combine
        .op
        .as_ref()
        .and_then(boolean_name)
        .ok_or_else(|| refuse("has an unsupported boolean"))?;
    let keep_tools = match combine.tools_after {
        Some(ToolDisposition::Kept) => true,
        Some(ToolDisposition::Consumed) => false,
        _ => return Err(refuse("does not state whether its tools remain")),
    };
    if !suppressed {
        if !keep_tools {
            lineage.drop_bodies(&tools);
        }
        lineage
            .feature_bodies
            .insert(feature.clone(), target.clone());
        lineage
            .feature_targets
            .insert(feature.clone(), vec![target.clone()]);
    }
    Ok(
        json!({"id":id,"name":name,"suppressed":suppressed,"type":"combine","target":target,"tools":tools,"operation":operation,"keep_tools":keep_tools}),
    )
}

pub(super) fn scale(
    lineage: &mut Lineage,
    transform: &cadmpeg_ir::design::ops::body::TransformBodies,
    id: u64,
    feature: &FeatureId,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformMode, TransformStep};
    use cadmpeg_ir::design::ops::shared::Locus;
    if !matches!(transform.mode, Some(TransformMode::Move)) {
        return Err(refuse("scales copies"));
    }
    if !transform.native_options.is_empty() {
        return Err(refuse("has unsupported options"));
    }
    let [TransformStep::Scale {
        center,
        factors: Some(factors),
    }] = transform.transformation.steps.as_slice()
    else {
        return Err(refuse("is no single scaling with a stated factor"));
    };
    let bodies = bodies(lineage, &transform.bodies)?;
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
        ScaleFactors::PerAxis { .. } => return Err(refuse("scales along the axes of a frame")),
    }
    match center {
        None => {}
        Some(Locus::Point(point)) if fixed(point) => {
            let point = point.resolved.as_ref();
            let p = point
                .ok_or_else(|| refuse("has an unresolved scaling centre"))?
                .get();
            output["origin"] = json!([p.x, p.y, p.z]);
        }
        Some(_) => return Err(refuse("has a scaling centre that depends on the model")),
    }
    if !suppressed {
        moved(lineage, feature, &bodies);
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
    if delete.retain != Some(Retention::DeleteSelected) {
        return Err(refuse("does not delete the bodies that it selects"));
    }
    if !delete.native_options.is_empty() {
        return Err(refuse("has unsupported options"));
    }
    let bodies = bodies(lineage, &delete.bodies)?;
    if !suppressed {
        lineage.drop_bodies(&bodies);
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
        return Err(refuse("has unsupported options"));
    }
    let copy = match &transform.mode {
        Some(TransformMode::Move) => false,
        Some(TransformMode::Copy {
            count: Some(Dimension::Literal(1)),
            divisions: None,
        }) => true,
        _ => return Err(refuse("makes a number of copies other than one")),
    };
    let selected = bodies(lineage, &transform.bodies)?;
    let mut output = json!({"id":id,"name":name,"suppressed":suppressed,"type":"move","bodies":selected,"copy":copy});
    let mut steps = transform.transformation.steps.as_slice();
    if let Some(TransformStep::Rotate { axis, angle }) = steps.first() {
        if !fixed(axis) {
            return Err(refuse("turns about an axis that depends on the model"));
        }
        let axis = axis.resolved.as_ref();
        let axis = axis.ok_or_else(|| refuse("turns about an unresolved axis"))?;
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
        _ => return Err(refuse("is no rotation followed by one translation")),
    };
    if !suppressed {
        moved(lineage, feature, &selected);
        lineage.body_counter.step_untracked(copy);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::shared::LinearLayout;
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{Members, PickDomain, Picked};
    use cadmpeg_ir::scalar::UnitVector3;
    use cadmpeg_test_support::design;

    fn deletion() -> DeleteBodies {
        DeleteBodies {
            retain: Some(Retention::DeleteSelected),
            ..DeleteBodies::new(Selection::new(
                Anchor::Input,
                Picks::Named(
                    Members::new(vec![Picked::new(PickTarget::Native { within: None })]).unwrap(),
                ),
            ))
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
            let value = Pattern::new(
                PatternSeeds::Bodies {
                    bodies: design::picked(PickTarget::FeatureResult(seed.clone())),
                    join: Some(false),
                },
                PatternLayout::Linear(LinearLayout {
                    second: Some(second),
                    ..LinearLayout::new(axis(
                        Some(UnitVector3::X_AXIS),
                        2,
                        Dimension::Literal(Length::new(5.0).unwrap()),
                    ))
                }),
                PatternInstances::Implicit(vec![]),
            );
            pattern(&ir, &mut lineage, &value, 2, &feature, "Pattern", true)
        };
        let mut placeholder = axis(None, 1, Dimension::Literal(Length::ZERO));
        placeholder.direction.inputs.push(ConstructionInput {
            reference: Some(InputReference::Picks(Selection::new(
                Anchor::Input,
                Picks::Unread,
            ))),
            ..ConstructionInput::new()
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
        use cadmpeg_ir::scalar::FinitePoint3;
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
            let value = Pattern::new(
                PatternSeeds::Bodies {
                    bodies: design::picked(PickTarget::FeatureResult(seed.clone())),
                    join: Some(false),
                },
                PatternLayout::Circular(CircularLayout {
                    orientation,
                    ..CircularLayout::new(
                        Construction::new(
                            Vec::new(),
                            Some(AxisValue {
                                origin: FinitePoint3::ZERO,
                                direction: UnitVector3::Z_AXIS,
                            }),
                        ),
                        PatternRun::new(spacing, None),
                    )
                }),
                PatternInstances::Implicit(vec![]),
            );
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
            mode: Some(TransformMode::Copy {
                count: Some(Dimension::Literal(1)),
                divisions: None,
            }),
            ..TransformBodies::new(
                design::picked(PickTarget::FeatureResult(box_id.clone())),
                Transformation {
                    steps: vec![TransformStep::Components {
                        frame: None,
                        delta: [
                            Some(Dimension::Literal(Length::new(10.0).unwrap())),
                            Some(Dimension::Literal(Length::ZERO)),
                            Some(Dimension::Literal(Length::ZERO)),
                        ],
                    }],
                    ..Transformation::new()
                },
            )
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

    #[test]
    fn a_consumed_combine_tool_no_longer_exists() {
        use cadmpeg_ir::design::ops::body::Combine;
        use cadmpeg_ir::design::ops::shared::ToolDisposition;
        use cadmpeg_ir::design::options::BooleanOp;
        let first = design::feature_id("Box1");
        let tool = design::feature_id("Box2");
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into(), "Body2".into()],
            feature_bodies: [
                (first.clone(), "Body1".into()),
                (tool.clone(), "Body2".into()),
            ]
            .into(),
            ..Default::default()
        };
        let value = Combine {
            target: Some(design::picked(PickTarget::FeatureResult(first.clone()))),
            op: Some(BooleanOp::Join),
            tools_after: Some(ToolDisposition::Consumed),
            ..Combine::new(design::picked(PickTarget::FeatureResult(tool.clone())))
        };
        combine(
            &mut lineage,
            &value,
            3,
            &design::feature_id("Combine"),
            "Combine",
            false,
        )
        .unwrap();
        assert_eq!(lineage.active_bodies, ["Body1"]);
        assert!(matches!(
            lineage.require_feature(&tool),
            Err(CodecError::NotImplemented(_))
        ));
        assert!(lineage.require_feature(&first).is_ok());
    }

    #[test]
    fn a_negative_pattern_extent_is_written_as_the_other_direction() {
        let ir = design::cube();
        let seed = design::feature_id("Box");
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into()],
            feature_bodies: [(seed.clone(), "Body1".into())].into(),
            ..Default::default()
        };
        let value = Pattern::new(
            PatternSeeds::Bodies {
                bodies: design::picked(PickTarget::FeatureResult(seed)),
                join: Some(false),
            },
            PatternLayout::Linear(LinearLayout::new(LinearRun {
                direction: Construction {
                    inputs: vec![],
                    after: vec![],
                    solution: None,
                    mode: None,
                    resolved: Some(UnitVector3::X_AXIS),
                    resolved_in: std::collections::BTreeMap::new(),
                },
                run: PatternRun {
                    spacing: Spacing::Span {
                        count: Some(Dimension::Literal(3)),
                        span: Some(Dimension::Literal(Length::new(-20.0).unwrap())),
                    },
                    sides: None,
                    seed: None,
                    increments: vec![],
                },
            })),
            PatternInstances::Implicit(vec![]),
        );
        let feature = design::feature_id("Pattern");
        let written = pattern(&ir, &mut lineage, &value, 2, &feature, "Pattern", true).unwrap();
        assert_eq!(written["pattern"]["extent1"], "20 mm");
        assert_eq!(written["pattern"]["dir1"], json!([-1.0, -0.0, -0.0]));
    }
}
