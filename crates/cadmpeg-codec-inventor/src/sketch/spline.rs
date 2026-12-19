// SPDX-License-Identifier: Apache-2.0
//! Stored planar spline arrays and exact polynomial curve forms.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;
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

pub(crate) fn point_relation_loss(
    constraints: &[super::PmDcSketchConstraint],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let count = constraints
        .iter()
        .filter(|constraint| {
            matches!(
                constraint.kind,
                super::PmDcSketchConstraintKind::SplinePoint { .. }
            )
        })
        .count();
    (count != 0).then(|| crate::loss::InventorLossCode::SketchSplinePointNative.note(format!(
        "Retained {count} Inventor spline-point relation(s): spline locus and parameter roles remain unresolved."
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
