// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{BooleanOp, SymmetricMeasure, Thickness, WallSide};
use cadmpeg_ir::scalar::{Length, PositiveLength};
use serde_json::Value;

use super::history::History;
use super::parameter;
use super::parameter_usage::ParameterUsage;
use super::refusal::Reading;
use super::selection::{Entities, Profile};
use super::sketch::{self, SolvedSketch};
use super::{features, id, rows, text, topology, Mapping};

/// The source curves of a thin wall over `profile`.
pub(super) fn profile(profile: Profile, sketches: &[SolvedSketch]) -> Mapping<Entities> {
    match profile {
        Profile::Sketch(sketch) => {
            let entities = sketch::find(sketches, sketch.as_str())
                .map(|solved| {
                    solved
                        .entities
                        .iter()
                        .filter(|entity| !entity.construction && entity.geometry.kind() != "point")
                        .map(|entity| entity.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            Ok(Entities { sketch, entities })
        }
        Profile::Entities(entities) => Ok(entities),
        Profile::Regions { .. } => Err("thin construction needs explicit source curves".into()),
    }
}

/// The path of a one-sided thin wall's side in its design feature.
pub(super) const SIDE: &str = "definition.operation.value.output.body.thickness.value.side";

/// A thin extrusion.
#[derive(Debug, Clone)]
pub(super) struct Thin {
    pub(super) curves: Vec<SketchEntityId>,
    pub(super) reversed: bool,
    pub(super) span: Span<Length>,
    pub(super) thickness: Thickness,
    /// The Boolean with the bodies before it; `None` makes a new body.
    pub(super) boolean: Option<BooleanOp>,
    /// The convention the wall's side assumes.
    pub(super) assumed: Option<String>,
}

/// The dimension of the parameter `key`: its formula, or `value`.
fn dimension<Q>(source: &Value, key: &str, value: Option<Q>) -> Reading<Dimension<Q>> {
    if formula(source, key) {
        let native = text(source, "featureId")?;
        return Ok(Dimension::Parameter(parameter::mint(&format!(
            "{native}/{key}"
        ))?));
    }
    Ok(Dimension::Literal(value.ok_or_else(|| {
        format!("{key} is outside the thin wall range")
    })?))
}

fn formula(source: &Value, key: &str) -> bool {
    features::parameter(source, key)
        .ok()
        .and_then(|row| row.get("expression"))
        .and_then(Value::as_str)
        .is_some_and(|expression| !super::expression::literal(expression))
}

pub(super) fn feature(
    source: &Value,
    history: &History,
    inputs: &topology::Inputs<'_>,
    ordinal: usize,
    usage: &ParameterUsage<'_>,
) -> Reading<Thin> {
    if features::value(source, "domain") != Some("MODEL") {
        return Err("thin construction has no stored MODEL domain".into());
    }
    let midplane = features::required_boolean(source, "midplane")?;
    let flip = features::required_boolean(source, "flipWall")?;
    let reversed = if features::parameter(source, "oppositeExtrudeDirection").is_ok() {
        features::required_boolean(source, "oppositeExtrudeDirection")?
    } else {
        features::required_boolean(source, "oppositeDirection")?
    };
    usage.account(&[
        "bodyType",
        "domain",
        "midplane",
        "oppositeDirection",
        "oppositeExtrudeDirection",
        "entities",
        "surfaceEntities",
        "surfaceOperationType",
        "defaultSurfaceScope",
        "booleanSurfaceScope",
    ]);
    features::enabled(source, "hasExtrudeDirection")?;
    if features::enabled(source, "startOffset")? {
        return Err("thin startOffset construction is unresolved".into());
    }
    usage.account(&[
        "hasExtrudeDirection",
        "extrudeDirection",
        "flatOperationType",
        "startOffset",
        "startOffsetBound",
        "startOffsetDistance",
        "startOffsetOppositeDirection",
        "startOffsetEntity",
    ]);
    if features::value(source, "operationType") != Some("NEW") {
        features::load(inputs, ordinal, source)?.whole_body_scope(source)?;
    }
    let Entities { entities, .. } = profile(
        features::profile(source, "wallShape", inputs)?,
        &inputs.sketches.borrow(),
    )?;
    if entities.is_empty() {
        return Err("thin construction has no source curves".into());
    }
    let mut closed = false;
    let mut clockwise = false;
    let mut reversed_interval = false;
    let mut directed = BTreeMap::new();
    for source_query in features::queries(source, "wallShape")? {
        if source_query
            .get("queryString")
            .and_then(Value::as_str)
            .is_some_and(|query| query.contains("qCompressed("))
        {
            let query = super::query::resolved(source_query)?;
            let [operation] = rows(&query, "operationId")? else {
                return Err("thin curve producer is unresolved".into());
            };
            let native = operation
                .as_str()
                .and_then(|operation| operation.strip_suffix(".wireOp"))
                .ok_or("thin sketch producer is missing")?;
            let source_id = text(&query, "sketchEntityId")?;
            let key = id("entity", &format!("{native}/{source_id}"));
            let entity = inputs.sketch_entity(native, source_id)?;
            if directed.insert(key, entity).is_some() {
                return Err("thin directed selections repeat".into());
            }
        } else {
            let native = text(source_query, "featureId")?;
            for entity in inputs.sketch_entities(native)? {
                let key = id("entity", &format!("{native}/{}", text(entity, "entityId")?));
                if directed.insert(key, entity).is_some() {
                    return Err("thin directed selections repeat".into());
                }
            }
        }
    }

    for selected in &entities {
        let entity = directed
            .get(selected.as_str())
            .ok_or("thin curve has no stored directed selection")?;
        if super::boolean_field(entity, "isConstruction")? {
            return Err("thin profile selects construction geometry".into());
        }
        let geometry = entity
            .get("geometry")
            .ok_or("stored thin curve direction is missing")?;
        match text(geometry, "btType")? {
            "BTCurveGeometryLine-117" => {
                let dx = super::coordinate(geometry, "dirX")?;
                let dy = super::coordinate(geometry, "dirY")?;
                let start = super::coordinate(entity, "startParam")?;
                let end = super::coordinate(entity, "endParam")?;
                if dx.hypot(dy) == 0.0 || start == end {
                    return Err("stored thin line direction is degenerate".into());
                }
                reversed_interval |= end < start;
            }
            "BTCurveGeometryCircle-115" | "BTCurveGeometryEllipse-1189"
                if entity.get("btType").and_then(Value::as_str) == Some("BTMSketchCurve-4") =>
            {
                closed = true;
                clockwise = geometry
                    .get("clockwise")
                    .and_then(Value::as_bool)
                    .ok_or("stored thin curve sense is missing")?;
            }
            _ => return Err("stored thin curve direction is unresolved".into()),
        }
    }
    usage.account(&["wallShape"]);
    let length = |key| -> Reading<f64> {
        let value = features::quantity(features::parameter(source, key)?, false, history)?;
        if value < 0.0 {
            return Err("thin thickness is negative".into());
        }
        usage.account(&[key]);
        Ok(value)
    };
    let mut assumed = None;
    usage.account(&["flipWall"]);
    let thickness = if midplane {
        usage.account(&["thickness1", "thickness2"]);
        let value = length("thickness")?;
        if value == 0.0 {
            return Err("thin thickness is zero".into());
        }
        Thickness::Symmetric(dimension(source, "thickness", PositiveLength::new(value))?)
    } else {
        usage.account(&["thickness"]);
        let first = length("thickness1")?;
        let second = length("thickness2")?;
        if first == 0.0 && second == 0.0 {
            return Err("thin thickness is zero".into());
        }
        let flip = flip ^ clockwise;
        let bound_offsets = closed
            && entities.len() == 1
            && (formula(source, "thickness1") || formula(source, "thickness2"));
        if first == second && !bound_offsets {
            let total = first + second;
            if !total.is_finite() {
                return Err("thin thickness exceeds the finite range".into());
            }
            for key in ["thickness1", "thickness2"] {
                if formula(source, key) {
                    usage.remark(
                        key,
                        "contributes to the evaluated symmetric wall without a formula binding",
                    );
                }
            }
            Thickness::Symmetric(Dimension::Literal(
                PositiveLength::new(total).ok_or("thin thickness is zero")?,
            ))
        } else if entities.len() != 1 {
            return Err("thin side over multiple curves is unresolved".into());
        } else if second == 0.0 || first == 0.0 {
            let omitted = if first == 0.0 {
                "thickness1"
            } else {
                "thickness2"
            };
            if formula(source, omitted) {
                usage.remark(omitted, "evaluates to zero without a wall formula binding");
            }
            let (value, flip) = if first == 0.0 {
                (
                    dimension(source, "thickness2", PositiveLength::new(second))?,
                    !flip,
                )
            } else {
                (
                    dimension(source, "thickness1", PositiveLength::new(first))?,
                    flip,
                )
            };
            let (side, name) = match (closed, flip) {
                (true, false) => (WallSide::Outside, "outside"),
                (true, true) => (WallSide::Inside, "inside"),
                (false, false) => (WallSide::Right, "right"),
                (false, true) => (WallSide::Left, "left"),
            };
            if !closed && reversed_interval {
                assumed = Some(format!(
                    "the thin wall's {name} side over a line with endParam < startParam follows the stored line direction; the source convention for a reversed interval is unresolved (ONSHAPE-007)"
                ));
            }
            Thickness::OneSide {
                value: Some(value),
                side: Some(side),
            }
        } else if closed {
            let first = dimension(source, "thickness1", Length::new(first))?;
            let second = dimension(source, "thickness2", Length::new(second))?;
            let (outside, inside) = if flip {
                (second, first)
            } else {
                (first, second)
            };
            Thickness::Offsets {
                outside: Some(outside),
                inside: Some(inside),
            }
        } else {
            return Err("two-sided open thin offsets are unresolved".into());
        }
    };
    let symmetric = features::enabled(source, "symmetric")?;
    let depth = || -> Reading<_> {
        let value = features::length(source, "depth", history)?;
        dimension(source, "depth", Length::new(value))
    };
    usage.account(&["depth"]);
    let span = match features::value(source, "endBound") {
        Some("BLIND") if symmetric => Span::Symmetric {
            amount: Some(depth()?),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        },
        Some("BLIND") => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(depth()?)),
        },
        Some("THROUGH_ALL") => Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::ThroughAll),
        },
        _ => return Err("thin termination is unresolved".into()),
    };
    usage.account(&[
        "endBound",
        "endBoundEntityFace",
        "endBoundEntityBody",
        "endBoundEntityVertex",
        "symmetric",
        "operationType",
        "secondDirectionBound",
        "secondDirectionDepth",
        "secondDirectionOppositeDirection",
        "secondDirectionOppositeExtrudeDirection",
        "secondDirectionBoundEntityFace",
        "secondDirectionBoundEntityBody",
        "secondDirectionBoundEntityVertex",
        "hasSecondDirectionOffset",
        "secondDirectionOffsetDistance",
        "secondDirectionOffsetOppositeDirection",
        "secondDirectionDraftAngle",
        "secondDirectionDraftPullDirection",
        "draftAngle",
        "draftPullDirection",
        "offsetDistance",
        "offsetOppositeDirection",
    ]);
    usage.ignore_false(&[
        "hasOffset",
        "hasDraft",
        "hasSecondDirection",
        "hasSecondDirectionDraft",
    ]);
    let boolean = match features::operation(source)? {
        "new_body" => None,
        "join" => Some(BooleanOp::Join),
        "cut" => Some(BooleanOp::Cut),
        _ => Some(BooleanOp::Intersect),
    };
    Ok(Thin {
        curves: entities,
        reversed,
        span,
        thickness,
        boolean,
        assumed,
    })
}
