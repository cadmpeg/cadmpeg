// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use serde_json::Value;

use super::expression::Dimension;
use super::history::{History, Staged};
use super::parameter::{self, Kind, Parameter, Row};
use super::refusal::{Cause, Control, Reading, Refusal};
use super::Report;
pub(super) const DRILL_TIP_ANGLE_TOLERANCE: f64 = 1e-9;
use super::selection::{Axis, Entities, Profile};
use super::{definition, id, rows, sketch, text, topology};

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
pub(super) fn source_properties(feature: &Value, definition: &Value) -> Reading<Value> {
    Ok(
        match definition.pointer("/value/kind").and_then(Value::as_str) {
            Some("fillet" | "chamfer") => json!({"tangent_propagation":
            if enabled(feature, "tangentPropagation")? { "resolved" } else { "off" }}),
            _ => json!({}),
        },
    )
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
            .is_some_and(|s| s.contains("qCompressed("))
    }) {
        return Ok(super::regions::profile(query, inputs)?);
    }
    let [query] = query else {
        return Err("multiple profile queries are not supported yet".into());
    };
    if query
        .get("deterministicIds")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
        && !whole_sketch_region_query(query)
    {
        return Err("deterministic sketch-region subsets are not supported yet".into());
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
        return Ok(super::regions::filtered_profile(&sketch, inputs)?);
    }
    Ok(Profile::Sketch(sketch))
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
            let native = operation
                .as_str()
                .and_then(|s| s.strip_suffix(".wireOp"))
                .ok_or("the source sketch operation is not supported yet")?;
            let sketch = id("sketch", native);
            if selected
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
/// The selected sketch line of a revolve axis.
pub(super) fn sketch_axis(feature: &Value, sketches: &[sketch::SolvedSketch]) -> Reading<Axis> {
    line_axis(feature, sketches).map_err(|refusal| Refusal::new(Cause::Axis, refusal))
}

fn line_axis(feature: &Value, sketches: &[sketch::SolvedSketch]) -> Reading<Axis> {
    let selected = sketch_entities(queries(feature, "axis")?, sketches, "EDGE")?;
    let [line] = selected.entities.as_slice() else {
        return Err("a revolve axis needs exactly one sketch construction line".into());
    };
    let entity = sketch::find_entity(sketches, line.as_str()).ok_or("the axis line is missing")?;
    if entity.geometry.kind() != "line" || !entity.construction {
        return Err("the selected revolve axis is not a sketch construction line; this axis is not supported yet".into());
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
        let owner = parameter::owner(text(feature, "featureId")?)?;
        let owned = staged.owned(history, &owner);
        if let Some(parameter) = formula(feature, ordinal, key, role, dimension, history, owned)? {
            staged.parameter(parameter)?;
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
    owned: usize,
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
    let parameter = Parameter {
        id: parameter::mint(&format!("{native}/{key}"))?,
        owner: Some(parameter::owner(native)?),
        ordinal: owned,
        name: format!("{key}{ordinal}"),
        dimension,
        value,
        definition,
        kind: Kind::Quantity(role),
        row: Row::new(source, dimension, ordinal, index),
    };
    parameter.arena()?;
    Ok(Some(parameter))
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
            ("depth", Ok("extrude")) => value(feature, "endBound") != Some("BLIND"),
            ("angle", Ok("revolve")) => {
                value(feature, "revolveType") == Some("FULL") || enabled(feature, "fullRevolve")?
            }
            ("tappedDepth", Ok("hole")) => !tapped_standard(feature) || tap_through(feature)?,
            ("tipAngle", Ok("hole")) => tip_angle_preset(feature).is_some(),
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

pub(super) fn dependencies(
    source: &Value,
    definition: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
) -> Reading<Vec<String>> {
    let mut result = Vec::new();
    if definition.pointer("/value/kind").and_then(Value::as_str) == Some("native") {
        return Ok(result);
    }
    let operation = definition.pointer("/value/kind").and_then(Value::as_str);
    if operation == Some("sketch") && sketch::built_in_frame(source)
        || operation == Some("datum_offset_plane") && super::planes::built_in(source)
    {
        return Ok(result);
    }
    let reference = |native: &str| -> Reading<String> {
        let feature = id("feature", native);
        if history.features.contains_key(&feature) {
            return Ok(feature);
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
        if operation == Some("extrude")
            && key == "endBound"
            && value(source, "endBound") == Some("UP_TO_NEXT")
        {
            let faces = definition
                .pointer("/value/value/extent/side/termination/face/value/faces")
                .and_then(Value::as_array)
                .ok_or("UP_TO_NEXT producer selection is missing")?;
            for face in faces {
                let producer = inputs.producer(
                    ordinal,
                    face.as_str().ok_or("UP_TO_NEXT target id is missing")?,
                    topology::OperandKind::Face,
                )?;
                let feature = reference(&producer)?;
                if !result.contains(&feature) {
                    result.push(feature);
                }
            }
            continue;
        }
        let consumed = match operation {
            Some("datum_offset_plane") => key == "entities",
            Some("sketch") => key == "sketchPlane",
            Some("extrude") => {
                key == if value(source, "bodyType") == Some("THIN") {
                    "wallShape"
                } else {
                    "entities"
                } || key == "endBoundEntityFace"
                    && value(source, "endBound") == Some("UP_TO_SURFACE")
                    || key == "booleanScope" && value(source, "operationType") != Some("NEW")
            }
            Some("revolve") => {
                matches!(key, "entities" | "axis")
                    || key == "booleanScope" && value(source, "operationType") != Some("NEW")
            }
            Some("sweep") => {
                matches!(key, "profiles" | "path")
                    || key == "booleanScope" && value(source, "operationType") != Some("NEW")
            }
            Some("fillet" | "chamfer" | "shell") => key == "entities",
            Some("hole") => key == "scope" || key == hole_profile,
            _ => false,
        };
        if !consumed {
            continue;
        }
        if operation == Some("sweep") && key == "path" {
            for source in rows(parameter, "queries")? {
                for query in super::query::resolved_leaves(source)? {
                    for operation in rows(&query, "operationId")? {
                        let native = operation
                            .as_str()
                            .and_then(|operation| operation.strip_suffix(".wireOp"))
                            .ok_or("the sweep path producer is unresolved")?;
                        let feature = reference(native)?;
                        if !result.contains(&feature) {
                            result.push(feature);
                        }
                    }
                }
            }
            continue;
        }
        for source in rows(parameter, "queries")? {
            let mut query = source.clone();
            if source
                .get("queryString")
                .and_then(Value::as_str)
                .is_some_and(|text| text.contains("qCompressed("))
            {
                let resolved = super::query::resolved(source)?;
                for (key, value) in resolved
                    .as_object()
                    .ok_or("dependency query is not an object")?
                {
                    if query.get(key).is_some_and(|outer| outer != value) {
                        return Err("feature dependency query fields contradict each other".into());
                    }
                    query[key] = value.clone();
                }
            }
            let mut explicit = Vec::new();
            if query.get("featureId").is_some() {
                explicit.push(text(&query, "featureId")?.to_owned());
            }
            if query.get("operationId").is_some() {
                for operation in rows(&query, "operationId")? {
                    let (native, _) = operation
                        .as_str()
                        .and_then(|operation| operation.rsplit_once('.'))
                        .ok_or("feature dependency operation is unresolved")?;
                    explicit.push(native.to_owned());
                }
            }
            let historical = match (operation, key) {
                (Some("extrude" | "revolve" | "sweep"), "booleanScope")
                | (Some("hole"), "scope") => Some(topology::OperandKind::Body),
                (Some("datum_offset_plane"), "entities")
                | (Some("sketch"), "sketchPlane")
                | (Some("extrude"), "endBoundEntityFace") => Some(topology::OperandKind::Face),
                (Some("fillet" | "chamfer"), "entities") => Some(topology::OperandKind::Edge),
                (Some("shell"), "entities") => Some(topology::OperandKind::Face),
                (Some("revolve"), "axis")
                    if query.get("queryType").and_then(Value::as_str) != Some("SKETCH_ENTITY") =>
                {
                    Some(topology::OperandKind::Edge)
                }
                _ => None,
            };
            let mut producers = Vec::new();
            if let Some(kind) = historical.filter(|_| {
                query.get("deterministicIds").is_some()
                    && !explicit.iter().any(|native| history.plane(native).is_ok())
            }) {
                let ids = rows(&query, "deterministicIds")?;
                if ids.is_empty() {
                    return Err("feature dependency selection is empty".into());
                }
                for native in ids {
                    let producer = inputs.producer(
                        ordinal,
                        native
                            .as_str()
                            .ok_or("feature dependency deterministic id must be a string")?,
                        kind,
                    )?;
                    if explicit.iter().any(|named| named != &producer) {
                        return Err(
                            "feature dependency explicit producer contradicts stored topology"
                                .into(),
                        );
                    }
                    producers.push(producer);
                }
            } else {
                producers = explicit;
            }
            if matches!(operation, Some("fillet" | "chamfer")) {
                let groups = definition
                    .pointer("/value/value/groups")
                    .and_then(Value::as_array)
                    .ok_or("feature dependency blend groups are missing")?;
                for group in groups {
                    let edges = group
                        .pointer("/edges/value/edges")
                        .and_then(Value::as_array)
                        .ok_or("feature dependency final edge selection is missing")?;
                    for edge in edges {
                        let producer = inputs.producer(
                            ordinal,
                            edge.as_str().ok_or("selected edge id is missing")?,
                            topology::OperandKind::Edge,
                        )?;
                        if !producers.contains(&producer) {
                            producers.push(producer);
                        }
                    }
                }
            }
            if producers.is_empty() {
                return Err("feature dependency has no resolved producer".into());
            }
            for producer in producers {
                let feature = reference(&producer)?;
                if !result.contains(&feature) {
                    result.push(feature);
                }
            }
        }
    }
    Ok(result)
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
) -> Reading<Value> {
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
        if enabled(feature, key)? {
            return Err(Refusal::new(cause, format!("{key} is not supported yet")));
        }
    }
    if enabled(feature, "symmetric")? && text(feature, "featureType")? != "extrude" {
        return Err("symmetric extents for this feature are not supported yet".into());
    }
    let scoped = if present_scope(feature, "booleanScope")? {
        let state = load(inputs, ordinal, feature)?;
        state.whole_body_scope(feature)?;
        Some(state)
    } else {
        None
    };
    match text(feature, "featureType")? {
        "cPlane" => {
            let definition = super::planes::map(feature, ordinal, inputs, history, staged)?;
            usage.account(&[
                "cplaneType",
                "entities",
                "offset",
                "oppositeDirection",
                "flipNormal",
                "flipAlignment",
            ]);
            Ok(definition)
        }
        "newSketch" => {
            let definition = sketch::map(feature, ordinal, inputs, history, staged, report)?;
            usage.account(&["sketchPlane"]);
            usage.ignore_false(&["disableImprinting"]);
            Ok(definition)
        }
        "assignVariable" => {
            if value(feature, "mode").is_some_and(|m| m != "ASSIGNED") {
                return Err("measured variables are not supported yet".into());
            }
            let name = value(feature, "name").ok_or("the variable name is missing")?;
            let suppressed = super::suppression(feature)?;
            if !suppressed && history.variables().any(|p| p.name == name) {
                return Err("variable reassignment is not supported yet".into());
            }
            let (key, dimension) = match value(feature, "variableType") {
                Some("LENGTH") => ("lengthValue", Dimension::Length),
                Some("ANGLE") => ("angleValue", Dimension::Angle),
                Some("NUMBER") => ("numberValue", Dimension::Scalar),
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
            let cached = super::expression::stored(source, dimension);
            if !suppressed && evaluated.is_none() && cached.is_none() {
                super::expression::evaluate(text(source, "expression")?, dimension, history)?;
            }
            let native = text(feature, "featureId")?;
            let description = value(feature, "description").map(str::to_owned);
            staged.parameter(Parameter {
                id: parameter::mint(native)?,
                owner: suppressed.then(|| parameter::owner(native)).transpose()?,
                ordinal: if suppressed { 0 } else { history.owned(None) },
                name: name.to_owned(),
                dimension,
                value: evaluated
                    .as_ref()
                    .map(|evaluated| evaluated.value)
                    .or(cached),
                definition: stated,
                row: Row::new(source, dimension, ordinal, ordinal),
                kind: Kind::Variable {
                    display_unit: evaluated.and_then(|evaluated| evaluated.display_unit),
                    description,
                },
            })?;
            if value(feature, "description").is_some() {
                usage.account(&["description"]);
            }
            usage.account(&["mode", "name", "variableType", key]);
            for inactive in ["lengthValue", "angleValue", "numberValue"] {
                if inactive != key {
                    usage.account(&[inactive]);
                }
            }
            usage.ignore_empty_queries(&["initEntities"]);
            Ok(definition(
                "tree_node",
                json!({"role":"equations", "children":{"children":[]}}),
            ))
        }
        "extrude" => {
            let thin = value(feature, "bodyType") == Some("THIN");
            if !matches!(value(feature, "bodyType"), Some("SOLID" | "THIN")) {
                return Err("non-solid extrudes are not supported yet".into());
            }
            let profile = profile(feature, if thin { "wallShape" } else { "entities" }, inputs)?;
            let profile = if thin {
                Profile::Entities(super::thin::profile(profile, &inputs.sketches.borrow())?)
            } else {
                profile
            };
            if enabled(feature, "symmetric")? && value(feature, "endBound") != Some("BLIND") {
                return Err("symmetric extrudes with this bound are not supported yet".into());
            }
            let termination = match value(feature, "endBound") {
                Some("BLIND") => {
                    json!({"kind": "blind", "length": length(feature, "depth", history)?})
                }
                Some("THROUGH_ALL") => json!({"kind": "through_all"}),
                Some("UP_TO_SURFACE") => {
                    let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
                    let face = state.selection(feature, "endBoundEntityFace", "faces")?;
                    state.require_planes(&face)?;
                    staged.state(&state.input)?;
                    json!({"kind": "to_face", "face": face})
                }
                Some("UP_TO_NEXT") => {
                    if scoped.is_some() {
                        return Err("UP_TO_NEXT with a booleanScope selection is not proved: \
                             no stored data shows how the scope limits the next face"
                            .into());
                    }
                    let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
                    let face = state.next_face(feature, &profile, &inputs.sketches.borrow())?;
                    state.require_planes(&face)?;
                    staged.state(&state.input)?;
                    json!({"kind": "to_face", "face": face})
                }
                _ => return Err("this extrude bound is not supported yet".into()),
            };
            if value(feature, "endBound") == Some("BLIND") {
                owned_formula(
                    feature,
                    ordinal,
                    "depth",
                    if enabled(feature, "symmetric")? {
                        "TotalDistance"
                    } else {
                        "AlongDistance"
                    },
                    Dimension::Length,
                    history,
                    staged,
                )?;
            }
            let direction = if enabled(feature, "oppositeDirection")? {
                json!({"kind": "reversed_profile_normal"})
            } else {
                json!({"kind": "profile_normal"})
            };
            let definition = definition(
                "extrude",
                json!({"profile": {"kind": "planar", "value": profile.arena()}, "direction": direction,
                "start": {"kind": "profile_plane"}, "extent": {"kind": if enabled(feature,"symmetric")? {"symmetric"} else {"one_sided"}, "side": {"termination": termination}}, "op": operation(feature)?, "solid": true}),
            );
            Ok(definition)
        }
        "sweep" => super::sweep::map(feature, inputs),
        "revolve" => {
            if value(feature, "bodyType") != Some("SOLID") {
                return Err("non-solid revolves are not supported yet".into());
            }
            let profile = profile(feature, "entities", inputs)?;
            let axis_queries = queries(feature, "axis")?;
            let axis = if axis_queries.iter().any(|q| {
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
            let angle = if enabled(feature, "oppositeDirection")? {
                -angle
            } else {
                angle
            };
            Ok(definition(
                "revolve",
                json!({"construction": {"kind": "resolved", "value": {"profile": profile.arena(), "axis": axis.arena(),
                "extent": {"kind": "one_sided", "termination": {"kind": "angle", "angle": angle}}}}, "op": operation(feature)?}),
            ))
        }
        kind @ ("fillet" | "chamfer") => {
            if kind == "fillet"
                && (value(feature, "crossSection") != Some("CIRCULAR")
                    || value(feature, "filletType").is_some_and(|s| s != "EDGE"))
            {
                return Err("only circular constant-radius edge fillets are supported yet".into());
            }
            let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
            let mut edges = state.selection(feature, "entities", "edges")?;
            if enabled(feature, "tangentPropagation")? {
                edges = state.tangent_chain(&edges)?;
            }
            state.require_edges(&edges)?;
            let mut group = json!({"edges": edges});
            let (key, spec) = if kind == "fillet" {
                (
                    "radius",
                    json!({"kind": "constant", "radius": length(feature, "radius", history)?}),
                )
            } else {
                (
                    "spec",
                    match value(feature, "chamferType") {
                        Some("EQUAL_OFFSETS") => {
                            json!({"kind": "distance", "distance": length(feature, "width", history)?})
                        }
                        Some("TWO_OFFSETS") => {
                            json!({"kind": "two_distances", "first": length(feature, "width1", history)?, "second": length(feature, "width2", history)?})
                        }
                        Some("OFFSET_ANGLE" | "DISTANCE_ANGLE") => {
                            json!({"kind": "distance_angle", "distance": length(feature, "width", history)?, "angle": quantity(parameter(feature, "angle")?, true, history)?})
                        }
                        _ => return Err("this chamfer type is not supported yet".into()),
                    },
                )
            };
            group
                .as_object_mut()
                .ok_or("blend group is missing")?
                .insert(key.into(), spec);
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
            staged.state(&state.input)?;
            let operation = if kind == "chamfer" {
                json!({"groups": [group], "flip_direction": enabled(feature, "oppositeDirection")?})
            } else {
                json!({"groups": [group]})
            };
            Ok(definition(kind, operation))
        }
        "hole" => hole(feature, ordinal, inputs, history, staged, report),
        "shell" => {
            let state = scoped.map_or_else(|| load(inputs, ordinal, feature), Ok)?;
            shell(feature, ordinal, &state, history, staged)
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
) -> Reading<Value> {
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
    let faces = state.selection(feature, "entities", "faces")?;
    if faces
        .pointer("/value/faces")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        return Err(shell_refusal(
            Cause::ShellForm,
            "no faces to remove are selected",
        ));
    }
    let thickness = length(feature, "thickness", history)?;
    owned_formula(
        feature,
        ordinal,
        "thickness",
        "Thickness",
        Dimension::Length,
        history,
        staged,
    )?;
    staged.state(&state.input)?;
    Ok(definition(
        "shell",
        json!({"removed_faces": faces, "thickness": thickness, "outward": false}),
    ))
}

fn hole(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
    staged: &mut Staged,
    report: &mut Report,
) -> Reading<Value> {
    if enabled(feature, "oppositeDirection")? {
        return Err("reversed hole drilling is not supported yet".into());
    }
    if rows(feature, "parameters")?.iter().any(|p| {
        p.get("parameterId")
            .and_then(Value::as_str)
            .is_some_and(|id| id.starts_with("standard") && id != "standardTappedOrClearance")
    }) {
        return Err("this hole standard table is not supported yet".into());
    }
    let standard = parameter(feature, "standardTappedOrClearance")
        .ok()
        .and_then(|p| p.get("value"))
        .filter(|v| !v.is_null());
    let tapped = match standard.map(|s| s.get("type").and_then(Value::as_str)) {
        None => false,
        Some(Some("Tapped")) => true,
        Some(Some("Clearance")) => false,
        Some(_) => return Err("this hole standard type is not supported yet".into()),
    };
    if enabled(feature, "isTapped")? && !tapped {
        return Err("a tapped hole without a thread standard is not supported yet".into());
    }
    let profile = profile(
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
        load(inputs, ordinal, feature)?.whole_body_scope_key(feature, "scope")?;
    }
    let form = match value(feature, "style") {
        Some("SIMPLE") => json!({"kind":"simple"}),
        Some("C_BORE") => {
            json!({"kind":"counterbore","diameter":length(feature, "cBoreDiameter", history)?,"depth":length(feature, "cBoreDepth", history)?})
        }
        Some("C_SINK") => {
            json!({"kind":"countersink","diameter":length(feature, "cSinkDiameter", history)?,"angle":quantity(parameter(feature, "cSinkAngle")?, true, history)?})
        }
        _ => return Err("this hole style is not supported yet".into()),
    };
    let through = match value(feature, "endStyle") {
        Some("THROUGH" | "THROUGH_ALL") => true,
        Some("BLIND") => false,
        _ => return Err("this hole end is not supported yet".into()),
    };
    let diameter = if tapped && parameter(feature, "tapDrillDiameter").is_ok() {
        length(feature, "tapDrillDiameter", history)?
    } else {
        length(feature, "holeDiameter", history)?
    };
    let mut construction = json!({"kind": form});
    if let (Some(standard), Some(fields)) = (standard, construction.as_object_mut()) {
        fields.insert(
            "specification".into(),
            specification(feature, standard, tapped, history, report)?,
        );
    }
    let mut operation = json!({"profile": profile.arena(), "profile_filter": "points",
        "shape": {"diameter": diameter, "construction": {"kind": "form", "value": construction}}});
    let fields = operation
        .as_object_mut()
        .ok_or("the hole definition is missing")?;
    if through {
        fields.insert("extent".into(), json!({"kind": "through_all"}));
    } else {
        let tip = if let Some(preset) = tip_angle_preset(feature) {
            preset
        } else {
            quantity(parameter(feature, "tipAngle")?, true, history)?
        };
        let bottom = if (tip - std::f64::consts::PI).abs() < DRILL_TIP_ANGLE_TOLERANCE {
            json!({"kind": "flat"})
        } else if tip > 0.0 && tip < std::f64::consts::PI {
            json!({"kind": "angled", "included_angle": tip, "depth_to_tip": required_boolean(feature, "depthToTip")?})
        } else {
            return Err("this drill point angle is not supported yet".into());
        };
        fields.insert(
            "extent".into(),
            json!({"kind": "blind", "length": length(feature, "holeDepth", history)?}),
        );
        fields.insert("bottom".into(), bottom);
    }
    let mut owned = vec![(
        if tapped && parameter(feature, "tapDrillDiameter").is_ok() {
            "tapDrillDiameter"
        } else {
            "holeDiameter"
        },
        "Diameter",
        false,
    )];
    match value(feature, "style") {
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
            key,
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
    Ok(definition("hole", operation))
}
fn specification(
    feature: &Value,
    standard: &Value,
    tapped: bool,
    history: &History,
    report: &mut Report,
) -> Reading<Value> {
    let name = standard
        .get("standard")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("the hole standard is missing")?;
    let hand = text(standard, "hand")?;
    if !matches!(hand, "left" | "right") {
        return Err("thread hand is unresolved".into());
    }
    let modeled = super::boolean_field(standard, "modeled")?;
    let cosmetic = super::boolean_field(standard, "cosmetic")?;
    if standard.get("modeled").is_none() || standard.get("cosmetic").is_none() {
        return Err("hole standard modeled and cosmetic facts are unresolved".into());
    }
    let size = standard
        .get("size")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !tapped {
        let mut clearance = json!({"kind": "clearance", "standard": name, "hand": hand, "modeled": modeled, "cosmetic": cosmetic, "depth": {"kind": "hole_depth"}});
        let fields = clearance
            .as_object_mut()
            .ok_or("the hole clearance is missing")?;
        if let Some(size) = size {
            fields.insert("designation".into(), json!(size));
        }
        if let Some(fit) = standard
            .get("fit")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            fields.insert("fit".into(), json!(fit));
        }
        return Ok(clearance);
    }
    let depth = if enabled(feature, "isTappedThrough")? {
        json!({"kind": "hole_depth"})
    } else {
        json!({"kind": "blind", "depth": length(feature, "tappedDepth", history)?})
    };
    let mut threaded = json!({"kind": "threaded", "standard": name, "hand": hand, "modeled": modeled, "cosmetic": cosmetic, "depth": depth});
    let fields = threaded
        .as_object_mut()
        .ok_or("the hole thread is missing")?;
    if let Some(size) = size {
        fields.insert("designation".into(), json!(size));
    }
    if let Some(source_pitch) = standard.get("pitch") {
        let pitch = source_pitch.as_str().and_then(pitch_mm);
        if let Some(pitch) = pitch.filter(|p| p.is_finite() && *p > 0.0) {
            fields.insert("pitch".into(), json!(pitch));
        } else {
            report.push_coded(
                text(feature, "featureId")?,
                crate::loss::OnshapeLossCode::RecordMalformed,
                format!("thread pitch {source_pitch} is unresolved; kept the thread without pitch"),
            );
        }
    }
    if parameter(feature, "majorDiameter").is_ok() {
        fields.insert(
            "major_diameter".into(),
            json!(length(feature, "majorDiameter", history)?),
        );
    }
    Ok(threaded)
}

pub(super) fn tip_angle_preset(feature: &Value) -> Option<f64> {
    let degrees: f64 = match value(feature, "tipAngleStyle") {
        Some("FLAT") => 180.0,
        Some("DEGREE118") => 118.0,
        Some("DEGREE135") => 135.0,
        _ => return None,
    };
    Some(degrees.to_radians())
}

pub(super) fn tapped_standard(feature: &Value) -> bool {
    parameter(feature, "standardTappedOrClearance")
        .is_ok_and(|param| param["value"]["type"] == "Tapped")
}

pub(super) fn through_hole(feature: &Value) -> bool {
    matches!(value(feature, "endStyle"), Some("THROUGH" | "THROUGH_ALL"))
}

pub(super) fn tap_through(feature: &Value) -> Reading<bool> {
    Ok(through_hole(feature) && enabled(feature, "isTappedThrough")?)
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
