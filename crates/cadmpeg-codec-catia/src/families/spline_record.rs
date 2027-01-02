// SPDX-License-Identifier: Apache-2.0
//! Splines of the class-`16` and class-`21` records of the A and B families
//! (`docs/formats/catia.md` §6.3 and §6.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsError};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{NonZeroReal, PositiveReal};

use super::knot_lane::{HeaderWidth, SplineAxis};
use crate::nurbs::{give_up_refused, note_refusal, LaneRefusals, SourceFrame};
use crate::wire::bytes::{allocation_reference, compact_uint, AllocationReference};
use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord, SourceExtent};

const SPAN_TOLERANCE: f64 = 1.0e-9;

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct SpaceSpline {
    pub(in crate::families) nurbs: NurbsCurve,
    pub(in crate::families) range: Option<[f64; 2]>,
    pub(in crate::families) inferred_degree: Option<u32>,
}

/// Read the spline of a class-`16` payload. `None` states a payload of another
/// form, and an error states lanes that no curve of the record admits.
pub(in crate::families) fn space_spline(payload: &[u8]) -> Option<Result<SpaceSpline, NurbsError>> {
    let mut view = View::over_retained(payload);
    let width = HeaderWidth::of(view)?;
    let axis = SplineAxis::read(&mut view, width)?;
    let rational = match width {
        HeaderWidth::Compact => compact_uint(&mut view)?,
        HeaderWidth::U32 => u32::from(view.u16_le()?),
    };
    let pole_bytes = match rational {
        0 => 24,
        1 => 32,
        _ => return None,
    };
    view.counted(u64_from_index(axis.pole_count), pole_bytes)?;
    let mut poles = Vec::new();
    poles.try_reserve_exact(axis.pole_count).ok()?;
    for _ in 0..axis.pole_count {
        let [x, y, z] = scalars(&mut view)?;
        poles.push(FinitePoint3::new(Point3::new(x, y, z))?);
    }
    let weights = if rational == 1 {
        let mut weights = Vec::new();
        weights.try_reserve_exact(axis.pole_count).ok()?;
        for _ in 0..axis.pole_count {
            weights.push(NonZeroReal::from(PositiveReal::new(view.f64_le()?)?));
        }
        Some(weights)
    } else {
        None
    };
    let ordinals = match width {
        HeaderWidth::Compact => [compact_uint(&mut view)?, compact_uint(&mut view)?],
        HeaderWidth::U32 => [u32::from(view.u16_le()?), u32::from(view.u16_le()?)],
    };
    let [lower, upper, scale, shift] = scalars(&mut view)?;
    let end: &[u8] = match width {
        HeaderWidth::Compact => &[0x00, 0x07],
        HeaderWidth::U32 => &[0x00, 0xfe, 0xff],
    };
    if scale != 1.0 || shift != 0.0 || view.unread() != end {
        return None;
    }
    if !axis.is_clamped() {
        return Some(Err(NurbsError::Structure(format!(
            "end knots that are not repeated {} times",
            axis.degree.checked_add(1)?
        ))));
    }
    let range = axis.lane.limits(ordinals, [lower, upper]);
    Some(
        NurbsCurve::from_checked_lanes(axis.degree, axis.knots, poles, weights, false).map(
            |nurbs| SpaceSpline {
                nurbs,
                range,
                inferred_degree: axis.inferred_degree,
            },
        ),
    )
}

/// Read the spline of a class-`16` record. A record whose lanes no curve
/// admits leaves the document.
pub(in crate::families) fn space_spline_from_record(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut LaneRefusals,
) -> Option<SpaceSpline> {
    let curve = space_spline(&record.payload_bytes(data, sources)?)?;
    let (name, kind) = match record.family() {
        ConsolidatedFamily::A => ("a5", "a5-nurbs-curve"),
        ConsolidatedFamily::B => ("b2", "b2-nurbs-curve"),
    };
    let offset = record.byte_offset();
    let label = format_args!("{name} NURBS curve record at byte {offset}");
    let curve = match record.range().and_then(|range| data.get(range)) {
        Some(bytes) => {
            let frame = SourceFrame {
                kind,
                offset,
                bytes,
            };
            give_up_refused(curve, refusal, label, frame)
        }
        None => note_refusal(curve, refusal, label),
    }?;
    if curve.inferred_degree.is_some() {
        refusal.push_nurbs_interiors_inferred(offset, [curve.inferred_degree, None]);
    }
    Some(curve)
}

/// A class-`16` record and its spline.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct SpaceSplineRecord {
    pub(in crate::families) pos: usize,
    pub(in crate::families) header_token: u32,
    pub(in crate::families) spline: SpaceSpline,
}

/// The class-`16` records of `family` that have one contiguous frame.
pub(in crate::families) fn space_splines_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
    family: ConsolidatedFamily,
    refusal: &mut LaneRefusals,
) -> Vec<SpaceSplineRecord> {
    records
        .iter()
        .filter(|record| record.family() == family && record.class() == 0x16)
        .filter(|record| record.range().is_some())
        .filter_map(|record| {
            Some(SpaceSplineRecord {
                pos: record.byte_offset(),
                header_token: record.header_token(),
                spline: space_spline_from_record(data, &[], record, refusal)?,
            })
        })
        .collect()
}

/// Report refused class-`16` records of `family` that no earlier lookup reported.
pub(in crate::families) fn report_unreferenced_refusals(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &[ConsolidatedRecord],
    family: ConsolidatedFamily,
    refusal: &mut LaneRefusals,
) {
    let kind = match family {
        ConsolidatedFamily::A => "a5-nurbs-curve",
        ConsolidatedFamily::B => "b2-nurbs-curve",
    };
    for record in records {
        if record.family() != family
            || record.class() != 0x16
            || record.range().is_none()
            || refusal.has_given_up_at(kind, record.byte_offset())
        {
            continue;
        }
        if matches!(
            record
                .payload_bytes(data, sources)
                .and_then(|payload| space_spline(&payload)),
            Some(Err(_))
        ) {
            space_spline_from_record(data, sources, record, refusal);
        }
    }
}

fn scalars<const N: usize>(view: &mut View<'_>) -> Option<[f64; N]> {
    let mut values = [0.0; N];
    for value in &mut values {
        *value = view.f64_le().filter(|value| value.is_finite())?;
    }
    Some(values)
}

/// The fields of a class-`21` record before its spline axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ChartSplineHead {
    U32,
    Compact {
        form: u8,
        spans: usize,
        last_span: f64,
    },
}

/// Form bit of a compact class-`21` record that stores no span count and has
/// one active span.
const SINGLE_SPAN: u8 = 0x04;
const TRAILING_SPANS: u8 = 0x20;
const TERMINAL_CONTROL: u8 = 0x40;

impl ChartSplineHead {
    pub(super) fn read(view: &mut View<'_>) -> Option<Self> {
        if view.unread().starts_with(&[0x00, 0x00]) {
            view.skip(2)?;
            return Some(Self::U32);
        }
        // The two-byte head has the same counted span and trailing lanes as 3a.
        let form = match view.u8()? {
            0x38 if view.u8()? == 0x01 => 0x3a,
            form => form,
        };
        if !matches!(form, 0x16 | 0x1a | 0x1e | 0x3a | 0x3e | 0x7a | 0x7e) {
            return None;
        }
        let spans = if form & SINGLE_SPAN == 0 {
            index_from_u32(compact_uint(view)?)
        } else {
            1
        };
        if form == 0x16 {
            PositiveReal::new(view.f64_le()?)?;
        }
        let [last_span] = scalars(view)?;
        Some(Self::Compact {
            form,
            spans,
            last_span,
        })
    }
}

/// The spline of a class-`21` record in the chart of its support surface.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct ChartSpline {
    pub(in crate::families) support: AllocationReference,
    pub(in crate::families) nurbs: PcurveNurbs,
    pub(in crate::families) range: [f64; 2],
    pub(in crate::families) terminal_inferred: bool,
    pub(in crate::families) inferred_degree: Option<u32>,
}

impl ChartSpline {
    pub(in crate::families) fn read(payload: &[u8]) -> Option<Self> {
        let mut at = 0;
        let support = allocation_reference(payload, &mut at)?;
        let mut view = View::over_retained(payload.get(at..)?);
        if view.unread().first() == Some(&0x0e) {
            view.skip(1)?;
            let (nurbs, range) = explicit_domain_cubic(&mut view)?;
            return Some(Self {
                support,
                nurbs,
                range,
                terminal_inferred: false,
                inferred_degree: None,
            });
        }
        let head = ChartSplineHead::read(&mut view)?;
        let width = match head {
            ChartSplineHead::U32 => HeaderWidth::U32,
            ChartSplineHead::Compact { .. } => HeaderWidth::Compact,
        };
        let axis = SplineAxis::read(&mut view, width)?;
        let poles = chart_poles(&mut view, axis.pole_count)?;
        let knots = &axis.lane.knots;
        let (leading, spans, last_span, terminal_inferred) = match head {
            ChartSplineHead::Compact {
                form,
                spans,
                last_span,
            } => {
                let mut counted = |bit| {
                    if form & bit == 0 {
                        Some(None)
                    } else {
                        compact_uint(&mut view).map(Some)
                    }
                };
                let trailing = index_from_u32(counted(TRAILING_SPANS)?.unwrap_or(0));
                let terminal = counted(TERMINAL_CONTROL)?;
                let leading = axis.lane.first_active;
                if leading.checked_add(spans)?.checked_add(trailing)?
                    != knots.len().checked_sub(1_usize)?
                {
                    return None;
                }
                let terminal_inferred = match terminal {
                    None | Some(1) => false,
                    Some(2) if leading != 0 || trailing != 0 => true,
                    Some(_) => return None,
                };
                (leading, spans, last_span, terminal_inferred)
            }
            ChartSplineHead::U32 => {
                if view.take(2)? != [0x01, 0x00] {
                    return None;
                }
                let spans = index_from_u32(view.u32_le()?);
                let leading = index_from_u32(view.u32_le()?);
                if view.take(2)? != [0x00, 0x00] {
                    return None;
                }
                let [last_span, scale, shift] = scalars(&mut view)?;
                if scale != 1.0 || shift != 0.0 || view.take(3)? != [0x00, 0xfe, 0xff] {
                    return None;
                }
                (leading, spans, last_span, false)
            }
        };
        let stop = leading.checked_add(spans)?;
        let range_end = *knots.get(stop)?;
        let range = [*knots.get(leading)?, range_end];
        let last = [*knots.get(stop.checked_sub(1)?)?, range_end];
        if spans == 0 || !has_length(last, last_span) || !view.is_empty() {
            return None;
        }
        let nurbs = PcurveNurbs::from_lanes(axis.degree, axis.knots, poles, None, false).ok()?;
        Some(Self {
            support,
            nurbs,
            range,
            terminal_inferred,
            inferred_degree: axis.inferred_degree,
        })
    }
}

fn has_length([start, end]: [f64; 2], length: f64) -> bool {
    (end - start - length).abs() <= SPAN_TOLERANCE
}

fn chart_poles(view: &mut View<'_>, count: usize) -> Option<Vec<Point2>> {
    view.counted(u64_from_index(count), 16)?;
    let mut poles = Vec::new();
    poles.try_reserve_exact(count).ok()?;
    for _ in 0..count {
        let [u, v] = scalars(view)?;
        poles.push(Point2::new(u, v));
    }
    Some(poles)
}

/// The class-`21` form `0e`: one cubic span between two stored limits.
fn explicit_domain_cubic(view: &mut View<'_>) -> Option<(PcurveNurbs, [f64; 2])> {
    let [span, upper, lower] = scalars(view)?;
    let range = IncreasingParameterInterval::new([lower, upper])?.endpoints();
    if !has_length(range, span) || view.take(3)? != [0x0d, 0x09, 0x0e] || scalars(view)? != range {
        return None;
    }
    let poles = chart_poles(view, 4)?;
    if !view.is_empty() {
        return None;
    }
    let knots: Vec<_> = range.into_iter().flat_map(|knot| [knot; 4]).collect();
    let nurbs = PcurveNurbs::from_lanes(3, knots, poles, None, false).ok()?;
    Some((nurbs, range))
}

#[cfg(test)]
mod tests;
