// SPDX-License-Identifier: Apache-2.0
//! Decoding of `ConstraintPointProperties` and `Constraints` rows.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, RadialMeasure, SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::scalar::{Angle, Length};
use serde_json::Value;

use super::curves::{mm_from_m, CurveKind};
use super::ids;

pub(super) struct SketchRefs<'a> {
    pub(super) controller_key: &'a str,
    pub(super) sketch_id: &'a SketchId,
    pub(super) curves: &'a BTreeMap<String, (SketchEntityId, CurveKind)>,
    pub(super) resolve_point: &'a mut dyn FnMut(&str) -> Option<Operand<Planar>>,
}

pub(super) enum ConstraintOutcome {
    Neutral(SketchConstraint<Planar>),
    Native(SketchConstraint<Planar>, String),
}

fn curve_operand(
    refs: &SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Option<(SketchEntityId, CurveKind)> {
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

fn native_kind(name: &str) -> cadmpeg_core::text::NonBlankString {
    cadmpeg_core::text::NonBlankString::new(name)
        .unwrap_or_else(|| cadmpeg_core::nonblank_const!("shapr3d:constraint-unknown"))
}

fn push_opt_curve(
    refs: &SketchRefs<'_>,
    obj: &serde_json::Map<String, Value>,
    key: &str,
    out: &mut Vec<Operand<Planar>>,
) {
    if let Some((id, _)) = curve_operand(refs, obj, key) {
        out.push(Operand::Entity(id));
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

fn length_dim_from_m(value: Option<&Value>) -> Option<Dimension<Length>> {
    value
        .and_then(Value::as_f64)
        .and_then(mm_from_m)
        .and_then(Length::new)
        .map(Dimension::Literal)
}

fn angle_dim_from_rad(value: Option<&Value>) -> Option<Dimension<Angle>> {
    value
        .and_then(Value::as_f64)
        .and_then(Angle::new)
        .map(Dimension::Literal)
}

fn make_constraint(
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
                                if let Some((id, _)) = refs.curves.get(&cid) {
                                    operands.push(Operand::Entity(id.clone()));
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
    let kind = native_kind(&format!("shapr3d:constraint-type-{ctype}"));
    let constraint = make_constraint(
        refs.controller_key,
        refs.sketch_id,
        raw_id,
        SketchRelation::Native {
            kind,
            operands,
            values,
        },
        broken,
    );
    ConstraintOutcome::Native(constraint, reason)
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

    let neutral = match ctype {
        // Circle radius (UUID-era JSON)
        2 => {
            let (cu, kind) = curve_operand(refs, obj, "circle")
                .or_else(|| curve_operand(refs, obj, "curve"))
                .ok_or_else(|| "radius constraint references missing circle".to_owned())?;
            if !matches!(kind, CurveKind::Circle | CurveKind::Arc) {
                return Err("type 2 radius constraint targets non-circular curve".to_owned());
            }
            let value = length_dim_from_m(obj.get("radius"))
                .ok_or_else(|| "type 2 radius constraint lacks finite radius".to_owned())?;
            Some(SketchRelation::Radial {
                of: cu,
                measure: RadialMeasure::Radius,
                value,
            })
        }
        // Unified radius (history-era JSON)
        21 => {
            let (cu, kind) = curve_operand(refs, obj, "curve")
                .or_else(|| curve_operand(refs, obj, "circle"))
                .ok_or_else(|| "type 21 radius constraint references missing curve".to_owned())?;
            if !matches!(
                kind,
                CurveKind::Circle | CurveKind::Arc | CurveKind::Ellipse { .. }
            ) {
                return Err("type 21 radius constraint targets non-radial curve".to_owned());
            }
            let value = length_dim_from_m(obj.get("radius"))
                .ok_or_else(|| "type 21 radius constraint lacks finite radius".to_owned())?;
            Some(SketchRelation::Radial {
                of: cu,
                measure: RadialMeasure::Radius,
                value,
            })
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
            let value = length_dim_from_m(obj.get("distance"))
                .filter(|d| match d {
                    Dimension::Literal(len) => len.get() >= 0.0,
                    Dimension::Parameter(_) | Dimension::Negated(_) => true,
                })
                .ok_or_else(|| "type 3 distance constraint has invalid distance".to_owned())?;
            Some(SketchRelation::Distance {
                a,
                b,
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value,
            })
        }
        // Point on curve
        5 => {
            let point = point_operand(refs, obj, "point")
                .ok_or_else(|| "type 5 point-on-curve missing point".to_owned())?;
            let (curve, _) = curve_operand(refs, obj, "curve")
                .ok_or_else(|| "type 5 point-on-curve missing curve".to_owned())?;
            Some(SketchRelation::Coincident {
                a: point,
                b: Operand::Entity(curve),
            })
        }
        // Parallel lines
        6 => {
            let (a, ka) = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 6 parallel missing line1".to_owned())?;
            let (b, kb) = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 6 parallel missing line2".to_owned())?;
            if ka != CurveKind::Line || kb != CurveKind::Line {
                return Err("type 6 parallel targets non-line curve".to_owned());
            }
            Some(SketchRelation::Parallel {
                a: Operand::Entity(a),
                b: Operand::Entity(b),
            })
        }
        // Perpendicular lines
        7 => {
            let (a, ka) = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 7 perpendicular missing line1".to_owned())?;
            let (b, kb) = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 7 perpendicular missing line2".to_owned())?;
            if ka != CurveKind::Line || kb != CurveKind::Line {
                return Err("type 7 perpendicular targets non-line curve".to_owned());
            }
            Some(SketchRelation::Perpendicular {
                a: Operand::Entity(a),
                b: Operand::Entity(b),
            })
        }
        // Horizontal / Vertical line
        8 => {
            let (line, kind) = curve_operand(refs, obj, "line")
                .ok_or_else(|| "type 8 H/V missing line".to_owned())?;
            if kind != CurveKind::Line {
                return Err("type 8 H/V targets non-line curve".to_owned());
            }
            match obj.get("axis").and_then(Value::as_i64) {
                Some(0) => Some(SketchRelation::Horizontal {
                    a: Operand::Entity(line),
                    b: None,
                }),
                Some(1) => Some(SketchRelation::Vertical {
                    a: Operand::Entity(line),
                    b: None,
                }),
                _ => {
                    return Ok(build_native(
                        refs,
                        obj,
                        raw_id,
                        ctype,
                        false,
                        "constraint type 8 with unrecognized axis kept native".to_owned(),
                    ));
                }
            }
        }
        // Midpoint of line
        12 => {
            let (line, kind) = curve_operand(refs, obj, "line")
                .ok_or_else(|| "type 12 midpoint missing line".to_owned())?;
            if !matches!(kind, CurveKind::Line | CurveKind::Arc) {
                return Err("type 12 midpoint targets unbounded curve".to_owned());
            }
            let Operand::Entity(point) = point_operand(refs, obj, "point")
                .ok_or_else(|| "type 12 midpoint missing point".to_owned())?
            else {
                return Ok(build_native(
                    refs,
                    obj,
                    raw_id,
                    ctype,
                    false,
                    "constraint type 12 referencing origin kept native".to_owned(),
                ));
            };
            Some(SketchRelation::Midpoint {
                point,
                of: Operand::Entity(line),
            })
        }
        // Line-to-line distance
        16 => {
            let (a, ka) = curve_operand(refs, obj, "line1")
                .ok_or_else(|| "type 16 line-line distance missing line1".to_owned())?;
            let (b, kb) = curve_operand(refs, obj, "line2")
                .ok_or_else(|| "type 16 line-line distance missing line2".to_owned())?;
            if ka != CurveKind::Line || kb != CurveKind::Line {
                return Err("type 16 line-line distance targets non-line curve".to_owned());
            }
            let value = length_dim_from_m(obj.get("distance"))
                .filter(|d| match d {
                    Dimension::Literal(len) => len.get() >= 0.0,
                    Dimension::Parameter(_) | Dimension::Negated(_) => true,
                })
                .ok_or_else(|| "type 16 line-line distance has invalid distance".to_owned())?;
            Some(SketchRelation::Distance {
                a: Operand::Entity(a),
                b: Operand::Entity(b),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value,
            })
        }
        // Arc sweep angle (confirmed CCW)
        17 => {
            let (arc, kind) = curve_operand(refs, obj, "arc")
                .or_else(|| curve_operand(refs, obj, "curve"))
                .ok_or_else(|| "type 17 arc sweep missing arc".to_owned())?;
            if kind != CurveKind::Arc {
                return Err("type 17 arc sweep targets non-arc curve".to_owned());
            }
            let value = angle_dim_from_rad(obj.get("angle"))
                .ok_or_else(|| "type 17 arc sweep lacks finite angle".to_owned())?;
            Some(SketchRelation::Angle {
                between: AngleOperands::Sweep(arc),
                sector: None,
                value,
            })
        }
        _ => None,
    };

    if let Some(relation) = neutral {
        return Ok(ConstraintOutcome::Neutral(make_constraint(
            refs.controller_key,
            refs.sketch_id,
            raw_id,
            relation,
            false,
        )));
    }

    Ok(build_native(
        refs,
        obj,
        raw_id,
        ctype,
        false,
        format!("constraint type {ctype} kept native"),
    ))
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
