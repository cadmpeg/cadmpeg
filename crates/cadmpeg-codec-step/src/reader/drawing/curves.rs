// SPDX-License-Identifier: Apache-2.0
//! Plane curves of a view: line segments, circles, and circular arcs.

use std::collections::BTreeSet;

use cadmpeg_ir::drawings::{DrawingCurve, DrawingCurveGeometry};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FiniteVector, HypotDirection2};

use crate::parse::{Exchange, RawRecord, Value};

use super::super::{RecordExt, ValueExt};
use super::{area, placement2, Placement2};

/// A trim point that lies on its circle within this fraction of the radius.
const ON_CIRCLE_RELATIVE_TOLERANCE: f64 = 1.0e-6;

pub(super) fn atan2(y: f64, x: f64) -> f64 {
    y.portable_atan2(x)
}

/// The curve an `ANNOTATION_CURVE_OCCURRENCE` draws, and the records that
/// hold it. `unit` is view-frame millimetres per source length unit and
/// `angle` is radians per source angle unit.
pub(super) fn stroke(
    exchange: &Exchange,
    id: u64,
    unit: f64,
    angle: f64,
) -> Option<(DrawingCurve, Vec<u64>)> {
    let curve = drawn(exchange.records().get(&id)?)?;
    let mut sources = vec![curve];
    let geometry = curve_geometry(exchange, curve, unit, angle, &mut sources)?;
    Some((
        DrawingCurve {
            geometry,
            visibility: None,
            displayed: None,
            source: None,
        },
        sources,
    ))
}

/// The curve of an `ANNOTATION_CURVE_OCCURRENCE`. A simple instance states
/// name, styles, and item.
fn drawn(record: &RawRecord) -> Option<u64> {
    let parameters = match record.simple_name() {
        Some(_) => record.parameters(),
        None => record.partial("STYLED_ITEM")?.parameters.as_slice(),
    };
    parameters.last()?.reference()
}

/// The curves that views draw, and the basis of each trimmed one. They lie in
/// the plane of their view.
pub(in crate::reader) fn plane_curves(exchange: &Exchange) -> BTreeSet<u64> {
    let mut curves = BTreeSet::new();
    for (_, view) in exchange.entities("PRESENTATION_VIEW") {
        let items = area(view, "PRESENTATION_VIEW").and_then(|area| area.items);
        for item in items.unwrap_or_default() {
            let curve = item
                .reference()
                .and_then(|item| exchange.records().get(&item))
                .filter(|item| item.partial("ANNOTATION_CURVE_OCCURRENCE").is_some())
                .and_then(drawn);
            let Some(curve) = curve else {
                continue;
            };
            curves.insert(curve);
            curves.extend(
                exchange
                    .records()
                    .get(&curve)
                    .and_then(|record| record.partial("TRIMMED_CURVE"))
                    .and_then(|trimmed| trimmed.parameters.get(1))
                    .and_then(ValueExt::reference),
            );
        }
    }
    curves
}

fn curve_geometry(
    exchange: &Exchange,
    id: u64,
    unit: f64,
    angle: f64,
    sources: &mut Vec<u64>,
) -> Option<DrawingCurveGeometry> {
    let record = exchange.records().get(&id)?;
    let geometry = if let Some(circle) = record.partial("CIRCLE") {
        let circle = Circle::read(exchange, &circle.parameters, unit)?;
        DrawingCurveGeometry::Circle {
            center: FiniteVector::new(circle.placement.origin)?,
            radius: PositiveLength::new(circle.radius)?,
        }
    } else if let Some(polyline) = record.partial("POLYLINE") {
        let [start, end] = polyline.parameters.get(1)?.list()? else {
            return None;
        };
        DrawingCurveGeometry::Line {
            start: FiniteVector::new(point(exchange, start.reference()?, unit)?)?,
            end: FiniteVector::new(point(exchange, end.reference()?, unit)?)?,
        }
    } else {
        let trimmed = record.partial("TRIMMED_CURVE")?;
        let [_, basis, first, second, sense, master, ..] = trimmed.parameters.as_slice() else {
            return None;
        };
        let basis_id = basis.reference()?;
        sources.push(basis_id);
        let trims = Trims {
            exchange,
            unit,
            by_parameter: master.enumeration() != Some("CARTESIAN"),
        };
        let forward = sense.logical()?;
        let basis = exchange.records().get(&basis_id)?;
        if let Some(line) = basis.partial("LINE") {
            let start = trims.on_line(&line.parameters, first)?;
            let end = trims.on_line(&line.parameters, second)?;
            DrawingCurveGeometry::Line {
                start: FiniteVector::new(start)?,
                end: FiniteVector::new(end)?,
            }
        } else {
            let circle = basis.partial("CIRCLE")?;
            let circle = Circle::read(exchange, &circle.parameters, unit)?;
            let start = trims.on_circle(&circle, first, angle)?;
            let end = trims.on_circle(&circle, second, angle)?;
            let turn = std::f64::consts::TAU;
            let sweep = if forward {
                (end - start).rem_euclid(turn)
            } else {
                -(start - end).rem_euclid(turn)
            };
            DrawingCurveGeometry::Arc {
                center: FiniteVector::new(circle.placement.origin)?,
                radius: PositiveLength::new(circle.radius)?,
                start: FiniteVector::new(circle.at(start))?,
                middle: FiniteVector::new(circle.at(start + sweep / 2.0))?,
                end: FiniteVector::new(circle.at(start + sweep))?,
            }
        }
    };
    geometry.is_valid().then_some(geometry)
}

struct Circle {
    placement: Placement2,
    radius: f64,
}

impl Circle {
    fn read(exchange: &Exchange, parameters: &[Value], unit: f64) -> Option<Self> {
        Some(Self {
            placement: placement2(exchange, parameters.get(1)?.reference()?, unit)?,
            radius: parameters.get(2)?.typed_number()? * unit,
        })
    }

    fn at(&self, angle: f64) -> [f64; 2] {
        let (sin, cos) = angle.portable_sin_cos();
        let [x, y] = self.placement.x_axis;
        let [cx, cy] = self.placement.origin;
        [
            cx + self.radius * (cos * x - sin * y),
            cy + self.radius * (cos * y + sin * x),
        ]
    }

    /// The angle of a point on the circle.
    fn angle_of(&self, point: [f64; 2]) -> Option<f64> {
        let [x, y] = self.placement.x_axis;
        let [cx, cy] = self.placement.origin;
        let (dx, dy) = (point[0] - cx, point[1] - cy);
        let distance = dx.portable_hypot(dy);
        ((distance - self.radius).abs() <= ON_CIRCLE_RELATIVE_TOLERANCE * self.radius)
            .then(|| atan2(dy * x - dx * y, dx * x + dy * y))
    }
}

/// The trim values of one trimmed curve.
struct Trims<'a> {
    exchange: &'a Exchange,
    unit: f64,
    /// Whether the parameter is the master representation, or neither is.
    by_parameter: bool,
}

impl Trims<'_> {
    fn parameter(trim: &[Value]) -> Option<f64> {
        trim.iter().find_map(|value| match value {
            Value::Typed(name, value) if name == "PARAMETER_VALUE" => value.typed_number(),
            _ => None,
        })
    }

    fn point(&self, trim: &[Value]) -> Option<[f64; 2]> {
        trim.iter()
            .find_map(ValueExt::reference)
            .and_then(|id| point(self.exchange, id, self.unit))
    }

    fn on_line(&self, line: &[Value], trim: &Value) -> Option<[f64; 2]> {
        let trim = trim.list()?;
        let by_parameter = || {
            let at = Self::parameter(trim)?;
            let start = point(self.exchange, line.get(1)?.reference()?, self.unit)?;
            let vector = self
                .exchange
                .records()
                .get(&line.get(2)?.reference()?)?
                .partial("VECTOR")?;
            let axis = direction(self.exchange, vector.parameters.get(1)?.reference()?)?;
            let length = vector.parameters.get(2)?.typed_number()? * self.unit;
            Some([
                start[0] + at * length * axis[0],
                start[1] + at * length * axis[1],
            ])
        };
        if self.by_parameter {
            by_parameter().or_else(|| self.point(trim))
        } else {
            self.point(trim).or_else(by_parameter)
        }
    }

    fn on_circle(&self, circle: &Circle, trim: &Value, angle: f64) -> Option<f64> {
        let trim = trim.list()?;
        let by_parameter = || Self::parameter(trim).map(|at| at * angle);
        let by_point = || self.point(trim).and_then(|point| circle.angle_of(point));
        if self.by_parameter {
            by_parameter().or_else(by_point)
        } else {
            by_point().or_else(by_parameter)
        }
    }
}

/// A two-dimensional `CARTESIAN_POINT` scaled by `unit`.
pub(super) fn point(exchange: &Exchange, id: u64, unit: f64) -> Option<[f64; 2]> {
    let partial = exchange.records().get(&id)?.partial("CARTESIAN_POINT")?;
    match partial.parameters.get(1)?.list()? {
        [x, y] => Some([x.typed_number()? * unit, y.typed_number()? * unit]),
        _ => None,
    }
}

/// A two-dimensional `DIRECTION` of unit length.
pub(super) fn direction(exchange: &Exchange, id: u64) -> Option<[f64; 2]> {
    let partial = exchange.records().get(&id)?.partial("DIRECTION")?;
    match partial.parameters.get(1)?.list()? {
        [x, y] => HypotDirection2::normalized_with_length([x.typed_number()?, y.typed_number()?])
            .map(|(direction, _)| direction.get()),
        _ => None,
    }
}
