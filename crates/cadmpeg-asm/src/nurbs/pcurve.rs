// SPDX-License-Identifier: Apache-2.0
//! Cached parameter-space curve (pcurve) block decoding, patch layouts, and cache entry points.

use crate::kernel_header::RefWidth;
use crate::nurbs::core::decode_unique_cache;
use crate::nurbs::reader::{is_periodic, KnotLayout};
use crate::nurbs::toks::{self, Cur, LexedPayload};
use crate::sab::Token;
use cadmpeg_ir::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles, WeightedPole2};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::units::FinitePoint2;
use std::ops::Range;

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

/// Locate the final valid 2D pcurve block at the stream's known integer width.
pub fn final_pcurve_patch_layout(record: &[u8], int_width: RefWidth) -> Option<PcurvePatchLayout> {
    let payload = LexedPayload::new(record, int_width);
    let (start, scope) = toks::located_cache_scope(payload.tokens())?;
    let block = toks::owned_marker_positions(scope)?
        .into_iter()
        .rev()
        .find_map(|marker| located_pcurve_block(scope, marker))?;
    Some(PcurvePatchLayout {
        degree_value_offset: payload.value_offset(start + block.degree)?,
        control_start: payload.offset(start + block.controls.start)?,
        rational: block.pcurve.weights().is_some(),
        control_count: block.pcurve.control_points().len(),
        knots: payload.knot_layout(start, &block.knots)?,
        periodic_value_offset: payload.value_offset(start + block.degree + 1)?,
    })
}

/// Read the 2D pcurve block at the byte `position`, and move `position` past it.
pub(super) fn take_pcurve_block(
    bytes: &[u8],
    position: &mut usize,
    int_width: RefWidth,
) -> Option<PcurveNurbs> {
    toks::read_payload(bytes, position, int_width, |cur| {
        let (pcurve, end) = pcurve_block_with_end(cur.toks(), cur.pos())?;
        cur.set_pos(end);
        Some(pcurve)
    })
}

/// Decode the unique well-formed 2D `nubs` block across both integer widths.
///
/// This generic entry point has no stream-width or owning-scope witness. It
/// therefore withholds when more than one `(width, marker)` candidate decodes.
pub fn decode_pcurve_cache(record_bytes: &[u8]) -> Option<PcurveNurbs> {
    decode_unique_cache(record_bytes, take_pcurve_block)
}

/// A 2D block with the token positions of the fields that an edit writes.
struct PcurveBlock {
    pcurve: PcurveNurbs,
    /// The degree; the closure follows it.
    degree: usize,
    /// The value and multiplicity pairs of the knots.
    knots: Range<usize>,
    /// The doubles of the control points, up to the end of the block.
    controls: Range<usize>,
}

/// Decode a 2D `nubs`/`nurbs` pcurve block at token `marker_pos`, returning
/// the pcurve and the token index just past the block.
pub(super) fn pcurve_block_with_end(
    toks: &[Token],
    marker_pos: usize,
) -> Option<(PcurveNurbs, usize)> {
    located_pcurve_block(toks, marker_pos).map(|block| (block.pcurve, block.controls.end))
}

fn located_pcurve_block(toks: &[Token], marker_pos: usize) -> Option<PcurveBlock> {
    let rational = toks::marker_at(toks, marker_pos)?.rational();
    let mut cur = Cur::at(toks, marker_pos + 1);
    let degree_position = cur.pos();
    let degree = cur.take_long()?;
    if !(1..=20).contains(&degree) {
        return None;
    }
    let closure = cur.take_enum()?;
    let n_uniq = cur.take_long()?;
    if !(1..=1000).contains(&n_uniq) {
        return None;
    }
    let knot_start = cur.pos();
    let (knots, n_poles) = toks::take_knot_table(&mut cur, usize::try_from(n_uniq).ok()?, degree)?;
    let controls = cur.pos();
    let mut points = if rational {
        Vec::new()
    } else {
        Vec::with_capacity(n_poles)
    };
    let mut weighted = if rational {
        Vec::with_capacity(n_poles)
    } else {
        Vec::new()
    };
    for _ in 0..n_poles {
        let u = cur.take_f64()?;
        let v = cur.take_f64()?;
        let point = FinitePoint2::new(Point2::new(u, v))?;
        if rational {
            weighted.push(WeightedPole2 {
                point,
                weight: NonZeroReal::new(cur.take_f64()?)?,
            });
        } else {
            points.push(point);
        }
    }
    let poles = if rational {
        PcurveNurbsPoles::Rational { points: weighted }
    } else {
        PcurveNurbsPoles::Polynomial { points }
    };
    let pcurve = PcurveNurbs::new(
        u32::try_from(degree).ok()?,
        knots,
        poles,
        is_periodic(closure),
    )
    .ok()?;
    Some(PcurveBlock {
        pcurve,
        degree: degree_position,
        knots: knot_start..controls,
        controls: controls..cur.pos(),
    })
}

fn pcurve_block(toks: &[Token], marker_pos: usize) -> Option<PcurveNurbs> {
    pcurve_block_with_end(toks, marker_pos).map(|(pcurve, _)| pcurve)
}

/// Decode the BS2 field owned directly by an `exp_par_cur` scope.
///
/// The scope grammar makes its first owned B-spline block the pcurve. Nested
/// support references are not searched because they belong to other fields.
///
/// The argument is the scope, so the marker walk is total: the unbalanced
/// stream the free walk refuses is a state [`toks::SubtypeScope`] cannot hold.
/// Marker positions index the scope's own tokens.
pub fn explicit_pcurve_cache(scope: toks::SubtypeScope<'_>) -> Option<PcurveNurbs> {
    let position = scope.owned_marker_positions().into_iter().next()?;
    pcurve_block(scope.tokens(), position)
}

/// Resolve an explicit pcurve through one subtype-table reference.
pub fn explicit_pcurve_cache_from_subtype_ref(
    index: i64,
    table: &toks::SubtypeTable,
) -> Option<PcurveNurbs> {
    let index = usize::try_from(index).ok()?;
    explicit_pcurve_cache(table.span(index)?)
}

/// The parameter-space fit tolerance immediately following the final valid 2D
/// pcurve block the scope itself owns.
///
/// The blocks searched are the ones [`explicit_pcurve_cache`] selects from, so
/// the tolerance belongs to the pcurve that function returns. Nested support
/// references are not searched because they belong to other fields.
///
/// The argument is the scope, so the marker walk is total: the unbalanced
/// stream the free walk refuses is a state [`toks::SubtypeScope`] cannot hold.
/// Marker positions index the scope's own tokens.
pub fn pcurve_fit_tolerance(scope: toks::SubtypeScope<'_>) -> Option<f64> {
    let tokens = scope.tokens();
    let (_, end) = scope
        .owned_marker_positions()
        .into_iter()
        .rev()
        .find_map(|pos| pcurve_block_with_end(tokens, pos))?;
    match tokens.get(end) {
        Some(Token::Double(value)) => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
