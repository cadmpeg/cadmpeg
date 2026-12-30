// SPDX-License-Identifier: Apache-2.0
//! The side entry of a list of reals, vectors or placements.

use std::fmt;

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteVector;

use crate::layout::{fillet_edge_item, link_array_side_entry_header::LEN as HEADER};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilletEdgesFault {
    Truncated,
    TooManyRecords,
    CountExceedsPayload,
    NonFiniteRadius,
    TrailingBytes,
}

impl fmt::Display for FilletEdgesFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Truncated => "is truncated",
            Self::TooManyRecords | Self::CountExceedsPayload => "count exceeds its payload",
            Self::NonFiniteRadius => "has a non-finite radius",
            Self::TrailingBytes => "has trailing bytes",
        })
    }
}

/// Parses a counted little-endian `Part::PropertyFilletEdges` side entry
/// (`u32` count followed by `(i32 index, f64 first, f64 second)` records).
pub(crate) fn parse_fillet_edges(
    mut view: View<'_>,
    max_records: Option<usize>,
    mut on_record: impl FnMut(i32, [f64; 2]),
) -> Result<(), FilletEdgesFault> {
    let count = view.u32_le().ok_or(FilletEdgesFault::Truncated)?;
    let count_usize = usize::try_from(count).map_err(|_| FilletEdgesFault::TooManyRecords)?;
    if max_records.is_some_and(|max| count_usize > max) {
        return Err(FilletEdgesFault::TooManyRecords);
    }
    let count = view
        .counted(u64::from(count), fillet_edge_item::LEN)
        .ok_or(FilletEdgesFault::CountExceedsPayload)?;
    for _ in 0..count.get() {
        let index = view.i32_le().ok_or(FilletEdgesFault::Truncated)?;
        let [first, second] = [
            view.f64_le().ok_or(FilletEdgesFault::Truncated)?,
            view.f64_le().ok_or(FilletEdgesFault::Truncated)?,
        ];
        if !first.is_finite() || !second.is_finite() {
            return Err(FilletEdgesFault::NonFiniteRadius);
        }
        on_record(index, [first, second]);
    }
    if !view.is_empty() {
        return Err(FilletEdgesFault::TrailingBytes);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RealListFault {
    Truncated,
    Size { count: u32, bytes: usize },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryReadFault<'p> {
    Multiple,
    Missing(&'p str),
    Payload(RealListFault),
}

/// The sole side entry in `side_entries`, `None` when empty, or `Multiple`
/// when more than one entry is named.
pub(crate) fn sole_side_entry<'p>(
    side_entries: &'p [String],
) -> Result<Option<&'p str>, EntryReadFault<'p>> {
    match side_entries {
        [] => Ok(None),
        [entry] => Ok(Some(entry.as_str())),
        _ => Err(EntryReadFault::Multiple),
    }
}

/// The groups of `N` reals from a property's sole side entry, or an empty
/// vector when the property stores no side entry.
pub(crate) fn read_property_list<'p, 'a, const N: usize>(
    property: &'p crate::native::PropertyRecord,
    lookup: impl FnOnce(&str) -> Option<View<'a>>,
) -> Result<Vec<FiniteVector<N>>, EntryReadFault<'p>> {
    let Some(entry) = sole_side_entry(property.side_entries())? else {
        return Ok(Vec::new());
    };
    let view = lookup(entry).ok_or(EntryReadFault::Missing(entry))?;
    read(view).map_err(EntryReadFault::Payload)
}

#[cfg(test)]
mod tests;
