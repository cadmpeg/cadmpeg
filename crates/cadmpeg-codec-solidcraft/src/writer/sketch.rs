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
                            let matching = ir
                                .design
                                .features
                                .iter()
                                .find(|f| &f.id == feature)
                                .and_then(|f| match &f.definition.operation {
                                    cadmpeg_ir::design::feature::FeatureOperation::Datum(datum) => {
                                        match &datum.element {
                                            cadmpeg_ir::design::ops::datum::DatumElement::Plane(
                                                plane,
                                            ) => plane.resolved.as_ref(),
                                            _ => None,
                                        }
                                    }
                                    _ => None,
                                })
                                .is_some_and(|datum| {
                                    datum.origin == frame.origin
                                        && datum.x_axis == frame.x_axis
                                        && datum.normal == frame.z_axis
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
        let indices = EntityIndices {
            curve: Some(curve_index),
            curve_id: Some(curve_id.clone()),
            point: None,
            start: index("a"),
            end: index("b"),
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
            if stored
                .iter()
                .zip(coords)
                .any(|(a, b)| (a - b).abs() > 32.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0))
            {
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
            curves[curve_index][field] = json!(point);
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
}
