// SPDX-License-Identifier: Apache-2.0
//! The parameter range that the edges on one curve state for it.
//!
//! A curve entity can state no range in its own record. An entity that points
//! to it takes the range of the edges that already lie on the curve.

use super::composite::close_with_tolerance;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::decode::{curve_point_solved, outer_refusal};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FiniteVector;

/// The range that the edges on a curve agree on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AgreedRange<T> {
    /// No edge states a range that fits.
    Unstated,
    /// The range, with the first edge that states it.
    Stated(FiniteVector<2>, T),
    /// Two edges state different ranges.
    Different,
}

impl<T> AgreedRange<T> {
    pub(super) fn stated(self) -> Option<(FiniteVector<2>, T)> {
        match self {
            Self::Stated(range, edge) => Some((range, edge)),
            Self::Unstated | Self::Different => None,
        }
    }
}

/// The range on which the `edges` of the curve `geometry` agree. An edge that
/// comes with two points takes part when the curve at its range ends lies at
/// them, by [`close_with_tolerance`]. Edges with one range are one answer.
pub(super) fn agreed_range<T>(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    edges: impl IntoIterator<Item = (FiniteVector<2>, Option<[Point3; 2]>, T)>,
    tolerance: f64,
) -> Result<AgreedRange<T>, ResourceLimit> {
    let mut agreed = AgreedRange::Unstated;
    for (range, points, edge) in edges {
        if let Some(points) = points {
            if !range_ends_at(ctx, geometry, range, points, tolerance)? {
                continue;
            }
        }
        match agreed {
            AgreedRange::Unstated => agreed = AgreedRange::Stated(range, edge),
            AgreedRange::Stated(stated, _) if stated == range => {}
            AgreedRange::Stated(..) | AgreedRange::Different => return Ok(AgreedRange::Different),
        }
    }
    Ok(agreed)
}

/// Whether the curve at the ends of `range` lies at `points`, by
/// [`close_with_tolerance`].
pub(super) fn range_ends_at(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    range: FiniteVector<2>,
    points: [Point3; 2],
    tolerance: f64,
) -> Result<bool, ResourceLimit> {
    for (parameter, point) in range.get().into_iter().zip(points) {
        let at_end =
            finite_or_refusal(outer_refusal(curve_point_solved(ctx, geometry, parameter))?)?;
        if !at_end.is_some_and(|at_end| close_with_tolerance(at_end.get(), point, Some(tolerance)))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
