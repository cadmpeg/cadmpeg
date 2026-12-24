// SPDX-License-Identifier: Apache-2.0
//! Record-boundary readings for a fixed-record layout.
//!
//! A caller that walks fixed-width records supplies a [`FixedLayout`]. The
//! reading reports a `Boundary`: the record kind, its non-null identity, its
//! byte range, and the payload shift its header states.
//!
//! This module owns no layout. Schema field lists stay in
//! [`crate::records`]; the fixed layout values are stated by
//! [`crate::xt::layout_profile::ParasolidFixedLayout`], which a caller hands
//! over through [`FixedLayout`].

use std::ops::Range;

use crate::pointer;
use crate::records::PrimaryRecords;
use crate::xmt::NonNullXmt;
use crate::xt::layout::{ChartLayout, NurbsLayout};

/// Which framing a boundary comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordKind {
    /// A fixed-layout record of the given kind.
    Fixed(u16),
}

/// One complete record at a byte offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Boundary {
    /// Which framing produced the boundary.
    pub(crate) kind: RecordKind,
    /// Non-null stream-local identity.
    pub(crate) xmt: NonNullXmt,
    /// Byte range of the record in its stream.
    pub(crate) range: Range<usize>,
    /// Extra bytes a fixed header places between its fixed fields and payload.
    pub(crate) payload_shift: usize,
}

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

/// The first complete fixed-layout record at `at`, when one starts there.
///
/// The direct identity reading is tried first; a `0xff` escape byte at the
/// identity starts a second reading one byte later.
#[must_use]
pub(crate) fn fixed_at(layout: &dyn FixedLayout, bytes: &[u8], at: usize) -> Option<Boundary> {
    if bytes.get(at) != Some(&0) {
        return None;
    }
    let tag = *bytes.get(at.checked_add(1)?)?;
    let kind = layout.kind(tag)?;
    let len = layout.fixed_len(kind)?;
    let identity_at = at.checked_add(2)?;
    if let Some(boundary) = fixed_candidate(layout, bytes, at, kind, len, identity_at, false) {
        return Some(boundary);
    }
    if bytes.get(identity_at) != Some(&0xff) {
        return None;
    }
    fixed_candidate(
        layout,
        bytes,
        at,
        kind,
        len,
        identity_at.checked_add(1)?,
        true,
    )
}

/// Whether `at` is the stream end or the start of a complete host record.
#[must_use]
pub(crate) fn fixed_boundary(layout: &dyn FixedLayout, bytes: &[u8], at: usize) -> bool {
    if at == bytes.len() {
        return true;
    }
    if bytes.get(at) != Some(&0) {
        return false;
    }
    if layout.boundary_override(bytes, at) {
        return true;
    }
    fixed_at(layout, bytes, at).is_some()
}

fn fixed_candidate(
    layout: &dyn FixedLayout,
    bytes: &[u8],
    at: usize,
    kind: u16,
    len: usize,
    identity_at: usize,
    escaped: bool,
) -> Option<Boundary> {
    let mut identity_end = identity_at;
    let xmt = pointer::read_at(bytes, &mut identity_end)?;
    let xmt = NonNullXmt::try_from(xmt).ok()?;
    let width = identity_end.checked_sub(identity_at)?;
    let shift = width.checked_sub(2)?;
    let header_shift = if escaped {
        shift.checked_add(1)?
    } else {
        shift
    };
    let payload_shift = layout.payload_shift(bytes, at, kind, header_shift)?;
    let end = at
        .checked_add(len)?
        .checked_add(header_shift)?
        .checked_add(payload_shift)?;
    bytes.get(at..end)?;
    Some(Boundary {
        kind: RecordKind::Fixed(kind),
        xmt,
        range: at..end,
        payload_shift,
    })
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

#[cfg(test)]
mod tests {
    use super::{fixed_at, fixed_boundary, Boundary, FixedLayout, RecordKind};
    use crate::xmt::NonNullXmt;
    use crate::xt::layout::{ChartLayout, NurbsLayout};

    /// A layout with one six-byte record kind and tag `5`.
    struct OneKind;

    impl FixedLayout for OneKind {
        fn kind(&self, tag: u8) -> Option<u16> {
            (tag == 5).then_some(0)
        }

        fn fixed_len(&self, kind: u16) -> Option<usize> {
            (kind == 0).then_some(6)
        }

        fn payload_shift(
            &self,
            _bytes: &[u8],
            _at: usize,
            _kind: u16,
            _header_shift: usize,
        ) -> Option<usize> {
            Some(0)
        }

        fn record_base(&self, kind: u16) -> Option<usize> {
            (kind == 0).then_some(2)
        }

        fn analytic_base(&self) -> usize {
            2
        }

        fn nurbs(&self) -> NurbsLayout {
            NurbsLayout::default()
        }

        fn chart(&self) -> ChartLayout {
            ChartLayout::default()
        }
    }

    fn boundary(bytes: &[u8], at: usize) -> Option<Boundary> {
        fixed_at(&OneKind, bytes, at)
    }

    #[test]
    fn fixed_at_reads_the_direct_then_the_escaped_identity() {
        let direct = [0, 5, 0, 3, 0, 0];
        let frame = boundary(&direct, 0).unwrap();
        assert_eq!(frame.kind, RecordKind::Fixed(0));
        assert_eq!(frame.xmt, NonNullXmt::try_from(3).unwrap());
        assert_eq!(frame.range, 0..6);
        assert_eq!(frame.payload_shift, 0);

        let escaped = [0, 5, 0xff, 0, 4, 0, 0];
        let frame = boundary(&escaped, 0).unwrap();
        assert_eq!(frame.xmt, NonNullXmt::try_from(4).unwrap());
        assert_eq!(frame.range, 0..7);

        assert!(boundary(&direct, 1).is_none());
        assert!(boundary(&[0, 5, 0, 1, 0, 0], 0).is_none());
        assert!(boundary(&direct[..5], 0).is_none());
    }

    #[test]
    fn fixed_boundary_accepts_the_stream_end_and_complete_records() {
        let bytes = [0, 5, 0, 3, 0, 0];
        assert!(fixed_boundary(&OneKind, &[], 0));
        assert!(fixed_boundary(&OneKind, &bytes, 0));
        assert!(fixed_boundary(&OneKind, &bytes, 6));
        assert!(!fixed_boundary(&OneKind, &bytes, 5));
        assert!(!fixed_boundary(&OneKind, &bytes, 7));
    }
}
