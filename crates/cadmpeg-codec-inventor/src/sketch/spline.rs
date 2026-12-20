// SPDX-License-Identifier: Apache-2.0
//! Stored planar spline arrays and exact polynomial curve forms.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint2;
use serde::{Deserialize, Serialize};

use super::{PmDcSketchEntity, PmDcSketchEntityKind, PmDcSketchEntityPayload};
use crate::layout::{
    pm_dc_open_cubic_curve_prefix as open_prefix, pm_dc_open_cubic_pole_prefix as open_poles,
    pm_dc_spline_curve_prefix as curve_prefix,
};
use crate::pmdc::{
    content_header, reference_list_with_context, u32_list_with_context, Cursor, PmDcListMetadata,
    PmDcReference, PmDcReferenceList, PmDcU32List,
};

const OPEN_ARRAY_TOLERANCE: f64 = 1.0e-9;
const OPEN_POLE_TOLERANCE: f64 = 1.0e-12;
/// Largest per-axis difference, in internal centimetres, between a spline end
/// pole and the point record the point-order list selects for that end. It
/// equals the kernel linear tolerance.
const EPS_SPLINE_END_ON_POLE_CM: f64 = 1.0e-6;
/// The first word of a type-2 list, read as one little-endian u32.
const LIST_MARKER_WORD: u32 = 0x3000_0002;

pub(super) const TYPE: [u8; 16] = [
    0xd4, 0x2f, 0x37, 0xf9, 0xd1, 0x11, 0x15, 0xd3, 0x00, 0x08, 0x47, 0xb0, 0x05, 0x24, 0xdc, 0x09,
];
pub(super) const POINT_RELATION_TYPE: [u8; 16] = [
    0x9e, 0x14, 0x6d, 0x7c, 0xd1, 0x11, 0x5b, 0xd5, 0x00, 0x08, 0x47, 0xb0, 0x05, 0x24, 0xdc, 0x09,
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SplineRecord {
    pub(crate) points: PmDcReferenceList,
    tail: SplineTail,
    handles: [u32; 7],
    point_values: PmDcU32List,
    state: u32,
    primary: SplineCurve,
    curve_state: u8,
    pub(crate) auxiliary: [PmDcReferenceList; 2],
    auxiliary_values: [u32; 3],
    secondary_prefix: u8,
    secondary_present: u32,
    secondary_state: u8,
    secondary: SplineCurve,
    terminal_values: [u32; 9],
}

/// The curve tail between the point list and the point-order list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum SplineTail {
    /// One reference list, empty in every record read.
    List { list: PmDcReferenceList },
    /// A gate pair; gate `1, 0` stores two reference lists, the first empty in
    /// every record read.
    Gate {
        present: u32,
        zero: u32,
        lists: Vec<PmDcReferenceList>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SplineCurve {
    form: u32,
    degree: u32,
    tolerance: FiniteReal,
    knot_value: u32,
    knots: Vec<FiniteReal>,
    knot_values: [u32; 2],
    pole_value: u32,
    poles: Vec<[FiniteReal; 2]>,
    pole_tolerance: FiniteReal,
    values: [u32; 2],
    interval: [FiniteReal; 2],
    terminal_value: FiniteReal,
}

fn reals(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    count: u32,
) -> Result<Vec<FiniteReal>, CodecError> {
    let count = cursor.view().counted(u64::from(count), 8).ok_or_else(|| {
        CodecError::malformed("Inventor spline scalar count exceeds remaining payload")
    })?;
    let mut values = ctx.alloc_filled(
        count.get(),
        FiniteReal::ZERO,
        "read Inventor spline scalars",
    )?;
    for value in &mut values {
        *value = cursor.f64("spline scalar")?;
    }
    Ok(values)
}

fn width(cursor: &mut Cursor<'_>) -> Result<(), CodecError> {
    if cursor.u32("spline scalar width")? != curve_prefix::SCALAR_WIDTH_VALUE {
        return Err(CodecError::NotImplemented(
            "Inventor spline scalar width is not 8".into(),
        ));
    }
    Ok(())
}

fn curve(ctx: &DecodeContext<'_>, cursor: &mut Cursor<'_>) -> Result<SplineCurve, CodecError> {
    let form = cursor.u32("spline curve form")?;
    let degree = cursor.u32("spline degree")?;
    let tolerance = cursor.f64("spline tolerance")?;
    let knot_count = cursor.u32("spline knot count")?;
    let knot_value = cursor.u32("spline knot value")?;
    width(cursor)?;
    let knots = reals(ctx, cursor, knot_count)?;
    let knot_values = cursor.u32_array("spline knot values")?;
    if knot_values != [0, 0] {
        return Err(CodecError::NotImplemented(
            "Inventor spline has nonzero knot values".into(),
        ));
    }
    width(cursor)?;
    let pole_count = cursor.u32("spline pole count")?;
    let pole_value = cursor.u32("spline pole value")?;
    width(cursor)?;
    let count = cursor
        .view()
        .counted(u64::from(pole_count), 16)
        .ok_or_else(|| {
            CodecError::malformed("Inventor spline pole count exceeds remaining payload")
        })?;
    let mut poles = ctx.alloc_filled(
        count.get(),
        [FiniteReal::ZERO; 2],
        "read Inventor spline poles",
    )?;
    for pole in &mut poles {
        *pole = super::point2(cursor, "spline pole")?;
    }
    let pole_tolerance = cursor.f64("spline pole tolerance")?;
    let values = cursor.u32_array("spline curve values")?;
    let interval = super::point2(cursor, "spline interval")?;
    let terminal_value = cursor.f64("spline curve terminal value")?;
    width(cursor)?;
    Ok(SplineCurve {
        form,
        degree,
        tolerance,
        knot_value,
        knots,
        knot_values,
        pole_value,
        poles,
        pole_tolerance,
        values,
        interval,
        terminal_value,
    })
}

/// The curve tail: one reference list, or a gate pair whose gate `1, 0`
/// stores two reference lists. The form is read from the bytes: a list starts
/// with the type-2 marker word, a gate with its count word.
fn spline_tail(ctx: &DecodeContext<'_>, cursor: &mut Cursor<'_>) -> Result<SplineTail, CodecError> {
    if cursor.peek_u32("spline tail marker")? == LIST_MARKER_WORD {
        return Ok(SplineTail::List {
            list: reference_list_with_context(ctx, cursor, 2, "spline tail list")?,
        });
    }
    let present = cursor.u32("spline tail gate")?;
    let zero = cursor.u32("spline tail gate")?;
    let mut lists = Vec::new();
    match present {
        0 => {}
        1 => {
            lists.push(reference_list_with_context(
                ctx,
                cursor,
                2,
                "spline tail list",
            )?);
            lists.push(reference_list_with_context(
                ctx,
                cursor,
                2,
                "spline tail list",
            )?);
        }
        _ => {
            return Err(CodecError::NotImplemented(
                "Inventor spline tail gate is not 0 or 1".into(),
            ))
        }
    }
    Ok(SplineTail::Gate {
        present,
        zero,
        lists,
    })
}

pub(crate) fn parse(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcSketchEntityPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("spline entity flags")?;
    let sketch = cursor.reference("spline sketch reference")?;
    let data = SplineRecord {
        points: reference_list_with_context(ctx, &mut cursor, 2, "spline point list")?,
        tail: spline_tail(ctx, &mut cursor)?,
        handles: cursor.u32_array("spline handle words")?,
        point_values: u32_list_with_context(ctx, &mut cursor, 2, "spline point value list")?,
        state: cursor.u32("spline state")?,
        primary: curve(ctx, &mut cursor)?,
        curve_state: cursor.u8("spline curve state")?,
        auxiliary: [
            reference_list_with_context(ctx, &mut cursor, 2, "spline auxiliary list")?,
            reference_list_with_context(ctx, &mut cursor, 2, "spline auxiliary list")?,
        ],
        auxiliary_values: cursor.u32_array("spline auxiliary values")?,
        secondary_prefix: cursor.u8("spline secondary prefix")?,
        secondary_present: cursor.u32("spline secondary presence")?,
        secondary_state: cursor.u8("spline secondary state")?,
        secondary: curve(ctx, &mut cursor)?,
        terminal_values: cursor.u32_array("spline terminal values")?,
    };
    cursor.finish("spline")?;
    Ok(PmDcSketchEntityPayload {
        save_version_major: version,
        header,
        entity_flags,
        sketch,
        kind: PmDcSketchEntityKind::Spline {
            data: Box::new(data),
        },
    })
}

impl SplineRecord {
    fn open_curve(&self) -> Option<PcurveNurbs> {
        let curve = &self.primary;
        if self.state != 0
            || !matches!(&self.tail, SplineTail::List { list } if list.references().is_empty())
            || self.handles != [0; 7]
            || self.curve_state != 2
            || self.secondary_present != 1
            || self.secondary_prefix != 0
            || self.secondary_state != 0
            || self.auxiliary_values != [0; 3]
            || self.terminal_values != [2, 0, 0, 0, 0, 0, 0, 0, 0]
            || self.points.marker() != 2
            || self.points.metadata() != Some(&PmDcListMetadata::U32([2, 0]))
            || self.points.references().len() != 2
            || self.point_values.marker() != 2
            || self.point_values.metadata() != Some(&PmDcListMetadata::U32([2, 0]))
            || self.point_values.values() != [0, 1]
            || self
                .auxiliary
                .iter()
                .any(|list| list.marker() != 2 || !list.references().is_empty())
            || curve != &self.secondary
            || curve.form != open_prefix::FORM_VALUE
            || curve.degree != open_prefix::DEGREE_VALUE
            || curve.tolerance.get() != OPEN_ARRAY_TOLERANCE
            || curve.pole_tolerance.get() != OPEN_POLE_TOLERANCE
            || curve.values != [1, 1]
            || curve.knot_values != [0, 0]
            || usize::try_from(curve.knot_value).ok()? != curve.knots.len()
            || curve.pole_value != open_poles::POLE_VALUE_VALUE
            || curve.terminal_value != FiniteReal::ZERO
            || curve.poles.first()? == curve.poles.last()?
        {
            return None;
        }
        let next_knot = usize::try_from(curve.degree.checked_add(1)?).ok()?;
        if curve.knots.get(next_knot)? <= curve.knots.first()?
            || curve.knots.get(curve.poles.len().checked_sub(1)?)? >= curve.knots.last()?
        {
            return None;
        }
        curve.clamped_curve(false)
    }

    pub(super) fn closed_curve(&self) -> Option<PcurveNurbs> {
        let curve = &self.primary;
        if self.curve_state != 2
            || self.secondary_present != 1
            || curve != &self.secondary
            || curve.form != 1
            || curve.degree == 0
            || curve.values != [1, 1]
            || curve.poles.first()? != curve.poles.last()?
            || self.state != 0
            || !matches!(
                &self.tail,
                SplineTail::Gate {
                    present: 0,
                    zero: 0,
                    lists
                } if lists.is_empty()
            )
            || self.handles != [0; 7]
            || self.auxiliary_values != [0; 3]
            || self.secondary_prefix != 0
            || self.secondary_state != 0
            || self.terminal_values != [2, 0, 0, 0, 0, 0, 0, 0, 0]
            || curve.knot_values != [0, 0]
            || curve.terminal_value != FiniteReal::ZERO
            || usize::try_from(curve.pole_value).ok()? != curve.poles.len()
        {
            return None;
        }
        curve.clamped_curve(true)
    }

    /// The end point references the point-order list selects, in curve order:
    /// the reference at the first order entry, then the reference at the last.
    pub(crate) fn ordered_end_references(&self) -> Vec<PmDcReference> {
        let order = self.point_values.values();
        let references = self.points.references();
        let select = |index: &u32| {
            usize::try_from(*index)
                .ok()
                .and_then(|i| references.get(i))
                .copied()
        };
        match (
            order.first().and_then(select),
            order.last().and_then(select),
        ) {
            (Some(first), Some(last)) => vec![first, last],
            _ => Vec::new(),
        }
    }

    /// The stored curve of a record outside the two settled forms: the primary
    /// block, which equals the secondary block, when it is a clamped polynomial
    /// B-spline over its whole knot domain and the point-order list selects the
    /// listed points that equal its end poles. The order list gives the order
    /// of the listed points along the curve; its first and last entries select
    /// the end points, which lie at the end poles within the kernel linear
    /// tolerance. A record that lists several points selects two distinct end
    /// points.
    fn stored_curve(
        &self,
        entity: &PmDcSketchEntity,
        entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    ) -> Result<PcurveNurbs, CurveRefusal> {
        if self.primary != self.secondary {
            return Err(CurveRefusal::UnequalArrays);
        }
        let curve = self.primary.domain_curve()?;
        let order = self.point_values.values();
        let references = self.points.references();
        if order.len() < 2
            || order
                .iter()
                .any(|&index| !matches!(usize::try_from(index), Ok(i) if i < references.len()))
        {
            return Err(CurveRefusal::EndpointJoin);
        }
        let first = usize::try_from(order[0]).map_err(|_| CurveRefusal::EndpointJoin)?;
        let last =
            usize::try_from(order[order.len() - 1]).map_err(|_| CurveRefusal::EndpointJoin)?;
        if references.len() > 1 && first == last {
            return Err(CurveRefusal::EndpointJoin);
        }
        let poles = [
            *self.primary.poles.first().ok_or(CurveRefusal::Controls)?,
            *self.primary.poles.last().ok_or(CurveRefusal::Controls)?,
        ];
        for (index, pole) in [(first, poles[0]), (last, poles[1])] {
            let reference = &references[index];
            let ordinal = reference
                .record_ordinal()
                .ok_or(CurveRefusal::EndpointJoin)?;
            let endpoint = entities
                .get(&(entity.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .ok_or(CurveRefusal::EndpointJoin)?;
            if endpoint.identity.type_id
                != crate::record_identity::RecordTypeId::from_bytes(super::POINT_TYPE)
                || endpoint.sketch.index() != entity.sketch.index()
                || endpoint.save_version_major != entity.save_version_major
            {
                return Err(CurveRefusal::EndpointJoin);
            }
            let PmDcSketchEntityKind::Point { position, .. } = &endpoint.kind else {
                return Err(CurveRefusal::EndpointJoin);
            };
            if !position
                .iter()
                .zip(pole.iter())
                .all(|(a, b)| (a.get() - b.get()).abs() <= EPS_SPLINE_END_ON_POLE_CM)
            {
                return Err(CurveRefusal::EndpointPosition);
            }
        }
        Ok(curve)
    }
}

impl SplineCurve {
    /// The stored curve over its whole knot domain: a clamped polynomial
    /// B-spline whose knot vector is the full nondecreasing vector of
    /// `pole_count + degree + 1` knots, whose end knots repeat `degree + 1`
    /// times, and whose interval is that domain. The curve is periodic when
    /// its first and last poles are equal.
    fn domain_curve(&self) -> Result<PcurveNurbs, CurveRefusal> {
        let curve = self;
        let degree = usize::try_from(curve.degree).map_err(|_| CurveRefusal::Controls)?;
        let poles = curve.poles.len();
        if degree == 0 || poles == 0 || curve.knots.len() != poles + degree + 1 {
            return Err(CurveRefusal::Controls);
        }
        if !curve.knots.windows(2).all(|pair| pair[0] <= pair[1]) {
            return Err(CurveRefusal::Controls);
        }
        let first = curve.knots[degree];
        let last = curve.knots[poles];
        if first >= last {
            return Err(CurveRefusal::Controls);
        }
        if !curve.knots[..=degree].iter().all(|knot| *knot == first)
            || !curve.knots[poles..].iter().all(|knot| *knot == last)
        {
            return Err(CurveRefusal::Controls);
        }
        if curve.interval != [first, last] {
            return Err(CurveRefusal::TrimmedInterval);
        }
        let periodic = curve.poles.first() == curve.poles.last();
        PcurveNurbs::from_lanes(
            curve.degree,
            curve.knots.iter().map(|x| x.get()).collect::<Vec<_>>(),
            curve
                .poles
                .iter()
                .map(|p| Point2::new(p[0].get(), p[1].get()))
                .collect(),
            None,
            periodic,
        )
        .map_err(|_| CurveRefusal::Controls)
    }

    fn clamped_curve(&self, periodic: bool) -> Option<PcurveNurbs> {
        let curve = self;
        let degree = usize::try_from(curve.degree).ok()?;
        if curve.interval
            != [
                *curve.knots.get(degree)?,
                *curve.knots.get(curve.poles.len())?,
            ]
        {
            return None;
        }
        let first = *curve.knots.get(degree)?;
        let last = *curve.knots.get(curve.poles.len())?;
        if first >= last
            || !curve
                .knots
                .get(..=degree)?
                .iter()
                .all(|knot| *knot == first)
            || !curve
                .knots
                .get(curve.poles.len()..)?
                .iter()
                .all(|knot| *knot == last)
        {
            return None;
        }
        PcurveNurbs::from_lanes(
            curve.degree,
            curve.knots.iter().map(|x| x.get()).collect::<Vec<_>>(),
            curve
                .poles
                .iter()
                .map(|p| Point2::new(p[0].get(), p[1].get()))
                .collect(),
            None,
            periodic,
        )
        .ok()
    }
}

#[derive(Debug, Clone, Copy)]
enum CurveRefusal {
    SourceType,
    UnequalArrays,
    Controls,
    TrimmedInterval,
    EndpointJoin,
    EndpointPosition,
}

impl CurveRefusal {
    fn message(self) -> &'static str {
        match self {
            Self::SourceType => "spline source type remains unresolved",
            Self::UnequalArrays => "spline primary and secondary arrays differ",
            Self::Controls => "spline control values or array structure require another curve form",
            Self::TrimmedInterval => "spline parameter interval trims the stored curve",
            Self::EndpointJoin => {
                "spline endpoint references require exact point records in the owning sketch"
            }
            Self::EndpointPosition => "spline endpoint positions differ from the ordered end poles",
        }
    }
}

fn checked_curve(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Result<PcurveNurbs, CurveRefusal> {
    if entity.identity.type_id != crate::record_identity::RecordTypeId::from_bytes(TYPE) {
        return Err(CurveRefusal::SourceType);
    }
    let PmDcSketchEntityKind::Spline { data } = &entity.kind else {
        return Err(CurveRefusal::SourceType);
    };
    if let Some(curve) = data.closed_curve() {
        return Ok(curve);
    }
    if entity.save_version_major == 23 && entity.entity_flags == 0x40 {
        if entity.sketch.index() == 0 {
            return Err(CurveRefusal::EndpointJoin);
        }
        if data.primary != data.secondary {
            return Err(CurveRefusal::UnequalArrays);
        }
        let curve = data.open_curve().ok_or(CurveRefusal::Controls)?;
        let poles = [
            data.primary.poles.first().ok_or(CurveRefusal::Controls)?,
            data.primary.poles.last().ok_or(CurveRefusal::Controls)?,
        ];
        for (reference, pole) in data.points.references().iter().zip(poles) {
            let ordinal = reference
                .record_ordinal()
                .ok_or(CurveRefusal::EndpointJoin)?;
            let endpoint = entities
                .get(&(entity.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .ok_or(CurveRefusal::EndpointJoin)?;
            if endpoint.identity.type_id
                != crate::record_identity::RecordTypeId::from_bytes(super::POINT_TYPE)
                || endpoint.sketch.index() != entity.sketch.index()
                || endpoint.save_version_major != entity.save_version_major
            {
                return Err(CurveRefusal::EndpointJoin);
            }
            let PmDcSketchEntityKind::Point { position, .. } = &endpoint.kind else {
                return Err(CurveRefusal::EndpointJoin);
            };
            if position != pole {
                return Err(CurveRefusal::EndpointPosition);
            }
        }
        return Ok(curve);
    }
    data.stored_curve(entity, entities)
}

pub(crate) fn resolved_curve(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<PcurveNurbs> {
    checked_curve(entity, entities).ok()
}

pub(super) fn native_reason(
    entity: &PmDcSketchEntity,
    entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
) -> Option<&'static str> {
    checked_curve(entity, entities)
        .err()
        .map(CurveRefusal::message)
}

/// Kernel linear tolerance on a projected sketch curve. Stored coordinates
/// are centimetres and the projection multiplies them by ten, so `1e-6` cm
/// is `1e-5` mm.
const EPS_SPLINE_POINT_ON_CURVE_MM: f64 = 1.0e-5;
/// Fraction of the knot-domain width used as the finite-difference step.
const SPLINE_POINT_DIFFERENCE_FRACTION: f64 = 1.0e-6;
/// Smallest finite-difference step on the spline parameter.
const SPLINE_POINT_DIFFERENCE_FLOOR: f64 = 1.0e-9;

/// Whether `point` lies on the polynomial spline `curve` within the kernel
/// linear tolerance. A rational curve has no answer here.
pub(super) fn point_lies_on_polynomial_spline(curve: &PcurveNurbs, point: Point2) -> bool {
    if curve.weights().is_some() {
        return false;
    }
    polynomial_distance(curve, point)
        .is_some_and(|distance| distance <= EPS_SPLINE_POINT_ON_CURVE_MM)
}

/// Minimum distance from `point` to an evaluated point of `curve`, in the
/// curve's length unit. Each nonempty span is projected on its own. The
/// value is never smaller than the true minimum.
fn polynomial_distance(curve: &PcurveNurbs, point: Point2) -> Option<f64> {
    let degree = usize::try_from(curve.degree()).ok()?;
    if degree == 0 {
        return None;
    }
    let knots = curve.knots().as_slice();
    let poles = curve
        .control_points()
        .into_iter()
        .map(FinitePoint2::get)
        .collect::<Vec<_>>();
    let upper = knots.len().checked_sub(degree)?.checked_sub(2)?;
    if upper < degree || poles.is_empty() {
        return None;
    }
    let lo = *knots.get(degree)?;
    let hi = *knots.get(upper + 1)?;
    if !lo.is_finite() || !hi.is_finite() || hi < lo {
        return None;
    }
    let mut best = f64::INFINITY;
    let mut saw_span = false;
    for span in degree..=upper {
        let start = knots[span];
        let end = knots[span + 1];
        if end <= start {
            continue;
        }
        saw_span = true;
        let mut seed = start;
        let mut seed_distance = f64::INFINITY;
        for step in 0..=15 {
            let t = start + (end - start) * f64::from(step) / 15.0;
            let Some(at) = polynomial_at(degree, knots, &poles, t) else {
                continue;
            };
            let distance = (at.u - point.u).hypot(at.v - point.v);
            if distance < seed_distance {
                seed_distance = distance;
                seed = t;
            }
        }
        if !seed_distance.is_finite() {
            continue;
        }
        let distance = if seed_distance <= EPS_SPLINE_POINT_ON_CURVE_MM {
            seed_distance
        } else {
            refine_distance(degree, knots, &poles, seed, point, (start, end, false))
                .map_or(seed_distance, |refined| refined.min(seed_distance))
        };
        if distance < best {
            best = distance;
        }
    }
    if !saw_span {
        let at = polynomial_at(degree, knots, &poles, lo)?;
        return Some((at.u - point.u).hypot(at.v - point.v));
    }
    best.is_finite().then_some(best)
}

fn polynomial_at(degree: usize, knots: &[f64], points: &[Point2], t: f64) -> Option<Point2> {
    let upper = knots.len().checked_sub(degree)?.checked_sub(2)?;
    if upper < degree {
        return None;
    }
    let mut span = degree;
    if t >= knots[upper + 1] {
        span = upper;
    } else {
        while span < upper && !(knots[span] <= t && t < knots[span + 1]) {
            span += 1;
        }
    }
    if span < degree {
        return None;
    }
    let mut window = Vec::with_capacity(degree + 1);
    for index in span - degree..=span {
        window.push(*points.get(index)?);
    }
    for level in 1..=degree {
        for index in (level..=degree).rev() {
            let left = *knots.get(span - degree + index)?;
            let right = *knots.get(span + 1 + index - level)?;
            let width = right - left;
            let alpha = if width == 0.0 {
                0.0
            } else {
                (t - left) / width
            };
            let previous = window[index - 1];
            let current = window[index];
            window[index] = Point2::new(
                (1.0 - alpha) * previous.u + alpha * current.u,
                (1.0 - alpha) * previous.v + alpha * current.v,
            );
        }
    }
    let at = window[degree];
    (at.u.is_finite() && at.v.is_finite()).then_some(at)
}

fn refine_distance(
    degree: usize,
    knots: &[f64],
    points: &[Point2],
    seed: f64,
    target: Point2,
    domain: (f64, f64, bool),
) -> Option<f64> {
    let (lo, hi, periodic) = domain;
    let width = hi - lo;
    if width <= 0.0 {
        let at = polynomial_at(degree, knots, points, lo)?;
        return Some((at.u - target.u).hypot(at.v - target.v));
    }
    let step = (width * SPLINE_POINT_DIFFERENCE_FRACTION).max(SPLINE_POINT_DIFFERENCE_FLOOR);
    let mut t = seed;
    let mut best = None;
    for _ in 0..10 {
        let Some(at) = polynomial_at(degree, knots, points, wrap_parameter(t, lo, hi, periodic))
        else {
            break;
        };
        let distance = (at.u - target.u).hypot(at.v - target.v);
        best = Some(best.map_or(distance, |prior: f64| prior.min(distance)));
        let Some(ahead) = polynomial_at(
            degree,
            knots,
            points,
            wrap_parameter(t + step, lo, hi, periodic),
        ) else {
            break;
        };
        let Some(behind) = polynomial_at(
            degree,
            knots,
            points,
            wrap_parameter(t - step, lo, hi, periodic),
        ) else {
            break;
        };
        let derivative = (
            (ahead.u - behind.u) / (2.0 * step),
            (ahead.v - behind.v) / (2.0 * step),
        );
        let second = (
            (ahead.u - 2.0 * at.u + behind.u) / (step * step),
            (ahead.v - 2.0 * at.v + behind.v) / (step * step),
        );
        let residual = (at.u - target.u) * derivative.0 + (at.v - target.v) * derivative.1;
        let slope = derivative.0 * derivative.0
            + derivative.1 * derivative.1
            + (at.u - target.u) * second.0
            + (at.v - target.v) * second.1;
        if slope.abs() < 1.0e-18 {
            break;
        }
        let delta = residual / slope;
        if !delta.is_finite() {
            break;
        }
        if delta.abs() < step {
            t = wrap_parameter(t - delta, lo, hi, periodic);
            if let Some(at) = polynomial_at(degree, knots, points, t) {
                let distance = (at.u - target.u).hypot(at.v - target.v);
                best = Some(best.map_or(distance, |prior| prior.min(distance)));
            }
            break;
        }
        t = wrap_parameter(t - delta, lo, hi, periodic);
    }
    best
}

fn wrap_parameter(t: f64, lo: f64, hi: f64, periodic: bool) -> f64 {
    if !periodic {
        return t.clamp(lo, hi);
    }
    let width = hi - lo;
    if width <= 0.0 {
        return lo;
    }
    lo + (t - lo).rem_euclid(width)
}

/// The loss for spline-point relations that remain. `count` is the number
/// whose operands resolve and whose point does not lie on the polynomial curve.
pub(crate) fn point_relation_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::InventorLossCode::SketchSplinePointNative.note(format!(
        "Retained {count} Inventor spline-point relation(s): the spline has no resolved polynomial curve, or the point does not lie on it, so the locus and the curve parameter stay unresolved."
    )))
}

pub(super) fn is_closed(curve: &super::read::ReadCurve) -> bool {
    let Some(PlanarCurve::Nurbs(curve)) = &curve.planar else {
        return false;
    };
    let points = curve.control_points();
    curve.periodic()
        && points
            .first()
            .is_some_and(|first| Some(first) == points.last())
}

#[cfg(test)]
mod tests;
