// SPDX-License-Identifier: Apache-2.0
//! Lower planar sketch geometry to `SolidCraft` records.

mod held;
mod offset;
mod pattern;

use crate::history::POINT_ROLE_AGREEMENT_MM;
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{
    ConstructionInput, FrameValue, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, Contact, DistanceAxis, Operand, Planar, RadialMeasure,
    SketchConstraint, SketchEntity, SketchRelation,
};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, PlanarCurve, SketchPlane, SketchText, TextLayout,
};
use cadmpeg_ir::design::regions::EPS_CUT_MM;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::disjoint_set::{root, roots, union_to_least};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{point_grid::PointGrid, Point2, Vector3};
use cadmpeg_ir::numeric::planar::same_circle;
use cadmpeg_ir::numeric::planar::segment::counterclockwise_sweep;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength};
use cadmpeg_ir::string_values::string_values;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

// Millimetres. The region search closes a gap of this size between two curve ends.
const JOINT_GAP_MM: f64 = 4.0 * EPS_CUT_MM;

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft sketch {message}"))
}

fn position(point: cadmpeg_ir::scalar::FinitePoint2) -> [f64; 2] {
    let p = point.get();
    [p.u, p.v]
}

#[derive(Default)]
struct Points(Vec<[f64; 2]>);

impl Points {
    fn push(&mut self, point: [f64; 2]) -> usize {
        self.0.push(point);
        self.0.len() - 1
    }

    fn agree(&self, index: usize, [u, v]: [f64; 2]) -> bool {
        self.0
            .get(index)
            .is_some_and(|stored| (stored[0] - u).hypot(stored[1] - v) <= POINT_ROLE_AGREEMENT_MM)
    }

    fn weld(&mut self, welds: Vec<usize>, entities: &mut SketchEntityMap, curves: &mut [Value]) {
        let welds = roots(welds);
        if welds.iter().enumerate().any(|(index, &root)| index != root) {
            self.reindex(entities, curves, |index, indices| {
                (welds[index] != index).then(|| indices[welds[index]])
            });
        }
    }

    fn drop_unused(&mut self, entities: &mut SketchEntityMap, curves: &mut [Value]) {
        let mut used = BTreeSet::from([0]);
        for entity in entities.0.values() {
            used.extend(
                [entity.point, entity.start, entity.end, entity.center]
                    .into_iter()
                    .flatten(),
            );
        }
        used.extend(curves.iter().flat_map(held::curve_points));
        if used.len() < self.0.len() {
            self.reindex(entities, curves, |index, _| {
                (!used.contains(&index)).then_some(0)
            });
        }
    }

    fn reindex(
        &mut self,
        entities: &mut SketchEntityMap,
        curves: &mut [Value],
        replaced: impl Fn(usize, &[usize]) -> Option<usize>,
    ) {
        let mut indices = Vec::with_capacity(self.0.len());
        let mut kept = 0;
        self.0.retain(|_| {
            if let Some(index) = replaced(indices.len(), &indices) {
                indices.push(index);
                false
            } else {
                indices.push(kept);
                kept += 1;
                true
            }
        });
        for entity in entities.0.values_mut() {
            for index in [
                &mut entity.point,
                &mut entity.start,
                &mut entity.end,
                &mut entity.center,
            ]
            .into_iter()
            .flatten()
            {
                *index = indices[*index];
            }
        }
        let remap = |value: &mut Value| {
            if let Some(index) = indexed_point(value) {
                *value = json!(indices[index]);
            }
        };
        for curve in curves {
            for key in ["a", "b", "c", "m"] {
                if let Some(value) = curve.get_mut(key) {
                    remap(value);
                }
            }
            if let Some(points) = curve.get_mut("pts").and_then(Value::as_array_mut) {
                points.iter_mut().for_each(remap);
            }
        }
    }
}

/// Welds point `a` to point `b` in the forest of the welded points, under the
/// earlier one, and reports whether they were apart.
fn weld(welds: &mut [usize], a: usize, b: usize) -> bool {
    let apart = root(welds, a) != root(welds, b);
    union_to_least(welds, a, b);
    apart
}

/// The bits of `point`, equal for equal points.
fn place(point: [f64; 2]) -> [u64; 2] {
    point.map(|v| if v == 0.0 { 0 } else { v.to_bits() })
}

struct CurveEnd {
    of: SketchEntityId,
    is_start: bool,
    place: Point2,
}

fn free_ends(
    entities: &SketchEntityMap,
    outputs: &BTreeMap<&SketchEntityId, Driver>,
    curves: &[Value],
    points: &[[f64; 2]],
) -> Vec<CurveEnd> {
    let mut ends = Vec::new();
    for (id, indices) in &entities.0 {
        if outputs.contains_key(id)
            || indices
                .curve
                .is_none_or(|curve| curves[curve]["infinite"] == true)
        {
            continue;
        }
        for (is_start, end) in [(true, indices.start), (false, indices.end)] {
            ends.extend(end.map(|point| CurveEnd {
                of: id.clone(),
                is_start,
                place: Point2::new(points[point][0], points[point][1]),
            }));
        }
    }
    ends
}

fn assume_joints(
    ends: &[CurveEnd],
    entities: &SketchEntityMap,
    point_count: usize,
    fixed_points: &BTreeSet<usize>,
    constraints: &mut Vec<Value>,
) -> usize {
    let point_of = |end: &CurveEnd| {
        let indices = &entities.0[&end.of];
        if end.is_start {
            indices.start
        } else {
            indices.end
        }
    };
    let mut joined: Vec<usize> = (0..point_count).collect();
    let mut fixed_places = PointGrid::<Point2, 2>::new(JOINT_GAP_MM);
    let mut fixed_first = Vec::new();
    for end in ends {
        let Some(point) = point_of(end).filter(|point| fixed_points.contains(point)) else {
            continue;
        };
        let at = fixed_places.weld(end.place);
        if at == fixed_first.len() {
            fixed_first.push(point);
        }
        weld(&mut joined, fixed_first[at], point);
    }
    for constraint in constraints.iter().filter(|c| c["type"] == "coincident") {
        if let (Some(p), Some(q)) = (
            indexed_point(&constraint["p"]),
            indexed_point(&constraint["q"]),
        ) {
            weld(&mut joined, p, q);
        }
    }
    let mut places = PointGrid::<Point2, 2>::new(JOINT_GAP_MM);
    let mut first = Vec::new();
    let stated = constraints.len();
    for end in ends {
        let Some(point) = point_of(end) else {
            continue;
        };
        let at = places.weld(end.place);
        if at == first.len() {
            first.push((&end.of, point));
        }
        let (of, held) = first[at];
        if *of != end.of && weld(&mut joined, held, point) {
            push_named(
                constraints,
                json!({"type": "coincident", "p": held, "q": point}),
            );
        }
    }
    constraints.len() - stated
}

pub(super) fn line_points(geometry: &PlanarCurve) -> Option<[[f64; 2]; 2]> {
    match geometry {
        PlanarCurve::Line { start, end } => Some([position(*start), position(*end)]),
        PlanarCurve::InfiniteLine { through, direction } => {
            let [u, v] = position(*through);
            let [du, dv] = direction.get();
            Some([[u, v], [u + du, v + dv]])
        }
        _ => None,
    }
}

fn curve(geometry: &PlanarCurve, points: &mut Points) -> Result<Value, CodecError> {
    if let Some(ends) = line_points(geometry) {
        let [a, b] = ends.map(|end| points.push(end));
        let mut line = json!({"type": "line", "a": a, "b": b});
        if matches!(geometry, PlanarCurve::InfiniteLine { .. }) {
            line["infinite"] = json!(true);
        }
        return Ok(line);
    }
    Ok(match geometry {
        PlanarCurve::Point(p) => json!({"point": points.push(position(*p))}),
        PlanarCurve::Circle { center, radius } => {
            json!({"type": "circle", "c": points.push(position(*center)), "r": radius.get()})
        }
        PlanarCurve::Arc { center, .. } => {
            let [start, end] = geometry
                .ends()
                .ok_or_else(|| refuse("has an arc without finite ends"))?;
            json!({"type": "arc", "c": points.push(position(*center)), "a": points.push(position(start)), "b": points.push(position(end))})
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range: None,
        } => {
            let c = position(*center);
            let axis = major.get();
            json!({"type": "ellipse", "c": points.push(c), "m": points.push([c[0] + axis[0] * radii[0].get(), c[1] + axis[1] * radii[0].get()]), "r": radii[1].get()})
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
            let mut poles = BTreeMap::new();
            let pts: Vec<_> = controls
                .into_iter()
                .map(|p| {
                    let pole = position(p);
                    *poles
                        .entry(place(pole))
                        .or_insert_with(|| points.push(pole))
                })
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
    source: usize,
    pub(super) curve: Option<usize>,
    pub(super) curve_id: Option<String>,
    pub(super) point: Option<usize>,
    pub(super) start: Option<usize>,
    pub(super) end: Option<usize>,
    pub(super) center: Option<usize>,
    /// Whether no dimension of the sketch can move the entity.
    fixed: bool,
}

struct Construct<'a> {
    source: &'a SketchSource<'a>,
    lineage: &'a super::lower::Lineage,
    map: &'a SketchEntityMap,
    curves: &'a [Value],
    points: &'a [[f64; 2]],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    Offset(usize),
    Copy(usize, usize),
}

fn check_output_points(
    outputs: &BTreeMap<&SketchEntityId, Driver>,
    map: &SketchEntityMap,
    curves: &[Value],
    fixed: &BTreeSet<usize>,
) -> Result<(), CodecError> {
    let mut owners = BTreeMap::new();
    for (id, indices) in &map.0 {
        let driver = outputs.get(id).copied();
        let mut claim = |point: usize, owner: Option<Driver>| {
            if (owner.is_some() && fixed.contains(&point))
                || owners.insert(point, owner).is_some_and(|old| old != owner)
            {
                return Err(refuse("has a shared or fixed output point"));
            }
            Ok(())
        };
        if let (Some(p), Some(owner)) = (indices.point, driver) {
            claim(p, Some(owner))?;
        }
        let Some(index) = indices.curve else {
            continue;
        };
        let curve = &curves[index];
        if driver.is_some() && curve["fixed"] == true {
            return Err(refuse("has a fixed offset or pattern output"));
        }
        for key in ["a", "b", "c", "m"] {
            if let Some(point) = indexed_point(&curve[key]) {
                let owner = match (driver, key) {
                    (Some(Driver::Offset(_)), "c") => None,
                    _ => driver,
                };
                claim(point, owner)?;
            }
        }
        if let Some(points) = curve["pts"].as_array() {
            for point in points.iter().filter_map(indexed_point) {
                claim(point, driver)?;
            }
        }
    }
    Ok(())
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

    fn is_fixed(&self, operand: &Operand<Planar>) -> bool {
        let entity = line_entity(operand).and_then(|id| self.0.get(id));
        entity.is_some_and(|indices| indices.fixed)
    }
}

const POINT_AGREEMENT_MM: f64 = 1.0e-7;
use crate::history::POINT_ROLE_AGREEMENT_MM as CARRIER_SNAP_MM;

const DISTANCE_GAP_AGREEMENT_MM: f64 = 1.0e-4;

const PARALLEL_LINE_SIN_TOLERANCE: f64 = 1.0e-6;

/// How far a stored angle can be from the angle of the saved lines.
const SECTOR_AGREEMENT_RAD: f64 = 1.0e-3;
/// Two sectors that agree with the saved lines this equally are one sector.
const SECTOR_TIE_RAD: f64 = 1.0e-9;

struct Carrier {
    center: [f64; 2],
    radius: f64,
    /// `None` is a full circle. An arc stores its counter-clockwise start and sweep.
    span: Option<(f64, f64)>,
}

fn is_construction_or_centerline(curve: &Value) -> bool {
    curve.get("construction").and_then(Value::as_bool) == Some(true)
        || curve.get("centerline").and_then(Value::as_bool) == Some(true)
}

fn round_carriers(points: &[[f64; 2]], curves: &[Value]) -> Vec<Carrier> {
    let mut carriers = Vec::new();
    for curve in curves {
        if is_construction_or_centerline(curve) {
            continue;
        }
        let Some(center) = curve
            .get("c")
            .and_then(indexed_point)
            .and_then(|index| points.get(index).copied())
        else {
            continue;
        };
        match curve.get("type").and_then(Value::as_str) {
            Some("circle") => {
                let Some(radius) = curve.get("r").and_then(Value::as_f64) else {
                    continue;
                };
                if radius > 0.0 {
                    carriers.push(Carrier {
                        center,
                        radius,
                        span: None,
                    });
                }
            }
            Some("arc") => {
                let Some(start) = curve
                    .get("a")
                    .and_then(indexed_point)
                    .and_then(|index| points.get(index).copied())
                else {
                    continue;
                };
                let Some(end) = curve
                    .get("b")
                    .and_then(indexed_point)
                    .and_then(|index| points.get(index).copied())
                else {
                    continue;
                };
                let radius = (start[0] - center[0]).hypot(start[1] - center[1]);
                if radius <= 0.0 {
                    continue;
                }
                let start_angle = (start[1] - center[1]).atan2(start[0] - center[0]);
                let end_angle = (end[1] - center[1]).atan2(end[0] - center[0]);
                carriers.push(Carrier {
                    center,
                    radius,
                    span: Some((start_angle, counterclockwise_sweep(start_angle, end_angle))),
                });
            }
            _ => {}
        }
    }
    carriers
}

fn on_carrier(carrier: &Carrier, point: [f64; 2]) -> bool {
    let (Some(center), Some(radius)) = (
        FinitePoint2::new(Point2::new(carrier.center[0], carrier.center[1])),
        PositiveLength::new(carrier.radius),
    ) else {
        return false;
    };
    let curve = match carrier.span {
        None => PlanarCurve::Circle { center, radius },
        Some((start, sweep)) => {
            let (Some(start), Some(end)) = (Angle::new(start), Angle::new(start + sweep)) else {
                return false;
            };
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            }
        }
    };
    curve.passes_through(Point2::new(point[0], point[1]), CARRIER_SNAP_MM)
}

/// Millimetres. Two round carriers count as the same circle when their centers
/// and radii agree within this floating-point rounding bound.
const SAME_CARRIER_AGREEMENT_MM: f64 = 1.0e-9;

fn snap_line_ends_onto_rounds(
    points: &mut [[f64; 2]],
    curves: &[Value],
    fixed_points: &BTreeSet<usize>,
) {
    let carriers = round_carriers(points, curves);
    if carriers.is_empty() {
        return;
    }
    let mut reserved = BTreeSet::from([0]);
    reserved.extend(fixed_points.iter().copied());
    let mut ends = BTreeSet::new();
    for curve in curves {
        for field in ["c", "m"] {
            if let Some(index) = curve.get(field).and_then(indexed_point) {
                reserved.insert(index);
            }
        }
        if let Some(pts) = curve.get("pts").and_then(Value::as_array) {
            for index in pts.iter().filter_map(indexed_point) {
                reserved.insert(index);
            }
        }
        if is_construction_or_centerline(curve)
            || curve.get("type").and_then(Value::as_str) != Some("line")
        {
            continue;
        }
        for field in ["a", "b"] {
            if let Some(index) = curve.get(field).and_then(indexed_point) {
                ends.insert(index);
            }
        }
    }
    for index in ends {
        if reserved.contains(&index) {
            continue;
        }
        let Some(point) = points.get(index).copied() else {
            continue;
        };
        let mut found: Option<([f64; 2], f64)> = None;
        for carrier in &carriers {
            if !on_carrier(carrier, point) {
                continue;
            }
            if let Some((prev_center, prev_radius)) = found {
                if same_circle(
                    (carrier.center.into(), carrier.radius),
                    (prev_center.into(), prev_radius),
                    SAME_CARRIER_AGREEMENT_MM,
                ) {
                    continue;
                }
                found = None;
                break;
            }
            found = Some((carrier.center, carrier.radius));
        }
        let Some((center, radius)) = found else {
            continue;
        };
        let du = point[0] - center[0];
        let dv = point[1] - center[1];
        let radial = du.hypot(dv);
        if radial == 0.0 {
            continue;
        }
        let scale = radius / radial;
        points[index] = [center[0] + du * scale, center[1] + dv * scale];
    }
}

fn planar_of<'a>(
    ir: &'a CadIr,
    map: &SketchEntityMap,
    id: &SketchEntityId,
) -> Option<&'a PlanarCurve> {
    let entity = ir.design.sketch_entities.get(map.0.get(id)?.source)?;
    held::written_curve(entity)
}

#[derive(Clone, Copy)]
enum DistEnd {
    Point {
        index: usize,
        at: [f64; 2],
    },
    Line {
        index: usize,
        a: [f64; 2],
        b: [f64; 2],
    },
    Round {
        index: usize,
        center: [f64; 2],
        radius: f64,
    },
}

fn dist_end(
    ir: &CadIr,
    map: &SketchEntityMap,
    origin: usize,
    operand: &Operand<Planar>,
) -> Option<DistEnd> {
    if let Some(index) = map.point(operand, origin) {
        let at = match operand {
            Operand::Frame(PrincipalEntity::Origin) => [0.0, 0.0],
            Operand::Entity(id) => {
                let PlanarCurve::Point(point) = planar_of(ir, map, id)? else {
                    return None;
                };
                position(*point)
            }
            _ => return None,
        };
        return Some(DistEnd::Point { index, at });
    }
    let Operand::Entity(id) = operand else {
        return None;
    };
    let index = map.curve(operand)?;
    let geometry = planar_of(ir, map, id)?;
    if let Some([a, b]) = line_points(geometry) {
        return Some(DistEnd::Line { index, a, b });
    }
    match geometry {
        PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. } => {
            Some(DistEnd::Round {
                index,
                center: position(*center),
                radius: radius.get(),
            })
        }
        _ => None,
    }
}

fn line_to_center(a: [f64; 2], b: [f64; 2], center: [f64; 2]) -> Option<f64> {
    let du = b[0] - a[0];
    let dv = b[1] - a[1];
    let len = du.hypot(dv);
    if len == 0.0 {
        return None;
    }
    let cross = (center[0] - a[0]) * dv - (center[1] - a[1]) * du;
    Some(cross.abs() / len)
}

fn gap_matches(stored: f64, gap: f64) -> bool {
    (stored - gap).abs() <= DISTANCE_GAP_AGREEMENT_MM
}

fn circle_edge(distance: f64, radius: f64) -> (f64, bool) {
    ((distance - radius).abs(), distance < radius)
}

fn with_inside(mut record: Value, inside: bool) -> Value {
    if inside {
        record["inside"] = json!(true);
    }
    record
}

fn two_circles(distance: f64, left: f64, right: f64) -> (&'static str, f64) {
    if distance >= left + right {
        ("apart", distance - left - right)
    } else if distance <= (left - right).abs() {
        ("nested", (left - right).abs() - distance)
    } else {
        ("crossing", left + right - distance)
    }
}

fn line_entity(operand: &Operand<Planar>) -> Option<&SketchEntityId> {
    match operand {
        Operand::Entity(id) => Some(id),
        _ => None,
    }
}

fn operands_are(
    a: &Operand<Planar>,
    b: &Operand<Planar>,
    left: &SketchEntityId,
    right: &SketchEntityId,
) -> bool {
    match (line_entity(a), line_entity(b)) {
        (Some(a), Some(b)) => (a == left && b == right) || (a == right && b == left),
        _ => false,
    }
}

fn active_relations<'a>(
    ir: &'a CadIr,
    index: &'a SketchIndex,
    sketch: &SketchId,
) -> impl Iterator<Item = &'a SketchRelation<Planar>> + 'a {
    index
        .constraints
        .get(sketch)
        .into_iter()
        .flatten()
        .map(move |&i| &ir.design.sketch_constraints[i])
        .filter(|entry| !matches!(entry.active, Some(Dimension::Literal(false))))
        .map(|entry| &entry.relation)
}

/// Whether a relation of the sketch, or a relation to a fixed line, already
/// holds the direction of `line`.
fn direction_is_held(
    ir: &CadIr,
    index: &SketchIndex,
    sketch: &SketchId,
    map: &SketchEntityMap,
    line: &SketchEntityId,
) -> bool {
    let is_line = |operand: &Operand<Planar>| line_entity(operand) == Some(line);
    active_relations(ir, index, sketch).any(|relation| match relation {
        SketchRelation::Horizontal { a, b: None } | SketchRelation::Vertical { a, b: None } => {
            is_line(a)
        }
        SketchRelation::Parallel { a, b }
        | SketchRelation::Perpendicular { a, b }
        | SketchRelation::Collinear { a, b }
        | SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            ..
        } => (is_line(a) && map.is_fixed(b)) || (is_line(b) && map.is_fixed(a)),
        _ => false,
    })
}

fn lines_already_parallel(
    ir: &CadIr,
    index: &SketchIndex,
    sketch: &SketchId,
    map: &SketchEntityMap,
    left: &SketchEntityId,
    right: &SketchEntityId,
) -> bool {
    let mut horizontal = BTreeSet::new();
    let mut vertical = BTreeSet::new();
    let mut perpendicular = BTreeMap::new();
    for relation in active_relations(ir, index, sketch) {
        match relation {
            SketchRelation::Parallel { a, b } if operands_are(a, b, left, right) => return true,
            SketchRelation::Horizontal { a, b: None } => {
                if let Some(id) = line_entity(a) {
                    horizontal.insert(id.clone());
                }
            }
            SketchRelation::Vertical { a, b: None } => {
                if let Some(id) = line_entity(a) {
                    vertical.insert(id.clone());
                }
            }
            SketchRelation::Perpendicular { a, b } => {
                if let (Some(a), Some(b)) = (line_entity(a), line_entity(b)) {
                    perpendicular
                        .entry(a)
                        .or_insert_with(BTreeSet::new)
                        .insert(b);
                    perpendicular
                        .entry(b)
                        .or_insert_with(BTreeSet::new)
                        .insert(a);
                }
            }
            _ => {}
        }
    }
    if horizontal.contains(left) && horizontal.contains(right) {
        return true;
    }
    if vertical.contains(left) && vertical.contains(right) {
        return true;
    }
    let is_fixed = |id: &SketchEntityId| map.0.get(id).is_some_and(|indices| indices.fixed);
    let turning = match (is_fixed(left), is_fixed(right)) {
        (true, false) => Some(right),
        (false, true) => Some(left),
        _ => None,
    };
    if turning.is_some_and(|line| direction_is_held(ir, index, sketch, map, line)) {
        return true;
    }
    let (Some(a), Some(b)) = (perpendicular.get(left), perpendicular.get(right)) else {
        return false;
    };
    a.intersection(b)
        .any(|&third| third != left && third != right)
}

fn unit_direction(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    let du = to[0] - from[0];
    let dv = to[1] - from[1];
    let len = du.hypot(dv);
    if !len.is_finite() || len == 0.0 {
        return None;
    }
    Some([du / len, dv / len])
}

fn line_line_distance(
    source: &SketchSource<'_>,
    lineage: &super::lower::Lineage,
    map: &SketchEntityMap,
    origin: usize,
    sketch: &SketchId,
    relation: &SketchRelation<Planar>,
) -> Result<Option<Vec<Value>>, CodecError> {
    let SketchRelation::Distance {
        a,
        b,
        along,
        doubled,
        sides: None,
        value,
    } = relation
    else {
        return Ok(None);
    };
    if !matches!(along, None | Some(DistanceAxis::Aligned)) || *doubled == Some(true) {
        return Ok(None);
    }
    let (
        Some(DistEnd::Line {
            index: first,
            a: from,
            b: to,
        }),
        Some(DistEnd::Line {
            index: second,
            a: other_from,
            b: other_to,
        }),
    ) = (
        dist_end(source.ir, map, origin, a),
        dist_end(source.ir, map, origin, b),
    )
    else {
        return Ok(None);
    };
    let (Some(left), Some(right)) = (line_entity(a), line_entity(b)) else {
        return Ok(None);
    };
    if first == second || left == right {
        return Err(refuse("distance has unsupported operands"));
    }
    let (Some(u1), Some(u2)) = (
        unit_direction(from, to),
        unit_direction(other_from, other_to),
    ) else {
        return Err(refuse("distance has unsupported operands"));
    };
    let sine = (u1[0] * u2[1] - u1[1] * u2[0]).abs();
    if !sine.is_finite() || sine > PARALLEL_LINE_SIN_TOLERANCE {
        return Err(refuse("distance has unsupported operands"));
    }
    let (number, binding) = scalar(
        source,
        lineage,
        value,
        cadmpeg_ir::scalar::Length::get,
        " mm",
    )?;
    let gaps = [
        line_to_center(other_from, other_to, from),
        line_to_center(other_from, other_to, to),
        line_to_center(from, to, other_from),
        line_to_center(from, to, other_to),
    ];
    let least = gaps.iter().flatten().copied().fold(f64::INFINITY, f64::min);
    let most = gaps.iter().flatten().copied().fold(0.0, f64::max);
    if most.max(number) <= DISTANCE_GAP_AGREEMENT_MM
        || !gap_matches(number, number.clamp(least, most.max(least)))
    {
        return Err(refuse("distance has unsupported operands"));
    }
    let start = map
        .0
        .get(left)
        .and_then(|entry| entry.start)
        .ok_or_else(|| refuse("distance has unsupported operands"))?;
    let mut distance =
        json!({"type": "point_line_distance", "p": start, "l": second, "value": number});
    if let Some(param) = binding {
        distance["param"] = json!(param);
    }
    let mut records = Vec::new();
    if !lines_already_parallel(source.ir, source.index(), sketch, map, left, right) {
        records.push(json!({"type": "parallel", "a": first, "b": second}));
    }
    records.push(distance);
    Ok(Some(records))
}

fn distance_record(
    source: &SketchSource<'_>,
    lineage: &super::lower::Lineage,
    map: &SketchEntityMap,
    origin: usize,
    ends: (&Operand<Planar>, &Operand<Planar>),
    along: Option<&DistanceAxis<Planar>>,
    measure: (bool, &Dimension<cadmpeg_ir::scalar::Length>),
) -> Result<(Value, Option<String>), CodecError> {
    let (a, b) = ends;
    let (doubled, value) = measure;
    let kind = match along {
        None | Some(DistanceAxis::Aligned) => "distance",
        Some(DistanceAxis::Horizontal) => "distance_x",
        Some(DistanceAxis::Vertical) => "distance_y",
        Some(DistanceAxis::Along(_)) => return Err(refuse("has an unsupported distance axis")),
    };
    let (number, binding) = scalar(
        source,
        lineage,
        value,
        cadmpeg_ir::scalar::Length::get,
        " mm",
    )?;
    let ((a, b), number) = if number < 0.0 && binding.is_none() {
        ((b, a), -number)
    } else {
        ((a, b), number)
    };
    let record = match (
        dist_end(source.ir, map, origin, a),
        dist_end(source.ir, map, origin, b),
    ) {
        (Some(DistEnd::Point { index: p, .. }), Some(DistEnd::Point { index: q, .. }))
            if !doubled =>
        {
            json!({"type": kind, "p": p, "q": q, "value": number})
        }
        (Some(DistEnd::Point { index: p, .. }), Some(DistEnd::Line { index: l, .. }))
        | (Some(DistEnd::Line { index: l, .. }), Some(DistEnd::Point { index: p, .. }))
            if kind == "distance" && !doubled =>
        {
            json!({"type": "point_line_distance", "p": p, "l": l, "value": number})
        }
        (Some(DistEnd::Point { index: p, .. }), Some(DistEnd::Line { index: l, .. }))
        | (Some(DistEnd::Line { index: l, .. }), Some(DistEnd::Point { index: p, .. }))
            if kind == "distance" && doubled =>
        {
            json!({"type": "linear_diameter", "p": p, "l": l, "value": number})
        }
        (
            Some(DistEnd::Point { index: p, at }),
            Some(DistEnd::Round {
                index: c,
                center,
                radius,
            }),
        )
        | (
            Some(DistEnd::Round {
                index: c,
                center,
                radius,
            }),
            Some(DistEnd::Point { index: p, at }),
        ) if kind == "distance" && !doubled => {
            let radial = (at[0] - center[0]).hypot(at[1] - center[1]);
            let (gap, inside) = circle_edge(radial, radius);
            if !gap_matches(number, gap)
                || gap_matches(number, radial)
                || gap <= DISTANCE_GAP_AGREEMENT_MM
            {
                return Err(refuse("distance does not match a circle edge gap"));
            }
            with_inside(
                json!({"type": "point_circle_distance", "p": p, "c": c, "value": number}),
                inside,
            )
        }
        (
            Some(DistEnd::Line {
                index: l,
                a: from,
                b: to,
            }),
            Some(DistEnd::Round {
                index: c,
                center,
                radius,
            }),
        )
        | (
            Some(DistEnd::Round {
                index: c,
                center,
                radius,
            }),
            Some(DistEnd::Line {
                index: l,
                a: from,
                b: to,
            }),
        ) if kind == "distance" && !doubled => {
            let Some(radial) = line_to_center(from, to, center) else {
                return Err(refuse("distance has unsupported operands"));
            };
            let (gap, inside) = circle_edge(radial, radius);
            if !gap_matches(number, gap)
                || gap_matches(number, radial)
                || gap <= DISTANCE_GAP_AGREEMENT_MM
            {
                return Err(refuse("distance does not match a circle edge gap"));
            }
            with_inside(
                json!({"type": "line_circle_distance", "l": l, "c": c, "value": number}),
                inside,
            )
        }
        (
            Some(DistEnd::Round {
                index: left,
                center: ca,
                radius: ra,
            }),
            Some(DistEnd::Round {
                index: right,
                center: cb,
                radius: rb,
            }),
        ) if kind == "distance" && !doubled => {
            if left == right {
                return Err(refuse("distance has unsupported operands"));
            }
            let radial = (ca[0] - cb[0]).hypot(ca[1] - cb[1]);
            let (circles, gap) = two_circles(radial, ra, rb);
            let near_tangency = gap <= DISTANCE_GAP_AGREEMENT_MM
                || (radial - (ra + rb)).abs() <= DISTANCE_GAP_AGREEMENT_MM
                || (radial - (ra - rb).abs()).abs() <= DISTANCE_GAP_AGREEMENT_MM;
            if !gap_matches(number, gap) || gap_matches(number, radial) || near_tangency {
                return Err(refuse("distance does not match a circle edge gap"));
            }
            let mut record =
                json!({"type": "circle_circle_distance", "a": left, "b": right, "value": number});
            if circles != "apart" {
                record["circles"] = json!(circles);
            }
            record
        }
        _ => return Err(refuse("distance has unsupported operands")),
    };
    Ok((record, binding))
}

/// The start-to-end direction of a saved line, from the sketch x axis, and the
/// index of its curve.
fn saved_direction(
    ir: &CadIr,
    map: &SketchEntityMap,
    origin: usize,
    operand: &Operand<Planar>,
) -> Option<(usize, f64)> {
    let DistEnd::Line { index, a, b } = dist_end(ir, map, origin, operand)? else {
        return None;
    };
    let [du, dv] = unit_direction(a, b)?;
    Some((index, dv.portable_atan2(du)))
}

/// The counterclockwise angle between two directions that an angle `value`
/// gives when it runs clockwise or goes to the reversed second direction.
fn sector_turn(value: f64, (clockwise, reversed): (bool, bool)) -> f64 {
    let swept = if clockwise { -value } else { value };
    swept + if reversed { PI } else { 0.0 }
}

/// Whether an angle `value` without a stated sector runs clockwise, and whether
/// it goes to the reversed second direction. `turn` is the saved
/// counterclockwise angle between the two directions.
fn saved_sector(turn: f64, value: f64) -> Option<(bool, bool)> {
    let mut nearest: Option<(f64, (bool, bool))> = None;
    for (clockwise, reversed) in [(false, false), (true, false), (false, true), (true, true)] {
        let off = (turn - sector_turn(value, (clockwise, reversed))).rem_euclid(TAU);
        let off = off.min(TAU - off);
        if nearest.is_none_or(|(least, _)| off < least - SECTOR_TIE_RAD) {
            nearest = Some((off, (clockwise, reversed)));
        }
    }
    nearest
        .filter(|(off, _)| *off <= SECTOR_AGREEMENT_RAD)
        .map(|(_, sector)| sector)
}

/// The `line_angle` of an angle without a stated sector between a sketch axis
/// and a line: the curve, the angle, and whether the angle is `value` itself.
/// `None` when neither operand is an axis.
fn unsectored_line_angle(
    ir: &CadIr,
    map: &SketchEntityMap,
    origin: usize,
    (a, b): (&Operand<Planar>, &Operand<Planar>),
    value: f64,
) -> Result<Option<(usize, f64, bool)>, CodecError> {
    let ((Operand::Frame(axis), line) | (line, Operand::Frame(axis))) = (a, b) else {
        return Ok(None);
    };
    let from = match axis {
        PrincipalEntity::XAxis => 0.0,
        PrincipalEntity::YAxis => FRAC_PI_2,
        _ => return Err(refuse("has an unsupported angle")),
    };
    let Some((index, direction)) = saved_direction(ir, map, origin, line) else {
        return Err(refuse("angle has unsupported operands"));
    };
    let Some((clockwise, reversed)) = saved_sector(direction - from, value) else {
        return Err(refuse("angle does not match the saved lines"));
    };
    if from == 0.0 && !clockwise && !reversed {
        return Ok(Some((index, value, true)));
    }
    let turn = sector_turn(value, (clockwise, reversed));
    Ok(Some((index, (from + turn).rem_euclid(TAU), false)))
}

/// `line_angle` is the stored start-to-end direction from the sketch x axis.
/// A directed angle runs counter-clockwise from the first operand to the
/// second. An axis in the first place adds its direction. An axis in the
/// second place subtracts the value from its direction.
fn axis_line_angle(
    map: &SketchEntityMap,
    a: &Operand<Planar>,
    b: &Operand<Planar>,
    sector: Option<&AngleSector>,
    value: f64,
) -> Option<(usize, f64, bool)> {
    let directed = matches!(
        sector,
        Some(AngleSector::Directed {
            second_reversed: false,
            clockwise: false,
        })
    );
    if !directed {
        return None;
    }
    let from_axis = match a {
        Operand::Frame(PrincipalEntity::XAxis) => Some((0.0, true)),
        Operand::Frame(PrincipalEntity::YAxis) => Some((FRAC_PI_2, false)),
        _ => None,
    };
    if let Some((offset, identity)) = from_axis {
        return Some((map.curve(b)?, value + offset, identity));
    }
    let offset = match b {
        Operand::Frame(PrincipalEntity::XAxis) => 0.0,
        Operand::Frame(PrincipalEntity::YAxis) => FRAC_PI_2,
        _ => return None,
    };
    Some((map.curve(a)?, offset - value, false))
}

/// The id of the point at `index` before the sketch gives its points their
/// last ids.
fn point_id(index: usize) -> String {
    if index == 0 {
        "origin".to_owned()
    } else {
        format!("p{}", index + 1)
    }
}

/// The id that a `SolidCraft` sketch gave `entity`.
fn native_entity(entity: &SketchEntity<Planar>) -> Option<&str> {
    super::lower::native_sketch_part(entity.id.as_str(), "sketch-entity")
}

/// The ids of the parts of one kind of a sketch. A part that a `SolidCraft`
/// sketch named keeps its id, and each other part gets the next free id.
struct PartIds {
    prefix: char,
    taken: BTreeSet<String>,
}

impl PartIds {
    fn new<'a>(prefix: char, native: impl Iterator<Item = &'a str>) -> Self {
        Self {
            prefix,
            taken: native.map(str::to_owned).collect(),
        }
    }

    /// The id of a part that no `SolidCraft` sketch named: `wanted`, or the
    /// next free id when a part has that id.
    fn mint(&mut self, wanted: String) -> String {
        if self.taken.insert(wanted.clone()) {
            return wanted;
        }
        let free = (1..=u64::MAX)
            .map(|number| format!("{}{number}", self.prefix))
            .find(|id| !self.taken.contains(id));
        let id = free.unwrap_or(wanted);
        self.taken.insert(id.clone());
        id
    }
}

fn push_named(constraints: &mut Vec<Value>, mut value: Value) {
    value["id"] = json!(format!("k{}", constraints.len() + 1));
    constraints.push(value);
}

#[derive(Default)]
struct SketchIndex {
    entities: BTreeMap<SketchId, Vec<usize>>,
    constraints: BTreeMap<SketchId, Vec<usize>>,
    text: std::cell::OnceCell<Result<TextReferences, CodecError>>,
}

pub(super) struct SketchSource<'a> {
    ir: &'a CadIr,
    index: std::cell::OnceCell<SketchIndex>,
}
impl<'a> SketchSource<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        Self {
            ir,
            index: std::cell::OnceCell::new(),
        }
    }
    fn index(&self) -> &SketchIndex {
        let ir = self.ir;
        self.index.get_or_init(|| {
            let mut index = SketchIndex::default();
            for (i, e) in ir.design.sketch_entities.iter().enumerate() {
                index.entities.entry(e.sketch.clone()).or_default().push(i);
            }
            for (i, c) in ir.design.sketch_constraints.iter().enumerate() {
                index
                    .constraints
                    .entry(c.sketch.clone())
                    .or_default()
                    .push(i);
            }
            index
        })
    }
}
fn scalar<T: Copy + serde::de::DeserializeOwned>(
    source: &SketchSource<'_>,
    lineage: &super::lower::Lineage,
    value: &Dimension<T>,
    get: impl Fn(T) -> f64,
    unit: &str,
) -> Result<(f64, Option<String>), CodecError> {
    let expression = super::expr::dimension(Some(value), &lineage.parameters, &get, unit)?;
    match value {
        Dimension::Literal(value) => Ok((get(*value), None)),
        Dimension::Parameter(_) => {
            let Some(value) = source.ir.dimension_value(value).ok().flatten() else {
                return Err(refuse("dimension has no cached value"));
            };
            Ok((get(value), Some(expression)))
        }
        Dimension::Negated(_) => Err(refuse(
            "has a negated dimension which needs a model parameter",
        )),
    }
}

fn constraint(
    source: &SketchSource<'_>,
    lineage: &super::lower::Lineage,
    map: &SketchEntityMap,
    origin: usize,
    relation: &SketchRelation<Planar>,
    native_options: &cadmpeg_ir::design::options::NativeOptions,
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
        SketchRelation::Midpoint { point: p, of } => {
            json!({"type":"midpoint","p":point(&Operand::Entity(p.clone()))?,"l":curve(of)?})
        }
        SketchRelation::Symmetric { a, b, about } => {
            json!({"type":"symmetric","p":point(a)?,"q":point(b)?,"l":curve(about)?})
        }
        SketchRelation::Distance { sides: Some(_), .. } => {
            return Err(refuse("has a distance to a stated side of a circle"));
        }
        SketchRelation::Distance {
            a,
            b,
            along,
            doubled,
            sides: None,
            value,
        } => {
            let (record, binding) = distance_record(
                source,
                lineage,
                map,
                origin,
                (a, b),
                along.as_ref(),
                (*doubled == Some(true), value),
            )?;
            param = binding;
            record
        }
        SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            sector,
            value,
        } => {
            let (number, binding) = scalar(
                source,
                lineage,
                value,
                cadmpeg_ir::scalar::Angle::get,
                " rad",
            )?;
            let from_axis = if sector.is_none() {
                unsectored_line_angle(source.ir, map, origin, (a, b), number)?
            } else {
                axis_line_angle(map, a, b, sector.as_ref(), number)
            };
            if let Some((line, angle, identity)) = from_axis {
                if !identity && binding.is_some() {
                    return Err(refuse("has a parameterized transformed axis angle"));
                }
                param = binding;
                json!({"type":"line_angle","l":line,"value":angle})
            } else if let (Operand::Entity(_), Operand::Entity(_)) = (a, b) {
                let (clockwise, second_reversed) = match sector {
                    Some(AngleSector::Directed {
                        second_reversed,
                        clockwise,
                    }) => (*clockwise, *second_reversed),
                    None => {
                        let direction = |line| saved_direction(source.ir, map, origin, line);
                        let (Some((_, first)), Some((_, second))) = (direction(a), direction(b))
                        else {
                            return Err(refuse("angle has unsupported operands"));
                        };
                        saved_sector(second - first, number)
                            .ok_or_else(|| refuse("angle does not match the saved lines"))?
                    }
                    Some(_) => return Err(refuse("has an unsupported angle")),
                };
                // The stored angle runs counter-clockwise from `a` to `b`, plus
                // a half turn when `flip` is set.
                let (from, to) = if clockwise { (b, a) } else { (a, b) };
                param = binding;
                let mut record =
                    json!({"type":"angle","a":curve(from)?,"b":curve(to)?,"value":number});
                if second_reversed {
                    record["flip"] = json!(true);
                }
                record
            } else {
                return Err(refuse("has an unsupported angle"));
            }
        }
        SketchRelation::Length { of, value } => {
            let [id] = of.as_slice() else {
                return Err(refuse("length has an unsupported curve"));
            };
            let Some(DistEnd::Line { index, .. }) =
                dist_end(source.ir, map, origin, &Operand::Entity(id.clone()))
            else {
                return Err(refuse("length has an unsupported curve"));
            };
            let (number, binding) = scalar(
                source,
                lineage,
                value,
                cadmpeg_ir::scalar::Length::get,
                " mm",
            )?;
            param = binding;
            json!({"type":"length","l":index,"value":number})
        }
        SketchRelation::Radial { of, measure, value } => {
            let kind = match measure {
                RadialMeasure::Radius => "radius",
                RadialMeasure::Diameter => "diameter",
                _ => return Err(refuse("has an unsupported radial measure")),
            };
            let (number, binding) = scalar(
                source,
                lineage,
                value,
                cadmpeg_ir::scalar::Length::get,
                " mm",
            )?;
            param = binding;
            json!({"type":kind,"c":curve(&Operand::Entity(of.clone()))?,"value":number})
        }
        SketchRelation::Native {
            kind,
            operands,
            values,
        } if matches!(
            kind.as_str(),
            "solidcraft:arc_length"
                | "solidcraft:angle"
                | "solidcraft:equal"
                | "solidcraft:length"
                | "solidcraft:midpoint"
        ) =>
        {
            use cadmpeg_ir::design::construction::ScalarDimension;
            use cadmpeg_ir::design::options::NativeOption;
            let op_type = &kind.as_str()["solidcraft:".len()..];
            let fields_key = cadmpeg_ir::codec_name!("solidcraft:operand_fields");
            let Some(field_list) = native_options
                .get(&fields_key)
                .and_then(NativeOption::literal_text)
            else {
                return Err(refuse(&format!(
                    "{op_type} is missing solidcraft:operand_fields"
                )));
            };
            let fields: Vec<_> = field_list.split(',').collect();
            if fields.len() != operands.len() {
                return Err(refuse(&format!(
                    "{op_type} operand field count does not match operands"
                )));
            }
            let mut out = serde_json::Map::new();
            out.insert("type".to_owned(), json!(op_type));
            for (field, operand) in fields.into_iter().zip(operands) {
                let index = if matches!(field, "p" | "q" | "center") {
                    point(operand)?
                } else {
                    curve(operand)?
                };
                out.insert(field.to_owned(), json!(index));
            }
            match values.as_slice() {
                [] => {}
                [ScalarDimension::Length(length)] => {
                    let (number, binding) = scalar(
                        source,
                        lineage,
                        length,
                        cadmpeg_ir::scalar::Length::get,
                        " mm",
                    )?;
                    param = binding;
                    out.insert("value".to_owned(), json!(number));
                }
                [ScalarDimension::Angle(angle)] => {
                    let (number, binding) = scalar(
                        source,
                        lineage,
                        angle,
                        cadmpeg_ir::scalar::Angle::get,
                        " rad",
                    )?;
                    param = binding;
                    out.insert("value".to_owned(), json!(number));
                }
                _ => {
                    return Err(refuse(&format!(
                        "{op_type} has unsupported values: {values:?}"
                    )));
                }
            }
            for (opt_key, opt_val) in native_options {
                if opt_key == &fields_key {
                    continue;
                }
                let Some(key) = opt_key.as_str().strip_prefix("solidcraft:") else {
                    continue;
                };
                let json_val = match opt_val {
                    NativeOption::Bool(Dimension::Literal(flag)) => json!(flag),
                    NativeOption::Integer(Dimension::Literal(n)) => json!(n),
                    NativeOption::Real(Dimension::Literal(n)) => json!(n.get()),
                    NativeOption::Text(Dimension::Literal(text)) => json!(text.as_str()),
                    NativeOption::Blank(blank) => json!(blank.as_str()),
                    _ => {
                        return Err(refuse(&format!(
                            "{op_type} option {key} cannot be serialized"
                        )));
                    }
                };
                out.insert(key.to_owned(), json_val);
            }
            Value::Object(out)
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

fn is_angle_without_sector(relation: &SketchRelation<Planar>) -> bool {
    matches!(
        relation,
        SketchRelation::Angle {
            between: AngleOperands::Between(_),
            sector: None,
            ..
        }
    )
}

/// Whether `relation` holds an entity to an axis of the sketch frame.
fn names_an_axis(relation: &SketchRelation<Planar>) -> bool {
    let axis = |operand: &Operand<Planar>| {
        matches!(
            operand,
            Operand::Frame(PrincipalEntity::XAxis | PrincipalEntity::YAxis)
        )
    };
    match relation {
        SketchRelation::Coincident { a, b }
        | SketchRelation::Parallel { a, b }
        | SketchRelation::Perpendicular { a, b }
        | SketchRelation::Collinear { a, b }
        | SketchRelation::Tangent { a, b, .. }
        | SketchRelation::Distance { a, b, .. }
        | SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            ..
        } => axis(a) || axis(b),
        SketchRelation::Symmetric { a, b, about } => axis(a) || axis(b) || axis(about),
        SketchRelation::Midpoint { of, .. } => axis(of),
        SketchRelation::Equal { members } => members.iter().any(axis),
        _ => false,
    }
}

/// Adds the records of a relation that is no offset and no pattern.
fn relation_records(
    source: &SketchSource<'_>,
    lineage: &super::lower::Lineage,
    map: &SketchEntityMap,
    origin: usize,
    sketch: &SketchId,
    entry: &SketchConstraint<Planar>,
    constraints: &mut Vec<Value>,
) -> Result<(), CodecError> {
    let relation = &entry.relation;
    let native_options = &entry.native_options;
    if let SketchRelation::Equal { members } = relation {
        if members.len() < 2 {
            return Err(refuse("equal constraint needs two curves"));
        }
        let mut members: Vec<_> = members.iter().collect();
        members.sort_by_key(|member| !map.is_fixed(member));
        for pair in members.windows(2) {
            let a = map
                .curve(pair[0])
                .ok_or_else(|| refuse("equal constraint has an unsupported curve"))?;
            let b = map
                .curve(pair[1])
                .ok_or_else(|| refuse("equal constraint has an unsupported curve"))?;
            constraints.push(
                json!({"id": format!("k{}", constraints.len() + 1), "type":"equal", "a":a, "b":b}),
            );
        }
        return Ok(());
    }
    if let SketchRelation::Tangent { a, b, contact } = relation {
        let left = map
            .curve(a)
            .ok_or_else(|| refuse("tangent constraint has an unsupported curve"))?;
        let right = map
            .curve(b)
            .ok_or_else(|| refuse("tangent constraint has an unsupported curve"))?;
        push_named(
            constraints,
            json!({"type": "tangent", "a": left, "b": right}),
        );
        match contact {
            None => {}
            Some(Contact::Via(point)) => {
                let index = map
                    .point(&Operand::Entity(point.clone()), origin)
                    .ok_or_else(|| refuse("tangent contact has an unsupported point"))?;
                for (curve, curve_index) in [(a, left), (b, right)] {
                    let Operand::Entity(id) = curve else {
                        return Err(refuse("tangent constraint has an unsupported curve"));
                    };
                    let already = map.0.get(id).is_some_and(|entry| {
                        entry.start == Some(index) || entry.end == Some(index)
                    });
                    if !already {
                        push_named(
                            constraints,
                            json!({"type": "point_on_curve", "p": index, "c": curve_index}),
                        );
                    }
                }
            }
            Some(Contact::Ends([p, q])) => {
                let first = map
                    .point(&Operand::Entity(p.clone()), origin)
                    .ok_or_else(|| refuse("tangent contact has an unsupported point"))?;
                let second = map
                    .point(&Operand::Entity(q.clone()), origin)
                    .ok_or_else(|| refuse("tangent contact has an unsupported point"))?;
                if first != second {
                    push_named(
                        constraints,
                        json!({"type": "coincident", "p": first, "q": second}),
                    );
                }
            }
        }
        return Ok(());
    }
    if let Some(records) = line_line_distance(source, lineage, map, origin, sketch, relation)? {
        for record in records {
            push_named(constraints, record);
        }
        return Ok(());
    }
    if let Some(value) = constraint(source, lineage, map, origin, relation, native_options)? {
        push_named(constraints, value);
    }
    Ok(())
}

use super::planes::FRAME_AGREEMENT as EMITTED_FRAME_AGREEMENT;

fn indexed_point(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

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

/// Makes the point `id` the control point `pole` of `spline`.
fn bind_pole(
    (id, spline, pole): (&SketchEntityId, &SketchEntityId, u32),
    points: &Points,
    claimed: &BTreeSet<usize>,
    entities: &mut SketchEntityMap,
    curves: &mut [Value],
) -> Result<(), CodecError> {
    let unmatched = || refuse("point role does not match its curve");
    let point = entities
        .0
        .get(id)
        .and_then(|held| held.point)
        .ok_or_else(unmatched)?;
    let target = entities
        .0
        .get_mut(spline)
        .ok_or_else(|| refuse("point role has a missing curve"))?;
    let controls = target
        .curve
        .and_then(|curve| curves[curve].get_mut("pts")?.as_array_mut())
        .ok_or_else(unmatched)?;
    let last = controls.len().checked_sub(1);
    let pole = usize::try_from(pole).map_err(|_| unmatched())?;
    let slot = controls.get_mut(pole).ok_or_else(unmatched)?;
    let stored = indexed_point(slot).ok_or_else(unmatched)?;
    if stored == point {
        return Ok(());
    }
    if claimed.contains(&stored) {
        return Err(refuse("two points hold one control point of a spline"));
    }
    if !points.agree(stored, points.0[point]) {
        return Err(unmatched());
    }
    *slot = json!(point);
    if pole == 0 {
        target.start = Some(point);
    }
    if Some(pole) == last {
        target.end = Some(point);
    }
    Ok(())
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

fn agrees(left: [f64; 3], right: [f64; 3]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() <= EMITTED_FRAME_AGREEMENT)
}

#[derive(Default)]
struct OmittedText<'a> {
    links: BTreeMap<&'a str, BTreeSet<&'a str>>,
    anchors: BTreeSet<&'a str>,
    whole_sketch: Option<Value>,
}

fn text_links(label: &SketchText<Planar>) -> BTreeSet<&str> {
    fn binding<T>(dimension: Option<&Dimension<T>>) -> Option<&str> {
        match dimension {
            Some(Dimension::Parameter(id) | Dimension::Negated(id)) => Some(id.as_str()),
            _ => None,
        }
    }
    let content = &label.text;
    let mut links = [
        binding(content.height.as_ref()),
        binding(content.width_factor.as_ref()),
        binding(content.angle.as_ref()),
        binding(content.tracking.as_ref()),
        binding(content.oblique.as_ref()),
        binding(content.filled.as_ref()),
    ]
    .into_iter()
    .flatten()
    .collect::<BTreeSet<_>>();
    match &label.layout {
        Some(TextLayout::Frame(frame)) => links.extend(frame.iter().map(SketchEntityId::as_str)),
        Some(TextLayout::Path { curve, .. }) => {
            links.insert(curve.as_str());
        }
        None => {}
    }
    links
}

#[derive(Default)]
struct TextReferences {
    ids: BTreeSet<String>,
    roles: BTreeMap<String, BTreeSet<String>>,
    targets: BTreeSet<String>,
}
impl TextReferences {
    /// Collects the ids that `value` holds outside its source settings, and
    /// the targets of its picks.
    fn collect(&mut self, value: &Value) {
        match value {
            Value::String(id) => {
                self.ids.insert(id.clone());
            }
            Value::Array(items) => items.iter().for_each(|item| self.collect(item)),
            Value::Object(fields) => {
                if let Some(target) = fields.get("target") {
                    self.targets.insert(target.to_string());
                }
                for (key, item) in fields {
                    if key != "source_settings" {
                        self.collect(item);
                    }
                }
            }
            _ => {}
        }
    }
    fn inspect(&mut self, value: impl serde::Serialize) -> Result<(), CodecError> {
        let record = cadmpeg_core::serde_erase::json::to_value(value)
            .map_err(|_| refuse("cannot check sketch text references"))?;
        self.collect(&record);
        Ok(())
    }
}
fn check_text_references<'a>(
    ir: &'a CadIr,
    id: &SketchId,
    text: &mut OmittedText<'a>,
    index: &SketchIndex,
) -> Result<(), CodecError> {
    for entity in index
        .entities
        .get(id)
        .into_iter()
        .flatten()
        .map(|&i| &ir.design.sketch_entities[i])
    {
        if let [role] = entity.roles.as_slice() {
            if role.role == DefiningRole::Anchor
                && matches!(
                    entity.definition,
                    EntityDefinition::Free(PlanarCurve::Point(_))
                )
            {
                if let Some(links) = text.links.get_mut(role.of.as_str()) {
                    text.anchors.insert(entity.id.as_str());
                    links.insert(entity.id.as_str());
                }
            }
        }
    }
    let refs = index
        .text
        .get_or_init(|| collect_references(ir))
        .as_ref()
        .map_err(|_| refuse("cannot check sketch text references"))?;
    for &id in text.links.keys().chain(&text.anchors) {
        if refs.ids.contains(id)
            || refs.roles.get(id).is_some_and(|owners| {
                owners
                    .iter()
                    .any(|owner| !text.anchors.contains(owner.as_str()))
            })
        {
            return Err(refuse(&format!("references sketch text {id}")));
        }
    }
    if text
        .whole_sketch
        .as_ref()
        .is_some_and(|pick| refs.targets.contains(&pick.to_string()))
    {
        return Err(refuse("whole-sketch pick includes omitted text"));
    }
    Ok(())
}
fn collect_references(ir: &CadIr) -> Result<TextReferences, CodecError> {
    let mut text = TextReferences::default();
    for entity in &ir.design.sketch_entities {
        string_values(&entity.roles, &mut |id| {
            let owners = text.roles.entry(id.to_owned()).or_default();
            owners.insert(entity.id.as_str().to_owned());
        })?;
        text.inspect(&entity.native_options)?;
        if let EntityDefinition::Defined { form, .. } = &entity.definition {
            match form.as_ref() {
                EntityForm::Text(label) => text.inspect(&label.layout)?,
                _ => text.inspect(form)?,
            }
        }
    }
    for entry in &ir.design.sketch_constraints {
        text.inspect((&entry.relation, &entry.native_options))?;
    }
    for entry in &ir.design.spatial_sketch_constraints {
        text.inspect((&entry.relation, &entry.native_options))?;
    }
    for entity in &ir.design.spatial_sketch_entities {
        text.inspect(&entity.native_options)?;
        if let EntityDefinition::Defined { form, .. } = &entity.definition {
            text.inspect(form)?;
        }
    }
    for sketch in &ir.design.sketches {
        text.inspect((&sketch.plane, &sketch.loops, &sketch.native_options))?;
    }
    for sketch in &ir.design.spatial_sketches {
        text.inspect(&sketch.native_options)?;
    }
    for parameter in &ir.design.parameters {
        text.inspect(parameter)?;
    }
    for program in &ir.design.programs {
        text.inspect(program)?;
    }
    for config in &ir.design.configurations {
        text.inspect(config)?;
    }
    for arrangement in &ir.design.arrangements {
        text.inspect(arrangement)?;
    }
    for feature in &ir.design.features {
        text.inspect((&feature.definition, &feature.placement))?;
    }
    for publication in &ir.design.publications {
        text.inspect(&publication.target)?;
    }
    Ok(text)
}

/// The role of the input that the plane of a sketch lies on.
const ON_REFERENCE: InputRole = InputRole {
    subject: Subject::Whole,
    relation: Relation::Coincident,
};

/// Whether `input` places the plane of a sketch, and does not only turn or move
/// it. An input without a stated role places it.
fn places_sketch(input: &ConstructionInput) -> bool {
    input.role.as_ref().is_none_or(|role| *role == ON_REFERENCE)
}

fn principal_plane(
    plane: &cadmpeg_ir::design::construction::Construction<
        cadmpeg_ir::design::construction::kinds::Frame,
    >,
) -> Option<PrincipalEntity> {
    if !plane.after.is_empty() || plane.solution.is_some() || plane.mode.is_some() {
        return None;
    }
    let [input] = plane.inputs.as_slice() else {
        return None;
    };
    if input.role != Some(ON_REFERENCE) || input.value.is_some() || input.reversed == Some(true) {
        return None;
    }
    match input.principal()? {
        (entity, None) => Some(entity),
        (_, Some(_)) => None,
    }
}

/// The plane that `plane` states at a distance from an origin plane, where
/// the stored frame of the sketch is the frame of that plane.
fn origin_offset_plane(
    ir: &CadIr,
    plane: &cadmpeg_ir::design::construction::Construction<
        cadmpeg_ir::design::construction::kinds::Frame,
    >,
    lineage: &super::lower::Lineage,
) -> Option<Value> {
    use cadmpeg_ir::design::construction::ScalarDimension;
    if !plane.after.is_empty() || plane.solution.is_some() || plane.mode.is_some() {
        return None;
    }
    let [input] = plane.inputs.as_slice() else {
        return None;
    };
    let offset = InputRole {
        subject: Subject::Whole,
        relation: Relation::Offset,
    };
    if input.role != Some(offset) || input.reversed == Some(true) {
        return None;
    }
    let Some(ScalarDimension::Length(length)) = &input.value else {
        return None;
    };
    let (entity, None) = input.principal()? else {
        return None;
    };
    let base = super::planes::origin_plane(entity).ok()?;
    let get = cadmpeg_ir::scalar::Length::get;
    let distance = super::expr::dimension(Some(length), &lineage.parameters, get, " mm").ok()?;
    let signed = ir.dimension_value(length).ok().flatten().map(get)?;
    let mut frame = base.frame;
    for (at, normal) in frame.origin.iter_mut().zip(frame.normal) {
        *at += normal * signed;
    }
    has_frame(&frame, plane.resolved.as_ref()?)
        .then(|| json!({"type": "offset", "base": base.plane, "distance": distance}))
}

/// The origin plane of [`principal_plane`], with its frame.
fn principal_origin_plane(
    plane: &cadmpeg_ir::design::construction::Construction<
        cadmpeg_ir::design::construction::kinds::Frame,
    >,
) -> Option<super::planes::LoweredPlane> {
    super::planes::origin_plane(principal_plane(plane)?).ok()
}

/// The plane of a sketch with the frame `frame` on the datum plane `datum`,
/// whose axes are not those of the sketch. `distance` is that of the datum from
/// an origin plane.
fn placed_plane(
    datum: &super::lower::PlaneFrame,
    distance: &str,
    frame: &FrameValue,
) -> Option<Value> {
    let origin = frame.origin.get();
    let origin = [origin.x, origin.y, origin.z];
    let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis].map(|axis| {
        let axis = Vector3::from(axis);
        [axis.x, axis.y, axis.z]
    });
    let along = (0..3).find(|&axis| datum.normal[axis] == 1.0)?;
    let mut on_datum = origin;
    on_datum[along] = datum.origin[along];
    let normal = datum.normal.map(|n| n * z[along].signum());
    (agrees(on_datum, origin) && agrees(normal, z)).then(|| {
        let mut stated = origin.map(|coordinate| format!("{coordinate} mm"));
        distance.clone_into(&mut stated[along]);
        json!({"type": "placed", "origin": stated, "x_dir": x, "y_dir": y})
    })
}

pub(super) fn sketch_plane_frame(
    plane: &cadmpeg_ir::design::construction::Construction<
        cadmpeg_ir::design::construction::kinds::Frame,
    >,
) -> Option<([f64; 3], [f64; 3])> {
    if let Some(frame) = &plane.resolved {
        let origin = frame.origin.get();
        let normal = cadmpeg_ir::math::Vector3::from(frame.z_axis);
        return Some((
            [origin.x, origin.y, origin.z],
            [normal.x, normal.y, normal.z],
        ));
    }
    let origin = principal_origin_plane(plane)?.frame;
    Some((origin.origin, origin.normal))
}

/// Whether the sketch frame `frame` is that of the live plane `live`. A sketch
/// on a live plane takes its axes from the plane.
fn has_frame(live: &super::lower::PlaneFrame, frame: &FrameValue) -> bool {
    live.agrees(
        &super::lower::PlaneFrame::from(frame),
        EMITTED_FRAME_AGREEMENT,
    )
}

pub(super) fn record(
    source: &SketchSource<'_>,
    id: &SketchId,
    feature_id: u64,
    name: &str,
    suppressed: bool,
    non_root_component: bool,
    lineage: &super::lower::Lineage,
) -> Result<(Value, SketchEntityMap), CodecError> {
    let ir = source.ir;
    let index = source.index();
    let members = index
        .entities
        .get(id)
        .into_iter()
        .flatten()
        .map(|&i| (i, &ir.design.sketch_entities[i]));
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|s| &s.id == id)
        .ok_or_else(|| refuse("is missing"))?;
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return Err(refuse("has no plane"));
    };
    let mut plane_ref = principal_origin_plane(plane)
        .filter(|origin| {
            let resolved = plane.resolved.as_ref();
            resolved.is_none_or(|frame| has_frame(&origin.frame, frame))
        })
        .map(|origin| origin.plane)
        .or_else(|| origin_offset_plane(ir, plane, lineage));
    if let Some(frame) = plane.resolved.as_ref() {
        let mut severed = None;
        for input in &plane.inputs {
            if plane_ref.is_some() {
                break;
            }
            let Some(InputReference::Picks(selection)) = &input.reference else {
                continue;
            };
            let Picks::Named(picks) = &selection.picks else {
                continue;
            };
            let [pick] = picks.as_slice() else {
                continue;
            };
            match &pick.target {
                PickTarget::Datum { feature, part } => {
                    let datum = lineage.datum_plane_frames.get(feature);
                    let datum = datum.filter(|_| places_sketch(input) && part.is_none());
                    plane_ref = match (datum, lineage.datum_planes.get(feature)) {
                        (Some(datum), Some(target)) if has_frame(datum, frame) => {
                            Some(json!({"type": "construction", "feature": target}))
                        }
                        (Some(datum), _) => lineage
                            .datum_offsets
                            .get(feature)
                            .and_then(|distance| placed_plane(datum, distance, frame)),
                        _ => None,
                    };
                    severed.get_or_insert_with(|| format!("plane {feature}"));
                }
                PickTarget::Entity(_) if places_sketch(input) => {
                    if non_root_component {
                        return Err(refuse(
                            "cannot attach a sketch to a face in a non-root component",
                        ));
                    }
                    let face = super::references::resolve_face(ir, lineage, pick, Some(frame))?;
                    plane_ref = Some(super::references::face_plane_ref(&face, frame)?);
                }
                PickTarget::Entity(_) => {
                    severed.get_or_insert_with(|| "face or edge that orients it".to_owned());
                }
                _ => {
                    severed.get_or_insert_with(|| "reference that it states".to_owned());
                }
            }
        }
        if let Some(severed) = severed.filter(|_| plane_ref.is_none()) {
            lineage.losses.borrow_mut().push(
                crate::loss::SolidcraftLossCode::WriterSketchPlaneBaked.note(format!(
                    "sketch {id} keeps its stored plane; the link to the {severed} is not written"
                )),
            );
        }
    } else if plane_ref.is_none() {
        return Err(refuse("has an unresolved plane"));
    }
    let is_point = |entity: &SketchEntity<Planar>| {
        matches!(held::written_curve(entity), Some(PlanarCurve::Point(_)))
    };
    let mut native_curves = BTreeSet::new();
    let mut curve_ids = PartIds::new(
        'c',
        (members.clone())
            .filter(|(_, entity)| !is_point(entity))
            .filter_map(|(_, entity)| native_entity(entity)),
    );
    let mut points = Points(vec![[0.0, 0.0]]);
    let mut curves = Vec::new();
    let mut entities = SketchEntityMap::default();
    let mut text = OmittedText::default();
    let mut derived = held::Derived::default();
    for (source, entity) in members.clone() {
        let geometry = match &entity.definition {
            EntityDefinition::Free(geometry) => geometry,
            EntityDefinition::Defined { form, solved } => {
                if let (EntityForm::Text(label), None, []) =
                    (form.as_ref(), solved, entity.roles.as_slice())
                {
                    text.links.insert(entity.id.as_str(), text_links(label));
                    if entity.construction != Some(true) {
                        text.whole_sketch = Some(json!(PickTarget::Sketch(id.clone())));
                    }
                    continue;
                }
                let Some((derivation, geometry)) = held::derivation(entity) else {
                    return Err(refuse(&format!(
                        "cannot preserve defined entity {} in sketch {id}",
                        entity.id
                    )));
                };
                derived.add(&entity.id, derivation);
                geometry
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
        let curve_id = match native_entity(entity).filter(|id| native_curves.insert(*id)) {
            Some(id) => id.to_owned(),
            None => curve_ids.mint(format!("c{}", curve_index + 1)),
        };
        let mut start = index("a");
        let mut end = index("b");
        if let Some((spline_start, spline_end)) = spline_terminals(&item) {
            start = spline_start;
            end = spline_end;
        }
        let indices = EntityIndices {
            source,
            curve: Some(curve_index),
            curve_id: Some(curve_id.clone()),
            point: None,
            start,
            end,
            center: index("c"),
            fixed: false,
        };
        item["id"] = json!(indices.curve_id);
        entities.0.insert(entity.id.clone(), indices);
        item["construction"] =
            json!(entity.construction.unwrap_or(false) || item["infinite"] == true);
        item["centerline"] = json!(entity.centerline.unwrap_or(false));
        if derived.holds(&entity.id) {
            item["fixed"] = json!(true);
        }
        curves.push(item);
    }
    if !text.links.is_empty() {
        check_text_references(ir, id, &mut text, index)?;
    }
    let mut claimed = BTreeSet::new();
    let mut poles = Vec::new();
    for (source, entity) in members.clone() {
        let Some(PlanarCurve::Point(position_value)) = held::written_curve(entity) else {
            continue;
        };
        if text.anchors.contains(entity.id.as_str()) {
            continue;
        }
        let coords = position(*position_value);
        let mut role_indices = Vec::new();
        for role in &entity.roles {
            if let DefiningRole::Pole(pole) = role.role {
                poles.push((&entity.id, &role.of, pole));
                continue;
            }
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
            if !points.agree(index, coords) {
                return Err(refuse("point role does not match its curve"));
            }
            role_indices.push((role.of.clone(), field, index));
        }
        let point = role_indices
            .first()
            .map(|(_, _, i)| *i)
            .filter(|i| !claimed.contains(i))
            .unwrap_or_else(|| points.push(coords));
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
                source,
                point: Some(point),
                ..EntityIndices::default()
            },
        );
    }
    for role in poles {
        bind_pole(role, &points, &claimed, &mut entities, &mut curves)?;
    }
    points.drop_unused(&mut entities, &mut curves);
    let origin_index = 0;
    let mut fixed_points = BTreeSet::new();
    let mut offsets = Vec::new();
    let mut outputs = BTreeMap::new();
    let mut relations = Vec::new();
    let mut redundant = held::Redundant::default();
    for (index, entry) in index
        .constraints
        .get(id)
        .into_iter()
        .flatten()
        .map(|&i| &ir.design.sketch_constraints[i])
        .enumerate()
    {
        match &entry.active {
            Some(Dimension::Literal(false)) => {
                lineage.losses.borrow_mut().push(
                    crate::loss::SolidcraftLossCode::WriterSketchRelationOmitted.note(format!(
                        "The writer omits inactive constraint {} in sketch {id}.",
                        entry.id
                    )),
                );
                continue;
            }
            None | Some(Dimension::Literal(true)) => {}
            _ => return Err(refuse("has parameterized constraint activity")),
        }
        match &entry.relation {
            SketchRelation::Fixed { of } => {
                if let Some(curve) = entities.curve(of) {
                    curves[curve]["fixed"] = json!(true);
                    continue;
                }
                if let Some(point) = entities.point(of, origin_index) {
                    fixed_points.insert(point);
                }
            }
            SketchRelation::Offset(offset) if derived.holds_all(offset.pairs.iter().flatten()) => {
                redundant.omitted.push(entry.id.to_string());
                continue;
            }
            SketchRelation::Pattern(pattern)
                if derived.holds_all(
                    pattern
                        .seeds
                        .iter()
                        .chain(pattern.instances.iter().flat_map(|copy| &copy.entities)),
                ) =>
            {
                redundant.omitted.push(entry.id.to_string());
                continue;
            }
            SketchRelation::Offset(offset) => {
                if offset
                    .pairs
                    .iter()
                    .any(|[_, out]| outputs.insert(out, Driver::Offset(offsets.len())).is_some())
                {
                    return Err(refuse("offset output has more than one driver"));
                }
                offsets.push(offset);
                continue;
            }
            SketchRelation::Pattern(pattern) => {
                for (instance, copy) in pattern.instances.iter().enumerate() {
                    let driver = Driver::Copy(index, instance);
                    if copy
                        .entities
                        .iter()
                        .any(|out| outputs.insert(out, driver).is_some())
                    {
                        return Err(refuse("pattern output has more than one driver"));
                    }
                }
            }
            _ => {}
        }
        relations.push(entry);
    }
    fixed_points.extend(derived.points(&entities, &curves));
    if !outputs.is_empty() {
        check_output_points(&outputs, &entities, &curves, &fixed_points)?;
    }
    let ends = free_ends(&entities, &outputs, &curves, &points.0);
    snap_line_ends_onto_rounds(&mut points.0, &curves, &fixed_points);
    let mut constraints = Vec::new();
    let mut welds: Vec<usize> = (0..points.0.len()).collect();
    let offsets = offset::lower_all(
        &Construct {
            source,
            lineage,
            map: &entities,
            curves: &curves,
            points: &points.0,
        },
        &offsets,
        &outputs,
        &mut welds,
        &mut constraints,
    )?;
    let copied: Vec<_> = relations
        .iter()
        .filter_map(|entry| match &entry.relation {
            SketchRelation::Pattern(pattern) => Some(pattern.as_ref()),
            _ => None,
        })
        .collect();
    pattern::join_copies(&copied, &entities, &points.0, &mut welds);
    points.weld(welds, &mut entities, &mut curves);
    let held_points = derived.points(&entities, &curves);
    let fixed = (!derived.is_empty()).then(|| {
        let mut stated = held_points.clone();
        stated.extend(relations.iter().filter_map(|entry| match &entry.relation {
            SketchRelation::Fixed { of } => entities.point(of, origin_index),
            _ => None,
        }));
        held::Fixed::of(stated, &curves)
    });
    if let Some(fixed) = &fixed {
        for indices in entities.0.values_mut() {
            indices.fixed = fixed.holds(indices);
        }
    }
    let mut patterns = Vec::new();
    let mut native_constraints = BTreeMap::new();
    for entry in relations {
        let relation = &entry.relation;
        if let SketchRelation::Pattern(pattern) = relation {
            let ctx = Construct {
                source,
                lineage,
                map: &entities,
                curves: &curves,
                points: &points.0,
            };
            patterns.push(pattern::lower(&ctx, pattern, &mut constraints)?);
            continue;
        }
        let marked = match relation {
            SketchRelation::Fixed { of } => entities.point(of, origin_index),
            _ => None,
        };
        if marked.is_some_and(|point| held_points.contains(&point)) {
            continue;
        }
        let written = constraints.len();
        match relation_records(
            source,
            lineage,
            &entities,
            origin_index,
            id,
            entry,
            &mut constraints,
        ) {
            Ok(()) => {
                if let Some(fixed) = fixed.as_ref().filter(|_| marked.is_none()) {
                    redundant.settle(fixed, entry.id.as_str(), written, &mut constraints);
                }
                let native =
                    super::lower::native_sketch_part(entry.id.as_str(), "sketch-constraint");
                if let Some(id) = native.filter(|_| constraints.len() > written) {
                    native_constraints.insert(written, id);
                }
            }
            Err(CodecError::NotImplemented(_))
                if fixed.is_some() && held::names_only_fixed(relation, &entities) =>
            {
                constraints.truncate(written);
                redundant.omitted.push(entry.id.to_string());
            }
            Err(CodecError::NotImplemented(reason))
                if names_an_axis(relation) || is_angle_without_sector(relation) =>
            {
                constraints.truncate(written);
                let what = if names_an_axis(relation) {
                    "a relation to a sketch axis"
                } else {
                    "an angle without a sector"
                };
                lineage.losses.borrow_mut().push(
                    crate::loss::SolidcraftLossCode::WriterSketchRelationOmitted
                        .note(format!("The writer omits {what} in sketch {id}. {reason}.")),
                );
            }
            Err(error) => return Err(error),
        }
    }
    let assumed = assume_joints(
        &ends,
        &entities,
        points.0.len(),
        &fixed.unwrap_or_default().points,
        &mut constraints,
    );
    if assumed > 0 {
        lineage.losses.borrow_mut().push(
            crate::loss::SolidcraftLossCode::WriterSketchJointAssumed.note(format!(
                "The writer joins curve ends of sketch {id} that lie at one place and that the source does not join ({assumed} in all)."
            )),
        );
    }
    let mut native_points = BTreeMap::new();
    for (_, entity) in members.clone() {
        let point = entities.0.get(&entity.id).and_then(|indices| indices.point);
        if let (Some(point), Some(id)) = (point.filter(|point| *point != 0), native_entity(entity))
        {
            native_points.entry(point).or_insert(id);
        }
    }
    let mut stated_points = BTreeSet::new();
    native_points.retain(|_, id| stated_points.insert(*id));
    let mut point_ids = PartIds::new('p', stated_points.into_iter());
    let mut renamed = BTreeMap::new();
    let points: Vec<_> = points
        .0
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == 0 {
                return json!({"id": "origin", "pos": p, "fixed": true});
            }
            let id = match native_points.get(&i) {
                Some(id) => (*id).to_owned(),
                None => point_ids.mint(point_id(i)),
            };
            renamed.insert(point_id(i), id.clone());
            if held_points.contains(&i) {
                json!({"id": id, "pos": p, "fixed": true})
            } else {
                json!({"id": id, "pos": p})
            }
        })
        .collect();
    let mut stated_constraints = BTreeSet::new();
    native_constraints.retain(|_, id| stated_constraints.insert(*id));
    let mut constraint_ids = PartIds::new('k', stated_constraints.into_iter());
    for (place, record) in constraints.iter_mut().enumerate() {
        let id = match native_constraints.get(&place) {
            Some(id) => (*id).to_owned(),
            None => constraint_ids.mint(format!("k{}", place + 1)),
        };
        if let Some(Value::String(old)) = record.get("id") {
            renamed.insert(old.clone(), id.clone());
        }
        record["id"] = json!(id);
    }
    let rename = |value: &mut Value| {
        if let Some(new) = value.as_str().and_then(|old| renamed.get(old)) {
            *value = json!(new);
        }
    };
    for pattern in &mut patterns {
        if let Some(center) = pattern.pointer_mut("/kind/center") {
            rename(center);
        }
        let instances = pattern.get_mut("instances").and_then(Value::as_array_mut);
        for instance in instances.into_iter().flatten() {
            let pairs = instance.get_mut("points").and_then(Value::as_array_mut);
            for pair in pairs.into_iter().flatten() {
                pair.as_array_mut().into_iter().flatten().for_each(rename);
            }
            let ids = instance
                .get_mut("constraints")
                .and_then(Value::as_array_mut);
            ids.into_iter().flatten().for_each(rename);
        }
    }
    let plane_ref = match plane_ref {
        Some(plane_ref) => plane_ref,
        None => {
            let frame = plane
                .resolved
                .as_ref()
                .ok_or_else(|| refuse("has an unresolved plane"))?;
            let origin = frame.origin.get();
            let x = cadmpeg_ir::math::Vector3::from(frame.x_axis);
            let y = cadmpeg_ir::math::Vector3::from(frame.y_axis);
            json!({"type": "custom", "plane": {"origin": [origin.x, origin.y, origin.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}})
        }
    };
    let mut data = json!({"points": points, "curves": curves, "constraints": constraints});
    if !offsets.is_empty() {
        data["offsets"] = Value::Array(offsets);
    }
    if !patterns.is_empty() {
        data["patterns"] = Value::Array(patterns);
    }
    for (entity, links) in text.links {
        let mut message =
            format!("The writer omits unreferenced sketch text {entity} in sketch {id}.");
        if !links.is_empty() {
            message.push_str(" This removes its links to ");
            message.push_str(&links.into_iter().collect::<Vec<_>>().join(", "));
            message.push('.');
        }
        lineage
            .losses
            .borrow_mut()
            .push(crate::loss::SolidcraftLossCode::WriterSketchTextOmitted.note(message));
    }
    let mut losses = lineage.losses.borrow_mut();
    losses.extend(derived.note(id));
    losses.extend(redundant.notes(id));
    drop(losses);
    Ok((
        json!({"id": feature_id, "name": name, "suppressed": suppressed, "type": "sketch", "plane": plane_ref, "sketch": data}),
        entities,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ops::sketch::SketchLoop;

    fn corner() -> CadIr {
        use cadmpeg_test_support::design::line;
        line_sketch(vec![
            line([0.0, 0.0], [1.0, 0.0]),
            line([1.0, 0.0], [1.0, 1.0]),
        ])
    }

    #[test]
    fn curve_ends_at_one_place_are_tied_points_unless_a_point_joins_them() {
        use cadmpeg_test_support::design;
        let mut ir = corner();
        let apart = write_sketch(&ir, "Sketch").unwrap();
        let curves = &apart["sketch"]["curves"];
        assert_ne!(curves[0]["b"], curves[1]["a"]);
        for (curve, field) in [(0, "b"), (1, "a")] {
            let at = point_xy(&apart, point_index(&curves[curve][field]));
            assert_eq!(at, [1.0, 0.0]);
        }
        let tie = &apart["sketch"]["constraints"];
        assert_eq!(tie.as_array().unwrap().len(), 1);
        assert_eq!(tie[0]["type"], "coincident");
        assert_eq!(
            [&tie[0]["p"], &tie[0]["q"]],
            [&curves[0]["b"], &curves[1]["a"]]
        );
        design::push_defining_point(
            &mut ir,
            "Sketch",
            "joint",
            [1.0, 0.0],
            &[
                ("Sketch-0", DefiningRole::End),
                ("Sketch-1", DefiningRole::Start),
            ],
        );
        let joined = write_sketch(&ir, "Sketch").unwrap();
        let curves = &joined["sketch"]["curves"];
        assert_eq!(curves[0]["b"], curves[1]["a"]);
        assert_eq!(joined["sketch"]["points"].as_array().unwrap().len(), 4);
        assert_eq!(joined["sketch"]["constraints"], json!([]));
    }

    #[test]
    fn equal_poles_of_one_spline_are_one_point() {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::math::Point2;
        let spline = PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            vec![
                Point2 { u: 0.0, v: 0.0 },
                Point2 { u: 1.0, v: 1.0 },
                Point2 { u: 1.0, v: -1.0 },
                Point2 { u: -0.0, v: 0.0 },
            ],
            None,
            false,
        )
        .unwrap();
        let mut points = Points::default();
        let record = curve(&PlanarCurve::Nurbs(spline), &mut points).unwrap();
        assert_eq!(record["pts"], json!([0, 1, 2, 0]));
    }

    type PolygonPoint<'a> = (&'a str, [f64; 2], &'a [(&'a str, DefiningRole)]);

    /// A spline of four poles and the first two lines of its control polygon.
    fn control_polygon(points: &[PolygonPoint<'_>]) -> CadIr {
        control_polygon_to([4.0, 0.0], points)
    }

    fn control_polygon_to(last: [f64; 2], points: &[PolygonPoint<'_>]) -> CadIr {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
        use cadmpeg_ir::scalar::UnitVector3;
        use cadmpeg_test_support::design;
        let spline = PcurveNurbs::from_lanes(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 2.0),
                Point2::new(3.0, 2.0),
                Point2::new(last[0], last[1]),
            ],
            None,
            false,
        )
        .unwrap();
        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            vec![
                PlanarCurve::Nurbs(spline),
                design::line([0.0, 0.0], [1.0, 2.0]),
                design::line([1.0, 2.0], [3.0, 2.0]),
            ],
        );
        for (key, at, roles) in points {
            design::push_defining_point(&mut ir, "Sketch", key, *at, roles);
        }
        ir
    }

    #[test]
    fn a_point_with_a_pole_role_is_the_control_point_of_the_spline() {
        let ir = control_polygon(&[
            (
                "p0",
                [0.0, 0.0],
                &[
                    ("Sketch-0", DefiningRole::Start),
                    ("Sketch-0", DefiningRole::Pole(0)),
                    ("Sketch-1", DefiningRole::Start),
                ],
            ),
            (
                "p1",
                [1.0, 2.0],
                &[
                    ("Sketch-0", DefiningRole::Pole(1)),
                    ("Sketch-1", DefiningRole::End),
                    ("Sketch-2", DefiningRole::Start),
                ],
            ),
            ("p3", [4.0, 0.0], &[("Sketch-0", DefiningRole::Pole(3))]),
        ]);
        let sketch = &write_sketch(&ir, "Sketch").unwrap()["sketch"];
        let curves = &sketch["curves"];
        assert_eq!(curves[0]["pts"][0], curves[1]["a"]);
        assert_eq!(curves[0]["pts"][1], curves[1]["b"]);
        assert_eq!(curves[0]["pts"][1], curves[2]["a"]);
        assert_ne!(curves[0]["pts"][2], curves[2]["b"]);
        // The origin, the four poles and the free end of the second line.
        assert_eq!(sketch["points"].as_array().unwrap().len(), 6);
        assert_eq!(sketch["constraints"], json!([]));
    }

    #[test]
    fn a_point_with_only_the_pole_role_of_an_end_is_the_end_of_the_spline() {
        let ends: [&[_]; 2] = [
            &[("Sketch-0", DefiningRole::Pole(0))],
            &[("Sketch-0", DefiningRole::Pole(3))],
        ];
        let ir = control_polygon(&[("p0", [0.0, 0.0], ends[0]), ("p3", [4.0, 0.0], ends[1])]);
        let (value, entities) = lowered(&ir, &super::super::lower::Lineage::default()).unwrap();
        let held = |key: &str| &entities.0[&cadmpeg_test_support::design::entity_id(key)];
        let spline = held("Sketch-0");
        let pts = &value["sketch"]["curves"][0]["pts"];
        assert!(spline.start.is_some() && spline.end.is_some());
        assert_eq!(spline.start, held("p0").point);
        assert_eq!(spline.end, held("p3").point);
        assert_eq!(json!(spline.start), pts[0]);
        assert_eq!(json!(spline.end), pts[3]);
    }

    #[test]
    fn one_point_is_the_first_and_the_last_control_point_of_a_closed_spline() {
        let ir = control_polygon_to(
            [0.0, 0.0],
            &[(
                "p0",
                [0.0, 0.0],
                &[
                    ("Sketch-0", DefiningRole::Pole(0)),
                    ("Sketch-0", DefiningRole::Pole(3)),
                    ("Sketch-1", DefiningRole::Start),
                ],
            )],
        );
        let sketch = &write_sketch(&ir, "Sketch").unwrap()["sketch"];
        let curves = &sketch["curves"];
        assert_eq!(curves[0]["pts"][0], curves[1]["a"]);
        assert_eq!(curves[0]["pts"][3], curves[1]["a"]);
    }

    #[test]
    fn two_points_at_one_pole_are_refused() {
        let end: PolygonPoint<'_> = ("end", [0.0, 0.0], &[("Sketch-0", DefiningRole::Start)]);
        let pole: PolygonPoint<'_> = (
            "pole",
            [0.0, 0.0],
            &[
                ("Sketch-0", DefiningRole::Pole(0)),
                ("Sketch-1", DefiningRole::Start),
            ],
        );
        for points in [[end, pole], [pole, end]] {
            assert!(matches!(
                write_sketch(&control_polygon(&points), "Sketch"),
                Err(CodecError::NotImplemented(_))
            ));
        }
    }

    #[test]
    fn a_pole_role_that_does_not_match_its_curve_is_refused() {
        for (at, of, pole) in [
            ([1.0, 2.1], "Sketch-0", 1),
            ([4.0, 0.0], "Sketch-0", 4),
            ([1.0, 2.0], "Sketch-1", 1),
            ([1.0, 2.0], "Sketch-3", 1),
        ] {
            let ir = control_polygon(&[("p", at, &[(of, DefiningRole::Pole(pole))])]);
            assert!(
                matches!(
                    write_sketch(&ir, "Sketch"),
                    Err(CodecError::NotImplemented(_))
                ),
                "{of} {pole}"
            );
        }
    }

    fn write_sketch(ir: &CadIr, key: &str) -> Result<Value, CodecError> {
        Ok(record(
            &SketchSource::new(ir),
            &cadmpeg_test_support::design::sketch_id(key),
            1,
            key,
            false,
            false,
            &super::super::lower::Lineage::default(),
        )?
        .0)
    }

    fn lowered(
        ir: &CadIr,
        lineage: &super::super::lower::Lineage,
    ) -> Result<(Value, SketchEntityMap), CodecError> {
        let id = cadmpeg_test_support::design::sketch_id("Sketch");
        record(
            &SketchSource::new(ir),
            &id,
            1,
            "Sketch",
            false,
            false,
            lineage,
        )
    }

    #[test]
    fn curve_ends_that_the_region_search_joins_are_tied() {
        use cadmpeg_test_support::design::line;
        for (gap, ties) in [(1.0e-9, 1), (1.0e-5, 1), (1.0e-3, 0)] {
            let ir = line_sketch(vec![
                line([0.0, 0.0], [1.0, 0.0]),
                line([1.0, gap], [1.0, 1.0]),
            ]);
            let lineage = super::super::lower::Lineage::default();
            let (written, _) = lowered(&ir, &lineage).unwrap();
            let constraints = written["sketch"]["constraints"].as_array().unwrap();
            assert_eq!(constraints.len(), ties, "{gap}");
            assert_eq!(lineage.losses.borrow().len(), ties, "{gap}");
        }
    }

    #[test]
    fn a_distance_of_almost_parallel_lines_is_any_value_between_their_gaps() {
        use cadmpeg_test_support::design;
        let slope = 9.0e-7;
        for (value, written) in [
            (10.0, true),
            (10.0005, true),
            (10.0009, true),
            (10.01, false),
        ] {
            let mut ir = line_sketch(vec![
                design::line([0.0, 0.0], [1000.0, 0.0]),
                design::line([0.0, 10.0], [1000.0, 10.0 + 1000.0 * slope]),
            ]);
            let of = |key| Operand::Entity(design::entity_id(key));
            design::push_constraint(
                &mut ir,
                "Sketch",
                "gap",
                SketchRelation::Distance {
                    a: of("Sketch-0"),
                    b: of("Sketch-1"),
                    along: None,
                    doubled: None,
                    sides: None,
                    value: Dimension::Literal(cadmpeg_ir::scalar::Length::new(value).unwrap()),
                },
            );
            assert_eq!(write_sketch(&ir, "Sketch").is_ok(), written, "{value}");
        }
    }

    #[test]
    fn a_turned_frame_on_an_origin_plane_costs_the_link_and_a_loss() {
        use cadmpeg_ir::scalar::UnitVector3;
        use cadmpeg_test_support::design;
        let mut ir = line_sketch(vec![design::line([0.0, 0.0], [1.0, 0.0])]);
        let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
            panic!("placed sketch");
        };
        let frame = plane.resolved.as_mut().unwrap();
        frame.y_axis = UnitVector3::new(frame.x_axis.as_raw().scale(-1.0)).unwrap();
        frame.x_axis = UnitVector3::Y_AXIS;
        plane.inputs = vec![ConstructionInput::coincident(design::picked(
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            },
        ))];
        let lineage = super::super::lower::Lineage::default();
        let (written, _) = lowered(&ir, &lineage).unwrap();
        assert_eq!(written["plane"]["type"], "custom");
        let losses = lineage.losses.borrow();
        let baked = crate::loss::SolidcraftLossCode::WriterSketchPlaneBaked.kind();
        assert_eq!(
            cadmpeg_test_support::losses::charged_kind(&losses, &baked).len(),
            1
        );
    }

    #[test]
    fn a_principal_plane_without_a_resolved_frame_is_an_origin_plane() {
        use cadmpeg_ir::design::construction::{
            ConstructionInput, InputReference, InputRole, Relation, Subject,
        };
        use cadmpeg_ir::design::selection::PrincipalEntity;
        use cadmpeg_test_support::design;

        let mut ir = line_sketch(vec![design::line([0.0, 0.0], [1.0, 0.0])]);
        let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
            panic!("placed sketch");
        };
        plane.resolved = None;
        plane.inputs = vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(design::picked(
                PickTarget::Principal {
                    entity: PrincipalEntity::XyPlane,
                    container: None,
                },
            ))),
            ..ConstructionInput::new()
        }];
        let value = write_sketch(&ir, "Sketch").unwrap();
        assert_eq!(value["plane"], json!({"type": "origin", "name": "XY"}));
    }

    #[test]
    fn a_solved_frame_keeps_a_named_plane_live_where_the_axes_agree() {
        use cadmpeg_ir::design::construction::{ConstructionInput, FrameValue};
        use cadmpeg_ir::design::selection::PrincipalEntity;
        use cadmpeg_ir::scalar::UnitVector3;
        use cadmpeg_test_support::design;

        let place = |target: PickTarget, frame: FrameValue| {
            let mut ir = line_sketch(vec![design::line([0.0, 0.0], [1.0, 0.0])]);
            let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
                panic!("placed sketch");
            };
            plane.resolved = Some(frame);
            plane.inputs = vec![ConstructionInput::coincident(design::picked(target))];
            let lineage = super::super::lower::Lineage::default();
            let (value, _) = record(
                &SketchSource::new(&ir),
                &design::sketch_id("Sketch"),
                1,
                "Sketch",
                false,
                false,
                &lineage,
            )
            .unwrap();
            let losses = lineage.losses.into_inner();
            (value["plane"].clone(), losses.len())
        };
        let xz = || PickTarget::Principal {
            entity: PrincipalEntity::XzPlane,
            container: None,
        };
        let solved = design::frame(UnitVector3::Y_AXIS);
        assert_eq!(
            place(xz(), solved.clone()),
            (json!({"type": "origin", "name": "XZ"}), 0)
        );
        let turned = FrameValue {
            x_axis: solved.y_axis,
            y_axis: solved.x_axis.negated(),
            ..solved.clone()
        };
        let (plane, losses) = place(xz(), turned);
        assert_eq!((&plane["type"], losses), (&json!("custom"), 1));

        let unwritten = PickTarget::Datum {
            feature: design::feature_id("Plane"),
            part: None,
        };
        let (plane, losses) = place(unwritten, solved);
        assert_eq!((&plane["type"], losses), (&json!("custom"), 1));
    }

    #[test]
    fn an_input_that_only_turns_a_sketch_keeps_its_link_to_the_plane_it_lies_on() {
        use cadmpeg_ir::scalar::UnitVector3;
        use cadmpeg_test_support::design;

        let datum = |name: &str| {
            design::picked(PickTarget::Datum {
                feature: design::feature_id(name),
                part: None,
            })
        };
        let on = |name| ConstructionInput::coincident(datum(name));
        let along = |name| ConstructionInput {
            role: Some(InputRole {
                subject: Subject::XAxis,
                relation: Relation::Parallel,
            }),
            ..on(name)
        };
        let place = |inputs: Vec<ConstructionInput>| {
            let mut ir = line_sketch(vec![design::line([0.0, 0.0], [1.0, 0.0])]);
            let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
                panic!("placed sketch");
            };
            plane.resolved = Some(design::frame(UnitVector3::Y_AXIS));
            plane.inputs = inputs;
            let mut lineage = super::super::lower::Lineage::default();
            let xz = super::super::planes::origin_plane(PrincipalEntity::XzPlane).unwrap();
            for (name, id) in [("Plane", 7), ("Written", 8)] {
                let feature = design::feature_id(name);
                lineage.datum_planes.insert(feature.clone(), id);
                lineage.datum_plane_frames.insert(feature, xz.frame);
            }
            let (value, _) = record(
                &SketchSource::new(&ir),
                &design::sketch_id("Sketch"),
                1,
                "Sketch",
                false,
                false,
                &lineage,
            )
            .unwrap();
            let losses = lineage.losses.into_inner().len();
            (value["plane"].clone(), losses)
        };
        let live = json!({"type": "construction", "feature": 7});
        for inputs in [
            vec![on("Plane"), along("Unwritten")],
            vec![along("Unwritten"), on("Plane")],
            vec![along("Written"), on("Plane")],
        ] {
            assert_eq!(place(inputs), (live.clone(), 0));
        }
        let (plane, losses) = place(vec![along("Written"), on("Unwritten")]);
        assert_eq!((&plane["type"], losses), (&json!("custom"), 1));
    }

    #[test]
    fn a_non_coincident_or_qualified_principal_plane_without_a_resolved_frame_is_refused() {
        use cadmpeg_ir::design::construction::{
            ConstructionInput, InputReference, InputRole, Relation, Subject,
        };
        use cadmpeg_ir::design::selection::{
            Anchor, DefinitionRef, Members, OrderedSelection, PickContext, Picked, Picks,
            PrincipalEntity,
        };
        use cadmpeg_test_support::design;

        fn principal_input(relation: Relation, context: Option<PickContext>) -> ConstructionInput {
            ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation,
                }),
                reference: Some(InputReference::Picks(OrderedSelection {
                    at: Anchor::Input,
                    picks: Picks::Named(
                        Members::new(vec![Picked {
                            context,
                            ..Picked::new(PickTarget::Principal {
                                entity: PrincipalEntity::XyPlane,
                                container: None,
                            })
                        }])
                        .unwrap(),
                    ),
                    native: None,
                })),
                ..ConstructionInput::new()
            }
        }

        fn place(relation: Relation, context: Option<PickContext>, solution: Option<u32>) -> CadIr {
            let mut ir = line_sketch(vec![design::line([0.0, 0.0], [1.0, 0.0])]);
            let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
                panic!("placed sketch");
            };
            plane.resolved = None;
            plane.solution = solution;
            plane.inputs = vec![principal_input(relation, context)];
            ir
        }

        let perpendicular = place(Relation::Perpendicular, None, None);
        assert!(
            refused(&perpendicular).contains("unresolved plane"),
            "{}",
            refused(&perpendicular)
        );
        let definition = perpendicular.design.scopes[0].definition.clone();
        let qualified = place(
            Relation::Coincident,
            Some(PickContext::Definition(DefinitionRef::new(definition))),
            None,
        );
        assert!(
            refused(&qualified).contains("unresolved plane"),
            "{}",
            refused(&qualified)
        );
        let solved = place(Relation::Coincident, None, Some(1));
        assert!(
            refused(&solved).contains("unresolved plane"),
            "{}",
            refused(&solved)
        );
    }

    #[test]
    fn an_active_arrangement_override_reaches_the_sketch_constraint() {
        use std::collections::BTreeSet;

        use cadmpeg_ir::design::configuration::{
            Arrangement, ArrangementKind, DesignConfiguration, Overrides, ParameterOverride,
        };
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ids::{ArrangementId, ConfigurationId};
        use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, SketchRelation};
        use cadmpeg_ir::design::parameter::ParameterValue;
        use cadmpeg_ir::design::selection::PrincipalEntity;
        use cadmpeg_ir::scalar::{FiniteReal, Length};
        use cadmpeg_test_support::design;

        let mut ir = line_sketch(Vec::new());
        ir.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            "end",
            PlanarCurve::Point(design::point(20.0, 0.0)),
        ));
        let Dimension::Parameter(width) =
            design::push_length::<Length>(&mut ir, "Sketch", "w", 20.0)
        else {
            panic!("parameter");
        };
        let configuration: ConfigurationId = "test:sketch:configuration#wide".try_into().unwrap();
        let arrangement_id: ArrangementId =
            "test:sketch:arrangement#positional".try_into().unwrap();
        let mut configuration_overrides = Overrides::default();
        configuration_overrides.parameters.insert(
            width.clone(),
            ParameterOverride {
                value: Some(ParameterValue::Number(FiniteReal::new(35.0).unwrap())),
                ..ParameterOverride::new()
            },
        );
        let mut arrangement_overrides = Overrides::default();
        arrangement_overrides.parameters.insert(
            width.clone(),
            ParameterOverride {
                value: Some(ParameterValue::Number(FiniteReal::new(42.0).unwrap())),
                ..ParameterOverride::new()
            },
        );
        let mut active_arrangements = BTreeSet::new();
        active_arrangements.insert(arrangement_id.clone());
        ir.design.configurations.push(DesignConfiguration {
            active_arrangements,
            ..DesignConfiguration::new(
                configuration.clone(),
                ir.design.scopes[0].definition.clone(),
                configuration_overrides,
            )
        });
        ir.design.arrangements.push(Arrangement {
            kind: Some(ArrangementKind::Positional),
            configuration: Some(configuration.clone()),
            ..Arrangement::new(
                arrangement_id,
                ir.design.scopes[0].definition.clone(),
                arrangement_overrides,
            )
        });
        ir.design.scopes[0].active_configuration = Some(configuration);
        design::push_constraint(
            &mut ir,
            "Sketch",
            "width",
            SketchRelation::Distance {
                a: Operand::Frame(PrincipalEntity::Origin),
                b: Operand::Entity(design::entity_id("end")),
                along: Some(DistanceAxis::Horizontal),
                doubled: None,
                sides: None,
                value: Dimension::Parameter(width.clone()),
            },
        );
        let mut lineage = super::super::lower::Lineage::default();
        lineage.parameters.insert(width.clone(), "w".to_owned());
        let lower = |ir: &CadIr| {
            record(
                &SketchSource::new(ir),
                &design::sketch_id("Sketch"),
                1,
                "Sketch",
                false,
                false,
                &lineage,
            )
        };
        let value = lower(&ir).unwrap().0;
        let constraint = &value["sketch"]["constraints"][0];
        assert_eq!(constraint["param"], "w");
        assert_eq!(constraint["value"], json!(42.0));

        ir.design.scopes[0].active_configuration = None;
        ir.design.scopes[0]
            .active_arrangements
            .insert(ir.design.arrangements[0].id.clone());
        ir.design.arrangements[0].configuration = None;
        assert_eq!(
            lower(&ir).unwrap().0["sketch"]["constraints"][0]["value"],
            json!(42.0)
        );
        ir.design.arrangements[0]
            .overrides
            .parameters
            .get_mut(&width)
            .unwrap()
            .value = None;
        assert!(matches!(lower(&ir), Err(CodecError::NotImplemented(_))));
    }

    fn arc_with_start(drift: f64) -> CadIr {
        use cadmpeg_ir::design::ops::sketch::EntityRole;
        use cadmpeg_ir::scalar::UnitVector3;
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
    fn arc_end_point_role_tolerance_accepts_and_refuses_drift() {
        for drift in [0.0, 2.5e-8, POINT_ROLE_AGREEMENT_MM] {
            let value = write_sketch(&arc_with_start(drift), "Arc").unwrap();
            let curve = &value["sketch"]["curves"][0];
            assert_eq!(curve["a"], json!(2), "drift {drift}");
            assert_eq!(value["sketch"]["points"].as_array().unwrap().len(), 4);
        }
        for drift in [1.0e-3, POINT_ROLE_AGREEMENT_MM + 1.0e-6] {
            let Err(CodecError::NotImplemented(message)) =
                write_sketch(&arc_with_start(drift), "Arc")
            else {
                panic!("drift {drift} was accepted");
            };
            assert!(message.contains("point role does not match its curve"));
        }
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
        use cadmpeg_test_support::design;

        let mut ir = line_sketch(vec![design::line([0.0, 0.0], [10.0, 0.0])]);
        push_points(&mut ir, "Sketch", &[[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]]);
        let point = |key: &str| Operand::Entity(design::entity_id(key));
        for (name, a, b) in [
            ("points", "p0", "p1"),
            ("points_end", "p1", "p2"),
            ("mixed", "p0", "Sketch-0"),
            ("mixed_end", "p0", "p1"),
        ] {
            design::push_constraint(
                &mut ir,
                "Sketch",
                name,
                SketchRelation::Coincident {
                    a: point(a),
                    b: point(b),
                },
            );
        }
        design::push_constraint(
            &mut ir,
            "Sketch",
            "same",
            SketchRelation::Coincident {
                a: Operand::Frame(PrincipalEntity::Origin),
                b: Operand::Frame(PrincipalEntity::Origin),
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
        use cadmpeg_test_support::design;

        let mut ir = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([0.0, 1.0], [10.0, 1.0]),
        ]);
        let line = |key: &str| Operand::Entity(design::entity_id(key));
        design::push_constraint(
            &mut ir,
            "Sketch",
            "curves",
            SketchRelation::Coincident {
                a: line("Sketch-0"),
                b: line("Sketch-1"),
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
                kind: cadmpeg_core::nonblank_literal!("test:coincident"),
                operands: vec![line("Sketch-0"), line("Sketch-1")],
                values: vec![ScalarDimension::Length(Dimension::Literal(
                    Length::new(1.0).unwrap(),
                ))],
            },
        );
        let Err(CodecError::NotImplemented(message)) = write_sketch(&ir, "Sketch") else {
            panic!("a valued coincident was accepted");
        };
        assert!(message.contains("unsupported constraint relation"));

        ir.design.sketch_constraints.clear();
        design::push_constraint(
            &mut ir,
            "Sketch",
            "offset",
            SketchRelation::Offset(SketchOffset {
                pairs: vec![[design::entity_id("Sketch-0"), design::entity_id("Sketch-1")]],
                ..SketchOffset::new(Dimension::Literal(Length::new(1.0).unwrap()))
            }),
        );
        let Err(CodecError::NotImplemented(message)) = write_sketch(&ir, "Sketch") else {
            panic!("an offset was accepted");
        };
        assert!(message.contains("unsupported constraint relation"));
    }

    const SNAPPED_RADIUS_RESIDUAL_MM: f64 = 1.0e-9;

    fn point_index(value: &Value) -> usize {
        usize::try_from(value.as_u64().unwrap()).unwrap()
    }

    fn point_xy(value: &Value, index: usize) -> [f64; 2] {
        let pos = &value["sketch"]["points"][index]["pos"];
        [pos[0].as_f64().unwrap(), pos[1].as_f64().unwrap()]
    }

    #[test]
    fn a_line_end_off_the_arc_or_near_two_circles_stays_put() {
        use cadmpeg_test_support::design;

        let gap = CARRIER_SNAP_MM / 10.0;
        let ir = line_sketch(vec![
            design::arc([0.0, 0.0], 10.0, 0.0, 0.2),
            design::line([-(10.0 + gap), 0.0], [-(10.0 + gap), 3.0]),
        ]);
        let value = write_sketch(&ir, "Sketch").unwrap();
        let end = point_xy(&value, point_index(&value["sketch"]["curves"][1]["a"]));
        assert!((end[0] + 10.0 + gap).abs() <= SNAPPED_RADIUS_RESIDUAL_MM);

        let near = CARRIER_SNAP_MM / 2.0;
        let ir = line_sketch(vec![
            design::circle([0.0, 0.0], 10.0),
            design::circle([0.0, 0.0], 10.0 + near),
            design::line([10.0 + near / 2.0, 0.0], [10.0 + near / 2.0, 4.0]),
        ]);
        let value = write_sketch(&ir, "Sketch").unwrap();
        let end = point_xy(&value, point_index(&value["sketch"]["curves"][2]["a"]));
        assert!((end[0] - (10.0 + near / 2.0)).abs() <= SNAPPED_RADIUS_RESIDUAL_MM);
    }

    #[test]
    fn a_circle_center_is_not_moved_onto_another_circle() {
        use cadmpeg_test_support::design;

        let gap = CARRIER_SNAP_MM / 10.0;
        let ir = line_sketch(vec![
            design::circle([0.0, 0.0], 10.0),
            design::circle([10.0 + gap, 0.0], 1.0),
            design::line([10.0 + gap, 0.0], [10.0 + gap, 4.0]),
        ]);
        let value = write_sketch(&ir, "Sketch").unwrap();
        let center = point_index(&value["sketch"]["curves"][1]["c"]);
        let at = point_xy(&value, center);
        assert!((at[0] - (10.0 + gap)).abs() <= SNAPPED_RADIUS_RESIDUAL_MM);
        assert_eq!(at[1], 0.0);
    }

    fn line_sketch(curves: Vec<PlanarCurve>) -> CadIr {
        use cadmpeg_ir::scalar::UnitVector3;
        use cadmpeg_test_support::design;

        let mut ir = design::cube();
        design::push_sketch(
            &mut ir,
            "Sketch",
            design::frame(UnitVector3::Z_AXIS),
            curves,
        );
        ir
    }

    fn refused(ir: &CadIr) -> String {
        match write_sketch(ir, "Sketch") {
            Err(CodecError::NotImplemented(message)) => message,
            Ok(value) => panic!("accepted {value}"),
            Err(error) => panic!("{error}"),
        }
    }

    fn annotated_sketch() -> CadIr {
        use cadmpeg_test_support::design;
        let mut ir = line_sketch(vec![design::circle([0.0, 0.0], 10.0)]);
        let mut text = design::entity(
            &design::sketch_id("Sketch"),
            "label",
            PlanarCurve::Point(design::point(1.0, 1.0)),
        );
        text.definition = EntityDefinition::Defined {
            form: Box::new(EntityForm::Text(Box::new(SketchText::new(
                cadmpeg_core::serde_erase::json::from_value(json!({"content":"Label"})).unwrap(),
            )))),
            solved: None,
        };
        ir.design.sketch_entities.push(text);
        ir
    }

    #[test]
    fn an_omitted_annotation_cannot_be_used_by_a_region_or_loop() {
        use cadmpeg_ir::design::options::Boolean;
        use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
        use cadmpeg_test_support::design;
        let mut ir = annotated_sketch();
        let record = write_sketch(&ir, "Sketch").unwrap();
        assert_eq!(record["sketch"]["curves"].as_array().unwrap().len(), 1);
        design::push_extrusion(&mut ir, "Solid", "Sketch", Boolean::NewBody, 3.0);
        refused(&ir);
        design::extrude(&mut ir, "Solid").profile = design::picked(PickTarget::SketchRegion {
            sketch: design::sketch_id("Sketch"),
            region: SketchRegion {
                outer: vec![BoundaryUse::whole(design::entity_id("Sketch-0"))],
                holes: vec![vec![BoundaryUse::whole(design::entity_id("label"))]],
                ..SketchRegion::new()
            },
        });
        refused(&ir);

        let mut looped = annotated_sketch();
        looped.design.sketches[0]
            .loops
            .push(SketchLoop::Boundary(vec![BoundaryUse::whole(
                design::entity_id("label"),
            )]));
        refused(&looped);
    }

    #[test]
    fn an_omitted_annotation_cannot_be_referenced_by_a_parameter_or_native_option() {
        use cadmpeg_ir::design::expr::{
            Expression, Measure, MeasureKind, MeasureTarget, Neutral, Node,
        };
        use cadmpeg_ir::design::options::NativeOption;
        use cadmpeg_ir::design::parameter::ParameterDefinition;
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_test_support::design;

        let ir = annotated_sketch();
        let label = design::entity_id("label");

        let mut native_option = ir.clone();
        native_option.design.sketch_entities[0]
            .native_options
            .insert(
                cadmpeg_ir::codec_name!("test:annotation_ref"),
                NativeOption::Selection(design::picked(PickTarget::SketchEntity(label.clone()))),
            );
        refused(&native_option);
        let entity = &mut native_option.design.sketch_entities[0];
        entity.source_settings = std::mem::take(&mut entity.native_options);
        write_sketch(&native_option, "Sketch").unwrap();

        let mut parameter = ir;
        design::push_length::<Length>(&mut parameter, "Sketch", "measured", 1.0);
        parameter.design.parameters.last_mut().unwrap().definition =
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Measure(Box::new(
                Measure::new(
                    MeasureKind::Length,
                    MeasureTarget::Selection(design::picked(PickTarget::SketchEntity(label))),
                ),
            )))));
        refused(&parameter);
    }

    #[test]
    fn a_full_turn_divides_the_circle_by_the_count_including_the_seed() {
        use cadmpeg_ir::design::names::InstanceIndex;
        use cadmpeg_ir::design::ops::shared::Spacing;
        use cadmpeg_ir::design::ops::sketch::{
            SketchPattern, SketchPatternInstance, SketchPatternLayout,
        };
        use cadmpeg_test_support::design;
        let ir = line_sketch(
            [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]]
                .map(|p| design::circle(p, 1.0))
                .to_vec(),
        );
        let mut turned = ir.clone();
        let span = design::push_length(&mut turned, "Sketch", "alpha", std::f64::consts::TAU);
        turned.design.parameters[0].kind = Some(cadmpeg_ir::design::units::ValueKind::Quantity(
            cadmpeg_ir::design::units::Quantity::ANGLE,
        ));
        let Dimension::Parameter(alpha) = &span else {
            panic!("a bound span")
        };
        let mut lineage = super::super::lower::Lineage::default();
        lineage.parameters.insert(alpha.clone(), "alpha".to_owned());
        let write = |ir: &CadIr| {
            record(
                &SketchSource::new(ir),
                &design::sketch_id("Sketch"),
                1,
                "Sketch",
                false,
                false,
                &lineage,
            )
        };
        let count = Some(Dimension::Literal(4));
        let rounded = cadmpeg_ir::scalar::Angle::new(std::f64::consts::TAU - 5.0e-10).unwrap();
        for (mut ir, spacing, expression) in [
            (
                ir.clone(),
                Spacing::Fit {
                    count: count.clone(),
                },
                None,
            ),
            (
                ir.clone(),
                Spacing::Span {
                    count: count.clone(),
                    span: Some(Dimension::Literal(cadmpeg_ir::scalar::Angle::FULL_TURN)),
                },
                None,
            ),
            (
                ir.clone(),
                Spacing::Span {
                    count: count.clone(),
                    span: Some(Dimension::Literal(rounded)),
                },
                None,
            ),
            (
                turned,
                Spacing::Span {
                    count,
                    span: Some(span),
                },
                Some("alpha"),
            ),
        ] {
            design::push_constraint(
                &mut ir,
                "Sketch",
                "turn",
                SketchRelation::Pattern(Box::new(SketchPattern {
                    seeds: vec![design::entity_id("Sketch-0")],
                    instances: (1..=3)
                        .map(|i| SketchPatternInstance {
                            entities: vec![design::entity_id(&format!("Sketch-{i}"))],
                            ..SketchPatternInstance::new(InstanceIndex(vec![i]))
                        })
                        .collect(),
                    ..SketchPattern::new(SketchPatternLayout::Circular {
                        center: Operand::Frame(PrincipalEntity::Origin),
                        spacing,
                        sides: None,
                    })
                })),
            );
            let written = write(&ir).unwrap().0;
            let pattern = &written["sketch"]["patterns"][0];
            let kind = &pattern["kind"];
            assert_eq!(kind["angle"], 360.0);
            assert_eq!(kind["center"], "origin");
            assert_eq!(kind["count"], 4);
            assert_eq!(pattern["expressions"]["angle"].as_str(), expression);
            let SketchRelation::Pattern(pattern) = &mut ir.design.sketch_constraints[0].relation
            else {
                panic!("unexpected branch")
            };
            pattern.instances[0].suppressed = Some(true);
            assert!(matches!(write(&ir), Err(CodecError::NotImplemented(_))));
        }
    }

    fn offset_sketch(curves: Vec<PlanarCurve>) -> CadIr {
        use cadmpeg_ir::design::ops::sketch::SketchOffset;
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_test_support::design;
        let n = curves.len() / 2;
        let mut ir = line_sketch(curves);
        let id = |i| design::entity_id(&format!("Sketch-{i}"));
        design::push_constraint(
            &mut ir,
            "Sketch",
            "chain",
            SketchRelation::Offset(SketchOffset {
                pairs: (0..n).map(|i| [id(i), id(i + n)]).collect(),
                ..SketchOffset::new(Dimension::Literal(Length::new(1.0).unwrap()))
            }),
        );
        ir
    }

    #[test]
    fn an_offset_cycle_loses_one_offset_and_an_oversized_distance_is_refused() {
        use cadmpeg_ir::design::ops::sketch::SketchOffset;
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_test_support::design;
        let mut cycle = offset_sketch(vec![
            design::circle([0.0, 0.0], 10.0),
            design::circle([0.0, 0.0], 9.0),
        ]);
        design::push_constraint(
            &mut cycle,
            "Sketch",
            "back",
            SketchRelation::Offset(SketchOffset {
                pairs: vec![[design::entity_id("Sketch-1"), design::entity_id("Sketch-0")]],
                ..SketchOffset::new(Dimension::Literal(Length::new(-1.0).unwrap()))
            }),
        );
        let lineage = super::super::lower::Lineage::default();
        let (written, _) = lowered(&cycle, &lineage).unwrap();
        assert_eq!(written["sketch"]["offsets"].as_array().unwrap().len(), 1);
        assert_eq!(lineage.losses.borrow().len(), 1);

        let mut oversized = offset_sketch(vec![
            design::circle([0.0, 0.0], 1.0e9 + 1.0),
            design::circle([0.0, 0.0], 1.0),
        ]);
        let SketchRelation::Offset(offset) = &mut oversized.design.sketch_constraints[0].relation
        else {
            panic!("unexpected branch")
        };
        offset.distance = Dimension::Literal(Length::new(1.0e9).unwrap());
        refused(&oversized);
    }

    #[test]
    fn separate_offset_point_roles_share_the_joint_before_constraints_are_written() {
        use cadmpeg_ir::design::ops::sketch::EntityRole;
        use cadmpeg_test_support::design::{self, entity_id, line};
        let mut ir = offset_sketch(vec![
            line([0.0, 0.0], [10.0, 0.0]),
            line([10.0, 0.0], [10.0, 10.0]),
            line([0.0, 1.0], [9.0, 1.0]),
            line([9.0, 1.0], [9.0, 10.0]),
        ]);
        push_points(&mut ir, "Sketch", &[[9.0, 1.0], [9.0, 1.0]]);
        for (index, role) in [(2, DefiningRole::End), (3, DefiningRole::Start)] {
            ir.design.sketch_entities[index + 2].roles.push(EntityRole {
                of: entity_id(&format!("Sketch-{index}")),
                role,
            });
        }
        design::push_constraint(
            &mut ir,
            "Sketch",
            "join",
            SketchRelation::Coincident {
                a: Operand::Entity(entity_id("p0")),
                b: Operand::Entity(entity_id("p1")),
            },
        );
        ir.design.sketch_constraints.reverse();
        let doc = write_sketch(&ir, "Sketch").unwrap();
        let sketch = &doc["sketch"];
        assert_eq!(sketch["curves"][2]["b"], sketch["curves"][3]["a"]);
        assert_eq!(constraint_kinds(&ir), ["offset_distance", "coincident"]);

        design::push_constraint(
            &mut ir,
            "Sketch",
            "lock",
            SketchRelation::Fixed {
                of: Operand::Entity(entity_id("p1")),
            },
        );
        refused(&ir);
        ir.design.sketch_constraints.pop();
        ir.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            "external",
            line([9.0, 1.0], [8.0, 5.0]),
        ));
        write_sketch(&ir, "Sketch").unwrap();
        ir.design
            .sketch_entities
            .iter_mut()
            .find(|entity| entity.id == entity_id("p1"))
            .unwrap()
            .roles
            .push(EntityRole {
                of: entity_id("external"),
                role: DefiningRole::Start,
            });
        refused(&ir);
    }

    #[test]
    fn an_open_offset_trims_each_round_at_the_near_intersection() {
        use cadmpeg_test_support::design::{arc, line};
        use std::f64::consts::FRAC_PI_2;
        let corner = offset_sketch(vec![
            line([0.0, 0.0], [10.0, 0.0]),
            arc([5.0, 0.0], 5.0, 0.0, FRAC_PI_2),
            line([0.0, 1.0], [5.0 + 15.0_f64.sqrt(), 1.0]),
            arc([5.0, 0.0], 4.0, 0.25_f64.asin(), FRAC_PI_2),
        ]);
        let x = 5.0_f64.midpoint(7.0_f64.sqrt());
        let angle = (5.0 - x).atan2(x);
        let rounds = offset_sketch(vec![
            arc([0.0, 0.0], 5.0, -FRAC_PI_2, 0.0),
            arc([5.0, 5.0], 5.0, -FRAC_PI_2, 0.0),
            arc([0.0, 0.0], 4.0, -FRAC_PI_2, angle),
            arc([5.0, 5.0], 4.0, -FRAC_PI_2 - angle, 0.0),
        ]);
        for ir in [corner, rounds] {
            let doc = write_sketch(&ir, "Sketch").unwrap();
            assert_eq!(doc["sketch"]["offsets"][0]["closed"], false);
        }
    }

    #[test]
    fn offsets_refuse_branching_disconnected_reversed_and_unsupported_pairs() {
        use cadmpeg_test_support::design::line;
        let a = line([0.0, 0.0], [10.0, 0.0]);
        let b = line([10.0, 0.0], [10.0, 10.0]);
        let x = line([0.0, 1.0], [9.0, 1.0]);
        let y = line([9.0, 1.0], [9.0, 10.0]);
        let branch = vec![
            a.clone(),
            b.clone(),
            line([10.0, 0.0], [20.0, 0.0]),
            x.clone(),
            y.clone(),
            line([10.0, 1.0], [20.0, 1.0]),
        ];
        let disconnected = vec![
            a.clone(),
            line([11.0, 0.0], [11.0, 10.0]),
            line([0.0, 1.0], [10.0, 1.0]),
            line([10.0, 0.0], [10.0, 10.0]),
        ];
        let reversed = vec![
            a.clone(),
            b.clone(),
            x.clone(),
            line([9.0, 10.0], [9.0, 1.0]),
        ];
        let wrong = vec![a, b, line([1.0, 1.0], [9.0, 1.0]), y];
        let ellipse = |a, b| PlanarCurve::Ellipse {
            center: cadmpeg_test_support::design::point(0.0, 0.0),
            major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [a, b].map(|r| cadmpeg_ir::scalar::PositiveLength::new(r).unwrap()),
            range: None,
        };
        let unsupported = vec![ellipse(10.0, 5.0), ellipse(9.0, 4.0)];
        for curves in [branch, disconnected, reversed, wrong, unsupported] {
            refused(&offset_sketch(curves));
        }
    }

    #[test]
    fn distance_operands_outside_the_native_constraints_stay_refused() {
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, SketchRelation};
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_test_support::design;

        let length = || Dimension::Literal(Length::new(4.0).unwrap());
        let mut parallel = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([0.0, 4.0], [10.0, 4.0]),
        ]);
        let line = |key: &str| Operand::Entity(design::entity_id(key));
        design::push_constraint(
            &mut parallel,
            "Sketch",
            "gap",
            SketchRelation::Distance {
                a: line("Sketch-0"),
                b: line("Sketch-1"),
                along: None,
                doubled: None,
                sides: None,
                value: length(),
            },
        );
        let written = write_sketch(&parallel, "Sketch").unwrap();
        let kinds: Vec<_> = written["sketch"]["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .map(|constraint| constraint["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["parallel", "point_line_distance"]);

        parallel.design.sketch_constraints.clear();
        design::push_constraint(
            &mut parallel,
            "Sketch",
            "doubled",
            SketchRelation::Distance {
                a: line("Sketch-0"),
                b: line("Sketch-1"),
                along: None,
                doubled: Some(true),
                sides: None,
                value: length(),
            },
        );
        assert!(refused(&parallel).contains("unsupported operands"));

        let mut point_line = line_sketch(vec![design::line([0.0, 0.0], [10.0, 0.0])]);
        point_line.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            "p",
            PlanarCurve::Point(design::point(2.0, 4.0)),
        ));
        design::push_constraint(
            &mut point_line,
            "Sketch",
            "horizontal",
            SketchRelation::Distance {
                a: Operand::Entity(design::entity_id("p")),
                b: line("Sketch-0"),
                along: Some(DistanceAxis::Horizontal),
                doubled: None,
                sides: None,
                value: length(),
            },
        );
        assert!(refused(&point_line).contains("unsupported operands"));

        let mut center = line_sketch(vec![design::circle([0.0, 0.0], 5.0)]);
        center.design.sketch_entities.push(design::entity(
            &design::sketch_id("Sketch"),
            "p",
            PlanarCurve::Point(design::point(10.0, 0.0)),
        ));
        design::push_constraint(
            &mut center,
            "Sketch",
            "centers",
            SketchRelation::Distance {
                a: Operand::Entity(design::entity_id("p")),
                b: line("Sketch-0"),
                along: None,
                doubled: None,
                sides: None,
                value: Dimension::Literal(Length::new(10.0).unwrap()),
            },
        );
        assert!(refused(&center).contains("does not match a circle edge gap"));
    }

    #[test]
    fn a_relation_to_a_sketch_axis_without_a_record_does_not_cost_the_sketch() {
        use cadmpeg_ir::scalar::{Angle, Length};
        use cadmpeg_test_support::design;

        let line = || Operand::Entity(design::entity_id("Sketch-0"));
        let axis = || Operand::Frame(PrincipalEntity::YAxis);
        let angle = |sector| SketchRelation::Angle {
            between: AngleOperands::Between([axis(), line()]),
            sector,
            value: Dimension::Literal(Angle::new(std::f64::consts::FRAC_PI_4).unwrap()),
        };
        for relation in [
            angle(Some(AngleSector::Directed {
                second_reversed: false,
                clockwise: true,
            })),
            SketchRelation::Parallel {
                a: line(),
                b: axis(),
            },
            SketchRelation::Equal {
                members: vec![line(), axis()],
            },
            SketchRelation::Tangent {
                a: axis(),
                b: line(),
                contact: None,
            },
            SketchRelation::Symmetric {
                a: Operand::Entity(design::entity_id("p")),
                b: Operand::Entity(design::entity_id("q")),
                about: axis(),
            },
            SketchRelation::Distance {
                a: axis(),
                b: Operand::Entity(design::entity_id("p")),
                along: None,
                doubled: None,
                sides: None,
                value: Dimension::Literal(Length::new(1.0).unwrap()),
            },
        ] {
            let mut ir = line_sketch(vec![design::line([0.0, 0.0], [2.0, 2.0])]);
            for (key, u) in [("p", 1.0), ("q", -1.0)] {
                ir.design.sketch_entities.push(design::entity(
                    &design::sketch_id("Sketch"),
                    key,
                    PlanarCurve::Point(design::point(u, 0.0)),
                ));
            }
            design::push_constraint(&mut ir, "Sketch", "axis", relation);
            let lineage = super::super::lower::Lineage::default();
            let (written, _) = lowered(&ir, &lineage).unwrap();
            assert_eq!(written["sketch"]["constraints"], json!([]));
            let losses = lineage.losses.borrow();
            let omitted = crate::loss::SolidcraftLossCode::WriterSketchRelationOmitted.kind();
            assert_eq!(
                cadmpeg_test_support::losses::charged_kind(&losses, &omitted).len(),
                1
            );
        }
    }

    #[test]
    fn a_directed_angle_between_two_lines_names_its_sector() {
        use cadmpeg_test_support::design;

        let line = |key: &str| Operand::Entity(design::entity_id(key));
        let written = |second_reversed, clockwise| {
            let mut ir = line_sketch(vec![
                design::line([0.0, 0.0], [2.0, 0.0]),
                design::line([0.0, 0.0], [2.0, 2.0]),
            ]);
            design::push_constraint(
                &mut ir,
                "Sketch",
                "sector",
                SketchRelation::Angle {
                    between: AngleOperands::Between([line("Sketch-0"), line("Sketch-1")]),
                    sector: Some(AngleSector::Directed {
                        second_reversed,
                        clockwise,
                    }),
                    value: Dimension::Literal(
                        cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
                    ),
                },
            );
            let output = write_sketch(&ir, "Sketch").unwrap();
            let record = &output["sketch"]["constraints"][0];
            assert_eq!(record["type"], "angle");
            (
                record["a"].clone(),
                record["b"].clone(),
                record["flip"] == true,
            )
        };
        let (first, second, flip) = written(false, false);
        assert!(!flip);
        assert_ne!(first, second);
        assert_eq!(written(false, true), (second.clone(), first.clone(), false));
        assert_eq!(written(true, false), (first.clone(), second.clone(), true));
        assert_eq!(written(true, true), (second, first, true));
    }

    /// The record of an angle without a sector between the operands, in a sketch
    /// with two lines from the origin at `directions` from the x axis.
    fn unsectored_angle(
        directions: [f64; 2],
        operands: [Operand<Planar>; 2],
        value: f64,
    ) -> Option<Value> {
        use cadmpeg_test_support::design;

        let mut ir = line_sketch(
            directions
                .map(|at| design::line([0.0, 0.0], [3.0 * at.cos(), 3.0 * at.sin()]))
                .to_vec(),
        );
        design::push_constraint(
            &mut ir,
            "Sketch",
            "angle",
            SketchRelation::Angle {
                between: AngleOperands::Between(operands),
                sector: None,
                value: Dimension::Literal(Angle::new(value).unwrap()),
            },
        );
        let lineage = super::super::lower::Lineage::default();
        let (written, _) = lowered(&ir, &lineage).unwrap();
        let records = written["sketch"]["constraints"].as_array().unwrap();
        let record = records
            .iter()
            .find(|record| record["type"] == "angle" || record["type"] == "line_angle")
            .cloned();
        let omitted = crate::loss::SolidcraftLossCode::WriterSketchRelationOmitted.kind();
        let losses = lineage.losses.borrow();
        assert_eq!(
            cadmpeg_test_support::losses::charged_kind(&losses, &omitted).len(),
            usize::from(record.is_none())
        );
        record
    }

    fn turns_agree(a: f64, b: f64) -> bool {
        let off = (a - b).rem_euclid(TAU);
        off.min(TAU - off) < 1.0e-9
    }

    #[test]
    fn an_angle_between_two_lines_without_a_sector_keeps_the_saved_lines() {
        use cadmpeg_test_support::design;

        let line = |key: &str| Operand::Entity(design::entity_id(key));
        for (first, second) in [(0.3, 1.2), (1.2, 0.3), (0.3, 2.9), (2.9, 0.3), (0.3, 4.0)] {
            let turn: f64 = second - first;
            for value in [turn, -turn, PI - turn, PI + turn] {
                let value = value.rem_euclid(TAU);
                let record =
                    unsectored_angle([first, second], [line("Sketch-0"), line("Sketch-1")], value)
                        .unwrap();
                assert_eq!(record["type"], "angle");
                assert_eq!(record["value"], json!(value));
                let direction = |field: &str| {
                    if record[field] == json!(0) {
                        first
                    } else {
                        second
                    }
                };
                assert_ne!(record["a"], record["b"]);
                let half = if record["flip"] == true { PI } else { 0.0 };
                assert!(
                    turns_agree(direction("b") - direction("a"), value + half),
                    "{first} {second} {value}: {record}"
                );
            }
        }
    }

    #[test]
    fn an_angle_between_a_sketch_axis_and_a_line_without_a_sector_keeps_the_saved_line() {
        use cadmpeg_test_support::design;

        let line = || Operand::Entity(design::entity_id("Sketch-0"));
        for (axis, from) in [
            (PrincipalEntity::XAxis, 0.0),
            (PrincipalEntity::YAxis, FRAC_PI_2),
        ] {
            for direction in [0.4_f64, 2.0, 3.6, 5.5] {
                let turn = direction - from;
                for value in [turn, -turn, PI - turn, PI + turn] {
                    let value = value.rem_euclid(TAU);
                    for operands in [
                        [Operand::Frame(axis), line()],
                        [line(), Operand::Frame(axis)],
                    ] {
                        let record = unsectored_angle([direction, 1.0], operands, value).unwrap();
                        assert_eq!(record["type"], "line_angle");
                        let written = record["value"].as_f64().unwrap();
                        assert!(
                            turns_agree(written, direction),
                            "{direction} {value}: {record}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_angle_without_a_sector_that_misses_the_saved_lines_is_left_out() {
        use cadmpeg_test_support::design;

        let line = |key: &str| Operand::Entity(design::entity_id(key));
        for operands in [
            [line("Sketch-0"), line("Sketch-1")],
            [Operand::Frame(PrincipalEntity::XAxis), line("Sketch-1")],
            [Operand::Frame(PrincipalEntity::YAxis), line("Sketch-1")],
        ] {
            assert_eq!(unsectored_angle([0.3, 1.2], operands, 0.7), None);
        }
    }

    fn constraint_kinds(ir: &CadIr) -> Vec<String> {
        write_sketch(ir, "Sketch").unwrap()["sketch"]["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .map(|constraint| constraint["type"].as_str().unwrap().to_owned())
            .collect()
    }

    fn distance(
        a: &str,
        b: &str,
        value: f64,
        along: Option<DistanceAxis<cadmpeg_ir::design::ops::sketch::Planar>>,
    ) -> SketchRelation<cadmpeg_ir::design::ops::sketch::Planar> {
        use cadmpeg_ir::design::ops::sketch::Operand;
        use cadmpeg_ir::scalar::Length;
        use cadmpeg_test_support::design;
        SketchRelation::Distance {
            a: Operand::Entity(design::entity_id(a)),
            b: Operand::Entity(design::entity_id(b)),
            along,
            doubled: None,
            sides: None,
            value: Dimension::Literal(Length::new(value).unwrap()),
        }
    }

    #[test]
    fn parallel_lines_that_are_already_horizontal_omit_a_second_parallel() {
        use cadmpeg_ir::design::ops::sketch::Operand;
        use cadmpeg_test_support::design;
        let mut ir = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([0.0, 4.0], [10.0, 4.0]),
        ]);
        for (key, line) in [("h0", "Sketch-0"), ("h1", "Sketch-1")] {
            design::push_constraint(
                &mut ir,
                "Sketch",
                key,
                SketchRelation::Horizontal {
                    a: Operand::Entity(design::entity_id(line)),
                    b: None,
                },
            );
        }
        design::push_constraint(
            &mut ir,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-1", 4.0, None),
        );
        assert_eq!(
            constraint_kinds(&ir),
            ["horizontal", "horizontal", "point_line_distance"]
        );
    }

    #[test]
    fn shared_perpendicular_lines_omit_a_second_parallel() {
        use cadmpeg_ir::design::ops::sketch::Operand;
        use cadmpeg_test_support::design;
        let mut ir = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([0.0, 4.0], [10.0, 4.0]),
            design::line([0.0, 0.0], [0.0, 4.0]),
        ]);
        let line = |key: &str| Operand::Entity(design::entity_id(key));
        for (key, a, b) in [
            ("p0", "Sketch-0", "Sketch-2"),
            ("p1", "Sketch-1", "Sketch-2"),
        ] {
            design::push_constraint(
                &mut ir,
                "Sketch",
                key,
                SketchRelation::Perpendicular {
                    a: line(a),
                    b: line(b),
                },
            );
        }
        design::push_constraint(
            &mut ir,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-1", 4.0, None),
        );
        assert_eq!(
            constraint_kinds(&ir),
            [
                "perpendicular",
                "perpendicular",
                "point_line_distance",
                "coincident",
                "coincident"
            ]
        );
    }

    #[test]
    fn non_parallel_same_line_mismatch_and_collinear_zero_stay_refused() {
        use cadmpeg_test_support::design;
        let mut crossed = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([0.0, 0.0], [10.0, 4.0]),
        ]);
        design::push_constraint(
            &mut crossed,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-1", 4.0, None),
        );
        assert!(refused(&crossed).contains("unsupported operands"));

        let mut same = line_sketch(vec![design::line([0.0, 0.0], [10.0, 0.0])]);
        design::push_constraint(
            &mut same,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-0", 4.0, None),
        );
        assert!(refused(&same).contains("unsupported operands"));

        let mut mismatch = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([0.0, 4.0], [10.0, 4.0]),
        ]);
        design::push_constraint(
            &mut mismatch,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-1", 9.0, None),
        );
        assert!(refused(&mismatch).contains("unsupported operands"));

        let mut collinear = line_sketch(vec![
            design::line([0.0, 0.0], [10.0, 0.0]),
            design::line([2.0, 0.0], [12.0, 0.0]),
        ]);
        design::push_constraint(
            &mut collinear,
            "Sketch",
            "gap",
            distance("Sketch-0", "Sketch-1", 0.0, None),
        );
        assert!(refused(&collinear).contains("unsupported operands"));
    }
}
