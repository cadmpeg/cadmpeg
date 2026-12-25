// SPDX-License-Identifier: Apache-2.0
//! Decoding of `ConstraintPointProperties`, JSON `Constraints`, and shared constraint builders.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, Contact, DistanceAxis, Operand, Planar, RadialMeasure,
    SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::scalar::{Angle, Length};
use serde_json::Value;

use super::curves::{mm_from_m, CurveKind};
use super::ids;

#[derive(Debug, Clone)]
pub(super) struct CurveEntry {
    pub(super) entity_id: SketchEntityId,
    pub(super) kind: CurveKind,
    pub(super) start_pt: Option<String>,
    pub(super) end_pt: Option<String>,
}

pub(super) struct SketchRefs<'a> {
    pub(super) controller_key: &'a str,
    pub(super) sketch_id: &'a SketchId,
    pub(super) curves: &'a BTreeMap<String, CurveEntry>,
    pub(super) resolve_point: &'a mut dyn FnMut(&str) -> Option<Operand<Planar>>,
}

pub(super) enum ConstraintOutcome {
    Neutral(SketchConstraint<Planar>),
    Native(SketchConstraint<Planar>, String),
}

const EPS_PARAM: f64 = 1e-12;

fn curve_operand(
    refs: &SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Option<CurveEntry> {
    let cid = obj.get(key).and_then(ids::json_id_key)?;
    refs.curves.get(&cid).cloned()
}

fn point_operand(
    refs: &mut SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Option<Operand<Planar>> {
    let pid = obj.get(key).and_then(ids::json_id_key)?;
    (refs.resolve_point)(&pid)
}

pub(super) fn native_kind(name: &str) -> cadmpeg_core::text::NonBlankString {
    cadmpeg_core::text::NonBlankString::new(name)
        .unwrap_or_else(|| cadmpeg_core::nonblank_const!("shapr3d:constraint-unknown"))
}

fn push_opt_curve(
    refs: &SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    key: &str,
    out: &mut Vec<Operand<Planar>>,
) {
    if let Some(entry) = curve_operand(refs, obj, key) {
        out.push(Operand::Entity(entry.entity_id));
    }
}

fn push_opt_point(
    refs: &mut SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    key: &str,
    out: &mut Vec<Operand<Planar>>,
) {
    if let Some(op) = point_operand(refs, obj, key) {
        out.push(op);
    }
}

pub(super) fn length_dim_from_m_f64(value_m: f64) -> Option<Dimension<Length>> {
    mm_from_m(value_m)
        .and_then(Length::new)
        .map(Dimension::Literal)
}

pub(super) fn non_negative_length_from_m(value_m: f64) -> Option<Dimension<Length>> {
    length_dim_from_m_f64(value_m).filter(|d| match d {
        Dimension::Literal(len) => len.get() >= 0.0,
        Dimension::Parameter(_) | Dimension::Negated(_) => true,
    })
}

pub(super) fn angle_dim_from_rad_f64(value_rad: f64) -> Option<Dimension<Angle>> {
    Angle::new(value_rad).map(Dimension::Literal)
}

fn length_dim_from_m(value: Option<&Value>) -> Option<Dimension<Length>> {
    value
        .and_then(Value::as_f64)
        .and_then(length_dim_from_m_f64)
}

fn angle_dim_from_rad(value: Option<&Value>) -> Option<Dimension<Angle>> {
    value
        .and_then(Value::as_f64)
        .and_then(angle_dim_from_rad_f64)
}

pub(super) fn make_constraint(
    controller_key: &str,
    sketch_id: &SketchId,
    raw_id: &str,
    relation: SketchRelation<Planar>,
    broken: bool,
) -> SketchConstraint<Planar> {
    let mut source_settings: NativeOptions = BTreeMap::new();
    if broken {
        source_settings.insert(
            cadmpeg_ir::codec_name!("shapr3d:broken"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    SketchConstraint {
        id: ids::constraint_id(controller_key, "k", raw_id),
        sketch: sketch_id.clone(),
        relation,
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings,
        native_ref: None,
    }
}

pub(super) fn build_radial(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    curve: &CurveEntry,
    value: Dimension<Length>,
) -> Result<ConstraintOutcome, String> {
    if !matches!(
        curve.kind,
        CurveKind::Circle | CurveKind::Arc | CurveKind::Ellipse { .. }
    ) {
        return Err("radius constraint targets non-radial curve".to_owned());
    }
    Ok(ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Radial {
            of: curve.entity_id.clone(),
            measure: RadialMeasure::Radius,
            value,
        },
        false,
    )))
}

pub(super) fn build_distance_aligned(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    a: Operand<Planar>,
    b: Operand<Planar>,
    value: Dimension<Length>,
) -> ConstraintOutcome {
    ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Distance {
            a,
            b,
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value,
        },
        false,
    ))
}

pub(super) fn build_point_on_curve(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    point: Operand<Planar>,
    curve: &CurveEntry,
) -> ConstraintOutcome {
    ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Coincident {
            a: point,
            b: Operand::Entity(curve.entity_id.clone()),
        },
        false,
    ))
}

pub(super) fn build_parallel(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    a: &CurveEntry,
    b: &CurveEntry,
) -> Result<ConstraintOutcome, String> {
    if a.kind != CurveKind::Line || b.kind != CurveKind::Line {
        return Err("parallel constraint targets non-line curve".to_owned());
    }
    Ok(ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Parallel {
            a: Operand::Entity(a.entity_id.clone()),
            b: Operand::Entity(b.entity_id.clone()),
        },
        false,
    )))
}

pub(super) fn build_perpendicular(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    a: &CurveEntry,
    b: &CurveEntry,
) -> Result<ConstraintOutcome, String> {
    if a.kind != CurveKind::Line || b.kind != CurveKind::Line {
        return Err("perpendicular constraint targets non-line curve".to_owned());
    }
    Ok(ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Perpendicular {
            a: Operand::Entity(a.entity_id.clone()),
            b: Operand::Entity(b.entity_id.clone()),
        },
        false,
    )))
}

pub(super) fn build_horizontal_vertical(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    line: &CurveEntry,
    axis: i64,
    native_label: &str,
) -> Result<ConstraintOutcome, String> {
    if line.kind != CurveKind::Line {
        return Err("horizontal/vertical constraint targets non-line curve".to_owned());
    }
    let relation = match axis {
        0 => SketchRelation::Horizontal {
            a: Operand::Entity(line.entity_id.clone()),
            b: None,
        },
        1 => SketchRelation::Vertical {
            a: Operand::Entity(line.entity_id.clone()),
            b: None,
        },
        _ => {
            return Ok(build_native_simple(
                refs,
                raw_id,
                native_label,
                vec![Operand::Entity(line.entity_id.clone())],
                Vec::new(),
                false,
                format!("horizontal/vertical constraint with unrecognized axis {axis} kept native"),
            ));
        }
    };
    Ok(ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        relation,
        false,
    )))
}

pub(super) fn build_midpoint(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    point: Operand<Planar>,
    line: &CurveEntry,
    native_label: &str,
) -> Result<ConstraintOutcome, String> {
    if !matches!(line.kind, CurveKind::Line | CurveKind::Arc) {
        return Err("midpoint constraint targets unbounded curve".to_owned());
    }
    let Operand::Entity(point_id) = point else {
        return Ok(build_native_simple(
            refs,
            raw_id,
            native_label,
            vec![Operand::Entity(line.entity_id.clone()), point],
            Vec::new(),
            false,
            "midpoint constraint referencing origin kept native".to_owned(),
        ));
    };
    Ok(ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Midpoint {
            point: point_id,
            of: Operand::Entity(line.entity_id.clone()),
        },
        false,
    )))
}

pub(super) fn build_equal_lines(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    a: &CurveEntry,
    b: &CurveEntry,
) -> Result<ConstraintOutcome, String> {
    if a.kind != CurveKind::Line || b.kind != CurveKind::Line {
        return Err("equal-length constraint targets non-line curve".to_owned());
    }
    Ok(ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Equal {
            members: vec![
                Operand::Entity(a.entity_id.clone()),
                Operand::Entity(b.entity_id.clone()),
            ],
        },
        false,
    )))
}

pub(super) fn build_angle_lines(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    a: &CurveEntry,
    b: &CurveEntry,
    second_reversed: bool,
    value: Dimension<Angle>,
    native_label: &str,
) -> ConstraintOutcome {
    if a.kind != CurveKind::Line || b.kind != CurveKind::Line {
        return build_native_simple(
            refs,
            raw_id,
            native_label,
            vec![
                Operand::Entity(a.entity_id.clone()),
                Operand::Entity(b.entity_id.clone()),
            ],
            vec![ScalarDimension::Angle(value)],
            false,
            "angle constraint on non-line curve kept native".to_owned(),
        );
    }
    ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Angle {
            between: AngleOperands::Between([
                Operand::Entity(a.entity_id.clone()),
                Operand::Entity(b.entity_id.clone()),
            ]),
            sector: Some(AngleSector::Directed {
                second_reversed,
                clockwise: false,
            }),
            value,
        },
        false,
    ))
}

pub(super) fn build_tangent(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    a: &CurveEntry,
    b: &CurveEntry,
    contact: Option<Contact<Planar>>,
) -> ConstraintOutcome {
    ConstraintOutcome::Neutral(make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Tangent {
            a: Operand::Entity(a.entity_id.clone()),
            b: Operand::Entity(b.entity_id.clone()),
            contact,
        },
        false,
    ))
}

pub(super) fn build_native_simple(
    refs: &SketchRefs<'_>,
    raw_id: &str,
    label: &str,
    operands: Vec<Operand<Planar>>,
    values: Vec<ScalarDimension>,
    broken: bool,
    reason: String,
) -> ConstraintOutcome {
    let constraint = make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Native {
            kind: native_kind(label),
            operands,
            values,
        },
        broken,
    );
    ConstraintOutcome::Native(constraint, reason)
}

fn build_native(
    refs: &mut SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    raw_id: &str,
    ctype: i64,
    broken: bool,
    reason: String,
) -> ConstraintOutcome {
    let mut operands = Vec::new();
    for key in [
        "curve", "circle", "arc", "ellipse", "line", "curve1", "curve2", "line1", "line2", "axis",
        "arc1", "arc2", "circle1", "circle2",
    ] {
        push_opt_curve(refs, obj, key, &mut operands);
    }
    for key in ["point", "point1", "point2"] {
        push_opt_point(refs, obj, key, &mut operands);
    }
    if let Some(pairing) = obj.get("offsetPairing").and_then(Value::as_array) {
        for pair in pairing {
            if let Some(pobj) = pair.as_object() {
                push_opt_curve(refs, pobj, "parent", &mut operands);
                push_opt_curve(refs, pobj, "offset", &mut operands);
            }
        }
    }
    if let Some(elements) = obj.get("elements").and_then(Value::as_array) {
        for elem in elements {
            if let Some(pairs) = elem.get("curvePairs").and_then(Value::as_array) {
                for pair in pairs {
                    if let Some(arr) = pair.as_array() {
                        for item in arr {
                            if let Some(cid) = ids::json_id_key(item) {
                                if let Some(entry) = refs.curves.get(&cid) {
                                    operands.push(Operand::Entity(entry.entity_id.clone()));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(pairs) = obj.get("seedToCopyPairs").and_then(Value::as_array) {
        for elem in pairs {
            if let Some(cpairs) = elem.get("curvePairs").and_then(Value::as_array) {
                for pair in cpairs {
                    if let Some(arr) = pair.as_array() {
                        for item in arr {
                            if let Some(cid) = ids::json_id_key(item) {
                                if let Some(entry) = refs.curves.get(&cid) {
                                    operands.push(Operand::Entity(entry.entity_id.clone()));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let mut values = Vec::new();
    for key in ["radius", "distance", "offsetDistance"] {
        if let Some(dim) = length_dim_from_m(obj.get(key)) {
            values.push(ScalarDimension::Length(dim));
        }
    }
    if let Some(dim) = angle_dim_from_rad(obj.get("angle")) {
        values.push(ScalarDimension::Angle(dim));
    }
    let label = format!("shapr3d:constraint-type-{ctype}");
    build_native_simple(refs, raw_id, &label, operands, values, broken, reason)
}

fn end_point_key(curve: &CurveEntry, param: f64) -> Option<&str> {
    if (param - 0.0).abs() <= EPS_PARAM {
        curve.start_pt.as_deref()
    } else if (param - 1.0).abs() <= EPS_PARAM {
        curve.end_pt.as_deref()
    } else {
        None
    }
}

fn is_endpoint_key(curve: &CurveEntry, key: &str) -> bool {
    curve.start_pt.as_deref() == Some(key) || curve.end_pt.as_deref() == Some(key)
}

fn resolve_tangent_contact(
    refs: &mut SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    c1: &CurveEntry,
    c2: &CurveEntry,
) -> Option<Contact<Planar>> {
    if let (Some(cp1), Some(cp2)) = (
        obj.get("curveParam1").and_then(Value::as_f64),
        obj.get("curveParam2").and_then(Value::as_f64),
    ) {
        let k1 = end_point_key(c1, cp1)?.to_owned();
        let k2 = end_point_key(c2, cp2)?.to_owned();
        if let (Some(Operand::Entity(p1)), Some(Operand::Entity(p2))) =
            ((refs.resolve_point)(&k1), (refs.resolve_point)(&k2))
        {
            return Some(Contact::Ends([p1, p2]));
        }
        return None;
    }
    if let (Some(sp1), Some(sp2)) = (
        obj.get("sharedPoint1").and_then(ids::json_id_key),
        obj.get("sharedPoint2").and_then(ids::json_id_key),
    ) {
        if is_endpoint_key(c1, &sp1) && is_endpoint_key(c2, &sp2) {
            if let (Some(Operand::Entity(p1)), Some(Operand::Entity(p2))) =
                ((refs.resolve_point)(&sp1), (refs.resolve_point)(&sp2))
            {
                return Some(Contact::Ends([p1, p2]));
            }
        }
    }
    None
}

pub(super) fn decode_constraint_row(
    refs: &mut SketchRefs<'_>,
    raw_id: &str,
    json: &Value,
    broken: bool,
) -> Result<ConstraintOutcome, String> {
    let obj = json
        .as_object()
        .ok_or_else(|| "constraint Data JSON is not an object".to_owned())?;
    let ctype = obj
        .get("type")
        .and_then(Value::as_i64)
        .ok_or_else(|| "constraint Data JSON lacks integer type".to_owned())?;

    if broken {
        return Ok(build_native(
            refs,
            obj,
            raw_id,
            ctype,
            true,
            format!("broken constraint type {ctype} kept native"),
        ));
    }

    match ctype {
        // Angle between curves (endpoints pick inward direction along each line)
        0 => {
            let c1 = curve_operand(refs, obj, "curve1")
                .ok_or_else(|| "type 0 angle constraint missing curve1".to_owned())?;
            let c2 = curve_operand(refs, obj, "curve2")
                .ok_or_else(|| "type 0 angle constraint missing curve2".to_owned())?;
            let value = angle_dim_from_rad(obj.get("angle"))
                .ok_or_else(|| "type 0 angle constraint lacks finite angle".to_owned())?;
            let p1_end = obj.get("p1End").and_then(Value::as_bool).unwrap_or(false);
            let p2_end = obj.get("p2End").and_then(Value::as_bool).unwrap_or(false);
            // Reversing curve1 leaves the counterclockwise angle equal to reversing curve2.
            Ok(build_angle_lines(
                refs,
                raw_id,
                &c1,
                &c2,
                p1_end ^ p2_end,
                value,
                "shapr3d:constraint-type-0",
            ))
        }
        // Arc radius (UUID-era JSON)
        1 => {
            let cu = curve_operand(refs, obj, "arc")
                .or_else(|| curve_operand(refs, obj, "curve"))
                .ok_or_else(|| "type 1 arc radius constraint missing arc".to_owned())?;
            let value = length_dim_from_m(obj.get("radius"))
                .ok_or_else(|| "type 1 arc radius constraint lacks finite radius".to_owned())?;
            build_radial(refs, raw_id, &cu, value)
        }
        // Circle radius (UUID-era JSON)
        2 => {
            let cu = curve_operand(refs, obj, "circle")
                .or_else(|| curve_operand(refs, obj, "curve"))
                .ok_or_else(|| "radius constraint references missing circle".to_owned())?;
            let value = length_dim_from_m(obj.get("radius"))
                .ok_or_else(|| "type 2 radius constraint lacks finite radius".to_owned())?;
            build_radial(refs, raw_id, &cu, value)
        }
        // Unified radius (history-era JSON)
        21 => {
            let cu = curve_operand(refs, obj, "curve")
                .or_else(|| curve_operand(refs, obj, "circle"))
                .ok_or_else(|| "type 21 radius constraint references missing curve".to_owned())?;
            let value = length_dim_from_m(obj.get("radius"))
                .ok_or_else(|| "type 21 radius constraint lacks finite radius".to_owned())?;
            build_radial(refs, raw_id, &cu, value)
        }
        // Point-to-point distance (distanceType 2 = aligned Euclidean confirmed)
        3 => {
            let dt = obj.get("distanceType").and_then(Value::as_i64).unwrap_or(2);
            if dt != 2 {
                return Ok(build_native(
                    refs,
                    obj,
                    raw_id,
                    ctype,
                    false,
                    format!("constraint type 3 with unverified distanceType {dt} kept native"),
                ));
            }
            let a = point_operand(refs, obj, "point1")
                .ok_or_else(|| "type 3 distance constraint missing point1".to_owned())?;
            let b = point_operand(refs, obj, "point2")
                .ok_or_else(|| "type 3 distance constraint missing point2".to_owned())?;
            let value = obj
                .get("distance")
                .and_then(Value::as_f64)
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "type 3 distance constraint has invalid distance".to_owned())?;
            Ok(build_distance_aligned(refs, raw_id, a, b, value))
        }
        // Point-to-line distance
        4 => {
            let point = point_operand(refs, obj, "point")
                .ok_or_else(|| "type 4 point-line distance missing point".to_owned())?;
            let line = curve_operand(refs, obj, "line")
                .ok_or_else(|| "type 4 point-line distance missing line".to_owned())?;
            if line.kind != CurveKind::Line {
                return Err("type 4 point-line distance targets non-line curve".to_owned());
            }
            let value = obj
                .get("distance")
                .and_then(Value::as_f64)
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "type 4 point-line distance has invalid distance".to_owned())?;
            Ok(build_distance_aligned(
                refs,
                raw_id,
                point,
                Operand::Entity(line.entity_id),
                value,
            ))
        }
        // Point on curve
        5 => {
            let point = point_operand(refs, obj, "point")
                .ok_or_else(|| "type 5 point-on-curve missing point".to_owned())?;
            let curve = curve_operand(refs, obj, "curve")
                .ok_or_else(|| "type 5 point-on-curve missing curve".to_owned())?;
            Ok(build_point_on_curve(refs, raw_id, point, &curve))
        }
        // Parallel lines
        6 => {
            let a = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 6 parallel missing line1".to_owned())?;
            let b = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 6 parallel missing line2".to_owned())?;
            build_parallel(refs, raw_id, &a, &b)
        }
        // Perpendicular lines
        7 => {
            let a = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 7 perpendicular missing line1".to_owned())?;
            let b = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 7 perpendicular missing line2".to_owned())?;
            build_perpendicular(refs, raw_id, &a, &b)
        }
        // Horizontal / Vertical line
        8 => {
            let line = curve_operand(refs, obj, "line")
                .ok_or_else(|| "type 8 H/V missing line".to_owned())?;
            let Some(axis) = obj.get("axis").and_then(Value::as_i64) else {
                return Ok(build_native(
                    refs,
                    obj,
                    raw_id,
                    ctype,
                    false,
                    "constraint type 8 with missing axis kept native".to_owned(),
                ));
            };
            build_horizontal_vertical(refs, raw_id, &line, axis, "shapr3d:constraint-type-8")
        }
        // Equal length lines
        9 => {
            let a = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 9 equal length missing line1".to_owned())?;
            let b = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 9 equal length missing line2".to_owned())?;
            build_equal_lines(refs, raw_id, &a, &b)
        }
        // Tangent curves
        11 => {
            let c1 = curve_operand(refs, obj, "curve1")
                .ok_or_else(|| "type 11 tangent missing curve1".to_owned())?;
            let c2 = curve_operand(refs, obj, "curve2")
                .ok_or_else(|| "type 11 tangent missing curve2".to_owned())?;
            if !matches!(
                c1.kind,
                CurveKind::Line | CurveKind::Arc | CurveKind::Circle
            ) || !matches!(
                c2.kind,
                CurveKind::Line | CurveKind::Arc | CurveKind::Circle
            ) {
                return Ok(build_native(
                    refs,
                    obj,
                    raw_id,
                    ctype,
                    false,
                    "constraint type 11 on non-analytic curve kept native".to_owned(),
                ));
            }
            let contact = resolve_tangent_contact(refs, obj, &c1, &c2);
            Ok(build_tangent(refs, raw_id, &c1, &c2, contact))
        }
        // Midpoint of line
        12 => {
            let line = curve_operand(refs, obj, "line")
                .ok_or_else(|| "type 12 midpoint missing line".to_owned())?;
            let point = point_operand(refs, obj, "point")
                .ok_or_else(|| "type 12 midpoint missing point".to_owned())?;
            build_midpoint(refs, raw_id, point, &line, "shapr3d:constraint-type-12")
        }
        // Line-to-line distance
        16 => {
            let a = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 16 line-line distance missing line1".to_owned())?;
            let b = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 16 line-line distance missing line2".to_owned())?;
            if a.kind != CurveKind::Line || b.kind != CurveKind::Line {
                return Err("type 16 line-line distance targets non-line curve".to_owned());
            }
            let value = obj
                .get("distance")
                .and_then(Value::as_f64)
                .and_then(non_negative_length_from_m)
                .ok_or_else(|| "type 16 line-line distance has invalid distance".to_owned())?;
            Ok(build_distance_aligned(
                refs,
                raw_id,
                Operand::Entity(a.entity_id),
                Operand::Entity(b.entity_id),
                value,
            ))
        }
        // Arc sweep angle (confirmed CCW)
        17 => {
            let arc = curve_operand(refs, obj, "arc")
                .or_else(|| curve_operand(refs, obj, "curve"))
                .ok_or_else(|| "type 17 arc sweep missing arc".to_owned())?;
            if arc.kind != CurveKind::Arc {
                return Err("type 17 arc sweep targets non-arc curve".to_owned());
            }
            let value = angle_dim_from_rad(obj.get("angle"))
                .ok_or_else(|| "type 17 arc sweep lacks finite angle".to_owned())?;
            Ok(ConstraintOutcome::Neutral(make_constraint(
                refs.controller_key,
                refs.sketch_id,
                raw_id,
                SketchRelation::Angle {
                    between: AngleOperands::Sweep(arc.entity_id),
                    sector: None,
                    value,
                },
                false,
            )))
        }
        _ => Ok(build_native(
            refs,
            obj,
            raw_id,
            ctype,
            false,
            format!("constraint type {ctype} kept native"),
        )),
    }
}

pub(super) fn coincidence_constraint(
    controller_key: &str,
    sketch_id: &SketchId,
    group_idx: usize,
    pair_idx: usize,
    a: Operand<Planar>,
    b: Operand<Planar>,
) -> SketchConstraint<Planar> {
    SketchConstraint {
        id: ids::constraint_id(controller_key, "cpp", &format!("{group_idx}-{pair_idx}")),
        sketch: sketch_id.clone(),
        relation: SketchRelation::Coincident { a, b },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

pub(super) fn broken_coincidence_constraint(
    controller_key: &str,
    sketch_id: &SketchId,
    group_idx: usize,
    operands: Vec<Operand<Planar>>,
) -> SketchConstraint<Planar> {
    let mut source_settings: NativeOptions = BTreeMap::new();
    source_settings.insert(
        cadmpeg_ir::codec_name!("shapr3d:broken"),
        NativeOption::Bool(Dimension::Literal(true)),
    );
    SketchConstraint {
        id: ids::constraint_id(controller_key, "cppb", &group_idx.to_string()),
        sketch: sketch_id.clone(),
        relation: SketchRelation::Native {
            kind: cadmpeg_core::nonblank_const!("shapr3d:coincidence-group"),
            operands,
            values: Vec::new(),
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings,
        native_ref: None,
    }
}

pub(super) fn fixed_point_constraint(
    controller_key: &str,
    sketch_id: &SketchId,
    point_key: &str,
    operand: Operand<Planar>,
) -> SketchConstraint<Planar> {
    SketchConstraint {
        id: ids::constraint_id(controller_key, "lock", point_key),
        sketch: sketch_id.clone(),
        relation: SketchRelation::Fixed { of: operand },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

pub(super) fn origin_operand() -> Operand<Planar> {
    Operand::Frame(PrincipalEntity::Origin)
}
