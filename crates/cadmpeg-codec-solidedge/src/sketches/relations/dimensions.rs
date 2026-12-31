// SPDX-License-Identifier: Apache-2.0
//! Sketch dimension constraints (`CLSID_JDim`, `docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::stated_relation::ascending;
use cadmpeg_ir::design::stated_relation::CurvePoint;
use std::f64::consts::TAU;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::sketch_measure::{Shape, Straight, Tolerance};
use cadmpeg_ir::scalar::{Angle, Length};

use super::origin_proxy;
use super::{constraint_id, point_number_selector, MemberOutcome, PointKind, RelationCtx};
use crate::counted_span;
use crate::dimension::diameter as diameter_of;
use crate::layout::{
    sketch_dim_after_operands, sketch_dim_compact_operand, sketch_dim_header,
    sketch_dim_legacy_counts, sketch_dim_legacy_operand, sketch_dim_operand,
    sketch_dim_short_operand,
};
use crate::proxy::PROXY_CLASS;
use crate::psm::Object;
use crate::units::MM_PER_M;

const DIM_CLASS: &str = "CLSID_JDim";

// resource-cap: MAX_OPERANDS = 1
const MAX_OPERANDS: usize = 4;

/// How an operand entry names a point of its curve.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Points {
    /// A keypoint selector at this entry offset.
    Selector(usize),
    /// A point index at this entry offset.
    Index(usize),
    Unstored,
}

struct Form {
    /// Header offset of the operand count.
    count: usize,
    /// Length of an operand entry.
    entry: usize,
    points: Points,
    /// Whether another form can read the record when the value of this one
    /// disagrees with the saved geometry.
    older: bool,
    /// Whether the word before the value names a reference line.
    reference_line: bool,
    /// Whether the offset of the driving state is an assumption.
    state_assumed: bool,
}

const fn current(count: usize) -> Form {
    Form {
        count,
        entry: sketch_dim_operand::LEN,
        points: Points::Selector(sketch_dim_operand::SELECTOR),
        older: false,
        reference_line: false,
        state_assumed: false,
    }
}

const fn older(count: usize, entry: usize, points: Points) -> Form {
    Form {
        count,
        entry,
        points,
        older: true,
        reference_line: true,
        state_assumed: false,
    }
}

/// The record forms in the order in which the decoder tries them (§5.5).
static FORMS: [Form; 11] = [
    current(144),
    current(140),
    current(136),
    current(124),
    current(120),
    current(104),
    older(
        sketch_dim_legacy_counts::STANDARD,
        sketch_dim_legacy_operand::LEN,
        Points::Index(sketch_dim_legacy_operand::POINT_INDEX),
    ),
    older(
        sketch_dim_legacy_counts::STANDARD,
        sketch_dim_operand::LEN,
        Points::Selector(sketch_dim_operand::SELECTOR),
    ),
    Form {
        state_assumed: true,
        ..older(
            sketch_dim_legacy_counts::COMPACT,
            sketch_dim_compact_operand::LEN,
            Points::Selector(sketch_dim_compact_operand::SELECTOR),
        )
    },
    Form {
        state_assumed: true,
        ..older(
            sketch_dim_legacy_counts::SHORT,
            sketch_dim_short_operand::LEN,
            Points::Unstored,
        )
    },
    Form {
        older: true,
        ..current(sketch_dim_legacy_counts::REDUCED)
    },
];

const NO_SELECTOR: &str = "operand entry stores no keypoint selector";
const NO_LAYOUT: &str = "unsupported record layout";

const KIND_LINEAR: u8 = 1;
const KIND_RADIUS: u8 = 2;
const KIND_ANGLE: u8 = 3;
const KIND_DIAMETER: u8 = 4;
const KIND_DIAMETER_ALT: u8 = 5;

const DIM_AXIS_MASK: u8 = 0x05;
const DIM_AXIS_HORIZ: u8 = 0x00;
const DIM_AXIS_ALIGNED: u8 = 0x01;
const DIM_AXIS_VERT: u8 = 0x04;
const DIM_RADIAL_DIFF_BIT: u8 = 0x80;

const EPS_DIM_MM: f64 = 1e-3;
const EPS_ANG_RAD: f64 = 1e-4;
const EPS_PARALLEL: f64 = 1e-5;

struct OperandEntry {
    entity: u32,
    selector: u32,
}

struct ParsedDim {
    form: &'static Form,
    kind: u8,
    orientation: u8,
    radial_flag: u8,
    operands: Vec<OperandEntry>,
    value: f64,
    driving: bool,
    reference_line: Option<u32>,
}

/// A dimension that does not read, with the operands of the last operand list
/// that parses.
struct UnreadDim {
    reason: &'static str,
    operands: Vec<u32>,
}

impl From<&'static str> for UnreadDim {
    fn from(reason: &'static str) -> Self {
        Self {
            reason,
            operands: Vec::new(),
        }
    }
}

/// The operands that the dimension `bytes` names.
pub(super) fn operand_ids(rctx: &RelationCtx<'_, '_>, class: &str, bytes: &[u8]) -> Vec<u32> {
    if class != DIM_CLASS {
        return Vec::new();
    }
    match parse_dim(rctx, bytes) {
        Ok(readings) => readings
            .iter()
            .flat_map(|dim| dim.operands.iter().map(|operand| operand.entity))
            .collect(),
        Err(unread) => unread.operands,
    }
}

enum Fit {
    Reads(ParsedDim),
    MissingOperand(UnreadDim),
    No,
}

/// The selector of the point that `index` names on the curve `entity`.
fn indexed_selector(rctx: &RelationCtx<'_, '_>, entity: u32, index: u32) -> Option<u32> {
    let (_, curve) = rctx.sketch.curves.get(&entity)?;
    point_number_selector(curve, index)
}

fn read_operands(
    rctx: &RelationCtx<'_, '_>,
    rows: &[u8],
    form: &Form,
    count: usize,
) -> Option<Vec<OperandEntry>> {
    let mut operands = Vec::with_capacity(count);
    for row in rows.chunks_exact(form.entry) {
        let entity = View::u32_le_at(row, sketch_dim_operand::ENTITY).filter(|id| *id != 0)?;
        rctx.cluster.object(entity)?;
        let selector = match form.points {
            Points::Selector(at) => View::u32_le_at(row, at)?,
            Points::Index(at) if count == 2 => {
                indexed_selector(rctx, entity, View::u32_le_at(row, at)?)?
            }
            Points::Index(_) | Points::Unstored => 0,
        };
        operands.push(OperandEntry { entity, selector });
    }
    Some(operands)
}

fn read_form(
    rctx: &RelationCtx<'_, '_>,
    bytes: &[u8],
    (kind, orientation, radial_flag): (u8, u8, u8),
    form: &'static Form,
) -> Fit {
    let Some((rows, end)) = counted_span(bytes, form.count, form.entry) else {
        return Fit::No;
    };
    let Some(count) = rows
        .len()
        .checked_div(form.entry)
        .filter(|count| (1..=MAX_OPERANDS).contains(count))
    else {
        return Fit::No;
    };
    let Some(value) = end
        .checked_add(sketch_dim_after_operands::VALUE)
        .and_then(|at| View::f64_le_at(bytes, at))
        .filter(|value| value.is_finite())
    else {
        return Fit::No;
    };
    let Some(operands) = read_operands(rctx, rows, form, count) else {
        return Fit::No;
    };
    let ids: Vec<u32> = operands.iter().map(|operand| operand.entity).collect();
    let in_sketch = |id: &&u32| rctx.sketch.curves.contains_key(*id);
    let curves = ids.iter().filter(in_sketch).count();
    let is_proxy = |id: &&u32| {
        !in_sketch(id)
            && rctx
                .cluster
                .object_of_class(rctx.types, **id, PROXY_CLASS)
                .is_some()
    };
    let to_proxy = kind == KIND_LINEAR
        && count == 2
        && curves == 1
        && ids.iter().filter(is_proxy).count() == 1;
    if curves != count && !to_proxy {
        return Fit::MissingOperand(UnreadDim {
            reason: rctx.missing_operand_reason(&ids),
            operands: ids,
        });
    }
    let flag = |at: usize| bytes.get(at).is_some_and(|flags| flags & 1 != 0);
    let orientation = if kind == KIND_LINEAR && matches!(form.points, Points::Index(_)) {
        let axis = if flag(sketch_dim_header::MEASURE) {
            orientation & DIM_AXIS_VERT
        } else {
            DIM_AXIS_ALIGNED
        };
        (orientation & DIM_RADIAL_DIFF_BIT) | axis
    } else {
        orientation
    };
    Fit::Reads(ParsedDim {
        form,
        kind,
        orientation,
        radial_flag,
        operands,
        value,
        driving: flag(sketch_dim_header::STATE),
        reference_line: end
            .checked_add(sketch_dim_after_operands::REFERENCE_LINE)
            .filter(|_| form.reference_line)
            .and_then(|at| View::u32_le_at(bytes, at))
            .filter(|id| *id != 0),
    })
}

/// The readings of the record in the order of [`FORMS`]. The first current
/// form that fits is the only reading.
fn parse_dim(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Result<Vec<ParsedDim>, UnreadDim> {
    let (Some(&kind), Some(&orientation), Some(&radial_flag)) = (
        bytes.get(sketch_dim_header::KIND),
        bytes.get(sketch_dim_header::ORIENTATION),
        bytes.get(sketch_dim_header::RADIAL_FLAG),
    ) else {
        return Err("unexpected record length".into());
    };
    let mut unread = UnreadDim::from(NO_LAYOUT);
    let mut readings = Vec::new();
    for form in &FORMS {
        match read_form(rctx, bytes, (kind, orientation, radial_flag), form) {
            Fit::Reads(dim) if !form.older => return Ok(vec![dim]),
            Fit::Reads(dim) => readings.push(dim),
            Fit::MissingOperand(missing) => unread = missing,
            Fit::No => {}
        }
    }
    if readings.is_empty() {
        return Err(unread);
    }
    Ok(readings)
}

/// Whether the two selected points of `dim` give its value.
fn points_agree(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim) -> bool {
    let [first, second] = dim.operands.as_slice() else {
        return false;
    };
    let v_mm = dim.value * MM_PER_M;
    let fits = |measured: f64| (measured - v_mm).abs() <= EPS_DIM_MM;
    let point = |op: &OperandEntry| {
        let plan = rctx.keypoints.plan(rctx.sketch, op.entity, op.selector)?;
        rctx.keypoints.coords(&plan)
    };
    if let Some(reference) = dim.reference_line {
        let other = if reference == first.entity {
            second
        } else {
            first
        };
        return rctx
            .sketch
            .curves
            .get(&reference)
            .and_then(|(_, line)| Shape::of_planar(line))
            .zip(point(other))
            .and_then(|(line, (u, v))| line.distance(Shape::point([u, v])))
            .is_some_and(fits);
    }
    let (Some(a), Some(b)) = (point(first), point(second)) else {
        return false;
    };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    match dim.orientation & DIM_AXIS_MASK {
        DIM_AXIS_HORIZ => fits(dx.abs()),
        DIM_AXIS_VERT => fits(dy.abs()),
        DIM_AXIS_ALIGNED => fits(dx.hypot(dy)),
        _ => fits(dx.abs()) || fits(dy.abs()) || fits(dx.hypot(dy)),
    }
}

/// Whether the keypoint selectors of the record give the value of the emitted
/// distance `dim` at other points than its point indices.
fn points_are_assumed(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim, readings: &[ParsedDim]) -> bool {
    if !matches!(dim.form.points, Points::Index(_)) {
        return false;
    }
    let Some(SketchRelation::Distance { a, b, .. }) = rctx
        .out
        .constraints
        .last()
        .map(|constraint| &constraint.relation)
    else {
        return false;
    };
    let [first, second] = dim.operands.as_slice() else {
        return false;
    };
    if first.entity == second.entity {
        return false;
    }
    let whole = |entity: u32| {
        rctx.sketch.curves.get(&entity).is_some_and(|(curve, _)| {
            [a, b]
                .into_iter()
                .any(|operand| matches!(operand, Operand::Entity(id) if id == curve))
        })
    };
    readings
        .iter()
        .filter(|other| {
            other.form.count == dim.form.count && matches!(other.form.points, Points::Selector(_))
        })
        .any(|other| {
            let differs = dim
                .operands
                .iter()
                .zip(&other.operands)
                .any(|(index, named)| index.selector != named.selector && !whole(index.entity));
            differs && points_agree(rctx, other)
        })
}

fn count_assumed(count: &mut usize) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("assumed sketch dimension count overflows"))?;
    Ok(())
}

pub(super) fn project_member(
    rctx: &mut RelationCtx<'_, '_>,
    class: &str,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    if class != DIM_CLASS {
        return Ok(None);
    }
    let readings = match parse_dim(rctx, object.bytes) {
        Ok(readings) => readings,
        Err(unread) => return Ok(Some(MemberOutcome::Unread(unread.reason))),
    };
    let mut refusal = None;
    for dim in &readings {
        let outcome = project_reading(rctx, object, dim)?;
        if !matches!(outcome, MemberOutcome::Emitted) {
            refusal = refusal.or(Some(outcome));
            continue;
        }
        if let Some(constraint) = rctx.out.constraints.last_mut() {
            constraint.native_options.insert(
                cadmpeg_ir::codec_name!("solidedge:dimension-driven"),
                NativeOption::Bool(Dimension::Literal(!dim.driving)),
            );
        }
        if dim.form.state_assumed {
            count_assumed(&mut rctx.out.assumed_states)?;
        }
        if points_are_assumed(rctx, dim, &readings) {
            count_assumed(&mut rctx.out.assumed_points)?;
        }
        return Ok(Some(outcome));
    }
    Ok(refusal.or(Some(MemberOutcome::Unread(NO_LAYOUT))))
}

fn project_reading(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    let unstated_points = dim.form.points == Points::Unstored && dim.operands.len() == 2;
    match dim.kind {
        KIND_LINEAR => {
            let outcome = project_linear(rctx, object.id, dim)?;
            if unstated_points && !matches!(outcome, MemberOutcome::Emitted) {
                return Ok(MemberOutcome::Unread(NO_SELECTOR));
            }
            Ok(outcome)
        }
        KIND_RADIUS => project_radial(rctx, object, dim, false),
        KIND_DIAMETER | KIND_DIAMETER_ALT => project_radial(rctx, object, dim, true),
        KIND_ANGLE if unstated_points => Ok(MemberOutcome::Unread(NO_SELECTOR)),
        KIND_ANGLE => project_angle(rctx, object.id, dim),
        _ => Ok(MemberOutcome::Unread("unsupported dimension kind")),
    }
}

fn saved_line(curve: &PlanarCurve) -> Option<Straight> {
    match Shape::of_planar(curve)? {
        Shape::Line(line) if line.length > Some(EPS_DIM_MM) => Some(line),
        _ => None,
    }
}

pub(super) struct SavedGeometry;

impl Tolerance for SavedGeometry {
    fn length(&self, _: f64) -> f64 {
        EPS_DIM_MM
    }

    fn angle(&self, _: f64) -> f64 {
        EPS_ANG_RAD
    }
}

fn project_linear(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    let v_mm = dim.value * MM_PER_M;
    if !v_mm.is_finite() || v_mm < 0.0 {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    }
    let Some(length) = Length::new(v_mm) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let op0 = &dim.operands[0];
    let same_line = dim.operands.len() == 1
        || (dim.operands.len() == 2 && op0.entity == dim.operands[1].entity);
    if same_line {
        let Some((_, PlanarCurve::Line { start, end })) = rctx.sketch.curves.get(&op0.entity)
        else {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        };
        let (a, b) = (start.get(), end.get());
        let (du, dv) = (b.u - a.u, b.v - a.v);
        let fits = |measured: f64| (measured - v_mm).abs() <= EPS_DIM_MM;
        let by_extent = dim.form.older && v_mm > EPS_DIM_MM;
        let (axis, along) = match dim.orientation & DIM_AXIS_MASK {
            _ if fits(du.hypot(dv)) => (DistanceAxis::Aligned, [0.0; 2]),
            DIM_AXIS_HORIZ if by_extent && fits(du.abs()) => (DistanceAxis::Horizontal, [a.u, b.u]),
            DIM_AXIS_VERT if by_extent && fits(dv.abs()) => (DistanceAxis::Vertical, [a.v, b.v]),
            _ => {
                return Ok(MemberOutcome::Disagrees(
                    "stored length disagrees with line length",
                ));
            }
        };
        let (Some(p0), Some(p1)) = (
            rctx.keypoints.plan_canonical(
                rctx.sketch,
                op0.entity,
                PointKind::Curve(CurvePoint::Start),
            ),
            rctx.keypoints.plan_canonical(
                rctx.sketch,
                op0.entity,
                PointKind::Curve(CurvePoint::End),
            ),
        ) else {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        };
        let start_id = rctx.keypoints.realize(rctx.ctx, p0, rctx.out)?;
        let end_id = rctx.keypoints.realize(rctx.ctx, p1, rctx.out)?;
        let [a_id, b_id] = ascending([start_id, end_id], along);
        rctx.emit(
            constraint_id(rctx.source_profile, member),
            "project Solid Edge sketch linear dimension",
            SketchRelation::Distance {
                a: Operand::Entity(a_id),
                b: Operand::Entity(b_id),
                along: Some(axis),
                doubled: None,
                value: Dimension::Literal(length),
            },
        )?;
        return Ok(MemberOutcome::Emitted);
    }
    if dim.operands.len() != 2 {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    if dim.radial_flag != 0 || (dim.orientation & DIM_RADIAL_DIFF_BIT) != 0 {
        return Ok(MemberOutcome::Unread("radial difference between curves"));
    }
    if let Some(reference) = dim.reference_line {
        let other = if reference == op0.entity {
            &dim.operands[1]
        } else if reference == dim.operands[1].entity {
            op0
        } else {
            return Ok(MemberOutcome::Unread("reference line is not an operand"));
        };
        let line = rctx.sketch.curves.get(&reference);
        if let Some((line_id, line)) = line.filter(|_| other.selector != 0) {
            if !matches!(line, PlanarCurve::Line { .. }) {
                return Ok(MemberOutcome::Unread("reference operand is not a line"));
            }
            let Some(plan) = rctx
                .keypoints
                .plan(rctx.sketch, other.entity, other.selector)
            else {
                return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
            };
            let Some(point) = rctx.keypoints.coords(&plan) else {
                return Ok(MemberOutcome::Unread("unsupported operand type"));
            };
            let Some(distance) = Shape::of_planar(line)
                .and_then(|line| line.distance(Shape::point([point.0, point.1])))
            else {
                return Ok(MemberOutcome::Unread("unsupported operand type"));
            };
            if (distance - v_mm).abs() > EPS_DIM_MM {
                return Ok(MemberOutcome::Disagrees(
                    "stored distance disagrees with reference line",
                ));
            }
            let line_id = line_id.clone();
            let point_id = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
            rctx.emit(
                constraint_id(rctx.source_profile, member),
                "project Solid Edge sketch reference-line dimension",
                SketchRelation::Distance {
                    a: Operand::Entity(line_id),
                    b: Operand::Entity(point_id),
                    along: Some(DistanceAxis::Aligned),
                    doubled: None,
                    value: Dimension::Literal(length),
                },
            )?;
            return Ok(MemberOutcome::Emitted);
        }
    }
    let op1 = &dim.operands[1];
    let has_0 = rctx.sketch.curves.contains_key(&op0.entity);
    let has_1 = rctx.sketch.curves.contains_key(&op1.entity);
    if has_0 ^ has_1 {
        let (curve_op, proxy_op, proxy_first) = if has_0 {
            (op0, op1, false)
        } else {
            (op1, op0, true)
        };
        if let Some(line) = origin_proxy::resolve_ref_plane_line(
            rctx.cluster,
            rctx.types,
            rctx.listed_index,
            rctx.sketch.user_object,
            &rctx.sketch.frame,
            proxy_op.entity,
        )
        .or_else(|| {
            origin_proxy::resolve_projected_line(
                rctx.cluster,
                rctx.types,
                &rctx.sketch.frame,
                proxy_op.entity,
            )
        }) {
            if let Some((curve_id, PlanarCurve::Line { start, end })) =
                rctx.sketch.curves.get(&curve_op.entity)
            {
                let (p0, p1) = (start.get(), end.get());
                if line.line_parallel((p0.u, p0.v), (p1.u, p1.v))
                    && [p0, p1].iter().all(|p| {
                        (line.signed_distance((p.u, p.v)).abs() - v_mm).abs() <= EPS_DIM_MM
                    })
                {
                    let curve_operand = Operand::Entity(curve_id.clone());
                    let (a, b) = if proxy_first {
                        (line.operand, curve_operand)
                    } else {
                        (curve_operand, line.operand)
                    };
                    rctx.emit(
                        constraint_id(rctx.source_profile, member),
                        "project Solid Edge sketch parallel-line dimension",
                        SketchRelation::Distance {
                            a,
                            b,
                            along: Some(DistanceAxis::Aligned),
                            doubled: None,
                            value: Dimension::Literal(length),
                        },
                    )?;
                    return Ok(MemberOutcome::Emitted);
                }
            }
            if let Some(plan) = rctx
                .keypoints
                .plan(rctx.sketch, curve_op.entity, curve_op.selector)
            {
                if rctx
                    .keypoints
                    .coords(&plan)
                    .is_some_and(|pt| (line.signed_distance(pt).abs() - v_mm).abs() <= EPS_DIM_MM)
                {
                    let pt_id = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
                    let pt_operand = Operand::Entity(pt_id);
                    let (a, b) = if proxy_first {
                        (line.operand, pt_operand)
                    } else {
                        (pt_operand, line.operand)
                    };
                    rctx.emit(
                        constraint_id(rctx.source_profile, member),
                        "project Solid Edge sketch keypoint distance dimension",
                        SketchRelation::Distance {
                            a,
                            b,
                            along: Some(DistanceAxis::Aligned),
                            doubled: None,
                            value: Dimension::Literal(length),
                        },
                    )?;
                    return Ok(MemberOutcome::Emitted);
                }
            }
        }
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[op0.entity, op1.entity]),
        ));
    }
    let (Some((id0, c0)), Some((id1, c1))) = (
        rctx.sketch.curves.get(&op0.entity),
        rctx.sketch.curves.get(&op1.entity),
    ) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    if let (Some(l0), Some(l1)) = (saved_line(c0), saved_line(c1)) {
        let at_distance = |from: Straight, line: Straight| {
            line.end()
                .into_iter()
                .chain([line.through])
                .all(|point| (from.distance(point) - v_mm).abs() <= EPS_DIM_MM)
        };
        if l0.sine(l1) <= EPS_PARALLEL && at_distance(l0, l1) && at_distance(l1, l0) {
            let relation = SketchRelation::Distance {
                a: Operand::Entity(id0.clone()),
                b: Operand::Entity(id1.clone()),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: Dimension::Literal(length),
            };
            rctx.emit(
                constraint_id(rctx.source_profile, member),
                "project Solid Edge sketch parallel-line dimension",
                relation,
            )?;
            return Ok(MemberOutcome::Emitted);
        }
    }
    let (Some(plan0), Some(plan1)) = (
        rctx.keypoints.plan(rctx.sketch, op0.entity, op0.selector),
        rctx.keypoints.plan(rctx.sketch, op1.entity, op1.selector),
    ) else {
        return Ok(MemberOutcome::Unread("unsupported keypoint selector"));
    };
    let (Some(q0), Some(q1)) = (rctx.keypoints.coords(&plan0), rctx.keypoints.coords(&plan1))
    else {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    };
    let dx = q1.0 - q0.0;
    let dy = q1.1 - q0.1;
    let dist = dx.hypot(dy);
    let m_dist = (dist - v_mm).abs() <= EPS_DIM_MM;
    let m_dx = (dx.abs() - v_mm).abs() <= EPS_DIM_MM;
    let m_dy = (dy.abs() - v_mm).abs() <= EPS_DIM_MM;
    let (axis, along) = match dim.orientation & DIM_AXIS_MASK {
        DIM_AXIS_HORIZ => {
            if !m_dx {
                return Ok(MemberOutcome::Disagrees(
                    "stored horizontal distance disagrees with saved geometry",
                ));
            }
            (DistanceAxis::Horizontal, [q0.0, q1.0])
        }
        DIM_AXIS_VERT => {
            if !m_dy {
                return Ok(MemberOutcome::Disagrees(
                    "stored vertical distance disagrees with saved geometry",
                ));
            }
            (DistanceAxis::Vertical, [q0.1, q1.1])
        }
        DIM_AXIS_ALIGNED => {
            if !m_dist {
                return Ok(MemberOutcome::Disagrees(
                    "stored aligned distance disagrees with saved geometry",
                ));
            }
            (DistanceAxis::Aligned, [0.0; 2])
        }
        _ => {
            if m_dist && !m_dx && !m_dy {
                (DistanceAxis::Aligned, [0.0; 2])
            } else if m_dx && !m_dy && !m_dist {
                (DistanceAxis::Horizontal, [q0.0, q1.0])
            } else if m_dy && !m_dx && !m_dist {
                (DistanceAxis::Vertical, [q0.1, q1.1])
            } else if m_dist || m_dx || m_dy {
                return Ok(MemberOutcome::Unread("ambiguous linear axis mode"));
            } else {
                return Ok(MemberOutcome::Disagrees(
                    "stored distance disagrees with saved geometry",
                ));
            }
        }
    };
    let e0 = rctx.keypoints.realize(rctx.ctx, plan0, rctx.out)?;
    let e1 = rctx.keypoints.realize(rctx.ctx, plan1, rctx.out)?;
    let [a_id, b_id] = ascending([e0, e1], along);
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch keypoint distance dimension",
        SketchRelation::Distance {
            a: Operand::Entity(a_id),
            b: Operand::Entity(b_id),
            along: Some(axis),
            doubled: None,
            value: Dimension::Literal(length),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}

fn project_radial(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    dim: &ParsedDim,
    diameter: bool,
) -> Result<MemberOutcome, CodecError> {
    if dim.operands.len() != 1 || dim.value <= 0.0 {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    let op = &dim.operands[0];
    let Some((id, curve)) = rctx.sketch.curves.get(&op.entity) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    let radius = match curve {
        PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. } => radius.get(),
        PlanarCurve::Point(_) if diameter => {
            return Ok(MemberOutcome::Unread("hole diameter operand"));
        }
        _ => return Ok(MemberOutcome::Unread("unsupported operand type")),
    };
    let id = id.clone();
    let (measure, target_mm) = if diameter {
        let tail = crate::dimension::parse_jdim_tail(rctx.ctx, object.bytes).map(|(tail, _)| tail);
        let circle = 2.0 * radius / MM_PER_M;
        let Some((stated, _)) = diameter_of(object.bytes, Some(dim.value), tail, Some(circle))
        else {
            return Ok(MemberOutcome::Unread("unexpected record length"));
        };
        if stated <= 0.0 {
            return Ok(MemberOutcome::Unread("invalid dimension value"));
        }
        let diam_mm = stated * MM_PER_M;
        if (diam_mm - 2.0 * radius).abs() > EPS_DIM_MM {
            return Ok(MemberOutcome::Disagrees(
                "stored diameter disagrees with circle radius",
            ));
        }
        (RadialMeasure::Diameter, diam_mm)
    } else {
        let stored_mm = dim.value * MM_PER_M;
        if (stored_mm - radius).abs() > EPS_DIM_MM {
            return Ok(MemberOutcome::Disagrees(
                "stored radius disagrees with circle radius",
            ));
        }
        (RadialMeasure::Radius, stored_mm)
    };
    let Some(length) = Length::new(target_mm) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch radial dimension",
        SketchRelation::Radial {
            of: id,
            measure,
            value: Dimension::Literal(length),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}

fn project_angle(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    if dim.operands.len() != 2 || dim.value <= 0.0 || dim.value >= TAU {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    }
    let (op0, op1) = (&dim.operands[0], &dim.operands[1]);
    if op0.entity == op1.entity {
        return Ok(MemberOutcome::Unread("self-referencing angle"));
    }
    let (Some((id0, c0)), Some((id1, c1))) = (
        rctx.sketch.curves.get(&op0.entity),
        rctx.sketch.curves.get(&op1.entity),
    ) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    let (Some(l0), Some(l1)) = (saved_line(c0), saved_line(c1)) else {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    };
    if !l0.at_angle(l1, dim.value, &SavedGeometry).holds() {
        return Ok(MemberOutcome::Disagrees(
            "stored angle disagrees with line angle",
        ));
    }
    let Some(angle) = Angle::new(dim.value) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let (id0, id1) = (id0.clone(), id1.clone());
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch angular dimension",
        SketchRelation::Angle {
            between: AngleOperands::Between([Operand::Entity(id0), Operand::Entity(id1)]),
            sector: None,
            value: Dimension::Literal(angle),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}
