// SPDX-License-Identifier: Apache-2.0
//! Sketch planes and sketch geometry.
//!
//! A sketch plane is an origin and orthonormal x and y axes; its normal is
//! x × y, and sketch point `(u, v)` is `origin + u x + v y`. The origin
//! planes are `XY` (normal +Z), `XZ` (x +X, y −Z, normal +Y), and `YZ`
//! (x +Y, y +Z, normal +X). A sketch's points are stored once and its
//! curves index them: a line runs from `a` to `b`, a circle is a centre `c`
//! and a radius `r`, an arc turns counterclockwise about `c` from `a` to
//! `b`, an ellipse is a centre `c`, the end `m` of its major axis, and a
//! minor radius `r`, and a control spline is the clamped uniform B-spline
//! of its `degree` over its points.

use cadmpeg_ir::math::array::cross;
use std::f64::consts::TAU;

use cadmpeg_core::json;
use cadmpeg_ir::design::ops::sketch::{EllipseAxes, PlanarCurve};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::ccw_range;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::UnitVector2;
use serde_json::Value;

use super::expr::{Kind, Scope};
use super::make;
use super::POINT_ROLE_AGREEMENT_MM;

pub(super) type V3 = [f64; 3];

const CHORD_FLOOR: f64 = 1e-9;

#[derive(Debug, Clone, Copy)]
pub(super) struct Frame {
    pub(super) origin: V3,
    pub(super) x: V3,
    pub(super) y: V3,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AxisLine {
    pub(super) origin: V3,
    pub(super) direction: V3,
}

const AXIS_EPSILON: f64 = 1.0e-12;

fn unit3(v: V3) -> Option<V3> {
    let norm = dot(v, v).sqrt();
    (norm.is_finite() && norm > AXIS_EPSILON).then(|| scaled(v, 1.0 / norm))
}

pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scaled(a: V3, factor: f64) -> V3 {
    [a[0] * factor, a[1] * factor, a[2] * factor]
}

fn plus(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

impl Frame {
    pub(super) fn normal(&self) -> V3 {
        cross(self.x, self.y)
    }

    pub(super) fn world(&self, [u, v]: [f64; 2]) -> V3 {
        plus(self.origin, plus(scaled(self.x, u), scaled(self.y, v)))
    }

    pub(super) fn direction(&self, [u, v]: [f64; 2]) -> V3 {
        plus(scaled(self.x, u), scaled(self.y, v))
    }
}

fn vector(value: Option<&Value>, scope: &Scope) -> Option<V3> {
    let items = value?.as_array()?;
    let [x, y, z] = items.as_slice() else {
        return None;
    };
    Some([
        scope.eval_json(x, Kind::Length)?,
        scope.eval_json(y, Kind::Length)?,
        scope.eval_json(z, Kind::Length)?,
    ])
}

pub(super) fn point(value: Option<&Value>, scope: &Scope) -> Option<V3> {
    vector(value, scope)
}

pub(super) fn numbers3(value: Option<&Value>) -> Option<V3> {
    let items = value?.as_array()?;
    let [x, y, z] = items.as_slice() else {
        return None;
    };
    Some([x.as_f64()?, y.as_f64()?, z.as_f64()?])
}

pub(super) fn origin_plane(name: &str) -> Option<Frame> {
    let origin = [0.0; 3];
    Some(match name.to_ascii_uppercase().as_str() {
        "XY" | "TOP" => Frame {
            origin,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        },
        "XZ" | "FRONT" => Frame {
            origin,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 0.0, -1.0],
        },
        "YZ" | "RIGHT" => Frame {
            origin,
            x: [0.0, 1.0, 0.0],
            y: [0.0, 0.0, 1.0],
        },
        _ => return None,
    })
}

pub(super) fn plane(
    reference: &Value,
    scope: &Scope,
    planes: &std::collections::BTreeMap<u64, Frame>,
    depth: usize,
) -> Option<Frame> {
    if depth > 16 {
        return None;
    }
    let next_depth = depth.checked_add(1)?;
    let base = |key: &str| plane(reference.get(key)?, scope, planes, next_depth);
    match reference.get("type")?.as_str()? {
        "face" => {
            let plane = reference.get("plane")?;
            Some(Frame {
                origin: numbers3(plane.get("origin"))?,
                x: numbers3(plane.get("x_dir"))?,
                y: numbers3(plane.get("y_dir"))?,
            })
        }
        "construction" => planes.get(&reference.get("feature")?.as_u64()?).copied(),
        "origin" => origin_plane(reference.get("name")?.as_str()?),
        "custom" => {
            let plane = reference.get("plane")?;
            Some(Frame {
                origin: numbers3(plane.get("origin"))?,
                x: numbers3(plane.get("x_dir"))?,
                y: numbers3(plane.get("y_dir"))?,
            })
        }
        "placed" => Some(Frame {
            origin: point(reference.get("origin"), scope)?,
            x: numbers3(reference.get("x_dir"))?,
            y: numbers3(reference.get("y_dir"))?,
        }),
        "offset" => {
            let base = base("base")?;
            let distance = scope.eval_json(reference.get("distance")?, Kind::Length)?;
            Some(Frame {
                origin: plus(base.origin, scaled(base.normal(), distance)),
                ..base
            })
        }
        "flipped" => {
            let base = base("base")?;
            let about_y = reference.get("about_y").and_then(Value::as_bool) == Some(true);
            Some(if about_y {
                Frame {
                    x: scaled(base.x, -1.0),
                    ..base
                }
            } else {
                Frame {
                    y: scaled(base.y, -1.0),
                    ..base
                }
            })
        }
        _ => None,
    }
}

pub(super) fn plane_operand(value: &Value) -> Option<&Value> {
    if value.get("type").and_then(Value::as_str) == Some("plane") {
        value.get("plane")
    } else {
        Some(value)
    }
}

pub(super) fn construction_axis(
    def: &Value,
    scope: &Scope,
    planes: &std::collections::BTreeMap<u64, Frame>,
) -> Option<AxisLine> {
    match def.get("type")?.as_str()? {
        "two_planes" => {
            let a = plane(plane_operand(def.get("a")?)?, scope, planes, 0)?;
            let b = plane(plane_operand(def.get("b")?)?, scope, planes, 0)?;
            let n1 = unit3(a.normal())?;
            let n2 = unit3(b.normal())?;
            let direction = unit3(cross(n1, n2))?;
            let d1 = dot(n1, a.origin);
            let d2 = dot(n2, b.origin);
            let c = dot(n1, n2);
            let denom = 1.0 - c * c;
            if !denom.is_finite() || denom.abs() <= AXIS_EPSILON {
                return None;
            }
            let c1 = (d1 - d2 * c) / denom;
            let c2 = (d2 - d1 * c) / denom;
            let origin = plus(scaled(n1, c1), scaled(n2, c2));
            if !origin.iter().all(|v| v.is_finite()) {
                return None;
            }
            Some(AxisLine { origin, direction })
        }
        _ => None,
    }
}

pub(super) struct SketchPoint {
    pub(super) id: String,
    pub(super) pos: [f64; 2],
    pub(super) fixed: bool,
}

pub(super) fn points(sketch: &Value) -> Vec<Option<SketchPoint>> {
    sketch
        .get("points")
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .map(|point| {
                    let pos = point.get("pos")?.as_array()?;
                    let [u, v] = pos.as_slice() else {
                        return None;
                    };
                    Some(SketchPoint {
                        id: point.get("id")?.as_str()?.to_owned(),
                        pos: [u.as_f64()?, v.as_f64()?],
                        fixed: point.get("fixed").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn uv([u, v]: [f64; 2]) -> Value {
    json!({"u": u, "v": v})
}

fn angle_of(centre: [f64; 2], at: [f64; 2]) -> f64 {
    let turn = (at[1] - centre[1]).portable_atan2(at[0] - centre[0]);
    if turn < 0.0 {
        turn + TAU
    } else {
        turn
    }
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn infinite_line(curve: &Value) -> bool {
    curve.get("type").and_then(Value::as_str) == Some("line")
        && curve.get("infinite").and_then(Value::as_bool) == Some(true)
}

fn fit_spline(curve: &Value) -> bool {
    curve.get("control").and_then(Value::as_bool) != Some(true)
        && curve.get("periodic").and_then(Value::as_bool) != Some(true)
        && curve.get("handles").is_none_or(|handles| {
            handles.is_null() || handles.as_array().is_some_and(Vec::is_empty)
        })
}

pub(super) fn point_list(curve: &Value, points: &[Option<SketchPoint>]) -> Option<Vec<[f64; 2]>> {
    curve
        .get("pts")?
        .as_array()?
        .iter()
        .map(|index| {
            Some(
                points
                    .get(usize::try_from(index.as_u64()?).ok()?)?
                    .as_ref()?
                    .pos,
            )
        })
        .collect()
}

fn nurbs_curve(record: Value) -> Option<PlanarCurve> {
    cadmpeg_core::serde_erase::json::from_value(record)
        .ok()
        .map(PlanarCurve::Nurbs)
}

pub(super) fn curve_geometry(curve: &Value, points: &[Option<SketchPoint>]) -> Option<PlanarCurve> {
    let at = |key: &str| -> Option<[f64; 2]> {
        let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
        Some(points.get(index)?.as_ref()?.pos)
    };
    Some(match curve.get("type")?.as_str()? {
        "line" if infinite_line(curve) => {
            let (a, b) = (at("a")?, at("b")?);
            let length = distance(a, b);
            PlanarCurve::InfiniteLine {
                through: make::point2(a)?,
                direction: UnitVector2::new([(b[0] - a[0]) / length, (b[1] - a[1]) / length])?,
            }
        }
        "line" => PlanarCurve::Line {
            start: make::point2(at("a")?)?,
            end: make::point2(at("b")?)?,
        },
        "circle" => PlanarCurve::Circle {
            center: make::point2(at("c")?)?,
            radius: PositiveLength::new(curve.get("r")?.as_f64()?)?,
        },
        "arc" => {
            let (centre, start, end) = (at("c")?, at("a")?, at("b")?);
            let radius = PositiveLength::new(distance(centre, start))?;
            if (distance(centre, end) - radius.get()).abs() > POINT_ROLE_AGREEMENT_MM {
                return None;
            }
            let center = make::point2(centre)?;
            let [start, end] = ccw_range(
                center.get(),
                make::point2(start)?.get(),
                make::point2(end)?.get(),
            )?;
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            }
        }
        "ellipse" => {
            let (centre, major) = (at("c")?, at("m")?);
            let axes = EllipseAxes::new(
                angle_of(centre, major),
                [distance(centre, major), curve.get("r")?.as_f64()?],
            )
            .major_first();
            PlanarCurve::Ellipse {
                center: make::point2(centre)?,
                major: UnitVector2::new([axes.angle.portable_cos(), axes.angle.portable_sin()])?,
                radii: [
                    PositiveLength::new(axes.radii[0])?,
                    PositiveLength::new(axes.radii[1])?,
                ],
                range: None,
            }
        }
        "spline" if fit_spline(curve) => {
            let points = point_list(curve, points)?;
            let chords: Vec<_> = points
                .windows(2)
                .map(|pair| distance(pair[0], pair[1]).max(CHORD_FLOOR))
                .collect();
            let points: Vec<_> = points.iter().map(|&[u, v]| Point2::new(u, v)).collect();
            PlanarCurve::Nurbs(PcurveNurbs::natural_cubic(&points, &chords)?)
        }
        "spline"
            if curve.get("control").and_then(Value::as_bool) == Some(true)
                && curve.get("nurbs").is_none_or(Value::is_null)
                && curve.get("periodic").and_then(Value::as_bool) != Some(true) =>
        {
            let poles = point_list(curve, points)?;
            let degree = usize::from(
                u8::try_from(curve.get("degree").and_then(Value::as_u64).unwrap_or(3)).ok()?,
            )
            .min(poles.len().checked_sub(1)?);
            let knots = clamped_uniform(poles.len(), degree)?;
            nurbs_curve(json!({
                "degree": degree,
                "knots": knots,
                "periodic": false,
                "poles": {"kind": "polynomial", "points": poles.iter().copied().map(uv).collect::<Vec<_>>()},
            }))?
        }
        "spline"
            if curve.get("control").and_then(Value::as_bool) == Some(true)
                && curve.get("nurbs").is_some_and(|nurbs| !nurbs.is_null())
                && curve.get("periodic").and_then(Value::as_bool) != Some(true) =>
        {
            let poles = point_list(curve, points)?;
            let degree = usize::from(u8::try_from(curve.get("degree")?.as_u64()?).ok()?);
            let nurbs = curve.get("nurbs")?;
            let knots: Vec<f64> = nurbs
                .get("knots")?
                .as_array()?
                .iter()
                .map(Value::as_f64)
                .collect::<Option<_>>()?;
            let weights: Vec<f64> = match nurbs.get("weights") {
                None | Some(Value::Null) => Vec::new(),
                Some(weights) => weights
                    .as_array()?
                    .iter()
                    .map(Value::as_f64)
                    .collect::<Option<_>>()?,
            };
            let expected_knots = poles.len().checked_add(degree)?.checked_add(1)?;
            if degree == 0 || poles.len() <= degree || knots.len() != expected_knots {
                return None;
            }
            let poles = if weights.is_empty() {
                json!({"kind": "polynomial", "points": poles.iter().copied().map(uv).collect::<Vec<_>>()})
            } else if weights.len() == poles.len() {
                json!({"kind": "rational", "points": poles
                    .iter()
                    .zip(&weights)
                    .map(|(pole, weight)| json!({"point": uv(*pole), "weight": weight}))
                    .collect::<Vec<_>>()})
            } else {
                return None;
            };
            nurbs_curve(json!({
                "degree": degree, "knots": knots, "periodic": false, "poles": poles,
            }))?
        }
        "conic" => {
            // A conic from `a` to `b` shaped by `apex` is the rational
            // quadratic whose middle weight is rho / (1 - rho): 0.5 is the
            // parabola, below it the ellipse, above it the hyperbola.
            let rho = curve
                .get("rho")?
                .as_f64()
                .filter(|rho| *rho > 0.0 && *rho < 1.0)?;
            let (a, b, apex) = (at("a")?, at("b")?, at("apex")?);
            nurbs_curve(json!({
                "degree": 2,
                "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                "periodic": false,
                "poles": {"kind": "rational", "points": [
                    {"point": uv(a), "weight": 1.0},
                    {"point": uv(apex), "weight": rho / (1.0 - rho)},
                    {"point": uv(b), "weight": 1.0},
                ]},
            }))?
        }
        _ => return None,
    })
}

fn clamped_uniform(count: usize, degree: usize) -> Option<Vec<f64>> {
    let spans = count.checked_sub(degree)?;
    let last_index = count.checked_add(degree)?;
    let knot_count = last_index.checked_add(1)?;
    let mut knots = Vec::with_capacity(knot_count);
    let mut step = 0.0;
    let mut steps = 0.0;
    for _ in 0..spans {
        steps += 1.0;
    }
    for index in 0..=last_index {
        if index <= degree {
            knots.push(0.0);
        } else if index >= count {
            knots.push(1.0);
        } else {
            step += 1.0;
            knots.push(step / steps);
        }
    }
    Some(knots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sketch_points(positions: &[[f64; 2]]) -> Vec<Option<SketchPoint>> {
        positions
            .iter()
            .enumerate()
            .map(|(index, pos)| {
                Some(SketchPoint {
                    id: format!("p{index}"),
                    pos: *pos,
                    fixed: false,
                })
            })
            .collect()
    }

    #[test]
    fn an_arc_turns_counterclockwise_from_a_to_b() {
        let points = sketch_points(&[[0.0, 0.0], [0.0, 2.0], [2.0, 0.0]]);
        let geometry =
            curve_geometry(&json!({"type": "arc", "c": 0, "a": 1, "b": 2}), &points).unwrap();
        let PlanarCurve::Arc {
            radius, start, end, ..
        } = geometry
        else {
            panic!("an arc record is an arc");
        };
        assert_eq!(radius.get(), 2.0);
        let (start, end) = (start.get(), end.get());
        assert!((start - TAU / 4.0).abs() < 1e-12 && (end - TAU).abs() < 1e-12);
    }

    #[test]
    fn an_arc_ends_on_its_circle() {
        let arc = json!({"type": "arc", "c": 0, "a": 1, "b": 2});
        for (end, reads) in [
            ([0.0, 2.0], true),
            ([0.0, 2.0 + POINT_ROLE_AGREEMENT_MM / 2.0], true),
            ([0.0, 5.0], false),
            ([0.0, 0.0], false),
        ] {
            let points = sketch_points(&[[0.0, 0.0], [2.0, 0.0], end]);
            assert_eq!(curve_geometry(&arc, &points).is_some(), reads, "{end:?}");
        }
    }

    #[test]
    fn a_fit_spline_that_repeats_a_point_passes_through_its_points() {
        let points = sketch_points(&[[0.0, 0.0], [3.0, 4.0], [3.0, 4.0], [6.0, 0.0]]);
        let record = json!({"type": "spline", "pts": [0, 1, 2, 3]});
        let Some(PlanarCurve::Nurbs(curve)) = curve_geometry(&record, &points) else {
            panic!("a fit spline is a spline");
        };
        assert_eq!(
            curve.knots().as_slice(),
            [
                0.0,
                0.0,
                0.0,
                0.0,
                5.0,
                5.0 + CHORD_FLOOR,
                5.0 + CHORD_FLOOR + 5.0,
                5.0 + CHORD_FLOOR + 5.0,
                5.0 + CHORD_FLOOR + 5.0,
                5.0 + CHORD_FLOOR + 5.0
            ]
        );
    }
}
