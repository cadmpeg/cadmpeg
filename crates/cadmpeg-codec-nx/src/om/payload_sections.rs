// SPDX-License-Identifier: Apache-2.0
//! The sections of a part payload by the places in its segment table, in the
//! containers of each age (`siemens_nx.md` §2, §2.4, and §3.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, View};

use super::model_objects::ExtLink;
use super::section_frame::link_rows;
use crate::layout::{
    legacy_ugii_payload_prefix as payload_prefix, legacy_ugii_segment_table as legacy,
    om_section_prefix as prefix, segment_table_end as table_end, segment_table_header as table,
    segment_table_row as row, segment_table_row_16 as short_row,
};

/// The first bytes of the payload in a legacy compound file.
pub(crate) const LEGACY_UGII_PREFIX: [u8; payload_prefix::VERSION] = *b"\x0d\x01UGII  ";

/// The segments of a part payload, in the order of their places.
pub(crate) struct PayloadSections<'a> {
    payload: &'a [u8],
    /// The place and the ID of each segment.
    segments: Vec<(usize, u32)>,
}

/// The link rows of one section.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LinkRows {
    pub(crate) segment: u32,
    span: Range<usize>,
    rows: Vec<ExtLink>,
}

impl LinkRows {
    /// The object that the row `place` leads to.
    pub(crate) fn row(&self, place: u32) -> Option<ExtLink> {
        self.rows.get(index_from_u32(place)).copied()
    }

    /// Whether the section holds these bytes of the payload.
    pub(crate) fn holds(&self, bytes: &Range<usize>) -> bool {
        self.span.start <= bytes.start && bytes.end <= self.span.end
    }
}

impl<'a> PayloadSections<'a> {
    pub(crate) fn read(payload: &'a [u8]) -> Option<Self> {
        let header = if payload.starts_with(&LEGACY_UGII_PREFIX) {
            payload.get(legacy::VERSION..)?
        } else {
            payload
        };
        let long = match View::u32_le_at(header, table::VERSION)? {
            table::VERSION_VALUE => true,
            legacy::VERSION_VALUE => false,
            _ => return None,
        };
        let width = if long { row::LEN } else { short_row::LEN };
        let count = index_from_u32(View::u32_le_at(header, table::ROW_COUNT)?);
        let end = count.checked_mul(width)?.checked_add(table::LEN)?;
        let rows = header.get(table::LEN..end)?;
        header
            .get(end..)?
            .starts_with(&table_end::MAGIC_VALUE)
            .then_some(())?;
        let mut segments = rows
            .chunks_exact(width)
            .map(|stated| {
                let place = if long {
                    usize::try_from(View::u64_le_at(stated, row::OFFSET)?).ok()?
                } else {
                    index_from_u32(View::u32_le_at(stated, short_row::OFFSET)?)
                };
                Some((place, View::u32_le_at(stated, row::SEGMENT_ID)?))
            })
            .collect::<Option<Vec<_>>>()?;
        segments.sort_unstable();
        Some(Self { payload, segments })
    }

    /// The number of the segment that holds the byte `at` of the payload.
    pub(crate) fn segment_at(&self, at: usize) -> Option<usize> {
        self.segments
            .partition_point(|(place, _)| *place <= at)
            .checked_sub(1)
    }

    /// The link rows of the section in a segment. `None` where two segments
    /// have one place, or where the section reaches into the next segment, so
    /// that no two sections share a row.
    pub(crate) fn link_rows(&self, number: usize) -> Option<LinkRows> {
        let &(place, segment) = self.segments.get(number)?;
        let other = number.checked_sub(1).and_then(|at| self.segments.get(at));
        if other.is_some_and(|(other, _)| *other == place) {
            return None;
        }
        let signed = self
            .payload
            .get(place..)?
            .starts_with(&prefix::SIGNATURE_VALUE);
        // An older section has no signature, so its first field is the size.
        let start = if signed {
            place
        } else {
            place.checked_sub(prefix::PAYLOAD_SIZE)?
        };
        let marker = start.checked_add(prefix::MARKER)?;
        let size = View::u32_be_at(self.payload, start.checked_add(prefix::PAYLOAD_SIZE)?)?;
        let span = start..marker.checked_add(index_from_u32(size))?;
        let next = number.checked_add(1).and_then(|at| self.segments.get(at));
        if next.is_some_and(|(next, _)| span.end > *next) {
            return None;
        }
        let section = self.payload.get(span.clone())?;
        section
            .get(prefix::MARKER..)?
            .starts_with(&prefix::MARKER_VALUE)
            .then_some(())?;
        Some(LinkRows {
            segment,
            span,
            rows: link_rows(section)?,
        })
    }
}

#[cfg(test)]
mod tests;
