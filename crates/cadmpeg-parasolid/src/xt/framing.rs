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
#![cfg_attr(
    not(test),
    deny(clippy::arithmetic_side_effects, clippy::indexing_slicing)
)]

use crate::xmt::past_escape;
use cadmpeg_core::decode::View;

use crate::pointer;
use crate::records::node_type;
use crate::xmt::NonNullXmt;
use crate::xt::attribute::{attribute_record_end, tag_values_start};
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;

#[derive(Debug, Clone, Copy)]
pub(crate) struct FixedRecordFrame {
    xmt: NonNullXmt,
    shift: usize,
    end: usize,
}

impl FixedRecordFrame {
    #[must_use]
    pub(crate) fn xmt(self) -> NonNullXmt {
        self.xmt
    }

    #[must_use]
    pub(crate) fn shift(self) -> usize {
        self.shift
    }

    #[must_use]
    pub(crate) fn end(self) -> usize {
        self.end
    }
}

/// The offsets where the identity of the record at `pos` can start: after the
/// type tag, and after a `0xff` escape byte that follows the tag.
pub(crate) fn identity_starts(
    stream: &[u8],
    pos: usize,
    escaped_first: bool,
) -> impl Iterator<Item = usize> {
    let direct = pos.checked_add(2);
    let escaped = direct
        .and_then(|at| past_escape(stream, at))
        .filter(|at| Some(*at) != direct);
    if escaped_first {
        [escaped, direct]
    } else {
        [direct, escaped]
    }
    .into_iter()
    .flatten()
}

pub(crate) fn fixed_record_frames<'a>(
    layout: &'a dyn FixedLayout,
    stream: &'a [u8],
    pos: usize,
) -> impl Iterator<Item = FixedRecordFrame> + 'a {
    fixed_record_kind(layout, stream, pos)
        .into_iter()
        .flat_map(move |(kind, len)| {
            identity_starts(stream, pos, false).filter_map(move |identity_at| {
                fixed_record_frame(layout, stream, pos, (kind, len), identity_at)
            })
        })
}

fn fixed_record_kind(layout: &dyn FixedLayout, stream: &[u8], pos: usize) -> Option<(u16, usize)> {
    let &[0, tag] = stream.get(pos..pos.checked_add(2)?)? else {
        return None;
    };
    let kind = layout.kind(tag)?;
    Some((kind, layout.fixed_len(kind)?))
}

fn fixed_record_frame(
    layout: &dyn FixedLayout,
    stream: &[u8],
    pos: usize,
    (kind, len): (u16, usize),
    identity_at: usize,
) -> Option<FixedRecordFrame> {
    let (xmt, width) = read_xmt_width(stream, identity_at)?;
    let xmt = NonNullXmt::try_from(xmt).ok()?;
    let shift = identity_at
        .checked_add(width)?
        .checked_sub(pos.checked_add(4)?)?;
    let payload_shift = layout.payload_shift(stream, pos, kind, shift)?;
    let end = pos
        .checked_add(len)?
        .checked_add(shift)?
        .checked_add(payload_shift)?;
    stream.get(pos..end)?;
    Some(FixedRecordFrame { xmt, shift, end })
}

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

#[must_use]
pub(crate) fn first_schema_declaration(layout: &dyn FixedLayout, stream: &[u8]) -> Option<usize> {
    layout.find_schema_declaration(stream, 0).map(|(at, _)| at)
}

fn starts_known_record(layout: &dyn FixedLayout, stream: &[u8], at: usize) -> bool {
    stream.get(at) == Some(&0)
        && at
            .checked_add(1)
            .and_then(|tag| stream.get(tag))
            .is_some_and(|tag| {
                layout.kind(*tag).is_some()
                    || ATTRIBUTE_RECORDS.contains(tag)
                    || matches!(
                        *tag,
                        CHART | TERM | MEMBER_OF_FEATURE | RING_LINK | TAG_VALUES
                    )
            })
}

/// Return whether `end` is the stream boundary or a complete record start.
///
/// A complete fixed record, a `FEATURE` frame with a non-null owner, a
/// complete attribute-family record, a `CHART` header, and a type-141 record
/// of five non-null references each start a record (`parasolid.md` §4.1).
#[must_use]
pub(crate) fn fixed_record_boundary(layout: &dyn FixedLayout, stream: &[u8], end: usize) -> bool {
    if end == stream.len() {
        return true;
    }
    if stream.get(end) != Some(&0) {
        return false;
    }
    if layout.boundary_override(stream, end)
        || fixed_record_frames(layout, stream, end).next().is_some()
    {
        return true;
    }
    let Some(&tag) = end.checked_add(1).and_then(|at| stream.get(at)) else {
        return false;
    };
    match tag {
        FEATURE => feature_frame(stream, end),
        CHART => chart_header(stream, end),
        RING_LINK => {
            let Some(mut at) = end.checked_add(2) else {
                return false;
            };
            read_sequence_at::<5>(stream, &mut at)
                .is_some_and(|references| references.iter().all(|reference| *reference > 1))
        }
        TAG_VALUES => tag_values_start(stream, end),
        tag if ATTRIBUTE_RECORDS.contains(&tag) => attribute_record_end(stream, end).is_some(),
        _ => false,
    }
}

const FEATURE: u8 = node_type::GROUP.to_be_bytes()[1];

pub(crate) const MEMBER_OF_FEATURE: u8 = node_type::MEMBER_OF_GROUP.to_be_bytes()[1];

const CHART: u8 = node_type::CHART.to_be_bytes()[1];

const TERM: u8 = node_type::LIMIT.to_be_bytes()[1];

const RING_LINK: u8 = node_type::GEOMETRIC_OWNER.to_be_bytes()[1];

const TAG_VALUES: u8 = node_type::TAG_VALUES.to_be_bytes()[1];

pub(crate) const ATTRIBUTE_RECORDS: std::ops::RangeInclusive<u8> = 0x4f..=0x54;

fn chart_header(stream: &[u8], pos: usize) -> bool {
    let header = |at: usize| -> Option<()> {
        let count = View::u32_be_at(stream, at)?;
        (count > 0 && usize::try_from(count).ok()? < stream.len()).then_some(())?;
        let (xmt, _) = read_xmt(stream, at.checked_add(4)?)?;
        NonNullXmt::try_from(xmt).ok().map(|_| ())
    };
    identity_starts(stream, pos, false).any(|at| header(at).is_some())
}

fn feature_frame(stream: &[u8], pos: usize) -> bool {
    owned_frame::<4>(stream, pos, |at| {
        *at = at.checked_add(1)?;
        pointer::read_at(stream, at).map(|_| ())
    })
}

pub(crate) fn owned_frame<const N: usize>(
    stream: &[u8],
    pos: usize,
    tail: impl Fn(&mut usize) -> Option<()>,
) -> bool {
    let frame = |identity_at: usize| -> Option<()> {
        let (xmt, extra) = read_xmt(stream, identity_at)?;
        NonNullXmt::try_from(xmt).ok()?;
        let mut at = identity_at.checked_add(6)?.checked_add(extra)?;
        let references = read_sequence_at::<N>(stream, &mut at)?;
        NonNullXmt::try_from(*references.get(1)?).ok()?;
        tail(&mut at)?;
        stream.get(pos..at).map(|_| ())
    };
    identity_starts(stream, pos, false).any(|identity_at| frame(identity_at).is_some())
}

pub(crate) fn read_sequence_at<const N: usize>(stream: &[u8], at: &mut usize) -> Option<[u32; N]> {
    let mut references = [0; N];
    for reference in &mut references {
        *reference = pointer::read_at(stream, at)?;
    }
    Some(references)
}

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

#[must_use]
pub(crate) fn read_xmt_width(stream: &[u8], at: usize) -> Option<(u32, usize)> {
    let mut end = at;
    let value = pointer::read_at(stream, &mut end)?;
    Some((value, end.checked_sub(at)?))
}

#[cfg(test)]
mod tests {
    use super::{
        fixed_record_frames, read_sequence_at, skip_sequence_at, FixedLayout, FixedRecordFrame,
    };
    use crate::xmt::NonNullXmt;
    use crate::xt::layout::{ChartLayout, NurbsLayout};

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

    fn first_frame(bytes: &[u8], at: usize) -> Option<FixedRecordFrame> {
        fixed_record_frames(&OneKind, bytes, at).next()
    }

    #[test]
    fn a_fixed_record_reads_the_direct_then_the_escaped_identity() {
        let direct = [0, 5, 0, 3, 0, 0];
        let frame = first_frame(&direct, 0).unwrap();
        assert_eq!(frame.xmt(), NonNullXmt::try_from(3).unwrap());
        assert_eq!((frame.shift(), frame.end()), (0, 6));

        let escaped = [0, 5, 0xff, 0, 4, 0, 0];
        let frame = first_frame(&escaped, 0).unwrap();
        assert_eq!(frame.xmt(), NonNullXmt::try_from(4).unwrap());
        assert_eq!((frame.shift(), frame.end()), (1, 7));

        assert!(first_frame(&direct, 1).is_none());
        assert!(first_frame(&[0, 5, 0, 1, 0, 0], 0).is_none());
        assert!(first_frame(&direct[..5], 0).is_none());
    }
}
