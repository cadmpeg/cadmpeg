// SPDX-License-Identifier: Apache-2.0
//! Lower sketch revolutions.

use super::lower::Lineage;
use crate::history::PROFILE_ON_AXIS_MM;
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{InputReference, PostStep};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Sketch, SketchPlane};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{BodyForm, LoopNesting, SymmetricMeasure};
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use serde_json::Value;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft revolve {message}"))
}

fn frame(sketch: &Sketch) -> Result<&cadmpeg_ir::design::construction::FrameValue, CodecError> {
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return Err(refuse("sketch has no plane"));
    };
    plane
        .resolved
        .as_ref()
        .ok_or_else(|| refuse("sketch frame is unresolved"))
}

fn world_point(frame: &cadmpeg_ir::design::construction::FrameValue, p: [f64; 2]) -> Point3 {
    frame
        .origin
        .get()
        .translated(Vector3::from(frame.x_axis), p[0])
        .translated(Vector3::from(frame.y_axis), p[1])
}

fn turns_from_normal(
    ir: &CadIr,
    sketch: &Sketch,
    revolve: &Revolve,
    origin: Point3,
    axis: Vector3,
) -> Result<bool, CodecError> {
    let toward_normal =
        LinearForm::toward_normal_in_plane(frame(sketch)?, origin, axis, PROFILE_ON_AXIS_MM, None)
            .ok_or_else(|| refuse("axis is not parallel to the sketch plane"))?;
    let arrangement = Arrangement::new(&ir.design.sketch_entities, &sketch.id).map_err(refuse)?;
    let faces = arrangement.faces().map_err(refuse)?;
    let taken = if revolve.loops == Some(LoopNesting::EveryLevel) {
        vec![(0..faces.faces().len()).collect()]
    } else {
        arrangement
            .taken_in(&revolve.profile, sketch)
            .map_err(refuse)?
    };
    let entities: std::collections::BTreeMap<_, _> = ir
        .design
        .sketch_entities
        .iter()
        .rev()
        .map(|e| (&e.id, e))
        .collect();
    let mut curves = Vec::new();
    for index in taken.into_iter().flatten() {
        let face = faces
            .faces()
            .get(index)
            .ok_or_else(|| refuse("profile region is invalid"))?;
        for usage in &face.outer {
            if usage.fragment.is_some() {
                continue;
            }
            let entity = entities
                .get(&usage.entity)
                .copied()
                .ok_or_else(|| refuse("profile entity is missing"))?;
            let geometry = match &entity.definition {
                EntityDefinition::Free(curve) => Some(curve),
                EntityDefinition::Defined { solved, .. } => solved.as_ref(),
            }
            .ok_or_else(|| refuse("profile curve geometry is missing"))?;
            curves.push(geometry);
        }
    }
    match toward_normal
        .side_over(curves, PROFILE_ON_AXIS_MM, true)
        .ok_or_else(|| refuse("profile side of the axis is not established"))?
    {
        Side::Positive => Ok(false),
        Side::Negative => Ok(true),
        Side::Both => Err(refuse("profile crosses the revolution axis")),
        Side::On => Err(refuse("profile has no usable point off the axis")),
    }
}

pub(super) fn record(
    ir: &CadIr,
    lineage: &Lineage,
    revolve: &Revolve,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    if revolve.fit.is_some() || !matches!(revolve.output.body, None | Some(BodyForm::Solid)) {
        return Err(refuse("has unsupported options"));
    }
    let (sketch, sketch_id, profiles) =
        super::extrude::profile(ir, lineage, &revolve.profile, revolve.loops)?;
    let construction = revolve.axis.as_ref().ok_or_else(|| refuse("has no axis"))?;
    let mut reversed = false;
    for step in &construction.after {
        match step {
            PostStep::Flip(Dimension::Literal(value)) => reversed ^= *value,
            _ => return Err(refuse("has unsupported axis steps")),
        }
    }
    let (axis, axis_origin, axis_dir) = if let [input] = construction.inputs.as_slice() {
        if input.value.is_some() {
            return Err(refuse("has unsupported axis input"));
        }
        reversed ^= input.reversed.unwrap_or(false);
        let Some(InputReference::Picks(selection)) = &input.reference else {
            return Err(refuse("has unsupported axis reference"));
        };
        let Picks::Named(picks) = &selection.picks else {
            return Err(refuse("has unsupported axis selection"));
        };
        let [pick] = picks.as_slice() else {
            return Err(refuse("has unsupported axis selection"));
        };
        match &pick.target {
            PickTarget::Principal {
                entity,
                container: None,
            } => {
                let (name, dir) = match entity {
                    PrincipalEntity::XAxis => ("X", Vector3::new(1.0, 0.0, 0.0)),
                    PrincipalEntity::YAxis => ("Y", Vector3::new(0.0, 1.0, 0.0)),
                    PrincipalEntity::ZAxis => ("Z", Vector3::new(0.0, 0.0, 1.0)),
                    _ => return Err(refuse("has unsupported axis")),
                };
                (
                    json!({"type":"world", "axis": name}),
                    Point3::new(0.0, 0.0, 0.0),
                    dir,
                )
            }
            PickTarget::SketchFrame {
                sketch: axis_sketch,
                entity,
            } if *axis_sketch == sketch.id => {
                let f = frame(sketch)?;
                let (name, dir) = match entity {
                    PrincipalEntity::XAxis => ("x", Vector3::from(f.x_axis)),
                    PrincipalEntity::YAxis => ("y", Vector3::from(f.y_axis)),
                    _ => return Err(refuse("has unsupported axis")),
                };
                (
                    json!({"type":"sketch_axis", "axis": name}),
                    f.origin.get(),
                    dir,
                )
            }
            PickTarget::SketchEntity(entity) => {
                let entity_data = ir
                    .design
                    .sketch_entities
                    .iter()
                    .find(|item| &item.id == entity)
                    .ok_or_else(|| refuse("axis entity is missing"))?;
                let axis_sketch = ir
                    .design
                    .sketches
                    .iter()
                    .find(|item| item.id == entity_data.sketch)
                    .ok_or_else(|| refuse("axis sketch is missing"))?;
                let axis_sketch_id = lineage
                    .features
                    .get(&axis_sketch.owner)
                    .ok_or_else(|| refuse("axis sketch has not been written"))?;
                let curve = lineage
                    .sketches
                    .get(&axis_sketch.id)
                    .and_then(|map| map.0.get(entity))
                    .and_then(|entry| entry.curve_id.as_ref())
                    .ok_or_else(|| refuse("axis curve has not been written"))?;
                let geometry = match &entity_data.definition {
                    EntityDefinition::Free(curve) => Some(curve),
                    EntityDefinition::Defined { solved, .. } => solved.as_ref(),
                };
                let Some([a, b]) = geometry.and_then(super::sketch::line_points) else {
                    return Err(refuse("axis curve is not a line"));
                };
                let f = frame(axis_sketch)?;
                let origin = world_point(f, a);
                let dir = world_point(f, b)
                    .vector_from(origin)
                    .unit()
                    .ok_or_else(|| refuse("axis line is degenerate"))?;
                (
                    json!({"type":"sketch_line", "curve":curve, "sketch":axis_sketch_id}),
                    origin,
                    dir,
                )
            }
            _ => return Err(refuse("has unsupported axis")),
        }
    } else if construction.inputs.is_empty() {
        let axis = construction
            .resolved
            .as_ref()
            .ok_or_else(|| refuse("axis is unresolved"))?;
        let p = axis.origin.get();
        let d = cadmpeg_ir::math::Vector3::from(axis.direction);
        reversed = false;
        (
            json!({"type":"line", "origin":[p.x,p.y,p.z], "dir":[d.x,d.y,d.z]}),
            p,
            d,
        )
    } else {
        return Err(refuse("has unsupported axis construction"));
    };
    let sign_reversed = turns_from_normal(
        ir,
        sketch,
        revolve,
        axis_origin,
        axis_dir.scale(if reversed { -1.0 } else { 1.0 }),
    )?;
    let angle = |value| {
        super::expr::dimension(
            Some(value),
            &lineage.parameters,
            cadmpeg_ir::scalar::Angle::get,
            " rad",
        )
        .map(|text| {
            if sign_reversed {
                format!("-({text})")
            } else {
                text
            }
        })
    };
    let mut result = json!({"id":id,"name":name,"suppressed":suppressed,"type":"revolve","sketch":sketch_id,"profiles":profiles,"axis":axis,"operation":super::extrude::operation(revolve.output.boolean.as_ref())?});
    match &revolve.span {
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::AtOrigin) => {
            match end.as_ref() {
                Limit::ThroughAll => {
                    result["angle"] = json!(if sign_reversed { "-360 deg" } else { "360 deg" });
                }
                Limit::Amount(value) => result["angle"] = json!(angle(value)?),
                _ => return Err(refuse("has unsupported span")),
            }
        }
        Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
            (Limit::Amount(second), Limit::Amount(first)) => {
                let (first, second) = if sign_reversed {
                    (second, first)
                } else {
                    (first, second)
                };
                let dimension = |value| {
                    super::expr::dimension(
                        Some(value),
                        &lineage.parameters,
                        cadmpeg_ir::scalar::Angle::get,
                        " rad",
                    )
                };
                result["angle"] = json!(dimension(first)?);
                result["angle2"] = json!(dimension(second)?);
            }
            _ => return Err(refuse("has unsupported span")),
        },
        Some(Span::Symmetric {
            amount: Some(value),
            measure: Some(measure),
            limit: None,
        }) => {
            let text = angle(value)?;
            result["angle"] = json!(if *measure == SymmetricMeasure::PerSide {
                format!("2 * ({text})")
            } else {
                text
            });
            result["symmetric"] = json!(true);
        }
        _ => return Err(refuse("has unsupported span")),
    }
    super::extrude::set_targets(&mut result, lineage, revolve.output.boolean.as_ref())?;
    Ok(result)
}
