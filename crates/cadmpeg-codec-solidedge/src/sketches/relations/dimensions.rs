// SPDX-License-Identifier: Apache-2.0
//! Sketch dimension constraints (`CLSID_JDim`, `docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::design::stated_relation::ascending;
use cadmpeg_ir::design::stated_relation::CurvePoint;
use std::f64::consts::TAU;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DistanceAxis, Operand, Planar, PlanarCurve, RadialMeasure, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::sketch_measure::{Shape, Straight, Tolerance};
use cadmpeg_ir::scalar::{Angle, Length};

use super::projected;
use super::{
    constraint_id, extreme_points, point_number_selector, HoleDiameter, MemberOutcome, PointKind,
    PointPlan, RelationCtx,
};
use crate::counted_span;
use crate::dimension::{diameter as diameter_of, parse_jdim_tail};
use crate::layout::{
    sketch_dim_after_operands, sketch_dim_compact_operand, sketch_dim_header,
    sketch_dim_legacy_counts, sketch_dim_legacy_operand, sketch_dim_operand,
    sketch_dim_short_operand,
};
use crate::proxy::PROXY_CLASS;
use crate::psm::Object;
use crate::sketches::HOLE_2D_CLASS;
use crate::units::MM_PER_M;

mod to_projected;

const DIM_CLASS: &str = "CLSID_JDim";

// resource-cap: MAX_OPERANDS = 1
const MAX_OPERANDS: usize = 4;

/// How an operand entry names a point of its curve.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Points {
    /// A keypoint selector at this entry offset.
    Selector(usize),
    /// A point index at this entry offset.
    Index(usize, IndexEntry),
}

/// The entry that holds a point index.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IndexEntry {
    /// The entry also has room for a keypoint selector. The measure flag of the
    /// header then selects between an axis distance and an aligned one.
    WithSelector,
    /// The index is the only point field, and the orientation flags have the
    /// meaning that they have with a keypoint selector.
    Alone,
}

/// The records of a form in which the word before the value names a reference
/// line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReferenceLine {
    Every,
    /// Those with a projected curve as an operand, and those of kind `9`. In a
    /// linear record between two sketch curves the use of the word is assumed.
    ToProjected,
    None,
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
    reference_line: ReferenceLine,
    /// Whether the offset of the driving state is an assumption.
    state_assumed: bool,
}

const fn current(count: usize) -> Form {
    Form {
        count,
        entry: sketch_dim_operand::LEN,
        points: Points::Selector(sketch_dim_operand::SELECTOR),
        older: false,
        reference_line: match count {
            144 | 124 | sketch_dim_legacy_counts::REDUCED => ReferenceLine::ToProjected,
            _ => ReferenceLine::None,
        },
        state_assumed: false,
    }
}

const fn older(count: usize, entry: usize, points: Points) -> Form {
    Form {
        count,
        entry,
        points,
        older: true,
        reference_line: ReferenceLine::Every,
        state_assumed: false,
    }
}

impl Form {
    fn index_alone(&self) -> bool {
        matches!(self.points, Points::Index(_, IndexEntry::Alone))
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
        Points::Index(
            sketch_dim_legacy_operand::POINT_INDEX,
            IndexEntry::WithSelector,
        ),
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
            Points::Index(sketch_dim_short_operand::POINT_INDEX, IndexEntry::Alone),
        )
    },
    Form {
        older: true,
        ..current(sketch_dim_legacy_counts::REDUCED)
    },
];

const ANGLE_OF_INDICES: &str = "angle in a record without keypoint selectors";
const ASSUMED_INDEX: &str = "saved geometry does not confirm the point index";
const NO_LAYOUT: &str = "unsupported record layout";
const NO_POINT: &str = "unsupported keypoint selector";
const NOT_AN_OPERAND: &str = "reference line is not an operand";
const NOT_A_LINE: &str = "reference operand is not a line";
const ANGLE_COUNT: &str = "unsupported angle operand count";
const ANGLE_RANGE: &str = "angle value outside zero to a full turn";
const ANGLE_OPERAND: &str = "angle operand is not a line";
const ANGLE_FORM: &str = "angle with one operand in a record form without a known axis bit";
const ANGLE_REFERENCE: &str = "angle with one operand and an unknown reference word";

const KIND_LINEAR: u8 = 1;
const KIND_RADIUS: u8 = 2;
const KIND_ANGLE: u8 = 3;
const KIND_DIAMETER: u8 = 4;
const KIND_DIAMETER_ALT: u8 = 5;
const KIND_TO_REFERENCE: u8 = 9;

const DIM_AXIS_MASK: u8 = 0x05;
const DIM_AXIS_HORIZ: u8 = 0x00;
const DIM_AXIS_ALIGNED: u8 = 0x01;
const DIM_AXIS_VERT: u8 = 0x04;
const DIM_RADIAL_DIFF_BIT: u8 = 0x80;
/// Set when an angle with one operand is from the y axis of the sketch, clear
/// when it is from the x axis.
const ANGLE_FROM_Y: u8 = 0x04;

const EPS_DIM_MM: f64 = 1e-3;
const EPS_ANG_RAD: f64 = 1e-4;
const EPS_PARALLEL: f64 = 1e-5;

/// The selector of an entry whose point index names no point of its curve.
const SEL_UNNAMED: u32 = u32::MAX;
/// The point index whose meaning is an assumption where the entry has no
/// keypoint selector.
const ASSUMED_POINT_INDEX: u32 = 2;

#[derive(Clone)]
struct OperandEntry {
    entity: u32,
    selector: u32,
    /// Whether the meaning of the point index is an assumption.
    index_assumed: bool,
}

#[derive(Clone)]
struct ParsedDim {
    form: &'static Form,
    kind: u8,
    orientation: u8,
    radial_flag: u8,
    operands: Vec<OperandEntry>,
    value: f64,
    driving: bool,
    /// The word before the value, when it is not zero.
    reference_word: Option<u32>,
    reference_line: Option<u32>,
    /// The reference word of a record in which its meaning is an assumption.
    assumed_reference: Option<u32>,
    /// Whether one of the two operands is a topology proxy.
    projected: bool,
}

impl ParsedDim {
    /// The sketch axis that the orientation flags select.
    fn flag_axis(&self) -> Option<DistanceAxis<Planar>> {
        match self.orientation & DIM_AXIS_MASK {
            DIM_AXIS_HORIZ => Some(DistanceAxis::Horizontal),
            DIM_AXIS_VERT => Some(DistanceAxis::Vertical),
            _ => None,
        }
    }

    /// Whether a measured point has an index that names no point or that is read
    /// by an assumption.
    fn has_uncertain_point(&self) -> bool {
        self.form.index_alone()
            && self
                .operands
                .iter()
                .filter(|operand| self.reference_line != Some(operand.entity))
                .any(|operand| operand.index_assumed || operand.selector == SEL_UNNAMED)
    }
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
    if let Some((_, curve)) = rctx.sketch.curves.get(&entity) {
        return point_number_selector(curve, index);
    }
    point_number_selector(&projected::resolve(rctx, entity)?.curve, index)
}

fn read_operands(
    rctx: &RelationCtx<'_, '_>,
    rows: &[u8],
    form: &Form,
    count: usize,
) -> Option<Vec<OperandEntry>> {
    let mut operands = Vec::new();
    for row in rows.chunks_exact(form.entry) {
        let entity = View::u32_le_at(row, sketch_dim_operand::ENTITY).filter(|id| *id != 0)?;
        rctx.cluster.object(entity)?;
        let (selector, index_assumed) = match form.points {
            Points::Selector(at) => (View::u32_le_at(row, at)?, false),
            Points::Index(at, entry) if count == 2 => {
                let index = View::u32_le_at(row, at)?;
                let named = indexed_selector(rctx, entity, index);
                match entry {
                    IndexEntry::WithSelector => (named?, false),
                    IndexEntry::Alone => (
                        named.unwrap_or(SEL_UNNAMED),
                        named.is_some() && index == ASSUMED_POINT_INDEX,
                    ),
                }
            }
            Points::Index(..) => (0, false),
        };
        operands.push(OperandEntry {
            entity,
            selector,
            index_assumed,
        });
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
    let to_proxy = matches!(kind, KIND_LINEAR | KIND_ANGLE | KIND_TO_REFERENCE)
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
    let reference = end
        .checked_add(sketch_dim_after_operands::REFERENCE_LINE)
        .and_then(|at| View::u32_le_at(bytes, at))
        .filter(|id| *id != 0);
    let (reference_line, assumed_reference) = match form.reference_line {
        ReferenceLine::Every => (reference, None),
        ReferenceLine::ToProjected if to_proxy || kind == KIND_TO_REFERENCE => (reference, None),
        ReferenceLine::ToProjected if kind == KIND_LINEAR => (None, reference),
        ReferenceLine::ToProjected | ReferenceLine::None => (None, None),
    };
    let measure_flag = matches!(form.points, Points::Index(_, IndexEntry::WithSelector));
    let orientation = if kind == KIND_LINEAR && measure_flag {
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
        reference_word: reference,
        reference_line,
        assumed_reference,
        projected: to_proxy,
    })
}

/// The readings of the record in the order of [`FORMS`]. The first current
/// form that fits is the only reading. With a projected curve as an operand, the
/// keypoint selectors precede the point indices of the same record.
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
    if let [first, second, ..] = readings.as_mut_slice() {
        if first.projected && first.form.count == second.form.count {
            std::mem::swap(first, second);
        }
    }
    Ok(readings)
}

/// Whether the two points that `dim` states give its value.
fn points_agree(rctx: &RelationCtx<'_, '_>, dim: &ParsedDim) -> bool {
    let [first, second] = dim.operands.as_slice() else {
        return false;
    };
    let v_mm = dim.value * MM_PER_M;
    let fits = |measured: f64| (measured - v_mm).abs() <= EPS_DIM_MM;
    let point = |op: &OperandEntry| rctx.keypoints.coords(&plan_stated(rctx, op)?);
    let extreme = |op: &OperandEntry| extreme_points::selects(rctx, op.entity, op.selector);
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
            .filter(|(_, line)| {
                !extreme(other)
                    || saved_line(line)
                        .and_then(extreme_points::normal_axis)
                        .is_some()
            })
            .and_then(|(_, line)| Shape::of_planar(line))
            .zip(point(other))
            .and_then(|(line, (u, v))| line.distance(Shape::point([u, v])))
            .is_some_and(fits);
    }
    if (extreme(first) || extreme(second)) && dim.flag_axis().is_none() {
        return false;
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
    if !matches!(dim.form.points, Points::Index(..)) {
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
                .any(|(index, named)| {
                    let named = extreme_points::stated_selector(rctx, named.entity, named.selector);
                    index.selector != named && !whole(index.entity)
                });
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
        if matches!(&outcome, MemberOutcome::HoleDiameter(hole) if hole.agrees_with_hole()) {
            return Ok(Some(outcome));
        }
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
        let points_assumed = match dim.kind {
            KIND_LINEAR | KIND_TO_REFERENCE if dim.projected => {
                to_projected::points_are_assumed(rctx, dim, &readings)
            }
            _ => points_are_assumed(rctx, dim, &readings),
        };
        if points_assumed {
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
    match dim.kind {
        KIND_LINEAR | KIND_TO_REFERENCE => {
            let outcome = if dim.kind == KIND_LINEAR {
                project_linear(rctx, object.id, dim)?
            } else {
                project_to_reference(rctx, object, dim)?
            };
            if matches!(outcome, MemberOutcome::Emitted) {
                return Ok(outcome);
            }
            if project_assumed_reference(rctx, object.id, dim)? {
                return Ok(MemberOutcome::Emitted);
            }
            if matches!(outcome, MemberOutcome::Disagrees(_)) && dim.has_uncertain_point() {
                return Ok(MemberOutcome::Unread(ASSUMED_INDEX));
            }
            Ok(outcome)
        }
        KIND_RADIUS => project_radial(rctx, object, dim, false),
        KIND_DIAMETER | KIND_DIAMETER_ALT => project_radial(rctx, object, dim, true),
        KIND_ANGLE if dim.form.index_alone() && dim.operands.len() == 2 => {
            Ok(MemberOutcome::Unread(ANGLE_OF_INDICES))
        }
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

/// The axis along which two points a step `(dx, dy)` apart, in stored order,
/// have the distance `v_mm`, and whether the second point is the first of the
/// relation.
fn axis_between(
    orientation: u8,
    (dx, dy): (f64, f64),
    v_mm: f64,
) -> Result<(DistanceAxis<Planar>, bool), MemberOutcome> {
    let fits = |measured: f64| (measured - v_mm).abs() <= EPS_DIM_MM;
    let (m_dist, m_dx, m_dy) = (fits(dx.hypot(dy)), fits(dx.abs()), fits(dy.abs()));
    match orientation & DIM_AXIS_MASK {
        DIM_AXIS_HORIZ if m_dx => Ok((DistanceAxis::Horizontal, dx < 0.0)),
        DIM_AXIS_HORIZ => Err(MemberOutcome::Disagrees(
            "stored horizontal distance disagrees with saved geometry",
        )),
        DIM_AXIS_VERT if m_dy => Ok((DistanceAxis::Vertical, dy < 0.0)),
        DIM_AXIS_VERT => Err(MemberOutcome::Disagrees(
            "stored vertical distance disagrees with saved geometry",
        )),
        DIM_AXIS_ALIGNED if m_dist => Ok((DistanceAxis::Aligned, false)),
        DIM_AXIS_ALIGNED => Err(MemberOutcome::Disagrees(
            "stored aligned distance disagrees with saved geometry",
        )),
        _ => match (m_dist, m_dx, m_dy) {
            (true, false, false) => Ok((DistanceAxis::Aligned, false)),
            (false, true, false) => Ok((DistanceAxis::Horizontal, dx < 0.0)),
            (false, false, true) => Ok((DistanceAxis::Vertical, dy < 0.0)),
            (false, false, false) => Err(MemberOutcome::Disagrees(
                "stored distance disagrees with saved geometry",
            )),
            _ => Err(MemberOutcome::Unread("ambiguous linear axis mode")),
        },
    }
}

/// A dimension of kind `9`: twice the distance from the operand that the
/// reference word names, or between the operands without that word (§5.5).
fn project_to_reference(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    let [first, second] = dim.operands.as_slice() else {
        return Ok(MemberOutcome::Unread("unsupported dimension kind"));
    };
    if first.entity == second.entity {
        return Ok(MemberOutcome::Unread("unsupported dimension kind"));
    }
    if dim
        .reference_line
        .is_some_and(|line| ![first.entity, second.entity].contains(&line))
    {
        return Ok(MemberOutcome::Unread(NOT_AN_OPERAND));
    }
    let full_mm = 2.0 * dim.value * MM_PER_M;
    let Some(full) = Length::new(full_mm) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let trailing = parse_jdim_tail(rctx.ctx, object.bytes)
        .map(|(value, _)| value)
        .filter(|value| *value != 0.0);
    if trailing.is_some_and(|value| (value * MM_PER_M - full_mm).abs() > EPS_DIM_MM) {
        return Ok(MemberOutcome::Unread(
            "trailing value is not twice the dimension value",
        ));
    }
    let outcome = project_linear(rctx, object.id, dim)?;
    if !matches!(outcome, MemberOutcome::Emitted) {
        return Ok(outcome);
    }
    if let Some(SketchRelation::Distance { doubled, value, .. }) = rctx
        .out
        .constraints
        .last_mut()
        .map(|constraint| &mut constraint.relation)
    {
        *doubled = Some(true);
        *value = Dimension::Literal(full);
    }
    if trailing.is_none() {
        count_assumed(&mut rctx.out.assumed_kinds)?;
    }
    Ok(outcome)
}

/// The operand of `dim` that is not `reference`, when `reference` is one of its
/// two operands.
fn other_operand(dim: &ParsedDim, reference: u32) -> Option<&OperandEntry> {
    let [first, second] = dim.operands.as_slice() else {
        return None;
    };
    if reference == first.entity {
        Some(second)
    } else if reference == second.entity {
        Some(first)
    } else {
        None
    }
}

/// The distance `length` from the sketch curve `reference` to the selected point
/// of `other`. `None` when `reference` is no sketch curve or `other` selects no
/// point.
fn from_reference_line(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    (reference, other): (u32, &OperandEntry),
    length: Length,
) -> Result<Option<MemberOutcome>, CodecError> {
    let line = rctx.sketch.curves.get(&reference);
    let Some((line_id, line)) = line.filter(|_| other.selector != 0) else {
        return Ok(None);
    };
    if !matches!(line, PlanarCurve::Line { .. }) {
        return Ok(Some(MemberOutcome::Unread(NOT_A_LINE)));
    }
    let extreme = extreme_points::selects(rctx, other.entity, other.selector);
    let Some(plan) = plan_stated(rctx, other) else {
        return Ok(Some(MemberOutcome::Unread(NO_POINT)));
    };
    if extreme
        && saved_line(line)
            .and_then(extreme_points::normal_axis)
            .is_none()
    {
        return Ok(Some(MemberOutcome::Unread(extreme_points::OTHER_AXIS)));
    }
    let Some(distance) = rctx
        .keypoints
        .coords(&plan)
        .zip(Shape::of_planar(line))
        .and_then(|((u, v), line)| line.distance(Shape::point([u, v])))
    else {
        return Ok(Some(MemberOutcome::Unread("unsupported operand type")));
    };
    if (distance - length.get()).abs() > EPS_DIM_MM {
        if extreme {
            return Ok(Some(MemberOutcome::Unread(extreme_points::OTHER_VALUE)));
        }
        return Ok(Some(MemberOutcome::Disagrees(
            "stored distance disagrees with reference line",
        )));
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
            sides: None,
            value: Dimension::Literal(length),
        },
    )?;
    if extreme {
        extreme_points::count(rctx)?;
    }
    if other.index_assumed {
        count_assumed(&mut rctx.out.assumed_indices)?;
    }
    Ok(Some(MemberOutcome::Emitted))
}

/// The point of a sketch curve that a distance to `operand` states.
fn plan_stated(rctx: &RelationCtx<'_, '_>, operand: &OperandEntry) -> Option<PointPlan> {
    let selector = extreme_points::stated_selector(rctx, operand.entity, operand.selector);
    rctx.keypoints.plan(rctx.sketch, operand.entity, selector)
}

/// States `dim` as the distance `length` between its two sketch curves when they
/// are parallel lines at that distance.
fn project_parallel_lines(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
    length: Length,
) -> Result<bool, CodecError> {
    let [first, second] = dim.operands.as_slice() else {
        return Ok(false);
    };
    let (Some((id0, c0)), Some((id1, c1))) = (
        rctx.sketch.curves.get(&first.entity),
        rctx.sketch.curves.get(&second.entity),
    ) else {
        return Ok(false);
    };
    let (Some(l0), Some(l1)) = (saved_line(c0), saved_line(c1)) else {
        return Ok(false);
    };
    let at_distance = |from: Straight, line: Straight| {
        line.end()
            .into_iter()
            .chain([line.through])
            .all(|point| (from.distance(point) - length.get()).abs() <= EPS_DIM_MM)
    };
    if l0.sine(l1) > EPS_PARALLEL || !at_distance(l0, l1) || !at_distance(l1, l0) {
        return Ok(false);
    }
    let relation = SketchRelation::Distance {
        a: Operand::Entity(id0.clone()),
        b: Operand::Entity(id1.clone()),
        along: Some(DistanceAxis::Aligned),
        doubled: None,
        sides: None,
        value: Dimension::Literal(length),
    };
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch parallel-line dimension",
        relation,
    )?;
    Ok(true)
}

/// States a linear dimension between two sketch curves that no other rule
/// reads, as the distance from the line that its reference word names. That the
/// word names a reference line in such a record is an assumption (§5.5).
fn project_assumed_reference(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
) -> Result<bool, CodecError> {
    let Some(reference) = dim.assumed_reference else {
        return Ok(false);
    };
    if dim.radial_flag != 0 || (dim.orientation & DIM_RADIAL_DIFF_BIT) != 0 {
        return Ok(false);
    }
    let (Some(other), Some(length)) = (
        other_operand(dim, reference).filter(|other| other.entity != reference),
        Length::new(dim.value * MM_PER_M).filter(|length| length.get() >= 0.0),
    ) else {
        return Ok(false);
    };
    let outcome = from_reference_line(rctx, member, (reference, other), length)?;
    let stated = matches!(outcome, Some(MemberOutcome::Emitted));
    if stated {
        count_assumed(&mut rctx.out.assumed_references)?;
    }
    Ok(stated)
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
    let Some(op0) = dim.operands.first() else {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    };
    let same_line = dim.operands.len() == 1
        || (dim.operands.len() == 2
            && dim
                .operands
                .get(1)
                .is_some_and(|op1| op0.entity == op1.entity));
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
                sides: None,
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
    if dim.projected {
        return to_projected::project_distance(rctx, member, dim, length);
    }
    if let Some(reference) = dim.reference_line {
        let Some(other) = other_operand(dim, reference) else {
            return Ok(MemberOutcome::Unread(NOT_AN_OPERAND));
        };
        if dim.form.index_alone() && project_parallel_lines(rctx, member, dim, length)? {
            return Ok(MemberOutcome::Emitted);
        }
        if let Some(outcome) = from_reference_line(rctx, member, (reference, other), length)? {
            return Ok(outcome);
        }
    }
    let Some(op1) = dim.operands.get(1) else {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    };
    if [op0, op1]
        .into_iter()
        .any(|op| !rctx.sketch.curves.contains_key(&op.entity))
    {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    }
    if project_parallel_lines(rctx, member, dim, length)? {
        return Ok(MemberOutcome::Emitted);
    }
    let (Some(plan0), Some(plan1)) = (plan_stated(rctx, op0), plan_stated(rctx, op1)) else {
        return Ok(MemberOutcome::Unread(NO_POINT));
    };
    let extreme = [op0, op1]
        .into_iter()
        .any(|op| extreme_points::selects(rctx, op.entity, op.selector));
    if extreme && dim.flag_axis().is_none() {
        return Ok(MemberOutcome::Unread(extreme_points::OTHER_AXIS));
    }
    let (Some(q0), Some(q1)) = (rctx.keypoints.coords(&plan0), rctx.keypoints.coords(&plan1))
    else {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    };
    let dx = q1.0 - q0.0;
    let dy = q1.1 - q0.1;
    let (axis, swap) = match axis_between(dim.orientation, (dx, dy), v_mm) {
        Ok(axis) => axis,
        Err(_) if extreme => return Ok(MemberOutcome::Unread(extreme_points::OTHER_VALUE)),
        Err(outcome) => return Ok(outcome),
    };
    let e0 = rctx.keypoints.realize(rctx.ctx, plan0, rctx.out)?;
    let e1 = rctx.keypoints.realize(rctx.ctx, plan1, rctx.out)?;
    let [a_id, b_id] = if swap { [e1, e0] } else { [e0, e1] };
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch keypoint distance dimension",
        SketchRelation::Distance {
            a: Operand::Entity(a_id),
            b: Operand::Entity(b_id),
            along: Some(axis),
            doubled: None,
            sides: None,
            value: Dimension::Literal(length),
        },
    )?;
    if extreme {
        extreme_points::count(rctx)?;
    }
    if op0.index_assumed || op1.index_assumed {
        count_assumed(&mut rctx.out.assumed_indices)?;
    }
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
    let Some(op) = dim.operands.first() else {
        return Ok(MemberOutcome::Unread("unsupported operand count"));
    };
    let Some((id, curve)) = rctx.sketch.curves.get(&op.entity) else {
        return Ok(MemberOutcome::Unread("operand not in sketch"));
    };
    let radius = match curve {
        PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. } => radius.get(),
        PlanarCurve::Point(_) if diameter => {
            let hole = rctx
                .cluster
                .object_of_class(rctx.types, op.entity, HOLE_2D_CLASS);
            return Ok(match hole {
                Some(hole) => HoleDiameter::read(rctx, object, &hole, dim.value)
                    .map_or_else(MemberOutcome::Unread, MemberOutcome::HoleDiameter),
                None => MemberOutcome::Unread("hole diameter operand"),
            });
        }
        _ => return Ok(MemberOutcome::Unread("unsupported operand type")),
    };
    let id = id.clone();
    let (measure, target_mm) = if diameter {
        let tail = parse_jdim_tail(rctx.ctx, object.bytes).map(|(tail, _)| tail);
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

/// A side of an angle.
struct AngleSide {
    line: Straight,
    operand: Operand<Planar>,
    /// Whether it is of a proxy with the tag of an older save.
    older_tag: bool,
}

fn angle_line(rctx: &RelationCtx<'_, '_>, entity: u32) -> Result<AngleSide, MemberOutcome> {
    let Some((id, curve)) = rctx.sketch.curves.get(&entity) else {
        return to_projected::whole_line(rctx, entity);
    };
    let Some(line) = saved_line(curve) else {
        return Err(MemberOutcome::Unread(ANGLE_OPERAND));
    };
    Ok(AngleSide {
        line,
        operand: Operand::Entity(id.clone()),
        older_tag: false,
    })
}

/// The sketch axis from which `dim`, an angle with one operand, measures (§5.5).
fn angle_axis(dim: &ParsedDim) -> Result<AngleSide, MemberOutcome> {
    if dim.form.reference_line == ReferenceLine::None {
        return Err(MemberOutcome::Unread(ANGLE_FORM));
    }
    if dim.reference_word.is_some() {
        return Err(MemberOutcome::Unread(ANGLE_REFERENCE));
    }
    let axis = if dim.orientation & ANGLE_FROM_Y == 0 {
        PrincipalEntity::XAxis
    } else {
        PrincipalEntity::YAxis
    };
    let Some(Shape::Line(line)) = Shape::of_frame(axis) else {
        return Err(MemberOutcome::Unread(ANGLE_OPERAND));
    };
    Ok(AngleSide {
        line,
        operand: Operand::Frame(axis),
        older_tag: false,
    })
}

fn angle_sides(
    rctx: &RelationCtx<'_, '_>,
    dim: &ParsedDim,
) -> Result<[AngleSide; 2], MemberOutcome> {
    let in_range = dim.value > 0.0 && dim.value < TAU;
    match dim.operands.as_slice() {
        [_] | [_, _] if !in_range => Err(MemberOutcome::Unread(ANGLE_RANGE)),
        [line] => Ok([angle_axis(dim)?, angle_line(rctx, line.entity)?]),
        [first, second] if first.entity == second.entity => {
            Err(MemberOutcome::Unread("self-referencing angle"))
        }
        [first, second] => Ok([
            angle_line(rctx, first.entity)?,
            angle_line(rctx, second.entity)?,
        ]),
        _ => Err(MemberOutcome::Unread(ANGLE_COUNT)),
    }
}

fn project_angle(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    dim: &ParsedDim,
) -> Result<MemberOutcome, CodecError> {
    let [first, second] = match angle_sides(rctx, dim) {
        Ok(sides) => sides,
        Err(outcome) => return Ok(outcome),
    };
    if !first
        .line
        .at_angle(second.line, dim.value, &SavedGeometry)
        .holds()
    {
        return Ok(MemberOutcome::Disagrees(
            "stored angle disagrees with line angle",
        ));
    }
    let Some(angle) = Angle::new(dim.value) else {
        return Ok(MemberOutcome::Unread("invalid dimension value"));
    };
    let older_tag = first.older_tag || second.older_tag;
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch angular dimension",
        SketchRelation::Angle {
            between: AngleOperands::Between([first.operand, second.operand]),
            sector: None,
            value: Dimension::Literal(angle),
        },
    )?;
    projected::count_tag(rctx, older_tag)?;
    Ok(MemberOutcome::Emitted)
}
