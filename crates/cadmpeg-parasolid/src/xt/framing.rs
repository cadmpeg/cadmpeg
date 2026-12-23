// SPDX-License-Identifier: Apache-2.0
//! Shared framing for fixed Parasolid records.
//!
//! The frame parser resolves the optional envelope escape, every extended XMT
//! in the record's known header, and the complete logical record boundary. It
//! does not assign family semantics; topology and geometry apply their own
//! field validity gates after framing.
//!
//! Every reader that resolves a fixed-record boundary takes the
//! [`FixedLayout`] as `&dyn FixedLayout`, so one shared grammar serves every
//! fixed-record profile. The XMT readers below carry no layout input.
#![deny(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;

use crate::pointer;
use crate::xmt::NonNullXmt;
use crate::xt::attribute::attribute_record_end;
use crate::xt::node_kind::NodeKind;
use crate::xt::record::{fixed_boundary, FixedLayout};

/// One structurally complete fixed-record interpretation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FixedRecordFrame {
    xmt: NonNullXmt,
    shift: usize,
    payload_shift: usize,
    end: usize,
}

impl FixedRecordFrame {
    /// Non-null stream-local identity the frame reads.
    #[must_use]
    pub(crate) fn xmt(self) -> NonNullXmt {
        self.xmt
    }

    /// Bytes the identity encoding takes past its first word.
    #[must_use]
    pub(crate) fn shift(self) -> usize {
        self.shift
    }

    /// Extra payload bytes the record header states.
    #[must_use]
    pub(crate) fn payload_shift(self) -> usize {
        self.payload_shift
    }

    /// Exclusive record end in the stream.
    #[must_use]
    pub(crate) fn end(self) -> usize {
        self.end
    }
}

/// Build all complete direct and escaped interpretations at one fixed-record
/// tag.
///
/// The framing grammar admits at most the direct and escaped readings at one
/// type-tag offset. Both slots stay inline so a rejected probe does not
/// allocate while a whole stream is scanned.
#[must_use]
pub(crate) fn fixed_record_candidates(
    layout: &dyn FixedLayout,
    stream: &[u8],
    pos: usize,
    kind: NodeKind,
) -> [Option<FixedRecordFrame>; 2] {
    let mut candidates = [None; 2];
    let Some(len) = layout.fixed_len(u16::from(kind.code())) else {
        return candidates;
    };
    let Some(identity_at) = pos.checked_add(2) else {
        return candidates;
    };
    if stream.get(pos..identity_at) != Some(&[0, kind.code()]) {
        return candidates;
    }
    if let Some((xmt, shift)) = read_xmt(stream, identity_at) {
        candidates[0] = complete_frame(layout, stream, pos, kind, len, xmt, shift);
    }
    if stream.get(identity_at) == Some(&0xff) {
        let Some(escaped_at) = identity_at.checked_add(1) else {
            return candidates;
        };
        if let Some((xmt, shift)) = read_xmt(stream, escaped_at) {
            candidates[1] = complete_frame(layout, stream, pos, kind, len, xmt, shift + 1);
        }
    }
    candidates
}

fn complete_frame(
    layout: &dyn FixedLayout,
    stream: &[u8],
    pos: usize,
    kind: NodeKind,
    len: usize,
    xmt: u32,
    shift: usize,
) -> Option<FixedRecordFrame> {
    let xmt = NonNullXmt::try_from(xmt).ok()?;
    let payload_shift = layout.payload_shift(stream, pos, u16::from(kind.code()), shift)?;
    let end = pos
        .checked_add(len)?
        .checked_add(shift)?
        .checked_add(payload_shift)?;
    stream.get(pos..end)?;
    Some(FixedRecordFrame {
        xmt,
        shift,
        payload_shift,
        end,
    })
}

/// The end of `frame`, read at `pos` as a record of `kind`.
///
/// INTERSECTION frames are read with six references. A record that no
/// first-use `intersection_data` declaration precedes has the five references
/// of older schemas when the sixth is the tag of a known record and no known
/// record starts after it. `declaration` is the offset of the stream's first
/// such declaration.
#[must_use]
pub(crate) fn scanned_record_end(
    layout: &dyn FixedLayout,
    stream: &[u8],
    pos: usize,
    kind: NodeKind,
    frame: FixedRecordFrame,
    declaration: Option<usize>,
) -> usize {
    let end = frame.end();
    let declared = declaration.is_some_and(|at| at < pos);
    if kind != NodeKind::Intersection || declared || end == stream.len() {
        return end;
    }
    match end.checked_sub(2) {
        Some(five_reference_end)
            if starts_known_record(layout, stream, five_reference_end)
                && !starts_known_record(layout, stream, end) =>
        {
            five_reference_end
        }
        _ => end,
    }
}

/// The offset of the first schema declaration `layout` reads in `stream`.
#[must_use]
pub(crate) fn first_schema_declaration(layout: &dyn FixedLayout, stream: &[u8]) -> Option<usize> {
    (0..stream.len()).find(|&at| layout.schema_declaration_end(stream, at).is_some())
}

/// Whether the tag of a known record starts at `at`.
fn starts_known_record(layout: &dyn FixedLayout, stream: &[u8], at: usize) -> bool {
    stream.get(at) == Some(&0)
        && at
            .checked_add(1)
            .and_then(|tag| stream.get(tag))
            .is_some_and(|tag| {
                layout.kind(*tag).is_some()
                    || ATTRIBUTE_RECORDS.contains(tag)
                    || matches!(*tag, CHART | TERM | MEMBER_OF_FEATURE | RING_LINK)
            })
}

/// Return whether `end` is the stream boundary or a complete record start.
///
/// A complete fixed record, a `FEATURE` frame with a non-null owner, a
/// complete attribute-family record, a `CHART` header, and a type-141 record
/// of five non-null references each start a record (`parasolid.md` §4.1).
#[must_use]
pub(crate) fn fixed_record_boundary(layout: &dyn FixedLayout, stream: &[u8], end: usize) -> bool {
    if fixed_boundary(layout, stream, end) {
        return true;
    }
    if stream.get(end) != Some(&0) {
        return false;
    }
    let Some(&tag) = end.checked_add(1).and_then(|at| stream.get(at)) else {
        return false;
    };
    match tag {
        FEATURE => feature_frame(stream, end),
        CHART => chart_header(stream, end),
        RING_LINK => {
            let mut at = end + 2;
            read_sequence_at::<5>(stream, &mut at)
                .is_some_and(|references| references.iter().all(|reference| *reference > 1))
        }
        tag if ATTRIBUTE_RECORDS.contains(&tag) => attribute_record_end(stream, end).is_some(),
        _ => false,
    }
}

/// Parasolid `FEATURE` record tag.
const FEATURE: u8 = 90;

/// Parasolid `MEMBER_OF_FEATURE` record tag.
pub(crate) const MEMBER_OF_FEATURE: u8 = 91;

/// Parasolid `CHART` record tag.
const CHART: u8 = 40;

/// Parasolid intersection terminator record tag.
const TERM: u8 = 41;

/// Record of five non-null references that links surface carriers.
const RING_LINK: u8 = 141;

/// Parasolid attribute-family record tags.
pub(crate) const ATTRIBUTE_RECORDS: std::ops::RangeInclusive<u8> = 0x4f..=0x54;

/// Return whether a `CHART` count and non-null identity start at `pos`.
fn chart_header(stream: &[u8], pos: usize) -> bool {
    let header = |at: usize| -> Option<()> {
        let count = View::u32_be_at(stream, at)?;
        (count > 0 && usize::try_from(count).ok()? < stream.len()).then_some(())?;
        let (xmt, _) = read_xmt(stream, at.checked_add(4)?)?;
        NonNullXmt::try_from(xmt).ok().map(|_| ())
    };
    let at = pos + 2;
    header(at).is_some() || (stream.get(at) == Some(&0xff) && header(at + 1).is_some())
}

/// Return whether a complete `FEATURE` frame with a non-null owner starts at `pos`.
fn feature_frame(stream: &[u8], pos: usize) -> bool {
    owned_frame::<4>(stream, pos, |at| {
        *at = at.checked_add(1)?;
        pointer::read_at(stream, at).map(|_| ())
    })
}

/// Return whether a complete frame with a non-null owner starts at `pos`: an
/// identity, four bytes, `N` references with a non-null owner second, then what
/// `tail` reads.
pub(crate) fn owned_frame<const N: usize>(
    stream: &[u8],
    pos: usize,
    tail: impl Fn(&mut usize) -> Option<()>,
) -> bool {
    let frame = |identity_at: usize| -> Option<()> {
        let (xmt, extra) = read_xmt(stream, identity_at)?;
        NonNullXmt::try_from(xmt).ok()?;
        let mut at = identity_at.checked_add(2 + extra + 4)?;
        let references = read_sequence_at::<N>(stream, &mut at)?;
        NonNullXmt::try_from(references[1]).ok()?;
        tail(&mut at)?;
        stream.get(pos..at).map(|_| ())
    };
    let identity_at = pos + 2;
    frame(identity_at).is_some()
        || (stream.get(identity_at) == Some(&0xff) && frame(identity_at + 1).is_some())
}

/// Read `N` encoded XMT references at `at` and advance past them.
pub(crate) fn read_sequence_at<const N: usize>(stream: &[u8], at: &mut usize) -> Option<[u32; N]> {
    let mut references = [0; N];
    for reference in &mut references {
        *reference = pointer::read_at(stream, at)?;
    }
    Some(references)
}

/// Advance across encoded XMT references without retaining them.
///
/// Fixed-record probing uses a reference sequence only to establish the shifted
/// field boundary. Keeping that validation allocation-free prevents rejected
/// byte candidates from creating temporary vectors during a whole-stream scan.
pub(crate) fn skip_sequence_at(stream: &[u8], at: &mut usize, count: usize) -> Option<()> {
    for _ in 0..count {
        pointer::read_at(stream, at)?;
    }
    Some(())
}

/// Read the encoded XMT at `at` (`parasolid.md` §1) and the bytes it takes
/// past its first word: `0` or `2`.
#[must_use]
pub(crate) fn read_xmt(stream: &[u8], at: usize) -> Option<(u32, usize)> {
    let (value, width) = read_xmt_width(stream, at)?;
    Some((value, width.checked_sub(2)?))
}

/// Read the encoded XMT at `at` and its full width: `2` or `4` bytes.
#[must_use]
pub(crate) fn read_xmt_width(stream: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut end = at;
    let value = pointer::read_at(stream, &mut end)?;
    Some((value, end.checked_sub(at)?))
}

/// Record an XMT-keyed entry, dropping every entry of an XMT that repeats.
pub(crate) fn insert_unique<T>(
    records: &mut BTreeMap<u32, T>,
    duplicates: &mut BTreeSet<u32>,
    xmt: u32,
    record: T,
) {
    if duplicates.contains(&xmt) {
        return;
    }
    if records.insert(xmt, record).is_some() {
        records.remove(&xmt);
        duplicates.insert(xmt);
    }
}

#[cfg(test)]
mod tests {
    use super::{read_sequence_at, skip_sequence_at};

    #[test]
    fn skip_sequence_tracks_compact_and_extended_xmt_widths() {
        let bytes = [0xff, 0xfe, 0x00, 0x02, 0x00, 0x03];
        let mut skipped_at = 0;
        assert_eq!(skip_sequence_at(&bytes, &mut skipped_at, 2), Some(()));
        assert_eq!(skipped_at, bytes.len());

        let mut read_at = 0;
        assert_eq!(
            read_sequence_at::<2>(&bytes, &mut read_at),
            Some([65_536, 3])
        );
        assert_eq!(read_at, skipped_at);
    }

    #[test]
    fn skip_sequence_rejects_truncated_xmt() {
        let mut at = 0;
        assert_eq!(skip_sequence_at(&[0xff, 0xfe, 0x00], &mut at, 1), None);
        assert_eq!(at, 0);
    }
}
