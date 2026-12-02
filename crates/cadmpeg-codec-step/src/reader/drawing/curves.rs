// SPDX-License-Identifier: Apache-2.0
//! Plane curves of a view: polylines, circles, ellipses, their arcs, and NURBS
//! curves.

use std::collections::BTreeSet;

use cadmpeg_ir::drawings::{DrawingCurve, DrawingCurveGeometry};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::{FiniteVector, HypotDirection2, UnitVector2};

use crate::parse::{Exchange, RawRecord, Value};

use super::super::geometry::nurbs_curve_definition;
use super::super::{named_parameter, RecordExt, ValueExt};
use super::{area, placement2, Placement2};

/// A trim point that lies on its circle or ellipse within this fraction of the
/// radius.
const ON_CONIC_RELATIVE_TOLERANCE: f64 = 1.0e-6;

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
    losses: &mut Vec<LossNote>,
) -> Option<(DrawingCurve, Vec<u64>)> {
    let (curve, set) = drawn(exchange, exchange.records().get(&id)?)?;
    let mut sources = vec![curve];
    sources.extend(set);
    let geometry = curve_geometry(exchange, curve, unit, angle, &mut sources, losses)?;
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

/// The curve of an `ANNOTATION_CURVE_OCCURRENCE`, and the set that holds it
/// alone. A simple instance states name, styles, and item.
fn drawn(exchange: &Exchange, record: &RawRecord) -> Option<(u64, Option<u64>)> {
    let parameters = match record.simple_name() {
        Some(_) => record.parameters(),
        None => record.partial("STYLED_ITEM")?.parameters.as_slice(),
    };
    let item = parameters.last()?.reference()?;
    let set = exchange.records().get(&item);
    match set.and_then(|set| named_parameter(set, "GEOMETRIC_CURVE_SET", 1)) {
        Some(members) => match members.list()? {
            [member] => Some((member.reference()?, Some(item))),
            _ => None,
        },
        None => Some((item, None)),
    }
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
                .and_then(|item| drawn(exchange, item));
            let Some((curve, _)) = curve else {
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
    losses: &mut Vec<LossNote>,
) -> Option<DrawingCurveGeometry> {
    let record = exchange.records().get(&id)?;
    let geometry = if let Some(conic) = Conic::read(exchange, record, unit) {
        conic.whole()?
    } else if let Some(polyline) = record.partial("POLYLINE") {
        let points = polyline
            .parameters
            .get(1)?
            .list()?
            .iter()
            .map(|at| FiniteVector::new(point(exchange, at.reference()?, unit)?))
            .collect::<Option<Vec<_>>>()?;
        match *points.as_slice() {
            [start, end] => DrawingCurveGeometry::Line { start, end },
            _ => DrawingCurveGeometry::Polyline { points },
        }
    } else if let Some(trimmed) = record.partial("TRIMMED_CURVE") {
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
            DrawingCurveGeometry::Line {
                start: FiniteVector::new(trims.on_line(&line.parameters, first)?)?,
                end: FiniteVector::new(trims.on_line(&line.parameters, second)?)?,
            }
        } else if let Some(conic) = Conic::read(exchange, basis, unit) {
            let start = trims.on_conic(&conic, first, angle)?;
            let end = trims.on_conic(&conic, second, angle)?;
            let turn = std::f64::consts::TAU;
            let sweep = if forward {
                (end - start).rem_euclid(turn)
            } else {
                -(start - end).rem_euclid(turn)
            };
            conic.arc(start, sweep)?
        } else {
            // A piece of a NURBS curve would need poles of its own.
            let nurbs = nurbs(exchange, basis_id, basis, unit, losses)?;
            let knots = nurbs.knots().as_slice();
            let degree = usize::try_from(nurbs.degree()).ok()?;
            let (low, high) = (knots.get(degree)?, knots.iter().rev().nth(degree)?);
            let at = |trim: &Value| Trims::parameter(trim.list()?);
            let whole = forward && at(first)? == *low && at(second)? == *high;
            DrawingCurveGeometry::Nurbs {
                nurbs: whole.then_some(nurbs)?,
            }
        }
    } else {
        DrawingCurveGeometry::Nurbs {
            nurbs: nurbs(exchange, id, record, unit, losses)?,
        }
    };
    geometry.is_valid().then_some(geometry)
}

fn nurbs(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    unit: f64,
    losses: &mut Vec<LossNote>,
) -> Option<PcurveNurbs> {
    let definition = nurbs_curve_definition(id, record, losses, "B_SPLINE_CURVE of a view")?;
    let poles = definition
        .control_points
        .iter()
        .map(|&pole| point(exchange, pole, unit).map(|[u, v]| Point2::new(u, v)))
        .collect::<Option<Vec<_>>>()?;
    PcurveNurbs::from_lanes(
        definition.degree,
        definition.knots,
        poles,
        definition.weights,
        definition.periodic,
    )
    .ok()
}

/// A circle or an ellipse. `radii` are along the placement's x axis and
/// across it.
struct Conic {
    placement: Placement2,
    radii: [f64; 2],
    round: bool,
}

impl Conic {
    fn read(exchange: &Exchange, record: &RawRecord, unit: f64) -> Option<Self> {
        let (partial, round) = match record.partial("CIRCLE") {
            Some(circle) => (circle, true),
            None => (record.partial("ELLIPSE")?, false),
        };
        let radius = |index: usize| Some(partial.parameters.get(index)?.typed_number()? * unit);
        Some(Self {
            placement: placement2(exchange, partial.parameters.get(1)?.reference()?, unit)?,
            radii: [radius(2)?, radius(if round { 2 } else { 3 })?],
            round,
        })
    }

    fn at(&self, angle: f64) -> [f64; 2] {
        let (sin, cos) = angle.portable_sin_cos();
        let [x, y] = self.placement.x_axis;
        let [cx, cy] = self.placement.origin;
        let [along, across] = [self.radii[0] * cos, self.radii[1] * sin];
        [cx + along * x - across * y, cy + along * y + across * x]
    }

    /// The parameter of a point on the curve.
    fn angle_of(&self, point: [f64; 2]) -> Option<f64> {
        let [x, y] = self.placement.x_axis;
        let [cx, cy] = self.placement.origin;
        let (dx, dy) = (point[0] - cx, point[1] - cy);
        let along = (dx * x + dy * y) / self.radii[0];
        let across = (dy * x - dx * y) / self.radii[1];
        ((along.portable_hypot(across) - 1.0).abs() <= ON_CONIC_RELATIVE_TOLERANCE)
            .then(|| atan2(across, along))
    }

    fn whole(&self) -> Option<DrawingCurveGeometry> {
        if self.round {
            Some(DrawingCurveGeometry::Circle {
                center: FiniteVector::new(self.placement.origin)?,
                radius: PositiveLength::new(self.radii[0])?,
            })
        } else {
            self.ellipse(None)
        }
    }

    fn arc(&self, start: f64, sweep: f64) -> Option<DrawingCurveGeometry> {
        if self.round {
            Some(DrawingCurveGeometry::Arc {
                center: FiniteVector::new(self.placement.origin)?,
                radius: PositiveLength::new(self.radii[0])?,
                start: FiniteVector::new(self.at(start))?,
                middle: FiniteVector::new(self.at(start + sweep / 2.0))?,
                end: FiniteVector::new(self.at(start + sweep))?,
            })
        } else {
            self.ellipse(Some([start, start + sweep]))
        }
    }

    /// An ellipse whose longer radius is across the x axis has its major axis
    /// there, a quarter turn on.
    fn ellipse(&self, range: Option<[f64; 2]>) -> Option<DrawingCurveGeometry> {
        let ([x, y], [along, across]) = (self.placement.x_axis, self.radii);
        let (major, radii, quarter) = if along >= across {
            ([x, y], [along, across], 0.0)
        } else {
            ([-y, x], [across, along], std::f64::consts::FRAC_PI_2)
        };
        let range = match range {
            Some([start, end]) => Some([Angle::new(start - quarter)?, Angle::new(end - quarter)?]),
            None => None,
        };
        Some(DrawingCurveGeometry::Ellipse {
            center: FiniteVector::new(self.placement.origin)?,
            major: UnitVector2::new(major)?,
            radii: [
                PositiveLength::new(radii[0])?,
                PositiveLength::new(radii[1])?,
            ],
            range,
        })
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

    fn on_conic(&self, conic: &Conic, trim: &Value, angle: f64) -> Option<f64> {
        let trim = trim.list()?;
        let by_parameter = || Self::parameter(trim).map(|at| at * angle);
        let by_point = || self.point(trim).and_then(|point| conic.angle_of(point));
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
