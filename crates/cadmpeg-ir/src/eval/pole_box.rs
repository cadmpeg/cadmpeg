// SPDX-License-Identifier: Apache-2.0
//! Boxes of the poles that NURBS evaluation uses, and the lower bound of a
//! distance that they prove.
//!
//! Over its knot domain a NURBS carrier whose weights are all positive lies in
//! the convex hull of its poles, and over one knot span in that of the poles
//! that act there. This holds for a periodic carrier too, because it states each
//! pole of its turn. An evaluated point leaves the hull by rounding only, far
//! less than [`EPS_HULL_ROUNDING`] of the coordinate scale.

use crate::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, WeightedPole3};
use crate::math::Point3;
use crate::scalar::FinitePoint3;
use std::cmp::Ordering;
use std::ops::RangeInclusive;

/// Relative rounding allowance of an evaluated point against its pole box.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;

/// The axis-aligned box of a non-empty pole set.
#[derive(Clone, Copy, Debug)]
pub struct PoleBox {
    low: [f64; 3],
    high: [f64; 3],
}

impl PoleBox {
    /// The box of `poles`; `None` where there is no pole or one of them is
    /// `None`.
    fn of(poles: impl IntoIterator<Item = Option<FinitePoint3>>) -> Option<Self> {
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for pole in poles {
            let pole = pole?;
            for (axis, value) in [pole.x, pole.y, pole.z].into_iter().enumerate() {
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
        (low[0] <= high[0]).then_some(Self { low, high })
    }

    /// The box of the poles of `surface`; `None` where a weight is not positive.
    #[must_use]
    pub fn of_surface(surface: &NurbsSurface) -> Option<Self> {
        Self::of_block(
            surface,
            0..=surface.u_count().checked_sub(1)?,
            0..=surface.v_count().checked_sub(1)?,
        )
    }

    /// The box of a block of the poles of `surface`; `None` where the block
    /// leaves the grid or a weight in it is not positive.
    pub(super) fn of_block(
        surface: &NurbsSurface,
        u_range: RangeInclusive<usize>,
        v_range: RangeInclusive<usize>,
    ) -> Option<Self> {
        fn block<P>(
            rows: &[Vec<P>],
            u_range: RangeInclusive<usize>,
            v_range: RangeInclusive<usize>,
        ) -> Option<impl Iterator<Item = &P>> {
            let rows = rows.get(u_range)?;
            if rows.iter().any(|row| *v_range.end() >= row.len()) {
                return None;
            }
            Some(
                rows.iter()
                    .flat_map(move |row| row.get(v_range.clone()).into_iter().flatten()),
            )
        }
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                Self::of(block(rows, u_range, v_range)?.map(|pole| Some(*pole)))
            }
            NurbsPoleGrid::Rational { rows } => {
                Self::of(block(rows, u_range, v_range)?.map(positive_weight_point))
            }
        }
    }

    /// The box of the poles that evaluation of `curve` on knot span `span` can
    /// use; `None` where no box bounds that part of the curve: a pole of weight
    /// zero or less, or a malformed knot vector.
    #[must_use]
    pub fn of_curve_span(curve: &NurbsCurve, span: usize) -> Option<Self> {
        let degree = usize::try_from(curve.degree()).ok()?;
        let poles = curve.pole_rows();
        let [first, last] = span_pole_range(curve.knots().as_slice(), degree, poles.count(), span)?;
        Self::of((first..=last).map(|index| {
            poles
                .point_at(index)
                .filter(|_| poles.weight_at(index).is_none_or(|weight| weight > 0.0))
        }))
    }

    /// The box of both boxes' poles.
    pub(super) fn merged(self, other: Self) -> Self {
        Self {
            low: [0, 1, 2].map(|axis| self.low[axis].min(other.low[axis])),
            high: [0, 1, 2].map(|axis| self.high[axis].max(other.high[axis])),
        }
    }

    /// The lowest and the highest coordinate on each axis.
    #[must_use]
    pub fn bounds(&self) -> [[f64; 2]; 3] {
        [0, 1, 2].map(|axis| [self.low[axis], self.high[axis]])
    }

    /// A lower bound of the distance from `point` to the bounded carrier part:
    /// the distance to the box less the rounding allowance, or zero.
    #[inline]
    pub(super) fn distance_bound(&self, point: Point3) -> f64 {
        let coordinates = [point.x, point.y, point.z];
        let mut scale = 1.0_f64;
        let mut squared = 0.0_f64;
        for ((low, high), coordinate) in self.low.into_iter().zip(self.high).zip(coordinates) {
            scale = scale.max(low.abs()).max(high.abs()).max(coordinate.abs());
            let excess = (low - coordinate).max(coordinate - high);
            if excess > 0.0 {
                squared += excess * excess;
            }
        }
        let bound = squared.sqrt() - EPS_HULL_ROUNDING * scale;
        if bound.is_finite() && bound > 0.0 {
            bound
        } else {
            0.0
        }
    }

    /// Whether the box proves that `point` is farther than `tolerance` from
    /// every point of the bounded carrier part.
    #[must_use]
    pub fn excludes(&self, point: Point3, tolerance: f64) -> bool {
        self.distance_bound(point) > tolerance
    }
}

/// A pole of negative weight leaves the hull of its block unstated.
fn positive_weight_point(pole: &WeightedPole3<FinitePoint3>) -> Option<FinitePoint3> {
    (pole.weight.get() > 0.0).then_some(pole.point)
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

/// The first of the `degree + 1` poles that act on each knot span of an axis
/// with `count` poles, without the empty spans.
pub(super) fn first_poles(knots: &[f64], degree: usize, count: usize) -> Option<Vec<usize>> {
    let active = knots.get(degree..=count)?;
    let mut poles = Vec::new();
    for (first, pair) in active.windows(2).enumerate() {
        if pair[0] < pair[1] {
            poles.push(first);
        }
    }
    Some(poles)
}

/// The pole box of a surface and that of each pair of its nonzero knot spans.
pub struct SurfaceBoxes {
    whole: PoleBox,
    patches: Vec<PoleBox>,
}

impl SurfaceBoxes {
    /// The boxes of `surface`; `None` where no box bounds it: a pole of weight
    /// zero or less, or a malformed knot vector.
    #[must_use]
    pub fn of(surface: &NurbsSurface) -> Option<Self> {
        let u_degree = usize::try_from(surface.u_degree()).ok()?;
        let v_degree = usize::try_from(surface.v_degree()).ok()?;
        let v_first = first_poles(surface.v_knots(), v_degree, surface.v_count())?;
        let mut patches = Vec::new();
        for u in first_poles(surface.u_knots(), u_degree, surface.u_count())? {
            for &v in &v_first {
                patches.push(PoleBox::of_block(
                    surface,
                    u..=u + u_degree,
                    v..=v + v_degree,
                )?);
            }
        }
        let whole = patches.iter().copied().reduce(PoleBox::merged)?;
        Some(Self { whole, patches })
    }

    /// Whether the boxes prove that `point` is farther than `tolerance` from
    /// every point of the surface over its knot domain.
    #[must_use]
    pub fn excludes(&self, point: Point3, tolerance: f64) -> bool {
        self.whole.excludes(point, tolerance)
            || self
                .patches
                .iter()
                .all(|patch| patch.excludes(point, tolerance))
    }
}

#[cfg(test)]
pub(super) mod tests;
