// SPDX-License-Identifier: Apache-2.0
//! Lower sketch revolutions.

use super::lower::Lineage;
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{InputReference, PostStep};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{BodyForm, SymmetricMeasure};
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft revolve {message}"))
}

pub(super) fn record(
    ir: &CadIr,
    lineage: &Lineage,
    revolve: &Revolve,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    if revolve.loops.is_some()
        || revolve.fit.is_some()
        || !matches!(revolve.output.body, None | Some(BodyForm::Solid))
    {
        return Err(refuse("has unsupported options"));
    }
    let (sketch, sketch_id, profiles) = super::extrude::profile(ir, lineage, &revolve.profile)?;
    let construction = revolve.axis.as_ref().ok_or_else(|| refuse("has no axis"))?;
    let mut reversed = false;
    for step in &construction.after {
        match step {
            PostStep::Flip(Dimension::Literal(value)) => reversed ^= *value,
            _ => return Err(refuse("has unsupported axis steps")),
        }
    }
    let axis = if let [input] = construction.inputs.as_slice() {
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
                json!({"type":"world", "axis": match entity { PrincipalEntity::XAxis => "X", PrincipalEntity::YAxis => "Y", PrincipalEntity::ZAxis => "Z", _ => return Err(refuse("has unsupported axis")) }})
            }
            PickTarget::SketchFrame {
                sketch: axis_sketch,
                entity,
            } if *axis_sketch == sketch.id => {
                json!({"type":"sketch_axis", "axis": match entity { PrincipalEntity::XAxis => "x", PrincipalEntity::YAxis => "y", _ => return Err(refuse("has unsupported axis")) }})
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
                json!({"type":"sketch_line", "curve":curve, "sketch":axis_sketch_id})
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
        json!({"type":"line", "origin":[p.x,p.y,p.z], "dir":[d.x,d.y,d.z]})
    } else {
        return Err(refuse("has unsupported axis construction"));
    };
    let angle = |value| {
        super::expr::dimension(
            Some(value),
            &lineage.parameters,
            cadmpeg_ir::scalar::Angle::get,
            " rad",
        )
        .map(|text| if reversed { format!("-({text})") } else { text })
    };
    let mut result = json!({"id":id,"name":name,"suppressed":suppressed,"type":"revolve","sketch":sketch_id,"profiles":profiles,"axis":axis,"operation":super::extrude::operation(revolve.output.boolean.as_ref())?});
    match &revolve.span {
        Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::AtOrigin) => {
            match end.as_ref() {
                Limit::ThroughAll => {
                    result["angle"] = json!(if reversed { "-360 deg" } else { "360 deg" });
                }
                Limit::Amount(value) => result["angle"] = json!(angle(value)?),
                _ => return Err(refuse("has unsupported span")),
            }
        }
        Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
            (Limit::Amount(second), Limit::Amount(first)) => {
                result["angle"] = json!(angle(first)?);
                result["angle2"] = json!(angle(second)?);
            }
            _ => return Err(refuse("has unsupported span")),
        },
        Some(Span::Symmetric {
            amount: Some(value),
            measure: Some(measure),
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
