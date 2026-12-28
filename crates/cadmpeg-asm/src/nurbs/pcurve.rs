// SPDX-License-Identifier: Apache-2.0
//! Cached parameter-space curve (pcurve) block decoding, patch layouts, and cache entry points.

use crate::kernel_header::RefWidth;
use crate::nurbs::core::{located_curve, CurveBlock};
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
    control_start: usize,
    rational: bool,
    /// Number of UV control points.
    pub control_count: usize,
    /// Native unique-knot payloads and expanded run lengths.
    pub knots: KnotLayout,
    /// Payload offset for the closure enum.
    pub periodic_value_offset: usize,
}

impl PcurvePatchLayout {
    fn control_stride(&self) -> usize {
        if self.rational {
            27
        } else {
            18
        }
    }

    /// Whether each native pole carries a homogeneous weight.
    pub fn rational(&self) -> bool {
        self.rational
    }

    /// Tagged-double payload offsets in `(u, v)` pole order.
    pub fn control_value_offsets(&self) -> impl ExactSizeIterator<Item = [usize; 2]> + '_ {
        (0..self.control_count).map(|ordinal| {
            let u = self.control_start + ordinal * self.control_stride() + 1;
            [u, u + 9]
        })
    }

    /// Tagged-double payload offsets for homogeneous weights.
    pub fn weight_value_offsets(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        (0..if self.rational { self.control_count } else { 0 })
            .map(|ordinal| self.control_start + ordinal * 27 + 19)
    }

    /// Offset immediately after the final control component.
    pub fn control_end(&self) -> usize {
        self.control_start + self.control_count * self.control_stride()
    }
}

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
    Some(PcurvePatchLayout {
        degree_value_offset: payload.value_offset(start + block.degree)?,
        control_start: payload.offset(start + block.controls.start)?,
        rational: block.curve.weights().is_some(),
        control_count: block.curve.control_points().len(),
        knots: payload.knot_layout(start, &block.knots)?,
        periodic_value_offset: payload.value_offset(start + block.degree + 1)?,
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
            let mut points = Vec::with_capacity(header.pole_count);
            for _ in 0..header.pole_count {
                points.push(WeightedPole2 {
                    point: take_point(cur)?,
                    weight: NonZeroReal::new(cur.take_f64()?)?,
                });
            }
            PcurveNurbsPoles::Rational { points }
        } else {
            let mut points = Vec::with_capacity(header.pole_count);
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
