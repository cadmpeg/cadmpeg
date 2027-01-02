// SPDX-License-Identifier: Apache-2.0
//! Byte-level readers, markers, and integer/float payload primitives shared across the NURBS decoders.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::kernel_header::RefWidth;
use crate::sab::int_le_at;
use crate::units::millimetres;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsPoles3, WeightedPole3};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroReal;

#[derive(Debug, Clone)]
pub(super) enum ReadPoles3 {
    Polynomial(Vec<Point3>),
    Rational(Vec<WeightedPole3>),
}

impl ReadPoles3 {
    pub(super) fn try_with_capacity(rational: bool, capacity: usize) -> Option<Self> {
        if rational {
            let mut points = Vec::new();
            points.try_reserve_exact(capacity).ok()?;
            Some(Self::Rational(points))
        } else {
            let mut points = Vec::new();
            points.try_reserve_exact(capacity).ok()?;
            Some(Self::Polynomial(points))
        }
    }

    pub(super) fn push(&mut self, point: Point3, weight: f64) -> Option<()> {
        match self {
            Self::Polynomial(points) => points.push(point),
            Self::Rational(points) => points.push(WeightedPole3 {
                point,
                weight: NonZeroReal::new(weight)?,
            }),
        }
        Some(())
    }

    pub(super) fn into_lane(self) -> NurbsPoles3 {
        match self {
            Self::Polynomial(points) => NurbsPoles3::Polynomial { points },
            Self::Rational(points) => NurbsPoles3::Rational { points },
        }
    }

    pub(super) fn into_transposed_grid(
        self,
        u_count: usize,
        v_count: usize,
    ) -> Option<NurbsPoleGrid> {
        fn transpose<T: Clone>(flat: &[T], u_count: usize, v_count: usize) -> Option<Vec<Vec<T>>> {
            (flat.len() == u_count.checked_mul(v_count)?).then_some(())?;
            let mut rows = Vec::new();
            rows.try_reserve_exact(u_count).ok()?;
            for u in 0..u_count {
                let mut row = Vec::new();
                row.try_reserve_exact(v_count).ok()?;
                for v in 0..v_count {
                    row.push(flat.get(v.checked_mul(u_count)?.checked_add(u)?)?.clone());
                }
                rows.push(row);
            }
            Some(rows)
        }
        match self {
            Self::Polynomial(points) => {
                transpose(&points, u_count, v_count).map(|rows| NurbsPoleGrid::Polynomial { rows })
            }
            Self::Rational(points) => {
                transpose(&points, u_count, v_count).map(|rows| NurbsPoleGrid::Rational { rows })
            }
        }
    }
}

#[cfg(test)]
pub(crate) const NUBS_MARKER: &[u8] = b"\x0d\x04nubs";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum BsplineMarker {
    Nubs,
    Nurbs,
}

impl BsplineMarker {
    pub(super) fn cp_dims(self) -> usize {
        match self {
            Self::Nubs => 3,
            Self::Nurbs => 4,
        }
    }

    pub(super) fn rational(self) -> bool {
        self == Self::Nurbs
    }
}

/// Consume a `tag`-prefixed integer of `int_width` bytes at `*pos`, advancing
/// past it.
pub fn take_tagged_int(b: &[u8], pos: &mut usize, tag: u8, int_width: RefWidth) -> Option<i64> {
    if *b.get(*pos)? != tag {
        return None;
    }
    let v = int_le_at(b, pos.checked_add(1)?, int_width)?;
    *pos = pos.checked_add(1)?.checked_add(int_width.bytes())?;
    Some(v)
}

// resource-cap: MAX_NURBS_POLES = 2
const MAX_NURBS_POLES: usize = 100_000;
// resource-cap: MAX_NURBS_DEGREE = 1
pub(crate) const MAX_NURBS_DEGREE: usize = 20;
// resource-cap: MAX_EXPANDED_NURBS_KNOTS = 2
const MAX_EXPANDED_NURBS_KNOTS: usize = MAX_NURBS_POLES + MAX_NURBS_DEGREE + 1;

pub(in crate::nurbs) struct KnotExpansionLayout {
    pub(super) n_poles: usize,
}

pub(super) fn checked_knot_layout(
    multiplicities: &[i64],
    degree: i64,
) -> Option<KnotExpansionLayout> {
    let degree = usize::try_from(degree)
        .ok()
        .filter(|degree| (1..=MAX_NURBS_DEGREE).contains(degree))?;
    let mut sum = 0usize;
    let mut expanded_len = 0usize;
    for (index, &multiplicity) in multiplicities.iter().enumerate() {
        let multiplicity = usize::try_from(multiplicity).ok()?;
        sum = sum.checked_add(multiplicity)?;
        let endpoint_extra =
            usize::from(index == 0 || index.checked_add(1) == Some(multiplicities.len()));
        let run_length = multiplicity.checked_add(endpoint_extra)?;
        expanded_len = expanded_len.checked_add(run_length)?;
        if expanded_len > MAX_EXPANDED_NURBS_KNOTS {
            return None;
        }
    }
    let n_poles = sum.checked_sub(degree.checked_sub(1)?)?;
    if !(2..=MAX_NURBS_POLES).contains(&n_poles) {
        return None;
    }
    let derived_max = n_poles.checked_add(degree)?.checked_add(1)?;
    (expanded_len <= derived_max).then_some(KnotExpansionLayout { n_poles })
}

/// Unique native knot payload offsets.
pub struct KnotLayout {
    /// Payload offsets for unique knot values.
    pub value_offsets: Vec<usize>,
}

pub(super) fn collect_poles(
    count: usize,
    marker: BsplineMarker,
    mut next: impl FnMut() -> Option<f64>,
) -> Option<ReadPoles3> {
    let mut poles = ReadPoles3::try_with_capacity(marker.rational(), count)?;
    for _ in 0..count {
        let mut comps = [0.0f64; 4];
        for comp in comps.iter_mut().take(marker.cp_dims()) {
            *comp = next()?;
        }
        let [x, y, z, w] = comps;
        poles.push(millimetres([x, y, z]), w)?;
    }
    Some(poles)
}

pub(super) fn is_periodic(enum_val: i64) -> bool {
    enum_val == 2
}

pub(super) enum Nullable<T> {
    Null,
    Value(T),
}

impl<T> Nullable<T> {
    pub(super) fn value(self) -> Option<T> {
        match self {
            Self::Null => None,
            Self::Value(value) => Some(value),
        }
    }
}

pub(super) fn normalized(value: [f64; 3]) -> Option<cadmpeg_ir::scalar::UnitVector3> {
    cadmpeg_ir::scalar::UnitVector3::normalized_nonzero(cadmpeg_ir::scalar::FiniteVector3::new(
        Vector3::from(value),
    )?)
}
