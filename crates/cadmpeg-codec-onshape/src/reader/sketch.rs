// SPDX-License-Identifier: Apache-2.0
const SPLINE_DOMAIN_TOLERANCE: f64 = 1e-9;
const POINT_U_TOLERANCE: f64 = 1e-6;
const POINT_V_TOLERANCE: f64 = 1e-6;
use crate::reader::MM_PER_METRE;
use cadmpeg_ir::design::stated_relation::CurvePoint;
use std::collections::BTreeMap;

use cadmpeg_core::json;
use cadmpeg_ir::design::ids::{FeatureId, SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::EllipseAxes;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use serde_json::Value;

use super::expression::Dimension;
use super::history::{History, Staged};
use super::intersection::ROUNDOFF;
use super::operation::Operation;
use super::parameter::{self as quantities, Kind, Parameter, Row};
use super::refusal::{Reading, Refusal};
use super::Report;
use super::{
    coordinate,
    features::{parameter, quantity, queries},
    id, number, optional_rows, query as compressed, rows, text, topology, Mapping,
};

mod record;
pub(in crate::reader) use record::{
    find, find_entity, Aligned, ConicFrame, Locus, ModelVertex, Operand, Relation, SketchFrame,
    SolvedEntity, SolvedGeometry, SolvedRelation, SolvedSketch,
};
const ORIGIN_ID: &str = "IB";
pub(super) enum PlanePick<'a> {
    Plane(String),
    Face(&'a str),
    Cap,
}

pub(super) fn plane_pick<'a>(
    queries: &'a [Value],
    is_plane: &dyn Fn(&str) -> bool,
) -> Reading<PlanePick<'a>> {
    let [query] = queries else {
        return Err(Refusal::form(
            "multiple sketch planes are not supported yet",
        ));
    };
    let mut ids = Vec::new();
    if query.get("deterministicIds").is_some() {
        for native in rows(query, "deterministicIds")? {
            ids.push(native.as_str().ok_or("a sketch face id is not a string")?);
        }
    }
    let face = || match ids.as_slice() {
        [native] => Ok(PlanePick::Face(native)),
        _ => Err(Refusal::form(
            "a sketch on more than one face is not supported yet",
        )),
    };
    let script = query.get("queryString").and_then(Value::as_str);
    if script.is_some_and(|s| s.contains("qCompressed(")) || compressed::is_plain_dummy(query) {
        let resolved = compressed::resolved(query)?;
        if resolved.get("queryType").and_then(Value::as_str) == Some("CAP_FACE") {
            if text(&resolved, "entityType")? != "FACE"
                || text(&resolved, "historyType")? != "CREATION"
            {
                return Err("the cap attachment query has no stored face creation".into());
            }
            super::boolean_field(&resolved, "isStart")?;
            return if ids.is_empty() {
                Ok(PlanePick::Cap)
            } else {
                face()
            };
        }
        if resolved.get("queryType").and_then(Value::as_str) != Some("DUMMY") {
            if resolved.get("entityType").and_then(Value::as_str) != Some("FACE") {
                return Err("the sketch plane query does not select a face".into());
            }
            return face();
        }
        let [operation] = rows(&resolved, "operationId")? else {
            return Err("the sketch plane has multiple source operations".into());
        };
        if resolved.get("entityType").and_then(Value::as_str) != Some("FACE")
            || resolved.get("historyType").and_then(Value::as_str) != Some("CREATION")
            || resolved.get("disambiguationData").is_some()
        {
            return Err("this sketch-plane query has no resolved in-plane frame".into());
        }
        let plane = operation
            .as_str()
            .and_then(|s| s.strip_suffix(".planeOp"))
            .ok_or("this sketch plane has no resolved in-plane frame")?;
        return Ok(PlanePick::Plane(plane.to_owned()));
    }
    if let Some(native) = query
        .get("featureId")
        .and_then(Value::as_str)
        .filter(|native| ids.is_empty() || is_plane(native))
    {
        return Ok(PlanePick::Plane(native.to_owned()));
    }
    if let Some(plane) = script.and_then(|script| {
        dummy_plane_operation(script).or_else(|| created_default_plane(script).map(str::to_owned))
    }) {
        return Ok(PlanePick::Plane(plane));
    }
    if ids.is_empty() {
        text(query, "queryString")?;
        return Err(Refusal::form("the sketch plane query is not supported yet"));
    }
    face()
}

pub(super) fn plane_frame(
    queries: &[Value],
    face: &dyn Fn(&str) -> Reading<SketchFrame>,
    datum: &dyn Fn(&str) -> Reading<SketchFrame>,
) -> Reading<SketchFrame> {
    match plane_pick(queries, &|native| datum(native).is_ok())? {
        PlanePick::Plane(name) => default_plane(&name).map_or_else(|| datum(&name), Ok),
        PlanePick::Face(native) => face(native),
        PlanePick::Cap => Err("the cap face that the query names has no stored id".into()),
    }
}

pub(super) fn frame(
    feature: &Value,
    face: &dyn Fn(&str) -> Reading<Value>,
    datum: &dyn Fn(&str) -> Reading<Value>,
) -> Reading<Value> {
    let queries = queries(feature, "sketchPlane")?;
    let stored = feature.get("plane").is_some();
    let (support, complete) = match plane_pick(queries, &|native| datum(native).is_ok())? {
        PlanePick::Cap => return Ok(stored_frame(feature)?),
        PlanePick::Plane(name) => (
            match default_plane(&name) {
                Some(plane) => plane.json(),
                None => datum(&name)?,
            },
            true,
        ),
        PlanePick::Face(native) => {
            let support = face(native)?;
            let complete = support.get("u_axis").is_some();
            (support, complete)
        }
    };
    if complete && !stored {
        return Ok(support);
    }
    Ok(attachment_frame(feature, &support)?)
}

fn default_plane(name: &str) -> Option<SketchFrame> {
    let (normal, u_axis) = match name {
        "Top" => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        "Front" => ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        "Right" => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        _ => return None,
    };
    Some(SketchFrame {
        origin: [0.0; 3],
        normal,
        u_axis,
    })
}

fn query_call(script: &str) -> String {
    let compact: String = script.chars().filter(|c| !c.is_whitespace()).collect();
    let call = compact.trim_end_matches(';');
    call.strip_prefix("query=").unwrap_or(call).to_owned()
}

fn created_default_plane(script: &str) -> Option<&'static str> {
    let call = query_call(script);
    ["Top", "Front", "Right"].into_iter().find(|name| {
        script.contains(&format!("\"{name}\""))
            && call == format!("qCreatedBy(makeId(\"{name}\"),EntityType.FACE)")
    })
}

pub(super) fn dummy_plane_operation(query: &str) -> Option<String> {
    let call = query_call(query);
    let feature = call
        .strip_prefix("dummyQuery(id+\"")?
        .strip_suffix(".planeOp\",EntityType.FACE)")?;
    (!feature.is_empty() && !feature.contains('"')).then(|| feature.to_owned())
}

pub(super) fn plane_feature(sketch: &Value) -> Option<String> {
    match plane_pick(queries(sketch, "sketchPlane").ok()?, &|_| true).ok()? {
        PlanePick::Plane(name) => Some(name),
        PlanePick::Face(_) | PlanePick::Cap => None,
    }
}

pub(super) fn stored_attachment(plane: &Value) -> Mapping<Value> {
    stored_frame(&json!({"plane": plane}))
}

pub(super) fn names_default_plane(queries: &[Value]) -> bool {
    matches!(plane_pick(queries, &|_| false), Ok(PlanePick::Plane(name)) if default_plane(&name).is_some())
}

fn stored_frame(feature: &Value) -> Mapping<Value> {
    let plane = feature
        .get("plane")
        .ok_or("the stored plane and x axis leave the sketch attachment translation and rotation unresolved")?;
    let origin = topology::vector(
        plane
            .get("origin")
            .ok_or("the sketch attachment origin is missing")?,
        MM_PER_METRE,
    )?;
    let normal = topology::unit(topology::vector(
        plane
            .get("normal")
            .ok_or("the sketch attachment normal is missing")?,
        1.0,
    )?)?;
    let x = topology::unit(topology::vector(
        plane
            .get("x")
            .ok_or("the sketch attachment stored x axis is missing")?,
        1.0,
    )?)?;
    let dot: f64 = x.into_iter().zip(normal).map(|(a, b)| a * b).sum();
    if dot.abs() > ROUNDOFF {
        return Err("the stored sketch x axis is not in its plane".into());
    }
    Ok(
        json!({"origin":topology::point(origin),"normal":topology::point(normal),"u_axis":topology::point(x)}),
    )
}

fn attachment_frame(feature: &Value, support: &Value) -> Mapping<Value> {
    let frame = stored_frame(feature)?;
    if !on_support(&frame, support, 0.0)? {
        return Err("the stored sketch attachment frame contradicts its planar face".into());
    }
    Ok(frame)
}

const SUPPORT_NORMAL_SINE: f64 = 4.472_135_953_881_546e-5;
const SUPPORT_OFFSET_TOLERANCE_MM: f64 = 1e-6;

pub(super) fn point_normal(origin: [f64; 3], normal: [f64; 3]) -> Option<(Point3, UnitVector3)> {
    Some((origin.into(), UnitVector3::normalized(normal.into())?))
}

/// Whether the plane of the stored attachment `frame` is the plane of the face
/// `support` after a move by `distance` along the normal of the frame.
pub(super) fn on_support(frame: &Value, support: &Value, distance: f64) -> Mapping<bool> {
    let plane = |row: &Value| -> Mapping<_> {
        let read =
            |key| topology::vector(row.get(key).ok_or("an attachment datum is missing")?, 1.0);
        Ok(point_normal(read("origin")?, read("normal")?))
    };
    Ok(plane(frame)?
        .zip(plane(support)?)
        .and_then(|(plane, face)| parallel::planes(plane, face, SUPPORT_NORMAL_SINE))
        .is_some_and(|(_, face_at)| (face_at + distance).abs() <= SUPPORT_OFFSET_TOLERANCE_MM))
}

fn point(u: f64, v: f64) -> Point2 {
    Point2 { u, v }
}

fn text_field<'a>(entity: &'a Value, key: &str) -> Mapping<&'a str> {
    if entity.get(key).is_some() {
        return text(entity, key);
    }
    text(parameter(entity, key)?, "value")
}

pub(super) fn geometry_with_frame(entity: &Value) -> Mapping<(SolvedGeometry, Option<ConicFrame>)> {
    if entity.get("btType").and_then(Value::as_str) == Some("BTMSketchPoint-158") {
        return Ok((
            SolvedGeometry::Point {
                position: point(
                    coordinate(entity, "x")? * MM_PER_METRE,
                    coordinate(entity, "y")? * MM_PER_METRE,
                ),
            },
            None,
        ));
    }
    if entity.get("btType").and_then(Value::as_str) == Some("BTMSketchTextEntity-1761") {
        use cadmpeg_core::text::NonBlankString;
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ops::sketch::TextContent;
        use cadmpeg_ir::scalar::{Angle, Length};
        let content =
            NonBlankString::new(text_field(entity, "text")?).ok_or("the sketch text is blank")?;
        let font = text_field(entity, "fontName")
            .ok()
            .and_then(NonBlankString::new);
        let height = number(entity, "ascent")
            .ok()
            .filter(|ascent| *ascent > 0.0)
            .and_then(|ascent| Length::new(ascent * MM_PER_METRE))
            .map(Dimension::Literal);
        let angle = if entity.get("baselineDirectionX").is_some()
            || entity.get("baselineDirectionY").is_some()
        {
            let x = coordinate(entity, "baselineDirectionX")?;
            let y = coordinate(entity, "baselineDirectionY")?;
            if x == 0.0 && y == 0.0 {
                return Err("the sketch text baseline has no direction".into());
            }
            Some(Dimension::Literal(
                Angle::new(y.atan2(x)).ok_or("the sketch text angle is invalid")?,
            ))
        } else {
            None
        };
        return Ok((
            SolvedGeometry::Text {
                anchor: point(
                    coordinate(entity, "baselineStartX")? * MM_PER_METRE,
                    coordinate(entity, "baselineStartY")? * MM_PER_METRE,
                ),
                content: TextContent {
                    font,
                    height,
                    angle,
                    ..TextContent::new(content)
                },
            },
            None,
        ));
    }
    let geometry = entity
        .get("geometry")
        .ok_or("a sketch entity has no solved geometry")?;
    match text(geometry, "btType")? {
        "BTCurveGeometryLine-117" => {
            if entity.get("btType").and_then(Value::as_str) != Some("BTMSketchCurveSegment-155") {
                return Err("unbounded sketch lines are not supported yet".into());
            }
            let x = coordinate(geometry, "pntX")?;
            let y = coordinate(geometry, "pntY")?;
            let dx = coordinate(geometry, "dirX")?;
            let dy = coordinate(geometry, "dirY")?;
            let start = coordinate(entity, "startParam")?;
            let end = coordinate(entity, "endParam")?;
            Ok((
                SolvedGeometry::Line {
                    start: point(
                        (x + start * dx) * MM_PER_METRE,
                        (y + start * dy) * MM_PER_METRE,
                    ),
                    end: point((x + end * dx) * MM_PER_METRE, (y + end * dy) * MM_PER_METRE),
                },
                None,
            ))
        }
        "BTCurveGeometryCircle-115" => {
            let center = point(
                coordinate(geometry, "xCenter")? * MM_PER_METRE,
                coordinate(geometry, "yCenter")? * MM_PER_METRE,
            );
            let radius = number(geometry, "radius")? * MM_PER_METRE;
            let clockwise = super::boolean_field(geometry, "clockwise")?;
            if entity.get("btType").and_then(Value::as_str) == Some("BTMSketchCurve-4") {
                let angle = if geometry.get("xDir").is_some() || geometry.get("yDir").is_some() {
                    let (x, y) = (coordinate(geometry, "xDir")?, coordinate(geometry, "yDir")?);
                    if x == 0.0 && y == 0.0 {
                        return Err("the conic axis has no resolved direction".into());
                    }
                    y.atan2(x)
                } else {
                    0.0
                };
                return Ok((
                    SolvedGeometry::Circle { center, radius },
                    Some(ConicFrame {
                        angle,
                        clockwise,
                        swapped: false,
                    }),
                ));
            }
            let (x, y) = (coordinate(geometry, "xDir")?, coordinate(geometry, "yDir")?);
            if x == 0.0 && y == 0.0 {
                return Err("the conic axis has no resolved direction".into());
            }
            let direction = y.atan2(x);
            let sign = if clockwise { -1.0 } else { 1.0 };
            let a = direction + sign * coordinate(entity, "startParam")?;
            let b = direction + sign * coordinate(entity, "endParam")?;
            let (a, b) = if sign < 0.0 { (b, a) } else { (a, b) };
            Ok((
                SolvedGeometry::Arc {
                    center,
                    radius,
                    start_angle: a,
                    end_angle: b,
                },
                Some(ConicFrame {
                    angle: direction,
                    clockwise,
                    swapped: false,
                }),
            ))
        }
        "BTCurveGeometryEllipse-1189" => {
            let x = coordinate(geometry, "xDir")?;
            let y = coordinate(geometry, "yDir")?;
            if x == 0.0 && y == 0.0 {
                return Err("the ellipse axis has no resolved direction".into());
            }
            let mut bounds = None;
            let clockwise = super::boolean_field(geometry, "clockwise")?;
            if entity.get("btType").and_then(Value::as_str) != Some("BTMSketchCurve-4") {
                if entity.get("btType").and_then(Value::as_str) != Some("BTMSketchCurveSegment-155")
                {
                    return Err("this elliptical sketch curve is not supported yet".into());
                }
                let start = coordinate(entity, "startParam")?;
                let end = coordinate(entity, "endParam")?;
                let (start, end) = if clockwise {
                    (-end, -start)
                } else {
                    (start, end)
                };
                if end <= start || end - start > std::f64::consts::TAU {
                    return Err(
                        "the elliptical arc must span a positive interval of at most one turn"
                            .into(),
                    );
                }
                bounds = Some([start, end]);
            }
            let raw_major = number(geometry, "radius")? * MM_PER_METRE;
            let raw_minor = number(geometry, "minorRadius")? * MM_PER_METRE;
            let raw_angle = y.atan2(x);
            let swapped = raw_minor > raw_major;
            let axes = EllipseAxes {
                range: bounds,
                ..EllipseAxes::new(raw_angle, [raw_major, raw_minor])
            }
            .major_first();
            Ok((
                SolvedGeometry::Ellipse {
                    center: point(
                        coordinate(geometry, "xCenter")? * MM_PER_METRE,
                        coordinate(geometry, "yCenter")? * MM_PER_METRE,
                    ),
                    major_angle: axes.angle,
                    major_radius: axes.radii[0],
                    minor_radius: axes.radii[1],
                    bounds: axes.range,
                },
                Some(ConicFrame {
                    angle: raw_angle,
                    clockwise,
                    swapped,
                }),
            ))
        }
        "BTCurveGeometrySpline-118" | "BTCurveGeometryControlPointSpline-2197" => {
            let knots = rows(geometry, "knots")?;
            match entity.get("btType").and_then(Value::as_str) {
                Some("BTMSketchCurve-4") => {}
                Some("BTMSketchCurveSegment-155") => {
                    let first = knots.first().and_then(Value::as_f64);
                    let last = knots.last().and_then(Value::as_f64);
                    let (Some(first), Some(last)) = (first, last) else {
                        return Err("spline knots are missing".into());
                    };
                    let tolerance = SPLINE_DOMAIN_TOLERANCE * (last - first).abs().max(1.0);
                    if (coordinate(entity, "startParam")? - first).abs() > tolerance
                        || (coordinate(entity, "endParam")? - last).abs() > tolerance
                    {
                        return Err("trimmed sketch splines are not supported yet".into());
                    }
                }
                _ => return Err("trimmed sketch splines are not supported yet".into()),
            }
            if super::boolean_field(geometry, "isRational")?
                || super::boolean_field(geometry, "isPeriodic")?
                || geometry.get("dimension").and_then(Value::as_u64) != Some(2)
            {
                return Err(
                    "rational, periodic, or non-planar sketch splines are not supported yet".into(),
                );
            }
            let controls = rows(geometry, "controlPoints")?;
            if controls.len() % 2 != 0
                || geometry.get("controlPointCount").and_then(Value::as_u64)
                    != Some(cadmpeg_core::decode::u64_from_index(controls.len() / 2))
            {
                return Err("spline control point count does not match its coordinates".into());
            }
            let mut points = Vec::new();
            for [u, v] in controls.as_chunks::<2>().0 {
                points.push(point(
                    u.as_f64().ok_or("spline coordinate is missing")? * MM_PER_METRE,
                    v.as_f64().ok_or("spline coordinate is missing")? * MM_PER_METRE,
                ));
            }
            Ok((
                SolvedGeometry::Nurbs {
                    degree: geometry.get("degree").cloned().unwrap_or(Value::Null),
                    knots: knots.to_vec(),
                    points,
                },
                None,
            ))
        }
        other => Err(format!("{other} sketch geometry is not supported yet")),
    }
}

pub(super) fn map(
    feature: &Value,
    ordinal: usize,
    inputs: &topology::Inputs<'_>,
    history: &History,
    staged: &mut Staged,
    report: &mut Report,
) -> Reading<Operation> {
    if feature.get("btType").and_then(Value::as_str) != Some("BTMSketch-151") {
        return Err("only planar sketches are supported yet".into());
    }
    let native = text(feature, "featureId")?;
    let sketch_id = record::mint_sketch(native)?;
    let created_plane = std::cell::Cell::new(false);
    let mut plane = frame(
        feature,
        &|face| {
            let support = inputs.load(ordinal, feature)?.face_frame(face)?;
            if feature.get("plane").is_some() {
                return Ok(support);
            }
            let Some(stored) = inputs.sketch_plane(native)? else {
                return Ok(support);
            };
            Ok(attachment_frame(&json!({"plane":stored}), &support)?)
        },
        &|native| {
            let frame = history.plane(native)?;
            created_plane.set(true);
            Ok(frame.json())
        },
    )?;
    if feature.get("plane").is_none() && created_plane.get() {
        let attachment = inputs.sketch_plane(native).and_then(|stored| {
            let stored = stored.ok_or("the sketch attachment matrix is missing")?;
            attachment_frame(&json!({"plane":stored}), &plane)
        });
        match attachment {
            Ok(stored) => plane = stored,
            Err(reason) => report.push_coded(
                native,
                crate::loss::OnshapeLossCode::SketchPlaneAssumed,
                format!("{reason}; assumed the support plane's in-plane frame"),
            ),
        }
    }
    let frame = SketchFrame::from_json(&plane)?;
    frame.value()?;
    let mut loci = BTreeMap::new();
    let mut ambiguous_loci = std::collections::BTreeSet::new();
    let mut entities = Vec::new();
    for entity in rows(feature, "entities")? {
        let native_entity = text(entity, "entityId")?;
        let entity_id = record::mint_entity(native, native_entity)?;
        if loci
            .insert(
                native_entity.to_owned(),
                Locus {
                    kind: None,
                    entity: entity_id.clone(),
                },
            )
            .is_some()
        {
            return Err("sketch entity ids repeat".into());
        }
        let clockwise =
            super::boolean_field(entity.get("geometry").unwrap_or(&Value::Null), "clockwise")?;
        let stored = |key: &str| {
            entity
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        };
        let endpoint_refs = match (stored("startPointId"), stored("endPointId")) {
            (Some(start), Some(end)) if clockwise => vec![end.to_owned(), start.to_owned()],
            (Some(start), Some(end)) => vec![start.to_owned(), end.to_owned()],
            _ => Vec::new(),
        };
        for (key, kind) in [
            (
                "startPointId",
                if clockwise {
                    Some(CurvePoint::End)
                } else {
                    Some(CurvePoint::Start)
                },
            ),
            (
                "endPointId",
                if clockwise {
                    Some(CurvePoint::Start)
                } else {
                    Some(CurvePoint::End)
                },
            ),
            ("centerId", Some(CurvePoint::Center)),
        ] {
            if let Some(endpoint) = entity
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                if ambiguous_loci.contains(endpoint) {
                    continue;
                }
                if loci.contains_key(endpoint) {
                    loci.remove(endpoint);
                    ambiguous_loci.insert(endpoint.to_owned());
                    report.push_coded(
                        native,
                        crate::loss::OnshapeLossCode::RecordMalformed,
                        format!(
                            "sketch endpoint id {endpoint} repeats; constraints naming it stay native"
                        ),
                    );
                    continue;
                }
                loci.insert(
                    endpoint.to_owned(),
                    Locus {
                        kind,
                        entity: entity_id.clone(),
                    },
                );
            }
        }
        let (geometry, conic) = match geometry_with_frame(entity) {
            Ok((geometry, conic)) => match geometry.admit() {
                Ok(()) => (geometry, conic),
                Err(reason) => {
                    report.push_coded(
                        native,
                        crate::loss::OnshapeLossCode::SketchGeometryNotSupported,
                        reason.clone(),
                    );
                    (record::native_geometry(&reason), None)
                }
            },
            Err(reason) => {
                report.push_coded(
                    native,
                    crate::loss::OnshapeLossCode::SketchGeometryNotSupported,
                    reason.clone(),
                );
                (record::native_geometry(&reason), None)
            }
        };
        if let SolvedGeometry::Text { content, .. } = &geometry {
            report.push_coded(native, crate::loss::OnshapeLossCode::SketchTextAssumed,
                "sketch text uses metres for ascent, ascent as cap height, the baseline vector as the text direction, and fontName as the font");
            let holds = |key| {
                entity.get(key).is_some_and(|value: &Value| {
                    !value.is_null() && value.as_array().is_none_or(|rows| !rows.is_empty())
                })
            };
            for (key, lost) in [
                ("parameters", holds("parameters")),
                ("controlBoxIds", holds("controlBoxIds")),
                (
                    "fontName",
                    content.font.is_none()
                        && (holds("fontName") || parameter(entity, "fontName").is_ok()),
                ),
                ("ascent", content.height.is_none() && holds("ascent")),
            ] {
                if lost {
                    report.push_coded(
                        native,
                        crate::loss::OnshapeLossCode::DesignParameterUnprojected,
                        format!(
                            "sketch text {native_entity} field {key} has no projected design field"
                        ),
                    );
                }
            }
        }
        if matches!(geometry, SolvedGeometry::Text { .. })
            && optional_rows(feature, "constraints")?
                .iter()
                .any(|constraint| {
                    optional_rows(constraint, "parameters").is_ok_and(|parameters| {
                        parameters.iter().any(|parameter| {
                            parameter.get("value").and_then(Value::as_str)
                                == Some(format!("{native_entity}.sketch_text.baseline").as_str())
                        })
                    })
                })
        {
            let x = coordinate(entity, "baselineStartX")?;
            let y = coordinate(entity, "baselineStartY")?;
            let dx = coordinate(entity, "baselineDirectionX")?;
            let dy = coordinate(entity, "baselineDirectionY")?;
            if dx != 0.0 || dy != 0.0 {
                let baseline = format!("{native_entity}.sketch_text.baseline");
                let baseline_id = record::mint_entity(native, &baseline)?;
                if loci
                    .insert(
                        baseline,
                        Locus {
                            kind: None,
                            entity: baseline_id.clone(),
                        },
                    )
                    .is_some()
                {
                    return Err("sketch entity ids repeat".into());
                }
                report.push_coded(native, crate::loss::OnshapeLossCode::SketchTextBaselineUnlinked,
                    format!("text {native_entity} baseline keeps its solved line; the link from text direction and anchor to baseline geometry is severed"));
                entities.push(SolvedEntity {
                    id: baseline_id,
                    construction: true,
                    endpoint_refs: Vec::new(),
                    conic: None,
                    geometry: SolvedGeometry::Line {
                        start: point(x * MM_PER_METRE, y * MM_PER_METRE),
                        end: point((x + dx) * MM_PER_METRE, (y + dy) * MM_PER_METRE),
                    },
                });
            }
        }
        entities.push(SolvedEntity {
            id: entity_id,
            construction: super::boolean_field(entity, "isConstruction")?,
            endpoint_refs,
            conic,
            geometry,
        });
    }
    let name = feature
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut sketch = SolvedSketch {
        id: sketch_id.clone(),
        owner: id("feature", native),
        name,
        frame,
        entities,
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    };
    let scope = DimensionScope {
        feature,
        inputs,
        state: std::cell::OnceCell::new(),
        native,
        ordinal,
        history,
    };
    for (index, constraint) in optional_rows(feature, "constraints")?.iter().enumerate() {
        let stated = constraint_row(
            (constraint, index),
            &scope,
            &plane,
            &loci,
            &sketch.entities,
            staged,
        )
        .and_then(|stated| {
            let repeats = stated
                .relations
                .iter()
                .any(|relation| sketch.relations.iter().any(|known| known.id == relation.id));
            if repeats {
                return Err("sketch constraint ids repeat".into());
            }
            Ok(stated)
        });
        match stated {
            Ok(stated) => {
                if let Some(parameter) = stated.parameter {
                    staged.parameters.push(parameter);
                }
                sketch.carriers.extend(stated.carrier);
                sketch.relations.extend(stated.relations);
            }
            Err(reason) => {
                match native_row(constraint, native, &loci, &sketch) {
                    Ok(relation) => sketch.relations.push(relation),
                    Err(_) => sketch.unread = true,
                }
                let kind = constraint
                    .get("constraintType")
                    .and_then(Value::as_str)
                    .unwrap_or("Unknown");
                report.push_coded(
                    feature
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(native),
                    crate::loss::OnshapeLossCode::ConstraintNotSupported,
                    format!("{kind} sketch constraint is not supported yet: {reason}; kept the solved sketch geometry"),
                );
            }
        }
    }
    staged.sketch = Some(sketch);
    Ok(Operation::Sketch)
}

struct StatedConstraint {
    carrier: Option<SolvedEntity>,
    relations: Vec<SolvedRelation>,
    parameter: Option<Parameter>,
}

struct DimensionScope<'a, 'b> {
    feature: &'a Value,
    inputs: &'a topology::Inputs<'b>,
    state: std::cell::OnceCell<Mapping<topology::State>>,
    native: &'a str,
    ordinal: usize,
    history: &'a History,
}

impl DimensionScope<'_, '_> {
    fn state(&self) -> Mapping<&topology::State> {
        self.state
            .get_or_init(|| self.inputs.load(self.ordinal, self.feature))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn maker(&self, id: &str) -> Option<FeatureId> {
        let maker = |body: &String| {
            self.inputs
                .producer(self.ordinal, body, topology::OperandKind::Body)
                .ok()
        };
        let (first, rest) = self.state().ok()?.holders(id).split_first()?;
        let native = maker(first)?;
        rest.iter()
            .all(|body| maker(body).as_ref() == Some(&native))
            .then(|| FeatureId::mint(super::id("feature", &native)).ok())
            .flatten()
    }
}

fn stored_id(query: &Value) -> Mapping<&str> {
    let ids = optional_rows(query, "deterministicIds")?;
    match ids {
        [id] if !super::query::needs_deterministic_ids(query) => id
            .as_str()
            .ok_or_else(|| "a selected id is not a string".into()),
        _ => Err("the external reference does not name one stored part of the model".into()),
    }
}

fn solved_at(point: &Locus, at: [f64; 3], plane: &Value, entities: &[SolvedEntity]) -> Mapping<()> {
    let [u, v] = projected(at, plane)?;
    let solved = locus_position(point, entities)?;
    if (solved.u - u).abs() > POINT_U_TOLERANCE || (solved.v - v).abs() > POINT_V_TOLERANCE {
        return Err(
            "the solved sketch does not hold the point at the model geometry the constraint names"
                .into(),
        );
    }
    Ok(())
}

fn native_row(
    constraint: &Value,
    native: &str,
    loci: &BTreeMap<String, Locus>,
    sketch: &SolvedSketch,
) -> Mapping<SolvedRelation> {
    let id = record::mint_constraint(native, text(constraint, "entityId")?)?;
    if sketch.relations.iter().any(|relation| relation.id == id) {
        return Err("sketch constraint ids repeat".into());
    }
    Ok(SolvedRelation {
        id,
        constraint_type: text(constraint, "constraintType")?.to_owned(),
        relation: Relation::Native,
        operands: operands(constraint, loci, None)?,
    })
}

fn operands(
    constraint: &Value,
    loci: &BTreeMap<String, Locus>,
    dimension: Option<&(&Value, Operand)>,
) -> Mapping<Vec<Operand>> {
    Ok(optional_rows(constraint, "parameters")?
        .iter()
        .map(|row| {
            if let Some((_, operand)) = dimension.filter(|(stated, _)| std::ptr::eq(*stated, row)) {
                return operand.clone();
            }
            row.get("value")
                .and_then(Value::as_str)
                .and_then(|name| loci.get(name))
                .map_or_else(
                    || Operand::Row(row.clone()),
                    |locus| Operand::Locus {
                        locus: locus.clone(),
                        row: Some(row.clone()),
                    },
                )
        })
        .collect())
}

fn locus_position(locus: &Locus, entities: &[SolvedEntity]) -> Mapping<Point2> {
    let entity = entities
        .iter()
        .find(|entity| entity.id == locus.entity)
        .ok_or("the sketch point's entity is missing")?;
    if matches!(entity.geometry, SolvedGeometry::Arc { .. })
        && matches!(locus.kind, Some(CurvePoint::Start | CurvePoint::End))
    {
        let [start, end] = entity
            .geometry
            .ends()?
            .ok_or("the sketch point's position is missing")?;
        return Ok(if locus.kind == Some(CurvePoint::Start) {
            start
        } else {
            end
        });
    }
    let key = match (locus.kind, entity.geometry.kind()) {
        (None, "point") => "position",
        (Some(CurvePoint::Start), "line") => "start",
        (Some(CurvePoint::End), "line") => "end",
        (Some(CurvePoint::Center), _) => "center",
        _ => return Err("this sketch point locus is not supported yet".into()),
    };
    entity.geometry.at(key)
}
fn is_line(id: &SketchEntityId, entities: &[SolvedEntity]) -> bool {
    entities
        .iter()
        .any(|e| e.id == *id && matches!(e.geometry, SolvedGeometry::Line { .. }))
}

fn names_origin(query: &Value) -> bool {
    let source = query
        .get("queryString")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let by_id = source.is_empty()
        && query
            .get("deterministicIds")
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.len() == 1 && ids.iter().all(|id| id == ORIGIN_ID));
    by_id
        || matches!(
            source.trim_end_matches(';'),
            "qOrigin(EntityType.VERTEX)" | "query=qOrigin(EntityType.VERTEX)"
        )
        || (query.get("featureId").and_then(Value::as_str) == Some("Origin")
            && query.get("btType").and_then(Value::as_str)
                == Some("BTMIndividualCreatedByQuery-137"))
}
fn projected_origin(plane: &Value) -> Mapping<[f64; 2]> {
    projected([0.0; 3], plane)
}

fn projected(at: [f64; 3], plane: &Value) -> Mapping<[f64; 2]> {
    let frame = SketchFrame::from_json(plane)?;
    let normal = topology::unit(frame.normal)?;
    let u = topology::unit(frame.u_axis)?;
    let v = topology::cross(normal, u);
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    Ok([
        dot(at, u) - dot(frame.origin, u),
        dot(at, v) - dot(frame.origin, v),
    ])
}

pub(super) fn on_sketch_origin(origin: [f64; 2]) -> bool {
    origin[0].abs() <= POINT_U_TOLERANCE && origin[1].abs() <= POINT_V_TOLERANCE
}

pub(super) struct ConstraintOutput {
    pub entities: usize,
    pub constraints: usize,
    pub parameters: usize,
}

enum ConstraintKind {
    Midpoint,
    Length,
    Distance,
    Radius,
    Diameter,
    Angle,
    Horizontal,
    Vertical,
    Fix,
    Parallel,
    Perpendicular,
    Tangent,
    Equal,
    Concentric,
    Coincident,
    Mirror,
}

fn constraint_kind(constraint: &Value) -> Mapping<ConstraintKind> {
    use ConstraintKind as K;
    match text(constraint, "constraintType")? {
        "MIDPOINT" => Ok(K::Midpoint),
        "LENGTH" => Ok(K::Length),
        "DISTANCE" => Ok(K::Distance),
        "RADIUS" => Ok(K::Radius),
        "DIAMETER" => Ok(K::Diameter),
        "ANGLE" => Ok(K::Angle),
        "HORIZONTAL" => Ok(K::Horizontal),
        "VERTICAL" => Ok(K::Vertical),
        "FIX" => Ok(K::Fix),
        "PARALLEL" => Ok(K::Parallel),
        "PERPENDICULAR" => Ok(K::Perpendicular),
        "TANGENT" => Ok(K::Tangent),
        "EQUAL" => Ok(K::Equal),
        "CONCENTRIC" => Ok(K::Concentric),
        "COINCIDENT" => Ok(K::Coincident),
        "MIRROR" => Ok(K::Mirror),
        kind => Err(format!("{kind} sketch constraints are not supported yet")),
    }
}

pub(super) fn constraint_output(constraint: &Value) -> Mapping<ConstraintOutput> {
    use ConstraintKind as K;
    let (entities, constraints, parameters) = match constraint_kind(constraint)? {
        K::Midpoint => (1, 3, 0),
        K::Length | K::Distance | K::Radius | K::Diameter | K::Angle => (0, 1, 1),
        _ => (0, 1, 0),
    };
    Ok(ConstraintOutput {
        entities,
        constraints,
        parameters,
    })
}

fn dimension_record(
    dimension: &Value,
    angular: bool,
    (constraint, index): (&str, usize),
    scope: &DimensionScope<'_, '_>,
    staged: &Staged,
) -> Reading<Parameter> {
    let history = scope.history;
    let owner = quantities::owner(scope.native)?;
    let kind = if angular {
        Dimension::Angle
    } else {
        Dimension::Length
    };
    let value = quantity(dimension, angular, history).ok();
    let id = quantities::mint(&format!("{}/{constraint}", scope.native))
        .map_err(|_| "the sketch dimension id is not an id")?;
    let ordinal = history
        .parameters
        .len()
        .checked_add(staged.parameters.len())
        .ok_or("the sketch dimension ordinal overflows")?;
    Ok(Parameter {
        id,
        owner: Some(owner),
        name: format!("dimension{ordinal}"),
        dimension: kind,
        value,
        definition: super::expression::definition(dimension, kind, history)?,
        kind: Kind::SketchDimension,
        row: Row::new(dimension, kind, scope.ordinal, index),
    })
}

fn constraint_row(
    (constraint, index): (&Value, usize),
    scope: &DimensionScope<'_, '_>,
    plane: &Value,
    loci: &BTreeMap<String, Locus>,
    entities: &[SolvedEntity],
    staged: &Staged,
) -> Mapping<StatedConstraint> {
    let native = scope.native;
    let parsed_kind = constraint_kind(constraint)?;
    let kind = text(constraint, "constraintType")?;
    let cid = record::mint_constraint(native, text(constraint, "entityId")?)?;
    let locus = |key: &str| -> Mapping<Locus> {
        let operand = parameter(constraint, key)?
            .get("value")
            .and_then(Value::as_str)
            .ok_or("a constraint operand is missing")?;
        loci.get(operand)
            .cloned()
            .ok_or_else(|| format!("constraint operand {operand} has no local geometry"))
    };
    let entity = |key: &str| -> Mapping<SketchEntityId> {
        let locus = locus(key)?;
        if locus.kind.is_some() {
            return Err("an endpoint constraint needs explicit loci".into());
        }
        Ok(locus.entity)
    };
    let aligned = || -> Mapping<(Locus, Option<Aligned>)> {
        let first = locus("localFirst")?;
        if parameter(constraint, "localSecond").is_ok() {
            return Ok((first, Some(Aligned::Locus(locus("localSecond")?))));
        }
        if parameter(constraint, "externalSecond").is_ok() {
            let [query] = queries(constraint, "externalSecond")? else {
                return Err("multiple external constraint references are not supported yet".into());
            };
            if !names_origin(query) {
                return Err("the external point of a horizontal or vertical constraint does not identify the sketch origin".into());
            }
            if !on_sketch_origin(projected_origin(plane)?) {
                return Err("the model origin lies off the sketch origin".into());
            }
            return Ok((first, Some(Aligned::Origin)));
        }
        if first.kind.is_some() {
            return Err("an endpoint constraint needs explicit loci".into());
        }
        Ok((first, None))
    };
    let mut carrier = None;
    let mut relations = Vec::new();
    let mut parameter_record = None;
    let mut dimension_row = None;
    let relation = match parsed_kind {
        ConstraintKind::Horizontal => {
            let (of, with) = aligned()?;
            Relation::Horizontal { of, with }
        }
        ConstraintKind::Vertical => {
            let (of, with) = aligned()?;
            Relation::Vertical { of, with }
        }
        ConstraintKind::Fix => Relation::Fixed {
            of: entity("localFirst")?,
        },
        ConstraintKind::Parallel => Relation::Parallel {
            first: entity("localFirst")?,
            second: entity("localSecond")?,
        },
        ConstraintKind::Perpendicular => Relation::Perpendicular {
            first: entity("localFirst")?,
            second: entity("localSecond")?,
        },
        ConstraintKind::Tangent => Relation::Tangent {
            first: entity("localFirst")?,
            second: entity("localSecond")?,
        },
        ConstraintKind::Equal => Relation::Equal {
            first: entity("localFirst")?,
            second: entity("localSecond")?,
        },
        ConstraintKind::Concentric => Relation::Concentric {
            first: entity("localFirst")?,
            second: entity("localSecond")?,
        },
        ConstraintKind::Coincident
            if parameter(constraint, "externalSecond").is_ok()
                || parameter(constraint, "externalFirst").is_ok() =>
        {
            let (external, local) = if parameter(constraint, "externalSecond").is_ok() {
                ("externalSecond", "localFirst")
            } else {
                ("externalFirst", "localSecond")
            };
            let [query] = queries(constraint, external)? else {
                return Err("multiple external constraint references are not supported yet".into());
            };
            let point = locus(local)?;
            if names_origin(query) {
                let [u, v] = projected_origin(plane)?;
                let at = locus_position(&point, entities)?;
                if (at.u - u).abs() > POINT_U_TOLERANCE || (at.v - v).abs() > POINT_V_TOLERANCE {
                    return Err("the point coincident with the origin is not at the origin in the solved sketch; this constraint is not supported yet".into());
                }
                Relation::OnOrigin {
                    point,
                    origin: [u, v],
                }
            } else {
                let id = stored_id(query)?;
                let at = scope
                    .state()
                    .and_then(|state| {
                        state
                            .vertex(id)
                            .ok_or_else(|| "it is not a vertex of the model before the sketch".into())
                    })
                    .map_err(|reason| {
                        format!("the external coincident reference does not identify the sketch origin; other references are model vertices: {reason}")
                    })?;
                solved_at(&point, at, plane, entities)?;
                Relation::OnModelVertex {
                    point,
                    vertex: ModelVertex {
                        id: id.to_owned(),
                        at,
                    },
                    maker: scope.maker(id),
                }
            }
        }
        ConstraintKind::Coincident => Relation::Coincident {
            first: locus("localFirst")?,
            second: locus("localSecond")?,
        },
        ConstraintKind::Mirror => {
            let axis = entity("localMirror")?;
            if !is_line(&axis, entities) {
                return Err("a mirror constraint needs a line to mirror about".into());
            }
            let (first, second) = (locus("localFirst")?, locus("localSecond")?);
            if first == second {
                return Err("a mirror constraint needs two distinct operands".into());
            }
            Relation::Symmetric {
                first,
                second,
                axis,
            }
        }
        ConstraintKind::Midpoint
            if parameter(constraint, "localMidpoint").is_err()
                && (parameter(constraint, "externalEntity1").is_ok()
                    || parameter(constraint, "externalEntity2").is_ok()) =>
        {
            let (external, local) = if parameter(constraint, "externalEntity1").is_ok() {
                ("externalEntity1", "localEntity2")
            } else {
                ("externalEntity2", "localEntity1")
            };
            let [query] = queries(constraint, external)? else {
                return Err("multiple external constraint references are not supported yet".into());
            };
            if !names_origin(query) {
                let point = locus(local)?;
                let edge = scope.state()?.straight_edge(stored_id(query)?).ok_or(
                    "the external reference of a midpoint is neither the sketch origin nor a straight edge of the model; this constraint is not supported yet",
                )?;
                solved_at(&point, edge.interior, plane, entities)?;
                relations.push(SolvedRelation {
                    id: cid,
                    constraint_type: kind.to_owned(),
                    relation: Relation::AtModelMidpoint {
                        point,
                        edge: edge.clone(),
                        maker: scope.maker(&edge.edge),
                    },
                    operands: operands(constraint, loci, None)?,
                });
                return Ok(StatedConstraint {
                    carrier,
                    relations,
                    parameter: None,
                });
            }
            let line = entity(local)?;
            if !is_line(&line, entities) {
                return Err("a midpoint carrier must be a line".into());
            }
            let end = |kind| {
                let entity = line.clone();
                locus_position(&Locus { kind, entity }, entities)
            };
            let (a, b) = (end(Some(CurvePoint::Start))?, end(Some(CurvePoint::End))?);
            let [u, v] = projected_origin(plane)?;
            if !on_sketch_origin([u, v]) {
                return Err("the model origin lies off the sketch origin".into());
            }
            if !on_sketch_origin([f64::midpoint(a.u, b.u), f64::midpoint(a.v, b.v)]) {
                return Err(
                    "the line centered on the origin is not centered in the solved sketch".into(),
                );
            }
            Relation::CenteredOnOrigin { line }
        }
        ConstraintKind::Midpoint => {
            if parameter(constraint, "localMidpoint").is_err() {
                let first = locus("localEntity1")?;
                let second = locus("localEntity2")?;
                let (point, line) = if locus_position(&first, entities).is_ok() {
                    (first, second)
                } else {
                    (second, first)
                };
                locus_position(&point, entities)?;
                if line.kind.is_some() || !is_line(&line.entity, entities) {
                    return Err("a midpoint carrier must be a line".into());
                }
                relations.push(SolvedRelation {
                    id: cid,
                    constraint_type: kind.to_owned(),
                    relation: Relation::Midpoint {
                        point,
                        carrier: line.entity,
                    },
                    operands: operands(constraint, loci, None)?,
                });
                return Ok(StatedConstraint {
                    carrier,
                    relations,
                    parameter: None,
                });
            }
            let point = locus("localMidpoint")?;
            locus_position(&point, entities)?;
            let first = locus("localEntity1")?;
            let second = locus("localEntity2")?;
            let a = locus_position(&first, entities)?;
            let b = locus_position(&second, entities)?;
            if a == b {
                return Err("a midpoint needs two distinct source points".into());
            }
            let line = SketchEntityId::mint(id(
                "entity",
                &format!("{native}/midpoint/{}", text(constraint, "entityId")?),
            ))
            .map_err(|_| "the sketch entity id is not an id")?;
            carrier = Some(SolvedEntity {
                id: line.clone(),
                construction: true,
                endpoint_refs: Vec::new(),
                conic: None,
                geometry: SolvedGeometry::Line { start: a, end: b },
            });
            for (suffix, endpoint, source, key) in [
                ("a", Some(CurvePoint::Start), first, "localEntity1"),
                ("b", Some(CurvePoint::End), second, "localEntity2"),
            ] {
                let end = Locus {
                    kind: endpoint,
                    entity: line.clone(),
                };
                relations.push(SolvedRelation {
                    id: SketchConstraintId::mint(format!("{}-{suffix}", cid.as_str()))
                        .map_err(|_| "the sketch constraint id is not an id")?,
                    constraint_type: kind.to_owned(),
                    operands: vec![
                        Operand::Locus {
                            locus: end.clone(),
                            row: None,
                        },
                        Operand::Locus {
                            locus: source.clone(),
                            row: Some(parameter(constraint, key)?.clone()),
                        },
                    ],
                    relation: Relation::Coincident {
                        first: end,
                        second: source,
                    },
                });
            }
            Relation::Midpoint {
                point,
                carrier: line,
            }
        }
        ConstraintKind::Length
        | ConstraintKind::Distance
        | ConstraintKind::Radius
        | ConstraintKind::Diameter
        | ConstraintKind::Angle => {
            if super::boolean_field(constraint, "drivenDimension")? {
                return Err("driven sketch dimensions are not supported yet".into());
            }
            let key = match kind {
                "LENGTH" => "length",
                "DISTANCE" => "distance",
                "RADIUS" => "radius",
                "DIAMETER" => "length",
                _ => "angle",
            };
            let row = parameter(constraint, key).or_else(|reason| {
                if matches!(kind, "DISTANCE" | "RADIUS") {
                    return parameter(constraint, "length");
                }
                if kind == "DIAMETER"
                    && rows(constraint, "parameters").is_ok_and(|rows| {
                        rows.iter()
                            .all(|p| p.get("parameterId").and_then(Value::as_str) != Some("length"))
                    })
                {
                    parameter(constraint, "diameter")
                } else {
                    Err(reason)
                }
            })?;
            let dimension = dimension_record(
                row,
                kind == "ANGLE",
                (text(constraint, "entityId")?, index),
                scope,
                staged,
            )?;
            let value = dimension.id.clone();
            parameter_record = Some(dimension);
            dimension_row = Some((
                row,
                Operand::Dimension {
                    value: value.clone(),
                    angular: kind == "ANGLE",
                },
            ));
            match kind {
                "LENGTH" => Relation::Length {
                    of: entity("localFirst")?,
                    value,
                },
                "DISTANCE" => 'distance: {
                    let first = locus("localFirst")?;
                    let second = locus("localSecond")?;
                    let direction = match parameter(constraint, "direction") {
                        Ok(row) => row
                            .get("value")
                            .and_then(Value::as_str)
                            .ok_or("the distance direction is not text")?,
                        Err(_) => "MINIMUM",
                    };
                    let axis = match direction {
                        "MINIMUM" => None,
                        "HORIZONTAL" => Some(true),
                        "VERTICAL" => Some(false),
                        _ => break 'distance Relation::UnsupportedDistance,
                    };
                    if axis.is_none() {
                        for operand in [&first, &second] {
                            if operand.kind.is_none()
                                && (parameter(constraint, "halfSpace0").is_ok()
                                    || parameter(constraint, "halfSpace1").is_ok())
                                && entities.iter().any(|e| {
                                    e.id == operand.entity
                                        && matches!(
                                            e.geometry,
                                            SolvedGeometry::Circle { .. }
                                                | SolvedGeometry::Arc { .. }
                                                | SolvedGeometry::Ellipse { .. }
                                        )
                                })
                            {
                                break 'distance Relation::UnsupportedDistance;
                            }
                        }
                    }
                    Relation::Distance {
                        first,
                        second,
                        value,
                        axis,
                    }
                }
                "ANGLE" => Relation::Angle {
                    first: entity("localFirst")?,
                    second: entity("localSecond")?,
                    value,
                },
                "RADIUS" => Relation::Radius {
                    of: entity("localFirst")?,
                    value,
                },
                _ => Relation::Diameter {
                    of: entity("localFirst")?,
                    value,
                },
            }
        }
    };
    relations.push(SolvedRelation {
        id: cid,
        constraint_type: kind.to_owned(),
        relation,
        operands: operands(constraint, loci, dimension_row.as_ref())?,
    });
    Ok(StatedConstraint {
        carrier,
        relations,
        parameter: parameter_record,
    })
}

#[cfg(test)]
mod tests;
