// SPDX-License-Identifier: Apache-2.0
//! The layout that a fixed-record reader takes from its host, and where the
//! records of a stream start.
//!
//! A caller that walks fixed-width records supplies a [`FixedLayout`];
//! [`crate::xt::framing`] frames the records.
//!
//! This module owns no layout. Schema field lists stay in
//! [`crate::records`]; the fixed layout values are stated by
//! [`crate::xt::layout_profile::ParasolidFixedLayout`], which a caller hands
//! over through [`FixedLayout`].

use std::ops::Range;

use crate::records::PrimaryRecords;
use crate::xt::layout::{ChartLayout, NurbsLayout};

/// A fixed-record layout.
pub trait FixedLayout {
    /// The record kind a type-tag byte names.
    fn kind(&self, tag: u8) -> Option<u16>;

    /// The fixed byte length of a record kind, before variable header bytes and
    /// payload bytes.
    fn fixed_len(&self, kind: u16) -> Option<usize>;

    /// Extra payload bytes the header of `kind` states at `at`.
    ///
    /// `header_shift` counts the bytes the identity encoding adds after the
    /// two-byte type tag.
    fn payload_shift(
        &self,
        bytes: &[u8],
        at: usize,
        kind: u16,
        header_shift: usize,
    ) -> Option<usize>;

    /// The offset of the attribute field in a record of `kind`, when the kind
    /// carries one.
    fn record_base(&self, kind: u16) -> Option<usize>;

    /// The offset of the attribute field in the analytic common header.
    fn analytic_base(&self) -> usize;

    /// Whether a schema declaration starts at `at`.
    fn schema_declaration_at(&self, _bytes: &[u8], _at: usize) -> bool {
        false
    }

    /// The exclusive end offset of a schema declaration that starts at `at`.
    ///
    /// A host that declares a fixed schema header returns the offset after the
    /// header bytes. The default reads no declaration.
    fn schema_declaration_end(&self, _bytes: &[u8], _at: usize) -> Option<usize> {
        None
    }

    /// The `(start, end)` offsets of the first schema declaration at or after
    /// `from`.
    fn find_schema_declaration(&self, bytes: &[u8], from: usize) -> Option<(usize, usize)> {
        (from..bytes.len())
            .find_map(|at| self.schema_declaration_end(bytes, at).map(|end| (at, end)))
    }

    /// The NURBS descriptor offsets and payload tags.
    fn nurbs(&self) -> NurbsLayout;

    /// The chart record offsets.
    fn chart(&self) -> ChartLayout;

    /// Whether `at` is a host-recognized boundary that is not a fixed record.
    fn boundary_override(&self, _bytes: &[u8], _at: usize) -> bool {
        false
    }
}

/// Parasolid `LIMIT` node type.
const LIMIT: u16 = 41;

/// Whether the LIMIT schema of a node sequence carries the inserted
/// `term_use` field. A sequence without LIMIT nodes reads as carrying it.
#[must_use]
pub(crate) fn limit_term_use(primary: &PrimaryRecords<'_>) -> bool {
    primary
        .nodes()
        .find(|node| node.kind() == LIMIT)
        .is_none_or(|node| node.field_range("term_use").is_some())
}

/// Where the auxiliary records of a stream start.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RecordStarts<'a> {
    /// Every offset that holds the record's type tag.
    Scan,
    /// The node ranges of a terminated node sequence.
    Nodes {
        /// The node ranges.
        records: &'a [Range<usize>],
        /// Whether the stream's LIMIT schema carries the inserted `term_use`
        /// field.
        limit_term_use: bool,
    },
}

impl RecordStarts<'_> {
    /// The offsets of `00 code` record tags, with the node end when the
    /// records come from a node sequence.
    #[must_use]
    pub(crate) fn tags(self, stream: &[u8], code: u8) -> Vec<(usize, Option<usize>)> {
        match self {
            Self::Scan => find_tags(stream, [0, code])
                .map(|tag| (tag, None))
                .collect(),
            Self::Nodes { records, .. } => records
                .iter()
                .filter(|record| stream.get(record.start..record.start + 2) == Some(&[0, code]))
                .map(|record| (record.start, Some(record.end)))
                .collect(),
        }
    }
}

/// Every offset that holds `tag`.
fn find_tags(stream: &[u8], tag: [u8; 2]) -> impl Iterator<Item = usize> + '_ {
    stream
        .windows(tag.len())
        .enumerate()
        .filter_map(move |(offset, window)| (window == tag).then_some(offset))
}
