// SPDX-License-Identifier: Apache-2.0
//! Bounding boxes of the pole supports that NURBS evaluation uses.
//!
//! A point of a NURBS carrier whose weights are all positive lies in the
//! convex hull of the poles that state it, so it lies in their bounding box.
//! An evaluated point leaves that box by rounding only, far less than
//! [`EPS_HULL_ROUNDING`] of the coordinate scale. A box that excludes a point
//! by more than a tolerance plus that allowance proves that no point of the
//! carrier part it bounds is within the tolerance.

use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::math::Point3;
use std::cmp::Ordering;

/// Relative rounding allowance of an evaluated point against its pole box.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;

/// The axis-aligned box of a non-empty pole set.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PoleBox {
    low: [f64; 3],
    high: [f64; 3],
}

impl PoleBox {
    /// The box of `poles`, absent when there is none.
    fn of(poles: impl IntoIterator<Item = FinitePoint3>) -> Option<Self> {
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        let mut any = false;
        for pole in poles {
            any = true;
            for (axis, value) in [pole.x, pole.y, pole.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
        any.then_some(Self { low, high })
    }

    /// The box of both boxes' poles.
    fn merged(self, other: Self) -> Self {
        Self {
            low: [0, 1, 2].map(|axis| self.low[axis].min(other.low[axis])),
            high: [0, 1, 2].map(|axis| self.high[axis].max(other.high[axis])),
        }
    }

    /// Whether `point` is farther than `tolerance` from every point of the
    /// bounded carrier part: it lies outside the box by more than the
    /// tolerance and the rounding allowance on some axis.
    pub(crate) fn excludes(&self, point: Point3, tolerance: f64) -> bool {
        let coordinates = [point.x, point.y, point.z];
        let scale = self
            .low
            .iter()
            .chain(&self.high)
            .chain(&coordinates)
            .filter(|value| value.is_finite())
            .fold(1.0_f64, |scale, value| scale.max(value.abs()));
        let margin = tolerance + EPS_HULL_ROUNDING * scale;
        coordinates
            .into_iter()
            .zip(self.low.into_iter().zip(self.high))
            .any(|(value, (low, high))| value < low - margin || value > high + margin)
    }
}

/// The inclusive range of pole indices that evaluation at any parameter in
/// the closed knot interval `[knots[span], knots[span + 1]]` can use, absent
/// when the knot vector does not support `count` poles of `degree`.
///
/// A parameter at or below the first domain knot evaluates in span `degree`,
/// one at or above the last domain knot in span `count - 1`, and one at an
/// interior knot of multiplicity `m` in the last span of that knot; the range
/// covers each of these.
fn span_pole_range(knots: &[f64], degree: usize, count: usize, span: usize) -> Option<[usize; 2]> {
    let required = count.checked_add(degree)?.checked_add(1)?;
    if count <= degree || knots.len() < required {
        return None;
    }
    let start = *knots.get(span)?;
    let end = *knots.get(span.checked_add(1)?)?;
    let lowest = if start <= knots[degree] { degree } else { span };
    let highest = if end >= knots[count] {
        count - 1
    } else {
        let mut last = span + 1;
        while last + 1 < count && knots[last + 1].partial_cmp(&end) == Some(Ordering::Equal) {
            last += 1;
        }
        last.min(count - 1)
    };
    if lowest <= highest {
        Some([lowest - degree, highest])
    } else {
        None
    }
}

/// The box of the poles that evaluation of `curve` on knot span `span` can
/// use, absent when no box bounds that part of the curve: a periodic curve,
/// a pole of weight zero or less, or a malformed knot vector.
pub(crate) fn curve_span_box(curve: &NurbsCurve, span: usize) -> Option<PoleBox> {
    if curve.periodic() {
        return None;
    }
    let degree = usize::try_from(curve.degree()).ok()?;
    let poles = curve.pole_rows();
    let [first, last] = span_pole_range(curve.knots().as_slice(), degree, poles.count(), span)?;
    let mut points = Vec::new();
    for index in first..=last {
        if poles.weight_at(index).is_some_and(|weight| weight <= 0.0) {
            return None;
        }
        points.push(poles.point_at(index)?);
    }
    PoleBox::of(points)
}

/// Bounding boxes of the pole patches of a surface, one for each pair of
/// nonzero knot spans, and the box of the whole control grid.
pub(crate) struct SurfaceBoxes {
    whole: PoleBox,
    patches: Vec<PoleBox>,
}

impl SurfaceBoxes {
    /// The boxes of `surface`, absent when no box bounds it: a periodic
    /// axis, a pole of weight zero or less, or a malformed knot vector.
    pub(crate) fn of(surface: &NurbsSurface) -> Option<Self> {
        if surface.u_periodic() || surface.v_periodic() {
            return None;
        }
        let u_ranges = axis_ranges(
            surface.u_knots().as_slice(),
            usize::try_from(surface.u_degree()).ok()?,
            surface.u_count(),
        )?;
        let v_ranges = axis_ranges(
            surface.v_knots().as_slice(),
            usize::try_from(surface.v_degree()).ok()?,
            surface.v_count(),
        )?;
        let mut patches = Vec::new();
        for u_range in &u_ranges {
            for v_range in &v_ranges {
                let mut points = Vec::new();
                for u in u_range[0]..=u_range[1] {
                    for v in v_range[0]..=v_range[1] {
                        if surface
                            .weight(u, v)
                            .is_some_and(|weight| weight.get() <= 0.0)
                        {
                            return None;
                        }
                        points.push(surface.pole(u, v)?);
                    }
                }
                patches.push(PoleBox::of(points)?);
            }
        }
        let whole = patches.iter().copied().reduce(PoleBox::merged)?;
        Some(Self { whole, patches })
    }

    /// Whether `point` is farther than `tolerance` from every point of the
    /// surface over its knot domain.
    pub(crate) fn excludes(&self, point: Point3, tolerance: f64) -> bool {
        self.whole.excludes(point, tolerance)
            || self
                .patches
                .iter()
                .all(|patch| patch.excludes(point, tolerance))
    }
}

/// The pole index ranges of the nonzero knot spans of one surface axis.
fn axis_ranges(knots: &[f64], degree: usize, count: usize) -> Option<Vec<[usize; 2]>> {
    let mut ranges = Vec::new();
    for span in degree..count {
        if knots.get(span)? < knots.get(span + 1)? {
            ranges.push(span_pole_range(knots, degree, count, span)?);
        }
    }
    (!ranges.is_empty()).then_some(ranges)
}

#[cfg(test)]
mod tests;
