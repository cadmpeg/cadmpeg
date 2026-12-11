// SPDX-License-Identifier: Apache-2.0
//! Lower planar sketch geometry to `SolidCraft` records.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft sketch {message}"))
}

fn position(point: cadmpeg_ir::units::FinitePoint2) -> [f64; 2] {
    let p = point.get();
    [p.u, p.v]
}

#[derive(Default)]
struct Points(Vec<[f64; 2]>);

impl Points {
    fn add(&mut self, point: [f64; 2]) -> usize {
        if let Some(index) = self.0.iter().position(|existing| *existing == point) {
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

pub(super) fn record(
    ir: &CadIr,
    id: &SketchId,
    feature_id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| &s.id == id)
        .ok_or_else(|| refuse("is missing"))?;
    if ir.design.sketch_constraints.iter().any(|c| c.sketch == *id) {
        return Err(refuse("has constraints which cannot yet be serialized"));
    }
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return Err(refuse("has no plane"));
    };
    let frame = plane
        .resolved
        .as_ref()
        .ok_or_else(|| refuse("has an unresolved plane"))?;
    let origin = frame.origin.get();
    let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
    let y = cadmpeg_ir::math::Vector3::from(frame.y_axis);
    let mut points = Points::default();
    let mut curves = Vec::new();
    for entity in ir.design.sketch_entities.iter().filter(|e| e.sketch == *id) {
        let geometry = match &entity.definition {
            EntityDefinition::Free(geometry) => geometry,
            EntityDefinition::Defined { .. } => {
                return Err(refuse(
                    "has a defined entity which cannot yet be serialized",
                ))
            }
        };
        let mut item = curve(geometry, &mut points)?;
        if matches!(geometry, PlanarCurve::Point(_)) {
            continue;
        }
        item["id"] = json!(format!("c{}", curves.len() + 1));
        item["construction"] = json!(entity.construction.unwrap_or(false));
        item["centerline"] = json!(entity.centerline.unwrap_or(false));
        curves.push(item);
    }
    let points: Vec<_> = points
        .0
        .iter()
        .enumerate()
        .map(|(i, p)| json!({"id": format!("p{}", i + 1), "pos": p}))
        .collect();
    Ok(
        json!({"id": feature_id, "name": name, "suppressed": suppressed, "type": "sketch", "plane": {"type": "custom", "plane": {"origin": [origin.x, origin.y, origin.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}}, "sketch": {"points": points, "curves": curves, "constraints": []}}),
    )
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
