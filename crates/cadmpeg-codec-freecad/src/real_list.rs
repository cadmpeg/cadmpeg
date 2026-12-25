// SPDX-License-Identifier: Apache-2.0
//! The side entry of a list of reals, vectors or placements.

use std::fmt;

use cadmpeg_core::decode::View;
use cadmpeg_ir::units::FiniteVector;

use crate::layout::link_array_side_entry_header::LEN as HEADER;

/// What is wrong with a list entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RealListFault {
    /// The entry ends before its count does.
    Truncated,
    /// The entry holds the count at neither width.
    Size { count: u32, bytes: usize },
    /// A value is not finite.
    NotFinite,
}

impl fmt::Display for RealListFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("is truncated"),
            Self::Size { count, bytes } => {
                write!(f, "count {count} does not match {bytes} bytes")
            }
            Self::NotFinite => f.write_str("holds a value that is not finite"),
        }
    }
}

/// The groups of `N` reals that the entry `view` stores after a `u32` count.
/// The exact length gives the width of the reals: 8 bytes, or 4 bytes in a
/// document that stores its lists in single precision.
pub(crate) fn read<const N: usize>(
    mut view: View<'_>,
) -> Result<Vec<FiniteVector<N>>, RealListFault> {
    let bytes = view.remaining();
    let count = view.u32_le().ok_or(RealListFault::Truncated)?;
    let holds = |width: usize| {
        usize::try_from(count).ok().and_then(|count| {
            count
                .checked_mul(N)?
                .checked_mul(width)?
                .checked_add(HEADER)
        }) == Some(bytes)
    };
    let double = holds(8);
    if !double && !holds(4) {
        return Err(RealListFault::Size { count, bytes });
    }
    let mut groups = Vec::new();
    for _ in 0..count {
        let mut group = [0.0; N];
        for value in &mut group {
            *value = if double {
                view.f64_le()
            } else {
                view.f32_le().map(f64::from)
            }
            .ok_or(RealListFault::Truncated)?;
        }
        groups.push(FiniteVector::new(group).ok_or(RealListFault::NotFinite)?);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests;
