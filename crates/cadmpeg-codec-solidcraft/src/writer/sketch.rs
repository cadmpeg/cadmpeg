// SPDX-License-Identifier: Apache-2.0
//! Lower planar sketch geometry to `SolidCraft` records.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::document::CadIr;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft sketch {message}"))
}

fn position(point: cadmpeg_ir::units::FinitePoint2) -> [f64; 2] {
    let p = point.get();
    [p.u, p.v]
}

#[derive(Default)]
struct Points(Vec<[f64; 2]>, bool);

impl Points {
    fn add(&mut self, point: [f64; 2]) -> usize {
        if let Some(index) =
            self.0.iter().enumerate().find_map(|(i, existing)| {
                (i >= usize::from(self.1) && *existing == point).then_some(i)
            })
        {
            index
        } else {
            let index = self.0.len();
            self.0.push(point);
            index
        }
    }
}

fn curve(geometry: &PlanarCurve, points: &mut Points) -> Result<Value, CodecError> {
    Ok(match geometry {
        PlanarCurve::Point(p) => json!({"point": points.add(position(*p))}),
        PlanarCurve::Line { start, end } => {
            json!({"type": "line", "a": points.add(position(*start)), "b": points.add(position(*end))})
        }
        PlanarCurve::Circle { center, radius } => {
            json!({"type": "circle", "c": points.add(position(*center)), "r": radius.get()})
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let c = position(*center);
            let at = |angle: f64| {
                [
                    c[0] + radius.get() * angle.cos(),
                    c[1] + radius.get() * angle.sin(),
                ]
            };
            json!({"type": "arc", "c": points.add(c), "a": points.add(at(start.get())), "b": points.add(at(end.get()))})
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range: None,
        } => {
            let c = position(*center);
            let axis = major.get();
            json!({"type": "ellipse", "c": points.add(c), "m": points.add([c[0] + axis[0] * radii[0].get(), c[1] + axis[1] * radii[0].get()]), "r": radii[1].get()})
        }
        PlanarCurve::Nurbs(spline) => {
            let degree = usize::try_from(spline.degree())
                .map_err(|_| refuse("has an unsupported spline degree"))?;
            let controls = spline.control_points();
            let knots = spline.knots().as_slice();
            let weights: Vec<f64> = spline
                .weights()
                .unwrap_or_default()
                .iter()
                .map(|w| w.get())
                .collect();
            if spline.periodic()
                || !(1..=9).contains(&degree)
                || controls.len() <= degree
                || controls.len() > 500
            {
                return Err(refuse("has an unsupported spline"));
            }
            let n = controls.len();
            let lo = knots[degree];
            let hi = knots[n];
            let mut run = 0;
            for (index, knot) in knots.iter().enumerate().take(n).skip(degree + 1) {
                run = if knots.get(index - 1) == Some(knot) {
                    run + 1
                } else {
                    1
                };
                if *knot == lo || *knot == hi || run > degree {
                    return Err(refuse("has unsupported spline knots"));
                }
            }
            if !((hi - lo).is_finite() && hi > lo)
                || knots.iter().take(degree + 1).any(|k| *k != lo)
                || knots.iter().skip(n).any(|k| *k != hi)
                || weights.iter().any(|w| *w <= 0.0)
                || (!weights.is_empty()
                    && weights.iter().copied().fold(0.0_f64, f64::max)
                        / weights.iter().copied().fold(f64::INFINITY, f64::min)
                        > 1e12)
            {
                return Err(refuse("has unsupported spline knots or weights"));
            }
            let pts: Vec<_> = controls
                .into_iter()
                .map(|p| points.add(position(p)))
                .collect();
            json!({"type": "spline", "pts": pts, "control": true, "degree": degree, "nurbs": {"knots": knots, "weights": weights}})
        }
        _ => return Err(refuse("has unsupported geometry")),
    })
}

#[derive(Default)]
pub(super) struct SketchEntityMap(pub(super) BTreeMap<SketchEntityId, EntityIndices>);

#[derive(Default)]
pub(super) struct EntityIndices {
    pub(super) curve: Option<usize>,
    pub(super) curve_id: Option<String>,
    pub(super) point: Option<usize>,
    pub(super) start: Option<usize>,
    pub(super) end: Option<usize>,
    pub(super) center: Option<usize>,
}

impl SketchEntityMap {
    fn point(&self, operand: &Operand<Planar>, origin: usize) -> Option<usize> {
        match operand {
            Operand::Entity(id) => self.0.get(id)?.point,
            Operand::Frame(PrincipalEntity::Origin) => Some(origin),
            _ => None,
        }
    }

    fn curve(&self, operand: &Operand<Planar>) -> Option<usize> {
        let Operand::Entity(id) = operand else {
            return None;
        };
        self.0.get(id)?.curve
    }
}

fn scalar<T: Copy>(
    ir: &CadIr,
    names: &super::expr::Names,
    value: &Dimension<T>,
    get: impl Fn(T) -> f64,
    unit: &str,
) -> Result<(f64, Option<String>), CodecError> {
    let expression = super::expr::dimension(Some(value), names, &get, unit)?;
    match value {
        Dimension::Literal(value) => Ok((get(*value), None)),
        Dimension::Parameter(id) => {
            let cached = ir
                .design
                .parameters
                .iter()
                .find(|p| p.id == *id)
                .and_then(|p| p.value.as_ref())
                .and_then(|v| match v {
                    ParameterValue::Number(v) => Some(v.get()),
                    _ => None,
                })
                .ok_or_else(|| refuse("dimension has no cached value"))?;
            Ok((cached, Some(expression)))
        }
        Dimension::Negated(_) => Err(refuse(
            "has a negated dimension which needs a model parameter",
        )),
    }
}

fn constraint(
    ir: &CadIr,
    names: &super::expr::Names,
    map: &SketchEntityMap,
    origin: usize,
    relation: &SketchRelation<Planar>,
) -> Result<Option<Value>, CodecError> {
    let point = |o| {
        map.point(o, origin)
            .ok_or_else(|| refuse("constraint has an unsupported point"))
    };
    let curve = |o| {
        map.curve(o)
            .ok_or_else(|| refuse("constraint has an unsupported curve"))
    };
    let pair = |kind, a, b| -> Result<Value, CodecError> {
        Ok(json!({"type":kind,"a":curve(a)?,"b":curve(b)?}))
    };
    let mut param = None;
    let mut record = match relation {
        SketchRelation::Fixed { of } => {
            let p = point(of)?;
            if p == origin {
                return Ok(None);
            }
            json!({"type":"fix", "p": p})
        }
        SketchRelation::Coincident { a, b } => {
            match (
                map.point(a, origin),
                map.point(b, origin),
                map.curve(a),
                map.curve(b),
            ) {
                (Some(p), Some(q), _, _) if p == q => return Ok(None),
                (Some(p), Some(q), _, _) => json!({"type":"coincident","p":p,"q":q}),
                (Some(p), _, _, Some(c)) | (_, Some(p), Some(c), _) => {
                    json!({"type":"point_on_curve","p":p,"c":c})
                }
                _ => return Err(refuse("coincident constraint has unsupported operands")),
            }
        }
        SketchRelation::Horizontal { a, b } | SketchRelation::Vertical { a, b } => {
            let horizontal = matches!(relation, SketchRelation::Horizontal { .. });
            if let Some(b) = b {
                json!({"type":if horizontal {"horizontal_points"} else {"vertical_points"},"p":point(a)?,"q":point(b)?})
            } else {
                json!({"type":if horizontal {"horizontal"} else {"vertical"},"l":curve(a)?})
            }
        }
        SketchRelation::Parallel { a, b } => pair("parallel", a, b)?,
        SketchRelation::Perpendicular { a, b } => pair("perpendicular", a, b)?,
        SketchRelation::Collinear { a, b } => pair("collinear", a, b)?,
        SketchRelation::Concentric { a, b } => pair("concentric", a, b)?,
        SketchRelation::Tangent {
            a,
            b,
            contact: None,
        } => pair("tangent", a, b)?,
        SketchRelation::Midpoint { point: p, of } => {
            json!({"type":"midpoint","p":point(&Operand::Entity(p.clone()))?,"l":curve(of)?})
        }
        SketchRelation::Symmetric { a, b, about } => {
            json!({"type":"symmetric","p":point(a)?,"q":point(b)?,"l":curve(about)?})
        }
        SketchRelation::Distance {
            a,
            b,
            along,
            doubled,
            value,
        } if *doubled != Some(true) => {
            let kind = match along {
                None | Some(DistanceAxis::Aligned) => "distance",
                Some(DistanceAxis::Horizontal) => "distance_x",
                Some(DistanceAxis::Vertical) => "distance_y",
                _ => return Err(refuse("has an unsupported distance axis")),
            };
            let (number, binding) =
                scalar(ir, names, value, cadmpeg_ir::scalar::Length::get, " mm")?;
            param = binding;
            match (
                map.point(a, origin),
                map.point(b, origin),
                map.curve(a),
                map.curve(b),
            ) {
                (Some(p), Some(q), _, _) => json!({"type":kind,"p":p,"q":q,"value":number}),
                (Some(p), _, _, Some(l)) | (_, Some(p), Some(l), _) if kind == "distance" => {
                    json!({"type":"point_line_distance","p":p,"l":l,"value":number})
                }
                _ => return Err(refuse("distance has unsupported operands")),
            }
        }
        SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            sector: None,
            value,
        } => {
            let (number, binding) =
                scalar(ir, names, value, cadmpeg_ir::scalar::Angle::get, " rad")?;
            param = binding;
            if matches!(a, Operand::Frame(PrincipalEntity::XAxis)) {
                json!({"type":"line_angle","l":curve(b)?,"value":number})
            } else {
                json!({"type":"angle","a":curve(a)?,"b":curve(b)?,"value":number})
            }
        }
        SketchRelation::Radial { of, measure, value } => {
            let kind = match measure {
                RadialMeasure::Radius => "radius",
                RadialMeasure::Diameter => "diameter",
                _ => return Err(refuse("has an unsupported radial measure")),
            };
            let (number, binding) =
                scalar(ir, names, value, cadmpeg_ir::scalar::Length::get, " mm")?;
            param = binding;
            json!({"type":kind,"c":curve(&Operand::Entity(of.clone()))?,"value":number})
        }
        _ => {
            return Err(refuse(&format!(
                "has an unsupported constraint relation: {relation:?}"
            )))
        }
    };
    if let Some(param) = param {
        record["param"] = json!(param);
    }
    Ok(Some(record))
}

/// Millimetres. A point role agrees with the curve point it names when the
/// distance is at most this value. An arc end built from a center and two
/// angles can miss the stored point by less than a tenth of a nanometre.
/// A mismatch of 0.001 mm is refused.
const POINT_ROLE_AGREEMENT_MM: f64 = 1.0e-5;

const EMITTED_FRAME_AGREEMENT: f64 = 1.0e-6;

fn indexed_point(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

/// Start and end control indices of a non-periodic spline. `None` for every
/// other curve, which stores those ends in `a` and `b`.
fn spline_terminals(item: &Value) -> Option<(Option<usize>, Option<usize>)> {
    if item.get("type").and_then(Value::as_str) != Some("spline") {
        return None;
    }
    let pts = item.get("pts")?.as_array()?;
    Some((
        pts.first().and_then(indexed_point),
        pts.last().and_then(indexed_point),
    ))
}

fn bind_curve_point(curve: &mut Value, field: &str, point: usize) -> Result<(), CodecError> {
    if curve.get("type").and_then(Value::as_str) == Some("spline") {
        let pts = curve
            .get_mut("pts")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| refuse("point role does not match its curve"))?;
        let slot = match field {
            "a" => 0,
            "b" => pts
                .len()
                .checked_sub(1)
                .ok_or_else(|| refuse("point role does not match its curve"))?,
            _ => return Err(refuse("has an unsupported point role")),
        };
        if slot >= pts.len() {
            return Err(refuse("point role does not match its curve"));
        }
        pts[slot] = json!(point);
        return Ok(());
    }
    curve[field] = json!(point);
    Ok(())
}

fn coincident_pairs(
    entities: &SketchEntityMap,
    origin: usize,
    operands: &[Operand<Planar>],
) -> Result<Vec<Value>, CodecError> {
    if operands.len() < 2 {
        return Err(refuse("coincident constraint has unsupported operands"));
    }
    let mut classified = Vec::with_capacity(operands.len());
    for operand in operands {
        match (entities.point(operand, origin), entities.curve(operand)) {
            (Some(point), None) => classified.push((Some(point), None)),
            (None, Some(curve)) => classified.push((None, Some(curve))),
            _ => return Err(refuse("coincident constraint has unsupported operands")),
        }
    }
    let mut records = Vec::new();
    if classified.iter().all(|(point, _)| point.is_some()) {
        for pair in classified.windows(2) {
            if let (Some(p), Some(q)) = (pair[0].0, pair[1].0) {
                if p != q {
                    records.push(json!({"type":"coincident","p":p,"q":q}));
                }
            }
        }
        return Ok(records);
    }
    let Some(anchor) = classified.iter().find_map(|(point, _)| *point) else {
        return Err(refuse("coincident constraint has unsupported operands"));
    };
    for (point, curve) in classified {
        match (point, curve) {
            (Some(point), _) if point != anchor => {
                records.push(json!({"type":"coincident","p":anchor,"q":point}));
            }
            (None, Some(curve)) => {
                records.push(json!({"type":"point_on_curve","p":anchor,"c":curve}));
            }
            _ => {}
        }
    }
    Ok(records)
}

fn agrees(left: [f64; 3], right: [f64; 3]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() <= EMITTED_FRAME_AGREEMENT)
}

pub(super) fn record(
    ir: &CadIr,
    id: &SketchId,
    feature_id: u64,
    name: &str,
    suppressed: bool,
    non_root_component: bool,
    lineage: &super::lower::Lineage,
) -> Result<(Value, SketchEntityMap), CodecError> {
    let names = &lineage.parameters;
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| &s.id == id)
        .ok_or_else(|| refuse("is missing"))?;
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return Err(refuse("has no plane"));
    };
    let frame = plane
        .resolved
        .as_ref()
        .ok_or_else(|| refuse("has an unresolved plane"))?;
    let mut plane_ref = None;
    for input in &plane.inputs {
        if let Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)) =
            &input.reference
        {
            if let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks {
                if let [pick] = picks.as_slice() {
                    if let cadmpeg_ir::design::selection::PickTarget::Datum { feature, .. } =
                        &pick.target
                    {
                        if let Some(target) = lineage.datum_planes.get(feature) {
                            let origin = frame.origin.get();
                            let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
                            let z = cadmpeg_ir::math::Vector3::from(frame.z_axis);
                            let matching =
                                lineage
                                    .datum_plane_frames
                                    .get(feature)
                                    .is_some_and(|datum| {
                                        agrees(datum.origin, [origin.x, origin.y, origin.z])
                                            && agrees(datum.x_axis, [x.x, x.y, x.z])
                                            && agrees(datum.normal, [z.x, z.y, z.z])
                                    });
                            if matching {
                                plane_ref =
                                    Some(json!({"type": "construction", "feature": target}));
                            }
                        }
                    } else if matches!(
                        pick.target,
                        cadmpeg_ir::design::selection::PickTarget::Entity(_)
                    ) {
                        if non_root_component {
                            return Err(refuse(
                                "cannot attach a sketch to a face in a non-root component",
                            ));
                        }
                        let face = super::references::resolve_face(ir, lineage, pick, Some(frame))?;
                        plane_ref = Some(super::references::face_plane_ref(&face, frame)?);
                    }
                }
            }
        }
    }
    let origin = frame.origin.get();
    let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
    let y = cadmpeg_ir::math::Vector3::from(frame.y_axis);
    let mut points = Points(vec![[0.0, 0.0]], true);
    let mut curves = Vec::new();
    let mut entities = SketchEntityMap::default();
    for entity in ir.design.sketch_entities.iter().filter(|e| e.sketch == *id) {
        let geometry = match &entity.definition {
            EntityDefinition::Free(geometry) => geometry,
            EntityDefinition::Defined { .. } => {
                return Err(refuse(
                    "has a defined entity which cannot yet be serialized",
                ))
            }
        };
        if matches!(geometry, PlanarCurve::Point(_)) {
            continue;
        }
        let mut item = curve(geometry, &mut points)?;
        let index = |field: &str| {
            item.get(field)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        let curve_index = curves.len();
        let curve_id = format!("c{}", curve_index + 1);
        let mut start = index("a");
        let mut end = index("b");
        if let Some((spline_start, spline_end)) = spline_terminals(&item) {
            start = spline_start;
            end = spline_end;
        }
        let indices = EntityIndices {
            curve: Some(curve_index),
            curve_id: Some(curve_id.clone()),
            point: None,
            start,
            end,
            center: index("c"),
        };
        item["id"] = json!(indices.curve_id);
        entities.0.insert(entity.id.clone(), indices);
        item["construction"] = json!(entity.construction.unwrap_or(false));
        item["centerline"] = json!(entity.centerline.unwrap_or(false));
        curves.push(item);
    }
    let mut claimed = BTreeSet::new();
    for entity in ir.design.sketch_entities.iter().filter(|e| e.sketch == *id) {
        let EntityDefinition::Free(PlanarCurve::Point(position_value)) = &entity.definition else {
            continue;
        };
        let coords = position(*position_value);
        let mut role_indices = Vec::new();
        for role in &entity.roles {
            let target = entities
                .0
                .get(&role.of)
                .ok_or_else(|| refuse("point role has a missing curve"))?;
            let (field, index) = match role.role {
                DefiningRole::Start => ("a", target.start),
                DefiningRole::End => ("b", target.end),
                DefiningRole::Center => ("c", target.center),
                _ => return Err(refuse("has an unsupported point role")),
            };
            let index = index.ok_or_else(|| refuse("point role does not match its curve"))?;
            let Some(stored) = points.0.get(index) else {
                return Err(refuse("point role does not match its curve"));
            };
            let du = stored[0] - coords[0];
            let dv = stored[1] - coords[1];
            if du.hypot(dv) > POINT_ROLE_AGREEMENT_MM {
                return Err(refuse("point role does not match its curve"));
            }
            role_indices.push((role.of.clone(), field, index));
        }
        let point = role_indices
            .first()
            .map(|(_, _, i)| *i)
            .filter(|i| !claimed.contains(i))
            .unwrap_or_else(|| {
                let i = points.0.len();
                points.0.push(coords);
                i
            });
        claimed.insert(point);
        for (curve_id, field, _) in role_indices {
            let target = entities
                .0
                .get_mut(&curve_id)
                .ok_or_else(|| refuse("point role has a missing curve"))?;
            let curve_index = target
                .curve
                .ok_or_else(|| refuse("point role has a missing curve"))?;
            bind_curve_point(&mut curves[curve_index], field, point)?;
            match field {
                "a" => target.start = Some(point),
                "b" => target.end = Some(point),
                "c" => target.center = Some(point),
                _ => return Err(refuse("has an unsupported point role")),
            }
        }
        entities.0.insert(
            entity.id.clone(),
            EntityIndices {
                point: Some(point),
                ..EntityIndices::default()
            },
        );
    }
    let origin_index = 0;
    let mut constraints = Vec::new();
    for entry in ir
        .design
        .sketch_constraints
        .iter()
        .filter(|c| c.sketch == *id)
    {
        match &entry.active {
            Some(Dimension::Literal(false)) => continue,
            None | Some(Dimension::Literal(true)) => {}
            _ => return Err(refuse("has parameterized constraint activity")),
        }
        if let SketchRelation::Equal { members } = &entry.relation {
            if members.len() < 2 {
                return Err(refuse("equal constraint needs two curves"));
            }
            for pair in members.windows(2) {
                let a = entities
                    .curve(&pair[0])
                    .ok_or_else(|| refuse("equal constraint has an unsupported curve"))?;
                let b = entities
                    .curve(&pair[1])
                    .ok_or_else(|| refuse("equal constraint has an unsupported curve"))?;
                constraints.push(json!({"id": format!("k{}", constraints.len() + 1), "type":"equal", "a":a, "b":b}));
            }
            continue;
        }
        if let SketchRelation::Fixed { of } = &entry.relation {
            if let Some(index) = entities.curve(of) {
                curves[index]["fixed"] = json!(true);
                continue;
            }
        }
        if let SketchRelation::Native {
            kind,
            operands,
            values,
        } = &entry.relation
        {
            if kind.as_str() == "f3d:coincident" {
                if !values.is_empty() {
                    return Err(refuse("coincident constraint has a parameter"));
                }
                for mut value in coincident_pairs(&entities, origin_index, operands)? {
                    value["id"] = json!(format!("k{}", constraints.len() + 1));
                    constraints.push(value);
                }
                continue;
            }
        }
        if let Some(mut value) = constraint(ir, names, &entities, origin_index, &entry.relation)? {
            value["id"] = json!(format!("k{}", constraints.len() + 1));
            constraints.push(value);
        }
    }
    let points: Vec<_> = points
        .0
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 {
                json!({"id": "origin", "pos": p, "fixed": true})
            } else {
                json!({"id": format!("p{}", i + 1), "pos": p})
            }
        })
        .collect();
    let plane_ref = plane_ref.unwrap_or_else(|| json!({"type": "custom", "plane": {"origin": [origin.x, origin.y, origin.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}}));
    Ok((
        json!({"id": feature_id, "name": name, "suppressed": suppressed, "type": "sketch", "plane": plane_ref, "sketch": {"points": points, "curves": curves, "constraints": constraints}}),
        entities,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::units::FinitePoint2;

    #[test]
    fn shared_line_endpoints_use_one_point() {
        let mut points = Points::default();
        let a = FinitePoint2::new(cadmpeg_ir::math::Point2 { u: 0.0, v: 0.0 }).unwrap();
        let b = FinitePoint2::new(cadmpeg_ir::math::Point2 { u: 1.0, v: 0.0 }).unwrap();
        let first = curve(&PlanarCurve::Line { start: a, end: b }, &mut points).unwrap();
        let second = curve(&PlanarCurve::Line { start: b, end: a }, &mut points).unwrap();
        assert_eq!(first["b"], second["a"]);
        assert_eq!(points.0.len(), 2);
    }

    #[test]
    fn rational_spline_keeps_knots_and_weights() {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::math::Point2;

        let spline = PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2 { u: 0.0, v: 0.0 },
                Point2 { u: 1.0, v: 1.0 },
                Point2 { u: 2.0, v: 0.0 },
            ],
            Some(vec![1.0, 0.5, 1.0]),
            false,
        )
        .unwrap();
        let mut points = Points::default();
        let result = curve(&PlanarCurve::Nurbs(spline), &mut points).unwrap();
        assert_eq!(result["type"], "spline");
        assert_eq!(result["degree"], 2);
        assert_eq!(result["pts"], json!([0, 1, 2]));
        assert_eq!(
            result["nurbs"]["knots"],
            json!([0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
        );
        assert_eq!(result["nurbs"]["weights"], json!([1.0, 0.5, 1.0]));
    }

    fn write_sketch(ir: &CadIr, key: &str) -> Result<Value, CodecError> {
        Ok(record(
            ir,
            &cadmpeg_test_support::design::sketch_id(key),
            1,
            key,
            false,
            false,
            &super::super::lower::Lineage::default(),
        )?
        .0)
    }

    fn arc_with_start(drift: f64) -> CadIr {
        use cadmpeg_ir::design::ops::sketch::EntityRole;
        use cadmpeg_ir::units::UnitVector3;
        use cadmpeg_test_support::design;

        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Arc",
            design::frame(UnitVector3::Z_AXIS),
            vec![design::arc(
                [0.0, 0.0],
                10.0,
                0.0,
                std::f64::consts::FRAC_PI_2,
            )],
        );
        let mut point = design::entity(
            &design::sketch_id("Arc"),
            "start",
            PlanarCurve::Point(design::point(10.0 + drift, 0.0)),
        );
        point.roles.push(EntityRole {
            of: design::entity_id("Arc-0"),
            role: DefiningRole::Start,
        });
        ir.design.sketch_entities.push(point);
        ir
    }

    #[test]
    fn an_arc_end_within_the_point_role_tolerance_shares_the_curve_point() {
        for drift in [0.0, 2.5e-8, POINT_ROLE_AGREEMENT_MM] {
            let value = write_sketch(&arc_with_start(drift), "Arc").unwrap();
            let curve = &value["sketch"]["curves"][0];
            assert_eq!(curve["a"], json!(2), "drift {drift}");
            assert_eq!(value["sketch"]["points"].as_array().unwrap().len(), 4);
        }
    }

    #[test]
    fn an_arc_end_a_thousandth_of_a_millimetre_away_is_refused() {
        for drift in [1.0e-3, POINT_ROLE_AGREEMENT_MM + 1.0e-6] {
            let Err(CodecError::NotImplemented(message)) =
                write_sketch(&arc_with_start(drift), "Arc")
            else {
                panic!("drift {drift} was accepted");
            };
            assert!(message.contains("point role does not match its curve"));
        }
    }

    #[test]
    fn a_spline_binds_start_and_end_in_its_control_points() {
        use cadmpeg_ir::design::ops::sketch::EntityRole;
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::units::UnitVector3;
        use cadmpeg_test_support::design;

        let spline = PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2 { u: 0.0, v: 0.0 },
                Point2 { u: 1.0, v: 1.0 },
                Point2 { u: 2.0, v: 0.0 },
            ],
            Some(vec![1.0, 1.0, 1.0]),
            false,
        )
        .unwrap();
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Spline",
            design::frame(UnitVector3::Z_AXIS),
            vec![PlanarCurve::Nurbs(spline)],
        );
        for (key, at, role) in [
            ("start", [1.0e-8, 0.0], DefiningRole::Start),
            ("end", [2.0, 0.0], DefiningRole::End),
        ] {
            let mut point = design::entity(
                &design::sketch_id("Spline"),
                key,
                PlanarCurve::Point(design::point(at[0], at[1])),
            );
            point.roles.push(EntityRole {
                of: design::entity_id("Spline-0"),
                role,
            });
            ir.design.sketch_entities.push(point);
        }
        let value = write_sketch(&ir, "Spline").unwrap();
        let curve = &value["sketch"]["curves"][0];
        assert!(curve.get("a").is_none());
        assert!(curve.get("b").is_none());
        assert_eq!(curve["pts"], json!([1, 2, 3]));
        assert_eq!(value["sketch"]["points"].as_array().unwrap().len(), 4);
    }

    fn push_points(ir: &mut CadIr, key: &str, points: &[[f64; 2]]) {
        use cadmpeg_test_support::design;
        for (index, point) in points.iter().enumerate() {
            ir.design.sketch_entities.push(design::entity(
                &design::sketch_id(key),
                &format!("p{index}"),
                PlanarCurve::Point(design::point(point[0], point[1])),
            ));
        }
    }

    #[test]
    fn a_multi_entity_coincident_chains_points_and_anchors_curves() {
        use cadmpeg_ir::design::ops::sketch::{Operand, SketchRelation};
        use cadmpeg_ir::design::selection::PrincipalEntity;
        use cadmpeg_ir::units::UnitVector3;
        use cadmpeg_test_support::design;

        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            vec![design::line([0.0, 0.0], [10.0, 0.0])],
        );
        push_points(&mut ir, "Sketch", &[[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]]);
        let point = |key: &str| Operand::Entity(design::entity_id(key));
        design::push_constraint(
            &mut ir,
            "Sketch",
            "points",
            SketchRelation::Native {
                kind: cadmpeg_core::text::NonBlankString::new("f3d:coincident").unwrap(),
                operands: vec![point("p0"), point("p1"), point("p2")],
                values: Vec::new(),
            },
        );
        design::push_constraint(
            &mut ir,
            "Sketch",
            "mixed",
            SketchRelation::Native {
                kind: cadmpeg_core::text::NonBlankString::new("f3d:coincident").unwrap(),
                operands: vec![
                    point("p0"),
                    Operand::Entity(design::entity_id("Sketch-0")),
                    point("p1"),
                ],
                values: Vec::new(),
            },
        );
        design::push_constraint(
            &mut ir,
            "Sketch",
            "same",
            SketchRelation::Native {
                kind: cadmpeg_core::text::NonBlankString::new("f3d:coincident").unwrap(),
                operands: vec![
                    Operand::Frame(PrincipalEntity::Origin),
                    Operand::Frame(PrincipalEntity::Origin),
                ],
                values: Vec::new(),
            },
        );
        let value = write_sketch(&ir, "Sketch").unwrap();
        let constraints = value["sketch"]["constraints"].as_array().unwrap();
        assert_eq!(constraints.len(), 4);
        assert_eq!(constraints[0]["type"], "coincident");
        assert_eq!(constraints[0]["p"], json!(3));
        assert_eq!(constraints[0]["q"], json!(4));
        assert_eq!(constraints[1]["p"], json!(4));
        assert_eq!(constraints[1]["q"], json!(5));
        assert_eq!(constraints[2]["type"], "point_on_curve");
        assert_eq!(constraints[2]["p"], json!(3));
        assert_eq!(constraints[2]["c"], json!(0));
        assert_eq!(constraints[3]["type"], "coincident");
        assert_eq!(constraints[3]["p"], json!(3));
        assert_eq!(constraints[3]["q"], json!(4));
    }

    #[test]
    fn unsupported_coincident_and_offset_relations_are_refused() {
        use cadmpeg_ir::design::construction::ScalarDimension;
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ops::sketch::{Operand, SketchOffset, SketchRelation};
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_ir::units::UnitVector3;
        use cadmpeg_test_support::design;

        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            vec![
                design::line([0.0, 0.0], [10.0, 0.0]),
                design::line([0.0, 1.0], [10.0, 1.0]),
            ],
        );
        let line = |key: &str| Operand::Entity(design::entity_id(key));
        design::push_constraint(
            &mut ir,
            "Sketch",
            "curves",
            SketchRelation::Native {
                kind: cadmpeg_core::text::NonBlankString::new("f3d:coincident").unwrap(),
                operands: vec![line("Sketch-0"), line("Sketch-1")],
                values: Vec::new(),
            },
        );
        let Err(CodecError::NotImplemented(message)) = write_sketch(&ir, "Sketch") else {
            panic!("two curves were accepted");
        };
        assert!(message.contains("unsupported operands"));

        ir.design.sketch_constraints.clear();
        design::push_constraint(
            &mut ir,
            "Sketch",
            "valued",
            SketchRelation::Native {
                kind: cadmpeg_core::text::NonBlankString::new("f3d:coincident").unwrap(),
                operands: vec![line("Sketch-0"), line("Sketch-1")],
                values: vec![ScalarDimension::Length(Dimension::Literal(
                    Length::new(1.0).unwrap(),
                ))],
            },
        );
        let Err(CodecError::NotImplemented(message)) = write_sketch(&ir, "Sketch") else {
            panic!("a valued coincident was accepted");
        };
        assert!(message.contains("has a parameter"));

        ir.design.sketch_constraints.clear();
        design::push_constraint(
            &mut ir,
            "Sketch",
            "offset",
            SketchRelation::Offset(SketchOffset {
                pairs: vec![[design::entity_id("Sketch-0"), design::entity_id("Sketch-1")]],
                distance: Dimension::Literal(Length::new(1.0).unwrap()),
            }),
        );
        let Err(CodecError::NotImplemented(message)) = write_sketch(&ir, "Sketch") else {
            panic!("an offset was accepted");
        };
        assert!(message.contains("unsupported constraint relation"));
    }
}
