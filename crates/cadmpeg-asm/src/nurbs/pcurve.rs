// SPDX-License-Identifier: Apache-2.0
//! Cached parameter-space curve (pcurve) block decoding, patch layouts, and cache entry points.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::kernel_header::RefWidth;
use crate::nurbs::core::{located_curve, CurveBlock, StrideOffsets};
use crate::nurbs::reader::KnotLayout;
use crate::nurbs::toks::{self, Cur, LexedPayload};
use crate::sab::Token;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::NonZeroReal;

/// Writable value offsets for one 2D pcurve cache.
pub struct PcurvePatchLayout {
    /// Tagged-integer payload offset for the curve degree.
    pub degree_value_offset: usize,
    first_control_value: usize,
    first_weight_value: usize,
    control_end: usize,
    rational: bool,
    /// Number of UV control points.
    pub control_count: usize,
    /// Native unique-knot payloads and expanded run lengths.
    pub knots: KnotLayout,
    /// Payload offset for the closure enum.
    pub periodic_value_offset: usize,
}

impl PcurvePatchLayout {
    const fn control_stride_for(rational: bool) -> usize {
        if rational {
            27
        } else {
            18
        }
    }

    fn control_stride(&self) -> usize {
        Self::control_stride_for(self.rational)
    }

    /// Whether each native pole carries a homogeneous weight.
    pub fn rational(&self) -> bool {
        self.rational
    }

    /// Tagged-double payload offsets in `(u, v)` pole order.
    pub fn control_value_offsets(&self) -> impl ExactSizeIterator<Item = [usize; 2]> + '_ {
        StridePairs {
            next: self.first_control_value,
            remaining: self.control_count,
            stride: self.control_stride(),
        }
    }

    /// Tagged-double payload offsets for homogeneous weights.
    pub fn weight_value_offsets(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        let count = if self.rational { self.control_count } else { 0 };
        StrideOffsets::new(self.first_weight_value, count, 27)
    }

    /// Offset immediately after the final control component.
    pub fn control_end(&self) -> usize {
        self.control_end
    }
}

struct StridePairs {
    next: usize,
    remaining: usize,
    stride: usize,
}

impl Iterator for StridePairs {
    type Item = [usize; 2];

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        let u = self.next;
        let v = u.checked_add(9)?;
        self.remaining = self.remaining.checked_sub(1)?;
        if self.remaining > 0 {
            self.next = self.next.checked_add(self.stride)?;
        }
        Some([u, v])
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for StridePairs {}

/// Locate the 2D block of an `exp_par_cur` scope, or the final valid 2D block of
/// another record, at the stream's known integer width.
pub fn final_pcurve_patch_layout(record: &[u8], int_width: RefWidth) -> Option<PcurvePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    let (start, scope) = toks::located_cache_scope(payload.tokens())?;
    let block = match scope {
        [Token::SubtypeOpen, Token::Ident(name) | Token::SubIdent(name), ..]
            if matches!(name.as_str(), "exp_par_cur" | "exppc") =>
        {
            explicit_pcurve_block(scope)?
        }
        _ => toks::owned_marker_positions(scope)?
            .into_iter()
            .rev()
            .find_map(|marker| located_pcurve_block(scope, marker))?,
    };
    let degree_index = start.checked_add(block.degree)?;
    let control_start = payload.offset(start.checked_add(block.controls.start)?)?;
    let rational = block.curve.weights().is_some();
    let control_count = block.curve.control_points().len();
    let control_end = control_start
        .checked_add(control_count.checked_mul(PcurvePatchLayout::control_stride_for(rational))?)?;
    let (first_control_value, first_weight_value) = if control_count == 0 {
        (control_start, control_start)
    } else {
        let first_control = control_start.checked_add(1)?;
        let first_weight = if rational {
            control_start.checked_add(19)?
        } else {
            control_start
        };
        (first_control, first_weight)
    };
    Some(PcurvePatchLayout {
        degree_value_offset: payload.value_offset(degree_index)?,
        first_control_value,
        first_weight_value,
        control_end,
        rational,
        control_count,
        knots: payload.knot_layout(start, &block.knots)?,
        periodic_value_offset: payload.value_offset(degree_index.checked_add(1)?)?,
    })
}

pub(super) fn pcurve_block_with_end(
    toks: &[Token],
    marker_pos: usize,
) -> Option<(PcurveNurbs, usize)> {
    located_pcurve_block(toks, marker_pos).map(|block| (block.curve, block.controls.end))
}

fn located_pcurve_block(toks: &[Token], marker_pos: usize) -> Option<CurveBlock<PcurveNurbs>> {
    fn take_point(cur: &mut Cur<'_>) -> Option<FinitePoint2> {
        FinitePoint2::new(Point2::new(cur.take_f64()?, cur.take_f64()?))
    }
    located_curve(toks, marker_pos, |cur, header| {
        let poles = if header.marker.rational() {
            let mut points = Vec::new();
            points.try_reserve_exact(header.pole_count).ok()?;
            for _ in 0..header.pole_count {
                points.push(WeightedPole2 {
                    point: take_point(cur)?,
                    weight: NonZeroReal::new(cur.take_f64()?)?,
                });
            }
            PcurveNurbsPoles::Rational { points }
        } else {
            let mut points = Vec::new();
            points.try_reserve_exact(header.pole_count).ok()?;
            for _ in 0..header.pole_count {
                points.push(take_point(cur)?);
            }
            PcurveNurbsPoles::Polynomial { points }
        };
        PcurveNurbs::new(header.degree, header.knots, poles, header.periodic).ok()
    })
}

impl Cur<'_> {
    pub(super) fn take_pcurve_block(&mut self) -> Option<PcurveNurbs> {
        let (pcurve, end) = pcurve_block_with_end(self.toks(), self.pos())?;
        self.set_pos(end);
        Some(pcurve)
    }
}

/// The one BS2 block that an `exp_par_cur` scope owns, which is its first
/// owned B-spline block.
fn explicit_pcurve_block(scope: &[Token]) -> Option<CurveBlock<PcurveNurbs>> {
    located_pcurve_block(scope, toks::first_owned_marker_balanced(scope)?)
}

/// Decode the BS2 field owned directly by an `exp_par_cur` scope.
///
/// The scope grammar makes its first owned B-spline block the pcurve. Nested
/// support references are not searched because they belong to other fields.
pub fn explicit_pcurve_cache(scope: toks::SubtypeScope<'_>) -> Option<PcurveNurbs> {
    located_pcurve_block(scope.tokens(), scope.first_owned_marker()?).map(|block| block.curve)
}

/// Resolve an explicit pcurve through one subtype-table reference.
pub fn explicit_pcurve_cache_from_subtype_ref(
    index: i64,
    table: &toks::SubtypeTable,
) -> Option<PcurveNurbs> {
    let index = usize::try_from(index).ok()?;
    explicit_pcurve_cache(table.span(index)?)
}

/// The parameter-space fit tolerance that immediately follows the pcurve that
/// [`explicit_pcurve_cache`] returns.
pub fn pcurve_fit_tolerance(scope: toks::SubtypeScope<'_>) -> Option<f64> {
    let end = located_pcurve_block(scope.tokens(), scope.first_owned_marker()?)?
        .controls
        .end;
    match scope.tokens().get(end) {
        Some(Token::Double(value)) => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
