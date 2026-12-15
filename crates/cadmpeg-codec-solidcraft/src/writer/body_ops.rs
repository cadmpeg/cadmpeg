// SPDX-License-Identifier: Apache-2.0
//! Lower operations on bodies.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::selection::{Anchor, Picks};
use serde_json::Value;

use super::lower::Lineage;

const FULL_TURN_ROUNDING: f64 = 1.0e-9;

fn refuse() -> CodecError {
    CodecError::NotImplemented("SolidCraft body operation has unsupported inputs or options".into())
}

pub(super) fn bodies(
    lineage: &Lineage,
    selection: &cadmpeg_ir::design::selection::SetSelection,
) -> Result<Vec<String>, CodecError> {
    if selection.at != Anchor::Input || selection.native.is_some() {
        return Err(refuse());
    }
    let Picks::Named(picks) = &selection.picks else {
        return Err(refuse());
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| {
            if pick.context.is_some() || pick.native.is_some() {
                return Err(refuse());
            }
            super::extrude::resolve_body(lineage, pick, picks.as_slice().len() == 1)?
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
    use cadmpeg_ir::design::selection::PickTarget;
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
        PatternSeeds::Features { features, method }
            if features.at == Anchor::Input && features.native.is_none() =>
        {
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

/// A second axis Fusion stores for a one-direction pattern: no resolved
/// direction, one instance, and a zero pitch or span.
fn inactive_linear(
    ir: &cadmpeg_ir::document::CadIr,
    linear: &cadmpeg_ir::design::ops::shared::LinearRun,
) -> bool {
    use cadmpeg_ir::design::ops::shared::Spacing;
    if linear.direction.resolved.is_some() {
        return false;
    }
    let (count, distance) = match &linear.run.spacing {
        Spacing::Pitch { count, pitch } => (count.as_ref(), pitch.as_ref()),
        Spacing::Span { count, span } => (count.as_ref(), span.as_ref()),
        _ => return false,
    };
    count_is_one(ir, count) && length_is_zero(ir, distance)
}

fn count_is_one(
    ir: &cadmpeg_ir::document::CadIr,
    count: Option<&cadmpeg_ir::design::dimension::Dimension<u32>>,
) -> bool {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::parameter::ParameterValue;
    match count {
        Some(Dimension::Literal(1)) => true,
        Some(Dimension::Parameter(id)) => ir.design.parameters.iter().any(|parameter| {
            &parameter.id == id
                && match parameter.value.as_ref() {
                    Some(ParameterValue::Integer(1)) => true,
                    Some(ParameterValue::Number(number)) => number.get() == 1.0,
                    _ => false,
                }
        }),
        _ => false,
    }
}

fn length_is_zero(
    ir: &cadmpeg_ir::document::CadIr,
    distance: Option<&cadmpeg_ir::design::dimension::Dimension<cadmpeg_ir::scalar::Length>>,
) -> bool {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::parameter::ParameterValue;
    match distance {
        Some(Dimension::Literal(length)) => length.get() == 0.0,
        Some(Dimension::Parameter(id)) => ir.design.parameters.iter().any(|parameter| {
            &parameter.id == id
                && matches!(
                    parameter.value.as_ref(),
                    Some(ParameterValue::Number(number)) if number.get() == 0.0
                )
        }),
        _ => false,
    }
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
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    if !pattern.native_options.is_empty()
        || !pattern.source_settings.is_empty()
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
            let mut emitted = false;
            for (index, linear) in [Some(&layout.first), layout.second.as_ref()]
                .into_iter()
                .enumerate()
            {
                let Some(linear) = linear else {
                    continue;
                };
                if !run_supported(&linear.run) {
                    return Err(refuse());
                }
                if inactive_linear(ir, linear) {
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
                emitted = true;
            }
            if !emitted {
                return Err(refuse());
            }
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"pattern","features":features,"bodies":bodies,"join":join,"pattern":output})
        }
        PatternLayout::Circular(layout)
            if layout.radial.is_none()
                && layout.orientation.is_none()
                && run_supported(&layout.angular) =>
        {
            let axis = layout.axis.resolved.as_ref().ok_or_else(refuse)?;
            let origin = axis.origin.get();
            let direction = cadmpeg_ir::math::Vector3::from(axis.direction);
            let (c, angle) = match &layout.angular.spacing {
                Spacing::Fit { count: c } => (count(c.as_ref())?, "360 deg".to_owned()),
                Spacing::Span { count: c, span } => (
                    count(c.as_ref())?,
                    super::expr::dimension(
                        span.as_ref(),
                        &lineage.parameters,
                        |v: cadmpeg_ir::scalar::Angle| v.get(),
                        " rad",
                    )?,
                ),
                Spacing::Pitch {
                    count: Some(cadmpeg_ir::design::dimension::Dimension::Literal(c)),
                    pitch: Some(cadmpeg_ir::design::dimension::Dimension::Literal(p)),
                } if *c > 1 => {
                    let pitch = p.get();
                    let total = pitch * f64::from(*c);
                    let angle = if (total - std::f64::consts::TAU).abs() < FULL_TURN_ROUNDING {
                        "360 deg".to_owned()
                    } else {
                        format!("{} rad", pitch * f64::from(*c - 1))
                    };
                    (c.to_string(), angle)
                }
                _ => return Err(refuse()),
            };
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"pattern","features":features,"bodies":bodies,"join":join,"pattern":{"type":"circular","origin":[origin.x,origin.y,origin.z],"axis":[direction.x,direction.y,direction.z],"count":c,"angle":angle}})
        }
        PatternLayout::Mirror(layout) if layout.stitch_tolerance.is_none() => {
            use cadmpeg_ir::design::construction::InputReference;
            use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
            let plane = &layout.plane;
            let reference = if plane.after.is_empty() {
                if let [input] = plane.inputs.as_slice() {
                    if input.value.is_some() || input.reversed == Some(true) {
                        return Err(refuse());
                    }
                    if let Some(InputReference::Picks(selection)) = &input.reference {
                        if selection.at != Anchor::Input || selection.native.is_some() {
                            return Err(refuse());
                        }
                        if let Picks::Named(picks) = &selection.picks {
                            if let [pick] = picks.as_slice() {
                                match &pick.target {
                                    PickTarget::Principal {
                                        entity,
                                        container: None,
                                    } => Some(
                                        json!({"type":"origin","name":match entity { PrincipalEntity::XyPlane => "XY", PrincipalEntity::XzPlane => "XZ", PrincipalEntity::YzPlane => "YZ", _ => return Err(refuse()) }}),
                                    ),
                                    PickTarget::Datum {
                                        feature,
                                        part: None,
                                    } => Some(
                                        json!({"type":"construction","feature":lineage.datum_planes.get(feature).ok_or_else(refuse)?}),
                                    ),
                                    _ => None,
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let plane = if let Some(reference) = reference {
                reference
            } else {
                let plane = plane.resolved.as_ref().ok_or_else(refuse)?;
                let o = plane.origin.get();
                let x = cadmpeg_ir::math::Vector3::from(plane.x_axis);
                let y = cadmpeg_ir::math::Vector3::from(plane.normal).cross(x);
                json!({"type":"custom","plane":{"origin":[o.x,o.y,o.z],"x_dir":[x.x,x.y,x.z],"y_dir":[y.x,y.y,y.z]}})
            };
            json!({"id":id,"name":name,"suppressed":suppressed,"type":"mirror","features":features,"bodies":bodies,"combine":join,"plane":plane})
        }
        _ => return Err(refuse()),
    };
    if !suppressed {
        note_pattern_effect(ir, lineage, feature, &bodies, &seed_features, join);
    }
    Ok(record)
}

fn allocates_body(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Extrude(extrude) => {
            matches!(extrude.output.boolean, Some(Boolean::NewBody))
        }
        FeatureOperation::Revolve(revolve) => {
            matches!(revolve.output.boolean, Some(Boolean::NewBody))
        }
        FeatureOperation::Primitive(primitive) => {
            matches!(primitive.output.boolean, Some(Boolean::NewBody))
        }
        _ => false,
    }
}

fn note_pattern_effect(
    ir: &cadmpeg_ir::document::CadIr,
    lineage: &mut Lineage,
    feature: &FeatureId,
    bodies: &[String],
    seed_features: &[FeatureId],
    join: bool,
) {
    lineage.unavailable_features.insert(feature.clone());
    for seed in seed_features {
        let operation = ir
            .design
            .features
            .iter()
            .find(|item| &item.id == seed)
            .map(|item| &item.definition.operation);
        if operation.is_some_and(allocates_body) {
            mark_bodies_untracked(lineage);
        } else if let Some(targets) = lineage.feature_targets.get(seed).cloned() {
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
    if !bodies.is_empty() {
        if join {
            for body in bodies {
                lineage.seal_body(body);
            }
        }
        mark_bodies_untracked(lineage);
    }
}

fn mark_bodies_untracked(lineage: &mut Lineage) {
    lineage.body_counter_unavailable = true;
    lineage.has_untracked_bodies = true;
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
    if !matches!(transform.mode, Some(TransformMode::Move))
        || !transform.native_options.is_empty()
        || !transform.source_settings.is_empty()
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
        Some(Locus::Point(point)) => {
            let p = point.resolved.as_ref().ok_or_else(refuse)?.get();
            output["origin"] = json!([p.x, p.y, p.z]);
        }
        Some(Locus::Centroid) => return Err(refuse()),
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
    if delete.retain != Some(Retention::DeleteSelected)
        || !delete.native_options.is_empty()
        || !delete.source_settings.is_empty()
        || delete.bodies.at != Anchor::Input
        || delete.bodies.native.is_some()
    {
        return Err(refuse());
    }
    let Picks::Named(picks) = &delete.bodies.picks else {
        return Err(refuse());
    };
    let bodies = picks
        .as_slice()
        .iter()
        .map(|pick| {
            super::extrude::resolve_body(lineage, pick, picks.as_slice().len() == 1)?
                .filter(|body| lineage.active_bodies.contains(body))
                .cloned()
                .ok_or_else(refuse)
        })
        .collect::<Result<Vec<_>, _>>()?;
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
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::body::{TransformMode, TransformStep};
    if !transform.native_options.is_empty() || !transform.source_settings.is_empty() {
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
        if !axis.inputs.is_empty()
            || !axis.after.is_empty()
            || axis.mode.is_some()
            || axis.solution.is_some()
        {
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
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::selection::{Members, PickTarget, Picked, Selection};

    fn deletion() -> DeleteBodies {
        DeleteBodies {
            bodies: Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![Picked {
                        target: PickTarget::Native { within: None },
                        context: None,
                        native: None,
                        domain: None,
                        witness: None,
                        resolved: None,
                        resolution: None,
                    }])
                    .unwrap(),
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
    fn remove_refuses_keep_selected() {
        let mut delete = deletion();
        delete.retain = Some(Retention::KeepSelected);
        assert!(matches!(
            remove(&mut Lineage::default(), &delete, 1, "Remove", false),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
