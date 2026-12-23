// SPDX-License-Identifier: Apache-2.0
//! The solved sketch geometry of `sketches.json`.
//!
//! `features.json` states the sketch geometry of the last edit of the sketch.
//! A later change of a variable or of an earlier feature solves the sketch
//! again and changes only `sketches.json`.

use super::{coordinate, number, rows, Mapping, Report};
use crate::loss::OnshapeLossCode;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

/// How far an end point of a curve can lie from its solved end point, in metres.
const SOLVED_END_TOLERANCE_M: f64 = 1e-9;

type Row = Map<String, Value>;
type Solved<'a> = BTreeMap<&'a str, &'a Value>;

/// Writes the solved geometry of `response` over the geometry of the sketches
/// in `history`. Everything that the solved sketch does not state stays.
pub(crate) fn apply(history: &mut Value, response: &Value, report: &mut Report) {
    let (sketches, missing) = match rows(response, "sketches") {
        Ok(sketches) => (
            sketches,
            "the solved sketch is missing, repeated, or lists no entities".to_owned(),
        ),
        Err(reason) => (&[][..], format!("no solved sketch is read: {reason}")),
    };
    let mut solved = BTreeMap::<&str, Option<Solved<'_>>>::new();
    for sketch in sketches {
        let (Some(native), Ok(entities)) = (
            sketch.get("featureId").and_then(Value::as_str),
            rows(sketch, "entities"),
        ) else {
            continue;
        };
        let entities = entities
            .iter()
            .filter_map(|row| Some((row.get("sketchEntityId")?.as_str()?, row)))
            .collect();
        solved
            .entry(native)
            .and_modify(|repeated| *repeated = None)
            .or_insert(Some(entities));
    }
    let Some(features) = history.get_mut("features").and_then(Value::as_array_mut) else {
        return;
    };
    for feature in features {
        if feature.get("btType").and_then(Value::as_str) != Some("BTMSketch-151") {
            continue;
        }
        let Some(native) = feature
            .get("featureId")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        let suppressed = ["suppressed", "parentSuppressed"]
            .iter()
            .any(|key| feature.get(key).and_then(Value::as_bool) == Some(true));
        let solution = solved.get(native.as_str()).and_then(Option::as_ref);
        let mut kept = Vec::new();
        for entity in feature
            .get_mut("entities")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let id = entity
                .get("entityId")
                .and_then(Value::as_str)
                .unwrap_or("without entityId")
                .to_owned();
            let result = solution
                .ok_or_else(|| missing.clone())
                .and_then(|solution| {
                    let row = solution
                        .get(id.as_str())
                        .ok_or("the solved sketch has no such entity")?;
                    solve(entity, row, solution)
                });
            if let Err(reason) = result {
                kept.push(format!("{id}: {reason}"));
            }
        }
        if !suppressed && !kept.is_empty() {
            report.push_coded(
                &native,
                OnshapeLossCode::SketchSolutionUnread,
                format!(
                    "kept the geometry of the last sketch edit, which can differ from the solved sketch, for {}",
                    kept.join(", ")
                ),
            );
        }
    }
}

fn solve(entity: &mut Value, row: &Value, solution: &Solved<'_>) -> Mapping<()> {
    let changes = changes(entity, row, solution)?;
    let entity = entity
        .as_object_mut()
        .ok_or("the sketch entity is no object")?;
    write(entity, changes.entity)?;
    if !changes.geometry.is_empty() {
        let geometry = entity
            .get_mut("geometry")
            .and_then(Value::as_object_mut)
            .ok_or("the sketch entity has no geometry")?;
        write(geometry, changes.geometry)?;
    }
    changes.unstated.map_or(Ok(()), |reason| Err(reason.into()))
}

fn write(row: &mut Row, fields: Vec<(&'static str, f64)>) -> Mapping<()> {
    for (key, value) in fields {
        let value = serde_json::Number::from_f64(value).ok_or("a solved value is not finite")?;
        row.insert(key.to_owned(), Value::Number(value));
    }
    Ok(())
}

/// The numbers that the solved sketch states for one entity.
#[derive(Default)]
struct Changes {
    entity: Vec<(&'static str, f64)>,
    geometry: Vec<(&'static str, f64)>,
    /// The listed geometry that stays and that the solved sketch cannot confirm.
    unstated: Option<&'static str>,
}

fn changes(entity: &Value, row: &Value, solution: &Solved<'_>) -> Mapping<Changes> {
    let shape = row.get("sketchEntityType").and_then(Value::as_str);
    let stored = entity.get("btType").and_then(Value::as_str);
    match (stored, shape) {
        (Some("BTMSketchPoint-158"), Some("skPoint")) => {
            let [x, y] = pair(row, "position2d")?;
            return Ok(Changes {
                entity: vec![("x", x), ("y", y)],
                ..Changes::default()
            });
        }
        (Some("BTMSketchTextEntity-1761"), Some("skText")) => {
            let source = row.get("geometry").unwrap_or(row);
            let [x, y] = pair(source, "lowerLeftCornerPosition2d")?;
            let [dx, dy] = pair(source, "baselineDirection2d")?;
            return Ok(Changes {
                entity: vec![
                    ("baselineStartX", x),
                    ("baselineStartY", y),
                    ("baselineDirectionX", dx),
                    ("baselineDirectionY", dy),
                    ("ascent", number(source, "height")?),
                ],
                ..Changes::default()
            });
        }
        _ => {}
    }
    let listed = entity
        .get("geometry")
        .ok_or("the feature list states no geometry")?;
    let curve = listed.get("btType").and_then(Value::as_str);
    let trimmed = stored == Some("BTMSketchCurveSegment-155");
    if curve.is_some_and(|curve| {
        matches!(
            curve,
            "BTCurveGeometrySpline-118" | "BTCurveGeometryControlPointSpline-2197"
        )
    }) && shape.is_some_and(|shape| shape.contains("Spline"))
    {
        return spline(entity, listed, row, solution);
    }
    let geometry = row
        .get("geometry")
        .ok_or("the solved entity states no geometry")?;
    match (curve, shape, trimmed) {
        (Some("BTCurveGeometryLine-117"), Some("skLineSegment"), true) => {
            let [x, y] = pair(geometry, "position2d")?;
            let [dx, dy] = pair(geometry, "direction2d")?;
            Ok(Changes {
                entity: parameters(row)?,
                geometry: vec![("pntX", x), ("pntY", y), ("dirX", dx), ("dirY", dy)],
                ..Changes::default()
            })
        }
        (Some("BTCurveGeometryCircle-115"), Some("skCircle"), false) => {
            let [x, y] = pair(geometry, "center2d")?;
            Ok(Changes {
                geometry: vec![
                    ("xCenter", x),
                    ("yCenter", y),
                    ("radius", number(geometry, "radius")?),
                ],
                ..Changes::default()
            })
        }
        (Some("BTCurveGeometryCircle-115"), Some("skArc"), true) => {
            arc(entity, listed, row, geometry, solution)
        }
        (Some("BTCurveGeometryEllipse-1189"), Some("skEllipticalArc"), true) => {
            ellipse(entity, listed, row, geometry, solution)
        }
        _ => Err("the solved entity has another form".into()),
    }
}

/// An arc. The solved parameters count from an axis that the solved sketch does
/// not state, so the solved end points give the angles from the listed axis.
fn arc(
    entity: &Value,
    listed: &Value,
    row: &Value,
    geometry: &Value,
    solution: &Solved<'_>,
) -> Mapping<Changes> {
    let clockwise = super::boolean_field(listed, "clockwise")?;
    if clockwise != super::boolean_field(geometry, "clockWise")? {
        return Err("the solved arc turns in the other sense".into());
    }
    let sense = if clockwise { -1.0 } else { 1.0 };
    let [x, y] = pair(geometry, "center2d")?;
    let [start, end] = ends(entity, row, solution)?;
    let axis = coordinate(listed, "yDir")?.atan2(coordinate(listed, "xDir")?);
    let angle = |[px, py]: [f64; 2]| sense * ((py - y).atan2(px - x) - axis);
    let before = coordinate(entity, "startParam")?;
    let first = nearest_turn(angle(start), before);
    let span = coordinate(row, "endParameter")? - coordinate(row, "startParameter")?;
    let sweep = nearest_turn(angle(end) - first, span);
    Ok(Changes {
        entity: vec![("startParam", first), ("endParam", first + sweep)],
        geometry: vec![
            ("xCenter", x),
            ("yCenter", y),
            ("radius", number(geometry, "radius")?),
        ],
        ..Changes::default()
    })
}

/// The angle that equals `angle` up to whole turns and lies nearest `reference`.
fn nearest_turn(angle: f64, reference: f64) -> f64 {
    reference + (angle - reference + PI).rem_euclid(TAU) - PI
}

/// An elliptical arc. The solved sketch states no radii, so the listed radii
/// hold only where the solved end points lie at the solved parameters.
fn ellipse(
    entity: &Value,
    listed: &Value,
    row: &Value,
    geometry: &Value,
    solution: &Solved<'_>,
) -> Mapping<Changes> {
    let sense = if super::boolean_field(listed, "clockwise")? {
        -1.0
    } else {
        1.0
    };
    let [x, y] = pair(geometry, "center2d")?;
    let [dx, dy] = pair(geometry, "majorAxis2d")?;
    let radii = [number(listed, "radius")?, number(listed, "minorRadius")?];
    let span = parameters(row)?;
    let mut reached = [false; 2];
    for ((_, parameter), point) in span.iter().zip(ends(entity, row, solution)?) {
        let (sine, cosine) = parameter.sin_cos();
        let [major, minor] = [radii[0] * cosine, radii[1] * sense * sine];
        reached[0] |= major.abs() > SOLVED_END_TOLERANCE_M;
        reached[1] |= minor.abs() > SOLVED_END_TOLERANCE_M;
        let at = [x + major * dx - minor * dy, y + major * dy + minor * dx];
        if !meets(at, point) {
            return Err("the solved ends are not on an ellipse with the listed radii".into());
        }
    }
    Ok(Changes {
        entity: span,
        geometry: vec![("xCenter", x), ("yCenter", y), ("xDir", dx), ("yDir", dy)],
        unstated: (reached != [true; 2])
            .then_some("the solved ends do not reach both listed radii of the ellipse"),
    })
}

/// A spline. The solved sketch states no control points, so the listed ones
/// stay, and equal end points do not confirm the shape between them.
fn spline(entity: &Value, listed: &Value, row: &Value, solution: &Solved<'_>) -> Mapping<Changes> {
    let controls = rows(listed, "controlPoints")?
        .iter()
        .map(|value| value.as_f64().ok_or("a spline control point is no number"))
        .collect::<Result<Vec<_>, _>>()?;
    let ([x0, y0, ..], [.., x1, y1]) = (controls.as_slice(), controls.as_slice()) else {
        return Err("the spline has no control points".into());
    };
    let [start, end] = ends(entity, row, solution)?;
    if meets([*x0, *y0], start) && meets([*x1, *y1], end) {
        Ok(Changes {
            unstated: Some("the solved spline has the listed ends and states no control points"),
            ..Changes::default()
        })
    } else {
        Err("the solved spline ends at other points and states no control points".into())
    }
}

/// The solved start and end point of a curve segment.
fn ends(entity: &Value, row: &Value, solution: &Solved<'_>) -> Mapping<[[f64; 2]; 2]> {
    let end = |key: &str| {
        let id = super::text(row, key)?;
        let listed = entity
            .get(key)
            .and_then(Value::as_str)
            .filter(|listed| !listed.is_empty());
        if listed.is_some_and(|listed| listed != id) {
            return Err(format!("the solved {key} names another point"));
        }
        let point = solution
            .get(id)
            .ok_or_else(|| format!("the solved {key} is missing"))?;
        pair(point, "position2d")
    };
    Ok([end("startPointId")?, end("endPointId")?])
}

fn meets(at: [f64; 2], point: [f64; 2]) -> bool {
    (at[0] - point[0]).hypot(at[1] - point[1]) <= SOLVED_END_TOLERANCE_M
}

fn parameters(row: &Value) -> Mapping<Vec<(&'static str, f64)>> {
    Ok(vec![
        ("startParam", coordinate(row, "startParameter")?),
        ("endParam", coordinate(row, "endParameter")?),
    ])
}

fn pair(row: &Value, key: &str) -> Mapping<[f64; 2]> {
    let vector = row.get(key).ok_or_else(|| format!("{key} is missing"))?;
    Ok([coordinate(vector, "x")?, coordinate(vector, "y")?])
}

#[cfg(test)]
mod tests;
