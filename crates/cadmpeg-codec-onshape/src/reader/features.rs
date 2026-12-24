// SPDX-License-Identifier: Apache-2.0
use std::borrow::Cow;

use serde_json::Value;

use super::expression::Dimension;
use super::history::{History, Staged};
use super::parameter::{self, Kind, Parameter, Row};
use super::refusal::{Cause, Control, Reading, Refusal};
use super::Report;
pub(super) const DRILL_TIP_ANGLE_TOLERANCE: f64 = 1e-9;
use super::operation::{End, Operation};
use super::selection::{Axis, Entities, Profile};
use super::{id, rows, sketch, text, topology};

pub(super) fn parameter<'a>(feature: &'a Value, key: &str) -> Reading<&'a Value> {
    let refuse = |reason| Refusal::new(Cause::Parameter(key.to_owned()), reason);
    let mut found = rows(feature, "parameters")
        .map_err(refuse)?
        .iter()
        .filter(|p| p.get("parameterId").and_then(Value::as_str) == Some(key));
    let result = found
        .next()
        .ok_or_else(|| refuse(format!("parameter {key} is missing")))?;
    if found.next().is_some() {
        return Err(refuse(format!("parameter {key} repeats")));
    }
    Ok(result)
}

pub(super) fn value<'a>(feature: &'a Value, key: &str) -> Option<&'a str> {
    parameter(feature, key).ok()?.get("value")?.as_str()
}

pub(super) fn check_symmetric_bound(feature: &Value) -> Reading<()> {
    if value(feature, "endBound") == Some("SYMMETRIC") {
        for key in ["hasSecondDirection", "hasOffset"] {
            if enabled(feature, key)? {
                return Err(Refusal::new(
                    Cause::Parameter(key.to_owned()),
                    format!("SYMMETRIC endBound with {key} is not proved"),
                ));
            }
        }
        enabled(feature, "oppositeDirection")?;
        enabled(feature, "oppositeExtrudeDirection")?;
    }
    Ok(())
}

fn symmetric_depth_assumed(feature: &Value, report: &mut Report) -> Reading<()> {
    report.push_coded(
        text(feature, "name").or_else(|_| text(feature, "featureId"))?,
        crate::loss::OnshapeLossCode::SymmetricDepthAssumed,
        "legacy SYMMETRIC depth is assumed to be the total distance between caps, half on each side of the sketch plane",
    );
    Ok(())
}

/// The profile of a solid or thin extrude, or none where it is a body face.
fn extrude_profile(
    feature: &Value,
    thin: bool,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
) -> Reading<Option<Profile>> {
    if !thin && value(feature, "bodyType") != Some("SOLID") {
        return Err("non-solid extrudes are not supported yet".into());
    }
    if !thin && body_face_profile(feature, "entities")? {
        face_profile(feature, ordinal, inputs)?;
        return Ok(None);
    }
    if !thin {
        return profile(feature, "entities", inputs).map(Some);
    }
    let wall = profile(feature, "wallShape", inputs)?;
    Ok(Some(Profile::Entities(super::thin::profile(
        wall,
        &inputs.sketches.borrow(),
    )?)))
}

/// The row that states whether an extrude runs against its profile normal.
pub(super) fn extrude_reversal_key(feature: &Value) -> &'static str {
    const CURRENT: &str = "oppositeExtrudeDirection";
    if parameter(feature, CURRENT).is_ok() {
        CURRENT
    } else {
        "oppositeDirection"
    }
}

/// The second row that a versioned hole can store for each of these parameters.
const VERSIONED_HOLE_ROWS: [(&str, &str); 14] = [
    ("style", "styleV2"),
    ("endStyle", "endStyleV2"),
    ("holeDiameter", "holeDiameterV2"),
    ("tapDrillDiameter", "tapDrillDiameterV2"),
    ("majorDiameter", "majorDiameterV2"),
    ("cBoreDiameter", "cBoreDiameterV2"),
    ("cBoreDepth", "cBoreDepthV2"),
    ("cSinkDiameter", "cSinkDiameterV2"),
    ("cSinkAngle", "cSinkAngleV2"),
    ("holeDepth", "holeDepthV2"),
    ("tipAngle", "tipAngleV2"),
    ("depthToTip", "depthToTipV2"),
    ("tappedDepth", "tappedDepthV2"),
    ("isTappedThrough", "isTappedThroughV2"),
];

/// Whether `key` names a second row that `hole_key` reads.
pub(super) fn versioned_hole_row(key: &str) -> bool {
    VERSIONED_HOLE_ROWS
        .iter()
        .any(|(_, versioned)| *versioned == key)
}

/// Whether a hole's V2 rows take precedence over its legacy rows.
pub(super) fn versioned_hole(feature: &Value) -> bool {
    feature.get("featureType").and_then(Value::as_str) == Some("hole")
        && (enabled(feature, "isV2") == Ok(true) || value(feature, "holeVersion") == Some("V3"))
}

/// The id of the row that states the parameter `key` of `feature`: in a versioned hole the
/// V2 row, where the record has one.
pub(super) fn hole_key<'k>(feature: &Value, key: &'k str) -> &'k str {
    if !versioned_hole(feature) {
        return key;
    }
    VERSIONED_HOLE_ROWS
        .iter()
        .find(|(legacy, _)| *legacy == key)
        .map(|(_, versioned)| *versioned)
        .filter(|versioned| parameter(feature, versioned).is_ok())
        .unwrap_or(key)
}

pub(super) fn symmetric_extrude(feature: &Value) -> Reading<bool> {
    let flag = enabled(feature, "symmetric")?;
    Ok(value(feature, "endBound") == Some("SYMMETRIC") || flag)
}

pub(super) fn enabled(feature: &Value, key: &str) -> Reading<bool> {
    if !rows(feature, "parameters")?
        .iter()
        .any(|p| p.get("parameterId").and_then(Value::as_str) == Some(key))
    {
        return Ok(false);
    }
    required_boolean(feature, key)
}
pub(super) fn required_boolean(feature: &Value, key: &str) -> Reading<bool> {
    parameter(feature, key)?
        .get("value")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            Refusal::new(
                Cause::Parameter(key.to_owned()),
                format!("parameter {key} must be Boolean"),
            )
        })
}
pub(super) fn quantity(parameter: &Value, angle: bool, history: &History) -> Reading<f64> {
    let dimension = if angle {
        Dimension::Angle
    } else {
        Dimension::Length
    };
    let evaluated = parameter.get("expression").map(|source| {
        let text = source
            .as_str()
            .ok_or("quantity expression must be a string")?;
        super::expression::evaluate(text, dimension, history)
            .map(|value| value.value)
            .or_else(|reason| {
                let Some((scalar, unit)) = text.trim().rsplit_once(char::is_whitespace) else {
                    return Err(reason);
                };
                let Some((factor, actual, _)) = super::expression::unit(unit) else {
                    return Err(reason);
                };
                if actual != dimension {
                    return Err(reason);
                }
                let value =
                    super::expression::evaluate(scalar, Dimension::Scalar, history)?.value * factor;
                value.is_finite().then_some(value).ok_or(reason)
            })
    });
    if let Some(Ok(value)) = evaluated {
        return Ok(value);
    }
    super::expression::stored(parameter, dimension).ok_or_else(|| match evaluated {
        Some(Err(reason)) => reason,
        _ => "quantity has no finite value in supported units".into(),
    })
}

pub(super) fn length(feature: &Value, key: &str, history: &History) -> Reading<f64> {
    let refuse = |reason: String| Refusal::new(Cause::Parameter(key.to_owned()), reason);
    let n = quantity(parameter(feature, key)?, false, history)
        .map_err(|refusal| refuse(refusal.within(key).reason))?;
    if n > 0.0 {
        Ok(n)
    } else {
        Err(refuse(format!(
            "{key} must have a positive resolved length"
        )))
    }
}

pub(super) fn queries<'a>(feature: &'a Value, key: &str) -> Reading<&'a [Value]> {
    let refuse = |reason| Refusal::new(Cause::Parameter(key.to_owned()), reason);
    let list = rows(parameter(feature, key)?, "queries").map_err(refuse)?;
    if list.is_empty() {
        Err(refuse(format!("{key} has no resolved queries")))
    } else {
        Ok(list)
    }
}

/// A feature from a `FeatureScript` namespace rather than a built-in feature.
pub(super) fn is_custom(feature: &Value) -> bool {
    feature
        .get("namespace")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn present_scope(feature: &Value, key: &str) -> Reading<bool> {
    if rows(feature, "parameters")?
        .iter()
        .any(|parameter| parameter.get("parameterId").and_then(Value::as_str) == Some(key))
    {
        let list = rows(parameter(feature, key)?, "queries")
            .map_err(|reason| Refusal::new(Cause::Parameter(key.to_owned()), reason))?;
        Ok(!list.is_empty())
    } else {
        Ok(false)
    }
}

pub(super) fn body_face_profile(feature: &Value, key: &str) -> Reading<bool> {
    if !rows(feature, "parameters")?
        .iter()
        .any(|p| p.get("parameterId").and_then(Value::as_str) == Some(key))
    {
        return Ok(false);
    }
    let queries = rows(parameter(feature, key)?, "queries")?;
    Ok(!queries.is_empty()
        && queries.iter().all(|query| {
            query
                .get("queryString")
                .and_then(Value::as_str)
                .is_some_and(|script| {
                    ["CAP_FACE", "SWEPT_FACE", "SPLIT"]
                        .iter()
                        .any(|form| script.contains(form))
                        && script.contains("makeQuery")
                        && !script.contains("SKETCH_REGION")
                })
        }))
}

pub(super) fn face_profile(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
) -> Reading<()> {
    let state = load(inputs, ordinal, feature)?;
    let faces = state
        .selection(feature, "entities", topology::OperandKind::Face)
        .map_err(|refusal| Refusal::new(Cause::BodyFaceProfile, refusal.reason))?;
    state
        .require_profile_plane(&faces)
        .map_err(|reason| Refusal::new(Cause::BodyFaceProfile, reason))?;
    Ok(())
}

pub(super) fn profile(
    feature: &Value,
    key: &str,
    inputs: &topology::Inputs<'_>,
) -> Reading<Profile> {
    let selection = (text(feature, "featureId")?.to_owned(), key.to_owned());
    if let Some(profile) = inputs.profiles.borrow().get(&selection) {
        return profile.clone();
    }
    let profile = decode_profile(feature, key, inputs)
        .map_err(|refusal| Refusal::new(Cause::Profile, refusal));
    inputs
        .profiles
        .borrow_mut()
        .insert(selection, profile.clone());
    profile
}

fn decode_profile(feature: &Value, key: &str, inputs: &topology::Inputs<'_>) -> Reading<Profile> {
    inputs
        .regions
        .try_borrow()
        .map_err(|_| "the sketch-region recovery state is already in use")?
        .check()?;
    let query = queries(feature, key)?;
    if key == "surfaceEntities"
        && feature.get("featureType").and_then(Value::as_str) == Some("extrude")
        && query.iter().all(|query| {
            super::query::resolved_leaves(query).is_ok_and(|leaves| {
                leaves
                    .iter()
                    .all(|leaf| leaf["queryType"] == "SKETCH_ENTITY")
            })
        })
    {
        return sketch_entities(query, &inputs.sketches.borrow(), "EDGE").map(Profile::Entities);
    }
    if query.iter().all(|q| {
        super::query::resolved(q)
            .is_ok_and(|q| q.get("queryType").and_then(Value::as_str) == Some("SKETCH_ENTITY"))
    }) {
        return sketch_entities(
            query,
            &inputs.sketches.borrow(),
            if value(feature, "bodyType") == Some("THIN") {
                "EDGE"
            } else {
                "VERTEX"
            },
        )
        .map(Profile::Entities);
    }
    if query.iter().any(|q| {
        q.get("queryString")
            .and_then(Value::as_str)
            .is_some_and(super::query::is_expression)
    }) {
        return Ok(super::regions::profile(query, inputs)?);
    }
    let [query] = query else {
        return Err("multiple profile queries are not supported yet".into());
    };
    let query = &region_query(query);
    if query
        .get("deterministicIds")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
        && !whole_sketch_region_query(query)
    {
        return single_region_subset(query, inputs)
            .map_err(|_| "deterministic sketch-region subsets are not supported yet".into());
    }
    if !matches!(
        query.get("btType").and_then(Value::as_str),
        Some(
            "BTMIndividualSketchRegionQuery-140"
                | "BTMIndividualSketchUniqueVerticesQuery-1472"
                | "BTMIndividualCreatedByQuery-137"
        )
    ) {
        return Err("the sketch query is not supported yet".into());
    }
    let sketch_id = id("sketch", text(query, "featureId")?);
    let sketches = inputs.sketches.borrow();
    let Some(solved) = sketch::find(&sketches, &sketch_id) else {
        return Err("the selected sketch has no resolved geometry and plane".into());
    };
    if solved.has_native_geometry() {
        return Err("the selected sketch contains unresolved geometry".into());
    }
    let sketch = solved.id.clone();
    drop(sketches);
    if super::boolean_field(query, "filterInnerLoops")? {
        if query.get("btType").and_then(Value::as_str) != Some("BTMIndividualSketchRegionQuery-140")
        {
            return Err("filtered inner sketch regions are not supported yet".into());
        }
        let stored = query
            .get("deterministicIds")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        return Ok(super::regions::filtered_profile(&sketch, stored, inputs)?);
    }
    Ok(Profile::Sketch(sketch))
}

fn single_region_subset(query: &Value, inputs: &topology::Inputs<'_>) -> Reading<Profile> {
    if query.get("btType").and_then(Value::as_str) != Some("BTMIndividualSketchRegionQuery-140")
        || !matches!(
            query.get("filterInnerLoops"),
            None | Some(Value::Bool(false))
        )
    {
        return Err("the sketch-region subset is unresolved".into());
    }
    let sketch_id = id("sketch", text(query, "featureId")?);
    let sketches = inputs.sketches.borrow();
    let solved = sketch::find(&sketches, &sketch_id)
        .ok_or("the selected sketch has no resolved geometry and plane")?;
    if solved.has_native_geometry() {
        return Err("the selected sketch contains unresolved geometry".into());
    }
    let sketch = solved.id.clone();
    drop(sketches);
    if !super::regions::single_region(&sketch, inputs)? {
        return Err("the sketch-region subset is unresolved".into());
    }
    Ok(Profile::Sketch(sketch))
}

/// A plain `BTMIndividualQuery-138` whose string is `qSketchRegion(id + "<sketch>", <flag>)` as the
/// `BTMIndividualSketchRegionQuery-140` that states the same sketch and flag.
fn region_query(query: &Value) -> Cow<'_, Value> {
    let parsed = (query.get("btType").and_then(Value::as_str) == Some("BTMIndividualQuery-138"))
        .then(|| query.get("queryString").and_then(Value::as_str))
        .flatten()
        .and_then(sketch_region_string);
    let Some((sketch, filter_inner_loops)) = parsed else {
        return Cow::Borrowed(query);
    };
    let mut region = query.clone();
    region["btType"] = Value::from("BTMIndividualSketchRegionQuery-140");
    region["featureId"] = Value::from(sketch);
    region["filterInnerLoops"] = Value::from(filter_inner_loops);
    Cow::Owned(region)
}

/// The sketch feature id and the flag of `query = qSketchRegion(id + "<sketch>", <flag>);`.
fn sketch_region_string(string: &str) -> Option<(String, bool)> {
    let rest = string.trim().strip_prefix("query")?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix("qSketchRegion")?.trim_start();
    let rest = rest.strip_prefix('(')?.trim_start();
    let rest = rest.strip_prefix("id")?.trim_start();
    let rest = rest.strip_prefix('+')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let (sketch, rest) = rest.split_once('"')?;
    if sketch.is_empty() || sketch.contains('\\') {
        return None;
    }
    let rest = rest.trim_start().strip_prefix(',')?.trim_start();
    let (flag, rest) = if let Some(rest) = rest.strip_prefix("true") {
        (true, rest)
    } else {
        (false, rest.strip_prefix("false")?)
    };
    let rest = rest.trim_start().strip_prefix(')')?.trim_start();
    rest.trim_start_matches(';')
        .trim()
        .is_empty()
        .then(|| (sketch.to_owned(), flag))
}

/// A sketch-region query whose query string selects every region of its sketch. Its
/// `deterministicIds` are the regions that string resolved to at the last regeneration, so the
/// string, not the list, is the selection.
fn whole_sketch_region_query(query: &Value) -> bool {
    let (Some("BTMIndividualSketchRegionQuery-140"), Some(sketch), Some(string)) = (
        query.get("btType").and_then(Value::as_str),
        query.get("featureId").and_then(Value::as_str),
        query.get("queryString").and_then(Value::as_str),
    ) else {
        return false;
    };
    let inner = match query.get("filterInnerLoops").and_then(Value::as_bool) {
        Some(true) => "true",
        Some(false) | None => "false",
    };
    let expected = format!("query=qSketchRegion(id+\"{sketch}\",{inner});");
    let stripped: String = string.chars().filter(|c| !c.is_whitespace()).collect();
    // The literal keeps its exact text, so ids that differ only in whitespace stay distinct.
    string.contains(&format!("\"{sketch}\""))
        && stripped == expected.replace(char::is_whitespace, "")
}
fn sketch_entities(
    queries: &[Value],
    sketches: &[sketch::SolvedSketch],
    entity_type: &str,
) -> Reading<Entities> {
    let mut selected = sketch_entities_in_order(queries, sketches, entity_type)?;
    selected.entities.sort();
    Ok(selected)
}

pub(super) fn sketch_entities_in_order(
    queries: &[Value],
    sketches: &[sketch::SolvedSketch],
    entity_type: &str,
) -> Reading<Entities> {
    sketch_entity_selection(queries, sketches, entity_type, false)
}

pub(super) fn sketch_path_entities(
    queries: &[Value],
    sketches: &[sketch::SolvedSketch],
) -> Reading<Entities> {
    sketch_entity_selection(queries, sketches, "EDGE", true)
}

fn sketch_entity_selection(
    queries: &[Value],
    sketches: &[sketch::SolvedSketch],
    entity_type: &str,
    multiple_sketches: bool,
) -> Reading<Entities> {
    let mut selected: Option<Entities> = None;
    for source in queries {
        for query in super::query::resolved_leaves(source)? {
            if text(&query, "queryType")? != "SKETCH_ENTITY"
                || text(&query, "historyType")? != "CREATION"
                || text(&query, "entityType")? != entity_type
            {
                return Err("this sketch entity selection is not supported yet".into());
            }
            let [operation] = rows(&query, "operationId")? else {
                return Err("a sketch entity needs one source operation".into());
            };
            let operation = operation
                .as_str()
                .ok_or("the source sketch operation is not supported yet")?;
            let native = operation.strip_suffix(".wireOp").unwrap_or(operation);
            let sketch = id("sketch", native);
            if !multiple_sketches
                && selected
                    .as_ref()
                    .is_some_and(|selected| selected.sketch.as_str() != sketch)
            {
                return Err("selections from multiple sketches are not supported yet".into());
            }
            let entity_id = id(
                "entity",
                &format!("{native}/{}", text(&query, "sketchEntityId")?),
            );
            let (sketch, entity) = sketches
                .iter()
                .find_map(|sketch| Some((sketch, sketch.entity(&entity_id)?)))
                .ok_or("the selected sketch entity has no solved geometry")?;
            if entity_type == "VERTEX" && entity.geometry.kind() != "point" {
                return Err(
                    "hole locations on sketch curve endpoints are not supported yet".into(),
                );
            }
            if entity_type == "EDGE" && entity.geometry.kind() == "point" {
                return Err("the selected sketch entity is not a curve".into());
            }
            let selected = selected.get_or_insert_with(|| Entities {
                sketch: sketch.id.clone(),
                entities: Vec::new(),
            });
            if selected.entities.contains(&entity.id) {
                return Err("the sketch selection repeats an entity".into());
            }
            selected.entities.push(entity.id.clone());
        }
    }
    Ok(selected.ok_or("the sketch selection is empty")?)
}
pub(super) fn datum_plane(feature: &Value, key: &str) -> Reading<Option<String>> {
    let queries = queries(feature, key)?;
    let [source] = queries else {
        return Ok(None);
    };
    let leaves = super::query::resolved_leaves(source)?;
    let [leaf] = leaves.as_slice() else {
        return Ok(None);
    };
    if leaf.get("queryType").and_then(Value::as_str) != Some("DUMMY")
        || leaf.get("entityType").and_then(Value::as_str) != Some("FACE")
        || leaf.get("historyType").and_then(Value::as_str) != Some("CREATION")
    {
        return Ok(None);
    }
    let [operation] = rows(leaf, "operationId")? else {
        return Ok(None);
    };
    Ok(operation
        .as_str()
        .and_then(|operation| operation.strip_suffix(".planeOp"))
        .map(str::to_owned))
}

/// The construction planes that bound an extrude, by the parameter that names them.
pub(super) fn plane_bounds(
    feature: &Value,
    history: &History,
) -> std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> {
    let mut bounds = std::collections::BTreeMap::new();
    if feature.get("featureType").and_then(Value::as_str) != Some("extrude") {
        return bounds;
    }
    let start = enabled(feature, "startOffset").unwrap_or(false)
        && value(feature, "startOffsetBound") == Some("ENTITY");
    for (key, active) in [
        (
            "endBoundEntityFace",
            value(feature, "endBound") == Some("UP_TO_SURFACE"),
        ),
        ("startOffsetEntity", start),
    ] {
        if !active {
            continue;
        }
        if let Ok(Some(native)) = datum_plane(feature, key) {
            if history.plane(&native).is_ok() {
                bounds.insert(
                    key.to_owned(),
                    std::collections::BTreeMap::from([(native.clone(), native)]),
                );
            }
        }
    }
    bounds
}

/// The selected sketch line of a revolve axis, a construction line or a line that a sketch
/// mirror produced.
pub(super) fn sketch_axis(feature: &Value, sketches: &[sketch::SolvedSketch]) -> Reading<Axis> {
    line_axis(feature, sketches).map_err(|refusal| Refusal::new(Cause::Axis, refusal))
}

fn line_axis(feature: &Value, sketches: &[sketch::SolvedSketch]) -> Reading<Axis> {
    let selected = sketch_entities(queries(feature, "axis")?, sketches, "EDGE")?;
    let [line] = selected.entities.as_slice() else {
        return Err("a revolve axis needs exactly one sketch line".into());
    };
    let entity = sketch::find_entity(sketches, line.as_str()).ok_or("the axis line is missing")?;
    if entity.geometry.kind() != "line" {
        return Err(
            "the selected revolve axis is not a sketch line; this axis is not supported yet".into(),
        );
    }
    let sketch = sketch::find(sketches, selected.sketch.as_str())
        .ok_or("the axis sketch has no resolved frame")?;
    let frame = sketch.frame;
    let origin = frame.origin;
    let u = frame.u_axis;
    let normal = frame.normal;
    let v = topology::cross(normal, u);
    let world = |key: &str| -> Reading<[f64; 3]> {
        let point = entity.geometry.at(key)?;
        let a = point.u;
        let b = point.v;
        let [ox, oy, oz] = origin;
        let [ux, uy, uz] = u;
        let [vx, vy, vz] = v;
        Ok([
            ox + a * ux + b * vx,
            oy + a * uy + b * vy,
            oz + a * uz + b * vz,
        ])
    };
    let start = world("start")?;
    let end = world("end")?;
    Ok(Axis {
        origin: start,
        direction: topology::unit(topology::sub(end, start))?,
        line: Some((sketch.id.clone(), line.clone())),
    })
}

pub(super) fn operation(feature: &Value) -> Reading<&'static str> {
    match value(feature, "operationType") {
        Some("NEW") => Ok("new_body"),
        Some("ADD") => Ok("join"),
        Some("REMOVE") => Ok("cut"),
        Some("INTERSECT") => Ok("intersect"),
        _ => Err("the Boolean operation is not supported yet".into()),
    }
}
pub(super) fn owned_formula(
    feature: &Value,
    ordinal: usize,
    key: &str,
    role: &'static str,
    dimension: Dimension,
    history: &History,
    staged: &mut Staged,
) -> Reading<()> {
    if parameter(feature, key)?
        .get("expression")
        .and_then(Value::as_str)
        .is_some_and(|expression| expression.contains('#'))
    {
        if let Some(parameter) = formula(feature, ordinal, key, role, dimension, history)? {
            staged.parameters.push(parameter);
        }
    }
    Ok(())
}

/// The quantity `key` of `feature`, the one after the `owned` quantities of
/// the feature, where the record states it by a formula.
pub(super) fn formula(
    feature: &Value,
    ordinal: usize,
    key: &str,
    role: &'static str,
    dimension: Dimension,
    history: &History,
) -> Reading<Option<Parameter>> {
    let source = parameter(feature, key)?;
    let Some(expression) = source
        .get("expression")
        .and_then(Value::as_str)
        .filter(|expression| !super::expression::literal(expression))
    else {
        return Ok(None);
    };
    let definition = super::expression::definition(source, dimension, history)?;
    let value = super::expression::evaluate(expression, dimension, history)
        .ok()
        .map(|evaluated| evaluated.value)
        .or_else(|| super::expression::stored(source, dimension));
    let native = text(feature, "featureId")?;
    let index = rows(feature, "parameters")?
        .iter()
        .position(|row| std::ptr::eq(row, source))
        .unwrap_or_default();
    Ok(Some(Parameter {
        id: parameter::mint(&format!("{native}/{key}"))?,
        owner: Some(parameter::owner(native)?),
        name: format!("{key}{ordinal}"),
        dimension,
        value,
        definition,
        kind: Kind::Quantity(role),
        row: Row::new(source, dimension, ordinal, index),
    }))
}

pub(super) fn report_evaluated_variables(
    feature: &Value,
    history: &History,
    extra: &[Parameter],
    report: &mut Report,
) -> Reading<()> {
    let native = text(feature, "featureId")?;
    let owner = id("feature", native);
    let name = feature
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(native);
    for row in rows(feature, "parameters").unwrap_or(&[]) {
        let (Some(key), Some(true)) = (
            row.get("parameterId").and_then(Value::as_str),
            row.get("expression")
                .and_then(Value::as_str)
                .map(|e| e.contains('#')),
        ) else {
            continue;
        };
        let unused = match (key, text(feature, "featureType")) {
            ("depth", Ok("extrude")) => {
                !matches!(value(feature, "endBound"), Some("BLIND" | "SYMMETRIC"))
            }
            ("angle", Ok("revolve")) => {
                value(feature, "revolveType") == Some("FULL") || enabled(feature, "fullRevolve")?
            }
            (_, Ok("hole")) if hole_key(feature, key) != key => true,
            ("tappedDepth" | "tappedDepthV2", Ok("hole")) => {
                !tapped_standard(feature) || tap_through(feature)?
            }
            ("tipAngle" | "tipAngleV2", Ok("hole")) => tip_angle_preset(feature).is_some(),
            ("turns" | "angle" | "pitch", Ok("sweep")) => !enabled(feature, "hasTwist")?,
            ("scaleFactor", Ok("sweep")) => !enabled(feature, "hasScale")?,
            _ => false,
        };
        let driven = unused
            || history.parameters.iter().chain(extra).any(|p| {
                p.owner.as_ref().is_some_and(|o| o.as_str() == owner)
                    && p.id.as_str() == id("parameter", &format!("{native}/{key}"))
            });
        if !driven {
            report.push_coded(
                name,
                crate::loss::OnshapeLossCode::VariableEvaluated,
                format!("{key} uses Part Studio variables; kept as its evaluated value, since driving this value from a parameter is not supported yet"),
            );
        }
    }
    Ok(())
}

pub(super) struct ValidatedDependencies {
    pub(super) producers:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    pub(super) identities: super::design::DependencyIdentities,
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|known| known == item) {
        list.push(item.to_owned());
    }
}

pub(super) fn validate_dependencies(
    source: &Value,
    operation: &Operation,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
    report: &mut Report,
    name: &str,
) -> Reading<ValidatedDependencies> {
    let body_faces = matches!(operation, Operation::Extrude { .. })
        && value(source, "bodyType") != Some("THIN")
        && body_face_profile(source, "entities")?;
    let source_feature = source;
    let mut superseded = 0usize;
    let mut stored_sketch_plane = false;
    let mut dependencies =
        std::collections::BTreeMap::<String, std::collections::BTreeMap<String, String>>::new();
    let mut identities = super::design::DependencyIdentities::default();
    if matches!(operation, Operation::Sketch) && sketch::built_in_frame(source)
        || matches!(operation, Operation::OffsetPlane) && super::planes::built_in(source)
    {
        return Ok(ValidatedDependencies {
            producers: dependencies,
            identities,
        });
    }
    let reference = |native: &str| -> Reading<()> {
        let feature = id("feature", native);
        if history.features.contains_key(&feature) {
            return Ok(());
        }
        Err(format!("feature dependency {native:?} is unresolved before this feature").into())
    };
    let parameters = rows(source, "parameters")?;
    let hole_profile = if parameters
        .iter()
        .any(|p| p.get("parameterId").and_then(Value::as_str) == Some("locations"))
    {
        "locations"
    } else {
        "entities"
    };
    for parameter in parameters {
        let key = text(parameter, "parameterId")?;
        if let (Operation::Extrude { end, .. }, "endBound", Some("UP_TO_NEXT")) =
            (operation, key, value(source, "endBound"))
        {
            let End::Face(face) = end else {
                return Err("UP_TO_NEXT producer selection is missing".into());
            };
            for face in &face.ids {
                let producer = inputs.producer(ordinal, face, topology::OperandKind::Face)?;
                reference(&producer)?;
                dependencies
                    .entry(key.to_owned())
                    .or_default()
                    .insert(face.clone(), producer);
            }
            continue;
        }
        if matches!(value(source, "splitType"), Some("PART" | "FACE"))
            && matches!(key, "tool" | "faceTools")
        {
            if let Some(native) = datum_plane(source, key)? {
                if matches!(native.as_str(), "Top" | "Front" | "Right") {
                    continue;
                }
                history.plane(&native)?;
                reference(&native)?;
                dependencies
                    .entry(key.to_owned())
                    .or_default()
                    .insert(native.clone(), native);
                continue;
            }
        }
        let consumed = match operation {
            Operation::OffsetPlane => key == "entities",
            Operation::Sketch => key == "sketchPlane",
            Operation::Extrude { .. } => {
                key == if value(source, "bodyType") == Some("THIN") {
                    "wallShape"
                } else {
                    "entities"
                } || key == "endBoundEntityFace"
                    && value(source, "endBound") == Some("UP_TO_SURFACE")
                    || key == "startOffsetEntity"
                        && enabled(source, "startOffset")?
                        && value(source, "startOffsetBound") == Some("ENTITY")
                    || key == "booleanScope" && value(source, "operationType") != Some("NEW")
            }
            Operation::Revolve => {
                matches!(key, "entities" | "axis")
                    || key == "booleanScope" && value(source, "operationType") != Some("NEW")
            }
            Operation::Sweep => {
                matches!(key, "profiles" | "path")
                    || key == "booleanScope" && value(source, "operationType") != Some("NEW")
            }
            Operation::Fillet { .. } | Operation::Chamfer { .. } | Operation::Shell => {
                key == "entities"
            }
            Operation::Hole => key == "scope" || key == hole_profile,
            Operation::StoredGeometry
            | Operation::Variable
            | Operation::Helix
            | Operation::Cut
            | Operation::Native => false,
        };
        if !consumed {
            continue;
        }
        if matches!(operation, Operation::Sweep) && key == "path" {
            for source in rows(parameter, "queries")? {
                for query in super::query::resolved_leaves(source)? {
                    if query.get("featureId").is_some() {
                        push_unique(&mut identities.feature_ids, text(&query, "featureId")?);
                    }
                    for operation in rows(&query, "operationId")? {
                        let full = operation
                            .as_str()
                            .ok_or("the sweep path producer is unresolved")?;
                        push_unique(&mut identities.operation_ids, full);
                        let native = full
                            .strip_suffix(".wireOp")
                            .or_else(|| full.strip_suffix(".opHelix"))
                            .ok_or("the sweep path producer is unresolved")?;
                        reference(native)?;
                        dependencies
                            .entry(key.to_owned())
                            .or_default()
                            .insert(native.to_owned(), native.to_owned());
                    }
                }
            }
            continue;
        }
        'queries: for source in rows(parameter, "queries")? {
            let named = super::query::resolved_leaves(&region_query(source))?;
            let mut explicit = Vec::new();
            for operand in &named {
                if operand.get("featureId").is_some() {
                    let native = text(operand, "featureId")?;
                    push_unique(&mut identities.feature_ids, native);
                    push_unique(&mut explicit, native);
                }
                if let Some(native) = operand
                    .get("queryString")
                    .and_then(Value::as_str)
                    .and_then(sketch::dummy_plane_operation)
                {
                    push_unique(&mut identities.operation_ids, &format!("{native}.planeOp"));
                    push_unique(&mut explicit, &native);
                }
                if operand.get("operationId").is_some() {
                    for operation in rows(operand, "operationId")? {
                        let full = operation
                            .as_str()
                            .ok_or("feature dependency operation is unresolved")?;
                        push_unique(&mut identities.operation_ids, full);
                        let native = if operand.get("queryType").and_then(Value::as_str)
                            == Some("SKETCH_ENTITY")
                        {
                            full.strip_suffix(".wireOp").unwrap_or(full)
                        } else {
                            full.rsplit_once('.')
                                .ok_or("feature dependency operation is unresolved")?
                                .0
                        };
                        push_unique(&mut explicit, native);
                    }
                }
            }
            let historical = match (operation, key) {
                (
                    Operation::Extrude { .. } | Operation::Revolve | Operation::Sweep,
                    "booleanScope",
                )
                | (Operation::Hole, "scope") => Some(topology::OperandKind::Body),
                (Operation::OffsetPlane, "entities")
                | (Operation::Sketch, "sketchPlane")
                | (Operation::Extrude { .. }, "endBoundEntityFace")
                | (Operation::Extrude { .. }, "startOffsetEntity") => {
                    Some(topology::OperandKind::Face)
                }
                (Operation::Fillet { .. } | Operation::Chamfer { .. }, "entities") => {
                    Some(topology::OperandKind::Edge)
                }
                (Operation::Extrude { .. }, "entities") if body_faces => {
                    Some(topology::OperandKind::Face)
                }
                (Operation::Shell, "entities") => Some(topology::OperandKind::Face),
                (Operation::Revolve, "axis")
                    if !named.iter().any(|leaf| {
                        leaf.get("queryType").and_then(Value::as_str) == Some("SKETCH_ENTITY")
                    }) =>
                {
                    Some(topology::OperandKind::Edge)
                }
                _ => None,
            };
            let mut leaf_ids = Vec::new();
            if source.get("deterministicIds").is_some() {
                for native in rows(source, "deterministicIds")? {
                    leaf_ids.push(
                        native
                            .as_str()
                            .ok_or("feature dependency deterministic id must be a string")?,
                    );
                }
            } else {
                for operand in &named {
                    if operand.get("deterministicIds").is_some() {
                        for native in rows(operand, "deterministicIds")? {
                            leaf_ids.push(
                                native.as_str().ok_or(
                                    "feature dependency deterministic id must be a string",
                                )?,
                            );
                        }
                    }
                }
            }
            let mut producers = Vec::new();
            if let Some(kind) = historical.filter(|_| {
                (!leaf_ids.is_empty()
                    || source.get("deterministicIds").is_some()
                    || named
                        .iter()
                        .any(|operand| operand.get("deterministicIds").is_some()))
                    && !explicit.iter().any(|native| history.plane(native).is_ok())
            }) {
                // A creation query names the feature that made the operand; a later
                // feature may have re-identified it, and that feature produces the
                // stored id.
                let created = source.get("historyType").and_then(Value::as_str) == Some("CREATION")
                    || named.iter().any(|operand| {
                        operand.get("historyType").and_then(Value::as_str) == Some("CREATION")
                    });
                let untyped = source.get("historyType").is_none()
                    && named
                        .iter()
                        .all(|operand| operand.get("historyType").is_none());
                if leaf_ids.is_empty() {
                    return Err("feature dependency selection is empty".into());
                }
                let face_axis = matches!((operation, key), (Operation::Revolve, "axis"));
                for selected in leaf_ids {
                    let producer = match inputs.producer(ordinal, selected, kind) {
                        Err(reason) if face_axis => inputs
                            .producer(ordinal, selected, topology::OperandKind::Face)
                            .map_err(|_| reason)?,
                        Err(reason)
                            if matches!((operation, key), (Operation::Sketch, "sketchPlane"))
                                && matches!(
                                    reason.as_str(),
                                    "feature dependency topology producer is unresolved"
                                        | "feature dependency topology id has no rollback producer"
                                )
                                && inputs
                                    .sketch_plane(text(source_feature, "featureId")?)?
                                    .is_some() =>
                        {
                            stored_sketch_plane = true;
                            continue 'queries;
                        }
                        found => found?,
                    };
                    superseded += explicit
                        .iter()
                        .filter(|named| {
                            *named != &producer
                                && untyped
                                && inputs.created_before(named, &producer)
                        })
                        .count();
                    if explicit.iter().any(|named| {
                        named != &producer
                            && !((created || untyped) && inputs.created_before(named, &producer))
                    }) {
                        return Err(
                            "feature dependency explicit producer contradicts stored topology"
                                .into(),
                        );
                    }
                    dependencies
                        .entry(key.to_owned())
                        .or_default()
                        .insert(selected.to_owned(), producer.clone());
                    producers.push(producer);
                }
                if created || superseded > 0 {
                    for named in explicit.iter().rev() {
                        if !producers.contains(named) {
                            producers.insert(0, named.clone());
                        }
                    }
                }
            } else {
                producers = explicit;
                if producers.is_empty() && !leaf_ids.is_empty() {
                    producers = same_id_producers(parameter, &leaf_ids)?;
                }
                for producer in &producers {
                    dependencies
                        .entry(key.to_owned())
                        .or_default()
                        .insert(producer.clone(), producer.clone());
                }
            }
            if let Operation::Fillet { edges, .. } | Operation::Chamfer { edges, .. } = operation {
                for edge in &edges.ids {
                    let producer = inputs.producer(ordinal, edge, topology::OperandKind::Edge)?;
                    dependencies
                        .entry(key.to_owned())
                        .or_default()
                        .insert(edge.clone(), producer.clone());
                    if !producers.contains(&producer) {
                        producers.push(producer);
                    }
                }
            }
            if producers.is_empty() {
                return Err("feature dependency has no resolved producer".into());
            }
            for producer in producers {
                reference(&producer)?;
            }
        }
    }
    if stored_sketch_plane {
        report.push_coded(
            name,
            crate::loss::OnshapeLossCode::SketchFaceProducerUnresolved,
            "the sketch face's producing feature is not resolved; kept the stored sketch plane; placement does not follow edits of that face",
        );
    }
    if body_faces {
        report.push_coded(
            name,
            crate::loss::OnshapeLossCode::ExtrudeFaceOrientationAssumed,
            "assumed that face orientation true keeps the surface normal and false reverses it",
        );
    }
    if superseded > 0 {
        report.push_coded(
            name,
            crate::loss::OnshapeLossCode::ProducerAssumed,
            "a selection names an earlier body feature without a creation history type; kept as a dependency together with the later feature that the rollback states prove produced the stored topology id, since the stored query does not say whether it names the creating or the modifying feature",
        );
    }
    Ok(ValidatedDependencies {
        producers: dependencies,
        identities,
    })
}

/// The producers that the other queries of `parameter` name for the same deterministic ids. An id
/// names one entity, so a query that this reader cannot state shares the producer of a stated
/// query with the same ids.
fn same_id_producers(parameter: &Value, ids: &[&str]) -> Reading<Vec<String>> {
    let mut producers = Vec::new();
    for source in rows(parameter, "queries")? {
        let Ok(stored) = rows(source, "deterministicIds") else {
            continue;
        };
        let stored: Vec<_> = stored.iter().filter_map(Value::as_str).collect();
        if stored != ids {
            continue;
        }
        let Ok(leaves) = super::query::resolved_leaves(&region_query(source)) else {
            continue;
        };
        for leaf in &leaves {
            let Ok(operations) = rows(leaf, "operationId") else {
                continue;
            };
            for full in operations.iter().filter_map(Value::as_str) {
                if let Some((native, _)) = full.rsplit_once('.') {
                    push_unique(&mut producers, native);
                }
            }
        }
    }
    Ok(producers)
}

/// Refuse a negative revolve angle.
pub(super) fn negative_angle() -> Refusal {
    Refusal::new(
        Cause::NegativeAngle,
        "the direction convention for a negative revolve angle is unresolved",
    )
}

/// The stored state before `feature`.
pub(super) fn load(
    inputs: &topology::Inputs<'_>,
    ordinal: usize,
    feature: &Value,
) -> Reading<topology::State> {
    inputs
        .load(ordinal, feature)
        .map_err(|reason| Refusal::new(Cause::State, reason))
}

pub(super) fn map(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
    staged: &mut Staged,
    report: &mut Report,
    usage: &super::parameter_usage::ParameterUsage<'_>,
) -> Reading<Operation> {
    if is_custom(feature) {
        let name = text(feature, "name").or_else(|_| text(feature, "featureId"))?;
        return Err(format!(
            "custom FeatureScript feature {name} is not supported yet: a namespaced \
             feature's stored parameters do not say which operation it performs"
        )
        .into());
    }
    if feature.get("featureType").and_then(Value::as_str) == Some("sweep") {
        super::sweep::validate_record(feature)?;
    } else {
        let mut keys = std::collections::BTreeSet::new();
        let refuse = |reason| Refusal::new(Cause::Parameters, reason);
        for parameter in rows(feature, "parameters").map_err(refuse)? {
            if !keys.insert(text(parameter, "parameterId").map_err(refuse)?) {
                return Err(refuse("feature parameter keys repeat".to_owned()));
            }
        }
    }
    for key in [
        "hasSecondDirection",
        "hasDraft",
        "hasSecondDirectionDraft",
        "hasOffset",
        "isVariable",
        "isPartial",
        "allowEdgeOverflow",
        "symmetric",
        "oppositeDirection",
        "fullRevolve",
        "tangentPropagation",
        "midplane",
        "flipWall",
        "isTapped",
        "isTappedThrough",
        "depthToTip",
    ] {
        enabled(feature, key)?;
    }
    for (key, cause) in [
        (
            "hasSecondDirection",
            Cause::Control(Control::SecondDirection),
        ),
        ("hasDraft", Cause::Control(Control::Draft)),
        (
            "hasSecondDirectionDraft",
            Cause::Control(Control::SecondDirectionDraft),
        ),
        ("hasOffset", Cause::Control(Control::LimitOffset)),
        ("isVariable", Cause::Other),
        ("isPartial", Cause::Other),
        ("allowEdgeOverflow", Cause::Other),
    ] {
        if enabled(feature, key)?
            && !(key == "allowEdgeOverflow" && text(feature, "featureType")? == "fillet")
        {
            return Err(Refusal::new(cause, format!("{key} is not supported yet")));
        }
    }
    if enabled(feature, "symmetric")? && text(feature, "featureType")? != "extrude" {
        return Err("symmetric extents for this feature are not supported yet".into());
    }
    let scoped = if present_scope(feature, "booleanScope")? {
        let state = load(inputs, ordinal, feature)?;
        state.body_scope(feature)?;
        Some(state)
    } else {
        None
    };
    match text(feature, "featureType")? {
        "cPlane" => {
            let operation = super::planes::map(feature, ordinal, inputs, history, staged)?;
            usage.account(&[
                "cplaneType",
                "entities",
                "offset",
                "oppositeDirection",
                "flipNormal",
                "flipAlignment",
            ]);
            Ok(operation)
        }
        "newSketch" => {
            let operation = sketch::map(feature, ordinal, inputs, history, staged, report)?;
            usage.account(&["sketchPlane"]);
            usage.ignore_false(&["disableImprinting"]);
            Ok(operation)
        }
        "assignVariable" => {
            if value(feature, "mode").is_some_and(|m| m != "ASSIGNED") {
                return Err("measured variables are not supported yet".into());
            }
            let name = value(feature, "name").ok_or("the variable name is missing")?;
            let suppressed = super::suppression(feature)?;
            let (key, dimension) = match value(feature, "variableType") {
                Some("LENGTH") => ("lengthValue", Dimension::Length),
                Some("ANGLE") => ("angleValue", Dimension::Angle),
                Some("NUMBER") => ("numberValue", Dimension::Scalar),
                Some("ANY") => {
                    let source = parameter(feature, "anyValue")?;
                    let dimensions = [Dimension::Scalar, Dimension::Length, Dimension::Angle];
                    let dimension = dimensions
                        .into_iter()
                        .find(|dimension| {
                            source
                                .get("expression")
                                .and_then(Value::as_str)
                                .is_some_and(|text| {
                                    super::expression::evaluate(text, *dimension, history).is_ok()
                                })
                        })
                        .or_else(|| {
                            dimensions.into_iter().find(|dimension| {
                                super::expression::stored(source, *dimension).is_some()
                                    && (*dimension != Dimension::Scalar
                                        || source
                                            .get("units")
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .is_empty())
                            })
                        })
                        .ok_or("the ANY variable is not a supported numeric quantity")?;
                    ("anyValue", dimension)
                }
                _ => return Err("this variable type is not supported yet".into()),
            };
            let source = parameter(feature, key)?;
            let stated = super::expression::definition(source, dimension, history)?;
            let evaluated =
                source
                    .get("expression")
                    .and_then(Value::as_str)
                    .and_then(|expression| {
                        super::expression::evaluate(expression, dimension, history).ok()
                    });
            let missing_reference = source
                .get("expression")
                .and_then(Value::as_str)
                .is_some_and(|expression| {
                    super::expression::referenced(expression).iter().any(|var| {
                        history.unresolved.contains(var)
                            || !history.variables().any(|p| p.name == *var)
                    })
                });
            let tabled = history.tabled(name, dimension).filter(|_| !suppressed);
            let cached = (!missing_reference)
                .then(|| {
                    super::expression::stored(source, dimension)
                        .or_else(|| inputs.variable_value(name, dimension))
                        .or(tabled)
                })
                .flatten();
            if !suppressed && evaluated.is_none() && cached.is_none() {
                super::expression::evaluate(text(source, "expression")?, dimension, history)?;
            }
            let native = text(feature, "featureId")?;
            let description = value(feature, "description").map(str::to_owned);
            let row = Row::new(source, dimension, ordinal, ordinal).with_value(tabled);
            staged.parameters.push(Parameter {
                id: parameter::mint(native)?,
                owner: (suppressed || history.variables().any(|parameter| parameter.name == name))
                    .then(|| parameter::owner(native))
                    .transpose()?,
                name: name.to_owned(),
                dimension,
                value: evaluated
                    .as_ref()
                    .map(|evaluated| evaluated.value)
                    .or(cached),
                definition: stated,
                row,
                kind: Kind::Variable {
                    display_unit: evaluated.and_then(|evaluated| evaluated.display_unit),
                    description,
                    active: !suppressed,
                    reference: None,
                },
            });
            if value(feature, "description").is_some() {
                usage.account(&["description"]);
            }
            usage.account(&["mode", "name", "variableType", key]);
            for inactive in ["lengthValue", "angleValue", "numberValue", "anyValue"] {
                if inactive != key {
                    usage.account(&[inactive]);
                }
            }
            if value(feature, "mode") == Some("ASSIGNED") {
                usage.account(&[
                    "measurementMode",
                    "entityCouple",
                    "minmax",
                    "extendEntities",
                    "measureFromAxis",
                    "distance",
                    "xOffset",
                    "yOffset",
                    "zOffset",
                    "componentSelector",
                    "customDirection",
                    "customOffset",
                    "lengthEntities",
                    "radius",
                    "diameterEntity",
                ]);
                if parameter(feature, "value").is_ok_and(|alias| {
                    source.get("expression").is_some()
                        && ["expression", "value", "units"]
                            .iter()
                            .all(|field| source.get(*field) == alias.get(*field))
                }) {
                    usage.account(&["value"]);
                }
            }
            usage.ignore_empty_queries(&["initEntities"]);
            Ok(Operation::Variable)
        }
        "extrude" => {
            let thin = value(feature, "bodyType") == Some("THIN");
            let profile = extrude_profile(feature, thin, ordinal, inputs);
            check_symmetric_bound(feature)?;
            if profile.is_err() && value(feature, "endBound") == Some("SYMMETRIC") {
                // The design layer can still state this extrude.
                symmetric_depth_assumed(feature, report)?;
            }
            let profile = profile?;
            if value(feature, "endBound") == Some("SYMMETRIC") {
                let normal = profile.as_ref().and_then(|profile| {
                    let id = match profile {
                        Profile::Sketch(id) | Profile::Regions { sketch: id, .. } => id,
                        Profile::Entities(entities) => &entities.sketch,
                    };
                    let sketches = inputs.sketches.borrow();
                    sketch::find(&sketches, id.as_str()).map(|sketch| sketch.frame.normal)
                });
                let confirmed = value(feature, "operationType") == Some("NEW")
                    && inputs.symmetric_caps(
                        ordinal,
                        normal,
                        length(feature, "depth", history)?,
                    )?;
                if !confirmed {
                    symmetric_depth_assumed(feature, report)?;
                }
            }
            if enabled(feature, "symmetric")?
                && !matches!(value(feature, "endBound"), Some("BLIND" | "SYMMETRIC"))
            {
                return Err("symmetric extrudes with this bound are not supported yet".into());
            }
            let end = match value(feature, "endBound") {
                Some("BLIND" | "SYMMETRIC") => {
                    length(feature, "depth", history)?;
                    End::Blind
                }
                Some("THROUGH_ALL") => End::ThroughAll,
                Some("UP_TO_SURFACE") if datum_plane(feature, "endBoundEntityFace")?.is_some() => {
                    let native = datum_plane(feature, "endBoundEntityFace")?
                        .ok_or("the datum bound has no source plane")?;
                    history.plane(&native)?;
                    End::Datum
                }
                Some("UP_TO_SURFACE") => {
                    let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
                    let face = state.selection(
                        feature,
                        "endBoundEntityFace",
                        topology::OperandKind::Face,
                    )?;
                    state.require_planes(&face)?;
                    End::Face(face)
                }
                Some("UP_TO_NEXT") => {
                    if scoped.is_some() {
                        return Err("UP_TO_NEXT with a booleanScope selection is not proved: \
                             no stored data shows how the scope limits the next face"
                            .into());
                    }
                    let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
                    let face = state.next_face(
                        feature,
                        profile
                            .as_ref()
                            .ok_or("UP_TO_NEXT from a body face is not supported yet")?,
                        &inputs.sketches.borrow(),
                    )?;
                    state.require_planes(&face)?;
                    End::Face(face)
                }
                _ => return Err("this extrude bound is not supported yet".into()),
            };
            if matches!(value(feature, "endBound"), Some("BLIND" | "SYMMETRIC")) {
                owned_formula(
                    feature,
                    ordinal,
                    "depth",
                    if symmetric_extrude(feature)? {
                        "TotalDistance"
                    } else {
                        "AlongDistance"
                    },
                    Dimension::Length,
                    history,
                    staged,
                )?;
            }
            enabled(feature, "oppositeDirection")?;
            enabled(feature, "symmetric")?;
            operation(feature)?;
            Ok(Operation::Extrude { end })
        }
        "sweep" => super::sweep::map(feature, inputs),
        "helix" => Ok(Operation::Helix),
        "revolve" => {
            if value(feature, "bodyType") != Some("SOLID") {
                return Err("non-solid revolves are not supported yet".into());
            }
            profile(feature, "entities", inputs)?;
            let axis_queries = queries(feature, "axis")?;
            if axis_queries.iter().any(|q| {
                super::query::resolved(q).is_ok_and(|q| {
                    q.get("queryType").and_then(Value::as_str) == Some("SKETCH_ENTITY")
                })
            }) {
                sketch_axis(feature, &inputs.sketches.borrow())?
            } else {
                scoped
                    .map_or_else(|| load(inputs, ordinal, feature), Ok)?
                    .axis(feature, "axis")
                    .map_err(|reason| Refusal::new(Cause::Axis, reason))?
            };
            let angle = match value(feature, "revolveType") {
                Some("FULL") => std::f64::consts::TAU,
                Some("ONE_DIRECTION") => quantity(parameter(feature, "angle")?, true, history)?,
                None if enabled(feature, "fullRevolve")? => std::f64::consts::TAU,
                None if parameter(feature, "fullRevolve")
                    .ok()
                    .and_then(|p| p.get("value"))
                    .and_then(Value::as_bool)
                    == Some(false) =>
                {
                    quantity(parameter(feature, "angle")?, true, history)?
                }
                _ => return Err("this revolve extent is not supported yet".into()),
            };
            if angle < 0.0 {
                return Err(negative_angle());
            }
            if angle < std::f64::consts::TAU {
                owned_formula(
                    feature,
                    ordinal,
                    "angle",
                    "AlongAngle",
                    Dimension::Angle,
                    history,
                    staged,
                )?;
            }
            enabled(feature, "oppositeDirection")?;
            operation(feature)?;
            Ok(Operation::Revolve)
        }
        kind @ ("fillet" | "chamfer") => {
            if kind == "fillet"
                && (!circular_section(feature)
                    || value(feature, "filletType").is_some_and(|s| s != "EDGE"))
            {
                return Err("only circular constant-radius edge fillets are supported yet".into());
            }
            let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
            let mut edges = state.selection(feature, "entities", topology::OperandKind::Edge)?;
            let tangent = enabled(feature, "tangentPropagation")?;
            if tangent {
                edges = state.tangent_chain(&edges)?;
            }
            state.require_edges(&edges)?;
            let operation = if kind == "fillet" {
                length(feature, "radius", history)?;
                Operation::Fillet { edges }
            } else {
                match value(feature, "chamferType") {
                    Some("EQUAL_OFFSETS") => {
                        length(feature, "width", history)?;
                    }
                    Some("TWO_OFFSETS") => {
                        length(feature, "width1", history)?;
                        length(feature, "width2", history)?;
                    }
                    Some("OFFSET_ANGLE" | "DISTANCE_ANGLE") => {
                        length(feature, "width", history)?;
                        quantity(parameter(feature, "angle")?, true, history)?;
                    }
                    _ => return Err("this chamfer type is not supported yet".into()),
                }
                enabled(feature, "oppositeDirection")?;
                Operation::Chamfer { edges }
            };
            let owned: &[(&str, &str, bool)] = match (kind, value(feature, "chamferType")) {
                ("fillet", _) => &[("radius", "Radius", false)],
                (_, Some("EQUAL_OFFSETS")) => &[("width", "Distance", false)],
                (_, Some("TWO_OFFSETS")) => &[
                    ("width1", "FirstDistance", false),
                    ("width2", "SecondDistance", false),
                ],
                _ => &[("width", "Distance", false), ("angle", "Angle", true)],
            };
            for (key, role, angle) in owned {
                owned_formula(
                    feature,
                    ordinal,
                    key,
                    role,
                    if *angle {
                        Dimension::Angle
                    } else {
                        Dimension::Length
                    },
                    history,
                    staged,
                )?;
            }
            Ok(operation)
        }
        "hole" => hole(feature, ordinal, inputs, history, staged, report),
        "shell" => {
            let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
            shell(feature, ordinal, &state, history, staged)
        }
        "loft" => Err(Refusal::form(
            "loft: stored geometry replay is unresolved; design sections are projected separately",
        )),
        "sheetMetalStart" | "sheetMetalFlange" | "sheetMetalHem" | "sheetMetalCornerBreak" => {
            Err(Refusal::form(
                "sheet-metal stored geometry replay is unresolved; design controls are projected separately",
            ))
        }
        other => Err(format!("{other} features are not supported yet").into()),
    }
}

/// Refuse a shell control outside the stored and specified forms.
fn shell_refusal(cause: Cause, reason: &str) -> Refusal {
    Refusal::new(cause, format!("shell: {reason}"))
}

/// Shell parameters named by the Onshape `shell` feature specification.
const SHELL_PARAMETERS: [&str; 5] = [
    "isHollow",
    "entities",
    "parts",
    "thickness",
    "oppositeDirection",
];

/// Whether every parameter key of a shell record is a specified key.
pub(super) fn shell_record_valid(feature: &Value) -> bool {
    rows(feature, "parameters").is_ok_and(|rows| {
        rows.iter().all(|row| {
            row.get("parameterId")
                .and_then(Value::as_str)
                .is_some_and(|key| SHELL_PARAMETERS.contains(&key))
        })
    })
}

/// Maps a face-removal shell. A stored `oppositeDirection` of `false` is the
/// inward wall; the opposite sense and the hollow form carry no stored case.
fn shell(
    feature: &Value,
    ordinal: usize,
    state: &topology::State,
    history: &History,
    staged: &mut Staged,
) -> Reading<Operation> {
    if !shell_record_valid(feature) {
        return Err(shell_refusal(
            Cause::ShellForm,
            "a parameter is outside the shell specification",
        ));
    }
    if enabled(feature, "isHollow")? {
        return Err(shell_refusal(
            Cause::Control(Control::HollowShell),
            "hollow shells are not supported yet",
        ));
    }
    // Any `parts` row refuses, a repeated one too (`parameter` reports a repeat as an error).
    if rows(feature, "parameters")?
        .iter()
        .any(|p| p.get("parameterId").and_then(Value::as_str) == Some("parts"))
    {
        return Err(shell_refusal(
            Cause::ShellForm,
            "a hollow part selection on a face-removal shell is not supported yet",
        ));
    }
    if enabled(feature, "oppositeDirection")? {
        return Err(shell_refusal(
            Cause::Control(Control::OutwardShell),
            "the legacy shell form supports inward walls",
        ));
    }
    let faces = state.selection(feature, "entities", topology::OperandKind::Face)?;
    if faces.ids.is_empty() {
        return Err(shell_refusal(
            Cause::ShellForm,
            "no faces to remove are selected",
        ));
    }
    length(feature, "thickness", history)?;
    owned_formula(
        feature,
        ordinal,
        "thickness",
        "Thickness",
        Dimension::Length,
        history,
        staged,
    )?;
    Ok(Operation::Shell)
}

fn hole(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
    staged: &mut Staged,
    report: &mut Report,
) -> Reading<Operation> {
    if enabled(feature, "oppositeDirection")? {
        return Err("reversed hole drilling is not supported yet".into());
    }
    let standard = hole_standard(feature, report)?;
    let tapped = match standard.map(|s| s.get("type").and_then(Value::as_str)) {
        None => false,
        Some(Some("Tapped")) => true,
        Some(Some("Clearance")) => false,
        Some(_) => return Err("this hole standard type is not supported yet".into()),
    };
    if enabled(feature, "isTapped")? && !tapped {
        return Err("a tapped hole without a thread standard is not supported yet".into());
    }
    profile(
        feature,
        if rows(feature, "parameters")?
            .iter()
            .any(|p| p.get("parameterId").and_then(Value::as_str) == Some("locations"))
        {
            "locations"
        } else {
            "entities"
        },
        inputs,
    )?;
    if present_scope(feature, "scope")? {
        load(inputs, ordinal, feature)?.body_scope_key(feature, "scope")?;
    }
    let row = |key: &'static str| hole_key(feature, key);
    match value(feature, row("style")) {
        Some("SIMPLE") => {}
        Some("C_BORE") => {
            length(feature, row("cBoreDiameter"), history)?;
            length(feature, row("cBoreDepth"), history)?;
        }
        Some("C_SINK") => {
            length(feature, row("cSinkDiameter"), history)?;
            quantity(parameter(feature, row("cSinkAngle"))?, true, history)?;
        }
        _ => return Err("this hole style is not supported yet".into()),
    }
    let through = match value(feature, row("endStyle")) {
        Some("THROUGH" | "THROUGH_ALL") => true,
        Some("BLIND") => false,
        _ => return Err("this hole end is not supported yet".into()),
    };
    let diameter = if tapped && parameter(feature, row("tapDrillDiameter")).is_ok() {
        "tapDrillDiameter"
    } else {
        "holeDiameter"
    };
    length(feature, row(diameter), history)?;
    if let Some(standard) = standard {
        specification(feature, standard, tapped, history, report)?;
    }
    if !through {
        let tip = if let Some(preset) = tip_angle_preset(feature) {
            preset
        } else {
            quantity(parameter(feature, row("tipAngle"))?, true, history)?
        };
        if (tip - std::f64::consts::PI).abs() < DRILL_TIP_ANGLE_TOLERANCE {
        } else if tip > 0.0 && tip < std::f64::consts::PI {
            if !tip_angle_omitted(feature) {
                required_boolean(feature, row("depthToTip"))?;
            }
        } else {
            return Err("this drill point angle is not supported yet".into());
        }
        length(feature, row("holeDepth"), history)?;
    }
    let mut owned = vec![(diameter, "Diameter", false)];
    match value(feature, row("style")) {
        Some("C_BORE") => owned.extend([
            ("cBoreDiameter", "CounterboreDiameter", false),
            ("cBoreDepth", "CounterboreDepth", false),
        ]),
        Some("C_SINK") => owned.extend([
            ("cSinkDiameter", "CountersinkDiameter", false),
            ("cSinkAngle", "CountersinkAngle", true),
        ]),
        _ => {}
    }
    if !through {
        owned.push(("holeDepth", "Depth", false));
        if tip_angle_preset(feature).is_none() {
            owned.push(("tipAngle", "TipAngle", true));
        }
    }
    for (key, role, angle) in owned {
        owned_formula(
            feature,
            ordinal,
            row(key),
            role,
            if angle {
                Dimension::Angle
            } else {
                Dimension::Length
            },
            history,
            staged,
        )?;
    }
    Ok(Operation::Hole)
}
/// The `standard*` row that resolves a hole: `standardTappedOrClearance` when it holds a
/// value, otherwise the first other `standard*` lookup row.
pub(super) fn standard_row(feature: &Value) -> Option<(&str, &Value)> {
    let rows = rows(feature, "parameters").ok()?;
    let lookups = || {
        rows.iter().filter_map(|row| {
            let id = row.get("parameterId").and_then(Value::as_str)?;
            let value = row.get("value").filter(|v| v.is_object())?;
            id.starts_with("standard").then_some((id, value))
        })
    };
    lookups()
        .find(|(id, _)| *id == "standardTappedOrClearance")
        .or_else(|| lookups().next())
}

/// The resolved standard of a hole. A second `standard*` row that names another table
/// entry than the one in use charges `record.malformed`.
fn hole_standard<'a>(feature: &'a Value, report: &mut Report) -> Reading<Option<&'a Value>> {
    let Some((used_id, used)) = standard_row(feature) else {
        return Ok(None);
    };
    for row in rows(feature, "parameters")? {
        let Some(id) = row.get("parameterId").and_then(Value::as_str) else {
            continue;
        };
        let Some(other) = row.get("value").filter(|v| v.is_object()) else {
            continue;
        };
        if id != used_id
            && id.starts_with("standard")
            && ["standard", "size", "type", "pitch"]
                .iter()
                .any(|key| other.get(key) != used.get(key))
        {
            report.push_coded(
                text(feature, "featureId")?,
                crate::loss::OnshapeLossCode::RecordMalformed,
                format!("hole standard row {id} names another table entry than {used_id}; kept {used_id}"),
            );
        }
    }
    Ok(Some(used))
}

fn specification(
    feature: &Value,
    standard: &Value,
    tapped: bool,
    history: &History,
    report: &mut Report,
) -> Reading<()> {
    standard
        .get("standard")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("the hole standard is missing")?;
    if standard.get("hand").is_some() && !matches!(text(standard, "hand")?, "left" | "right") {
        return Err("thread hand is unresolved".into());
    }
    super::boolean_field(standard, "modeled")?;
    super::boolean_field(standard, "cosmetic")?;
    if tapped {
        thread(feature, standard, history, report)?;
    }
    Ok(())
}

fn thread(
    feature: &Value,
    standard: &Value,
    history: &History,
    report: &mut Report,
) -> Reading<()> {
    let row = |key: &'static str| hole_key(feature, key);
    if !enabled(feature, row("isTappedThrough"))? && parameter(feature, row("tappedDepth")).is_ok()
    {
        length(feature, row("tappedDepth"), history)?;
    }
    if let Some(source_pitch) = standard.get("pitch") {
        let pitch = source_pitch
            .as_str()
            .and_then(pitch_mm)
            .filter(|p| p.is_finite() && *p > 0.0);
        if pitch.is_none() {
            report.push_coded(
                text(feature, "featureId")?,
                crate::loss::OnshapeLossCode::RecordMalformed,
                format!("thread pitch {source_pitch} is unresolved; kept the thread without pitch"),
            );
        }
    }
    if parameter(feature, row("majorDiameter")).is_ok() {
        length(feature, row("majorDiameter"), history)?;
    }
    Ok(())
}

/// Whether a hole record states no drill-point row at all: the reader takes
/// the 118 degree Onshape default drill point, measured to the shoulder.
pub(super) fn tip_angle_omitted(feature: &Value) -> bool {
    let stated = |key| {
        rows(feature, "parameters").is_ok_and(|rows| {
            rows.iter()
                .any(|row| row.get("parameterId").and_then(Value::as_str) == Some(key))
        })
    };
    !["tipAngleStyle", "tipAngle", "tipAngleV2"]
        .into_iter()
        .any(stated)
}

/// The drill-point angle of a blind hole that states no tip row.
pub(super) const DEFAULT_DRILL_POINT_DEGREES: f64 = 118.0;

pub(super) fn tip_angle_preset(feature: &Value) -> Option<f64> {
    let degrees: f64 = match value(feature, "tipAngleStyle") {
        Some("FLAT") => 180.0,
        Some("DEGREE118") => 118.0,
        Some("DEGREE135") => 135.0,
        None if tip_angle_omitted(feature) => DEFAULT_DRILL_POINT_DEGREES,
        _ => return None,
    };
    Some(degrees.to_radians())
}

pub(super) fn tapped_standard(feature: &Value) -> bool {
    standard_row(feature).is_some_and(|(_, value)| value["type"] == "Tapped")
}

pub(super) fn through_hole(feature: &Value) -> bool {
    matches!(
        value(feature, hole_key(feature, "endStyle")),
        Some("THROUGH" | "THROUGH_ALL")
    )
}

pub(super) fn tap_through(feature: &Value) -> Reading<bool> {
    Ok(through_hole(feature) && enabled(feature, hole_key(feature, "isTappedThrough"))?)
}

pub(super) fn pitch_mm(source: &str) -> Option<f64> {
    let mut source = source.trim();
    if let Some(prefix) = source.strip_suffix(')') {
        let (pitch, suffix) = prefix.rsplit_once('(')?;
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return None;
        }
        source = pitch.trim_end();
    }
    let (number, units) = ["mm", "tpi", "in"]
        .into_iter()
        .find_map(|unit| source.strip_suffix(unit).map(|number| (number, unit)))?;
    let mut parts = number.split_whitespace();
    let mut number = parts.next()?.parse::<f64>().ok()?;
    if let Some(fraction) = parts.next() {
        let (numerator, denominator) = fraction.split_once('/')?;
        number += numerator.parse::<f64>().ok()? / denominator.parse::<f64>().ok()?;
    }
    if parts.next().is_some() || !number.is_finite() || number <= 0.0 {
        return None;
    }
    Some(match units {
        "mm" => number,
        "tpi" => 25.4 / number,
        _ => number * 25.4,
    })
}

#[cfg(test)]
mod tests;

/// Whether the fillet `feature` has the circular cross section: stated, or
/// absent on a constant-radius fillet, where the enumeration defaults to it.
pub(super) fn circular_section(feature: &Value) -> bool {
    match value(feature, "crossSection") {
        Some(section) => section == "CIRCULAR",
        None => enabled(feature, "isVariable") == Ok(false),
    }
}
