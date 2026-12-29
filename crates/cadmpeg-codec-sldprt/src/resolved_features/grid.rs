// SPDX-License-Identifier: Apache-2.0
//! Quantized identity and checked integer-grid admission.

use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::convert::{f64_from_i64, truncate_f64_to_i64};
use cadmpeg_ir::math::Point2;

/// The grid of sketch coordinates, in millimetres.
pub(super) const QUANTUM: f64 = 1.0e-8;

const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
const I64_END_F64: f64 = 9_223_372_036_854_775_808.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum GridCoordinate {
    BelowRange(u64),
    Cell(i64),
    AboveRange(u64),
    Invalid(u64),
}

impl GridCoordinate {
    pub(super) fn new(value: f64, quantum: f64) -> Self {
        if !value.is_finite() || !quantum.is_finite() || quantum <= 0.0 {
            return Self::Invalid(value.to_bits());
        }
        let cell = (value / quantum).round();
        if cell < I64_MIN_F64 {
            Self::BelowRange(!value.to_bits())
        } else if cell >= I64_END_F64 {
            Self::AboveRange(value.to_bits())
        } else {
            match truncate_f64_to_i64(cell) {
                Some(cell) => Self::Cell(cell),
                None => Self::Invalid(value.to_bits()),
            }
        }
    }
    pub(super) fn coordinate(self, quantum: f64) -> Option<f64> {
        match self {
            Self::BelowRange(bits) => Some(f64::from_bits(!bits)),
            Self::Cell(cell) => Some(f64_from_i64(cell)? * quantum),
            Self::AboveRange(bits) | Self::Invalid(bits) => Some(f64::from_bits(bits)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct GridPoint(GridCoordinate, GridCoordinate);

impl GridPoint {
    pub(super) fn cells(self) -> Option<(i64, i64)> {
        match self {
            Self(GridCoordinate::Cell(u), GridCoordinate::Cell(v)) => Some((u, v)),
            _ => None,
        }
    }
    /// The cell and the eight cells around it.
    pub(super) fn near(self) -> impl Iterator<Item = Self> {
        let around = self.cells().into_iter().flat_map(|(u, v)| {
            let steps = (-1..=1).flat_map(|du| (-1..=1).map(move |dv| (du, dv)));
            steps.filter_map(move |(du, dv)| Some((u.checked_add(du)?, v.checked_add(dv)?)))
        });
        std::iter::once(self).chain(around.map(Self::from))
    }

    /// Whether the two cells can hold one point that was rounded twice.
    pub(super) fn touches(self, other: Self) -> bool {
        self.near().any(|cell| cell == other)
    }

    pub(super) fn point(self, quantum: f64) -> Option<Point2> {
        Some(Point2::new(
            self.0.coordinate(quantum)?,
            self.1.coordinate(quantum)?,
        ))
    }
}

impl From<(i64, i64)> for GridPoint {
    fn from((u, v): (i64, i64)) -> Self {
        Self(GridCoordinate::Cell(u), GridCoordinate::Cell(v))
    }
}

impl PartialEq<(i64, i64)> for GridPoint {
    fn eq(&self, other: &(i64, i64)) -> bool {
        self.cells().as_ref() == Some(other)
    }
}

pub(super) fn quantize(point: Point2, quantum: f64) -> GridPoint {
    GridPoint(
        GridCoordinate::new(point.u, quantum),
        GridCoordinate::new(point.v, quantum),
    )
}

/// The cell of a sketch point that a stream states in metres.
pub(super) fn native_cell([u, v]: [f64; 2]) -> GridPoint {
    quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM)
}

/// A sketch point stated in metres, on the millimetre grid.
pub(super) fn native_millimetres(position: [f64; 2]) -> Option<Point2> {
    located(native_cell(position).cells()?)
}

/// The sketch point of a cell, in millimetres.
pub(super) fn located(cell: (i64, i64)) -> Option<Point2> {
    GridPoint::from(cell).point(QUANTUM)
}

#[cfg(test)]
mod tests {
    use super::{native_millimetres, quantize, Point2, NATIVE_TO_IR, QUANTUM};
    #[test]
    fn large_coordinate_keys_do_not_alias_or_enter_integer_transforms() {
        for sign in [-1., 1.] {
            let a = quantize(Point2::new(sign * 1e14, 0.), 1e-6);
            let b = quantize(Point2::new(sign * 2e14, 0.), 1e-6);
            assert_ne!(a, b);
            assert!(a.cells().is_none());
            assert_eq!(a.point(1e-6), Some(Point2::new(sign * 1e14, 0.)));
        }
        assert_eq!(
            quantize(Point2::new(1.25, -2.5), 0.25).cells(),
            Some((5, -10))
        );
        assert!(quantize(Point2::new(f64::NAN, 0.), 1.).cells().is_none());
    }

    #[test]
    fn a_stored_metre_point_lands_on_the_millimetre_grid() {
        assert_eq!(
            native_millimetres([0.00125, -0.0025]),
            Some(Point2::new(1.25, -2.5))
        );
        let half = QUANTUM / 2.0 / NATIVE_TO_IR;
        assert_eq!(
            native_millimetres([half, -half]),
            Some(Point2::new(QUANTUM, -QUANTUM))
        );
        assert!(native_millimetres([f64::NAN, 0.0]).is_none());
    }
}
