// SPDX-License-Identifier: Apache-2.0
//! The layout of an ASM history stream and the index of its state headers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::history::{delta_state_offsets, read_delta_state, DeltaStateHeader};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::nurbs::reader::take_tagged_int;
use cadmpeg_core::decode::u64_from_index;

use super::fast_map::FastMap;
use super::{AsmBulletinBoard, AsmDeltaState, AsmHistory, AsmHistoryRecord, AsmPreamble};

pub const PREAMBLE: &[u8] = b"\x0d\x0ehistory_stream";

/// Independent cache key for [`HistoryHeaderIndex`] discovery, preserving
/// boundary `0` vs. `history_boundary` independence from `RawSabArchive`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HistoryHeaderKey {
    pub stream: String,
    pub width: RefWidth,
    pub boundary: usize,
}

/// Independent cache of discovered [`HistoryHeaderIndex`] outcomes keyed by
/// `(stream, width, boundary)`. Stores `Option<HistoryHeaderIndex>` so
/// failed boundary scans do not mask or poison another boundary or archive
/// build.
#[derive(Debug, Default)]
pub struct HistoryHeaderCache {
    entries: FastMap<HistoryHeaderKey, Option<HistoryHeaderIndex>>,
}

impl HistoryHeaderCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Look up or discover the header index for `key`, optionally slicing
    /// markers from a caller-provided full-stream `full_scan` (scanned at
    /// boundary `0`) so one physical marker scan serves multiple boundaries
    /// while preserving their independent failure semantics.
    pub fn get_or_read(
        &mut self,
        key: HistoryHeaderKey,
        bytes: &[u8],
        full_scan: Option<&HistoryFraming>,
    ) -> Option<&HistoryHeaderIndex> {
        let width = key.width;
        let boundary = key.boundary;
        self.entries
            .entry(key)
            .or_insert_with(|| match full_scan {
                Some(scan) => {
                    let sliced = scan.slice_for_boundary(bytes, boundary);
                    HistoryHeaderIndex::read_from_framing(bytes, width, &sliced)
                }
                None => HistoryHeaderIndex::read(bytes, width, boundary),
            })
            .as_ref()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryHeaderIndex {
    history_offset: usize,
    preamble: Option<AsmPreamble>,
    states: Vec<DeltaStateHeader>,
}

impl HistoryHeaderIndex {
    pub fn read(bytes: &[u8], width: RefWidth, history_boundary: usize) -> Option<Self> {
        let framing = HistoryFraming::scan(bytes, width, history_boundary);
        Self::read_from_framing(bytes, width, &framing)
    }

    /// Parse state headers from an already-scanned [`HistoryFraming`].
    pub fn read_from_framing(
        bytes: &[u8],
        width: RefWidth,
        framing: &HistoryFraming,
    ) -> Option<Self> {
        let mut states = Vec::new();
        for &offset in &framing.delta_offsets {
            let state = read_delta_state(bytes, offset, width, |_| {}).ok()?;
            states.extend(state.map(|(header, _)| header));
        }
        (!states.is_empty()).then(|| Self {
            history_offset: framing.history_offset(),
            preamble: framing.preamble(bytes, width),
            states,
        })
    }

    #[must_use]
    pub fn history_offset(&self) -> usize {
        self.history_offset
    }

    #[must_use]
    pub fn preamble(&self) -> Option<AsmPreamble> {
        self.preamble
    }

    #[must_use]
    pub fn states(&self) -> &[DeltaStateHeader] {
        &self.states
    }

    #[must_use]
    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    #[must_use]
    pub fn resident_bytes(&self) -> u64 {
        [
            u64_from_index(std::mem::size_of::<Self>()),
            u64_from_index(std::mem::size_of_val(self.states.as_slice())),
        ]
        .into_iter()
        .sum()
    }

    pub fn history(&self, stream: &str) -> AsmHistory {
        let history_id = history_record_id(self.history_offset, stream);
        let states = self
            .states
            .iter()
            .map(|header| {
                delta_state_from_header(
                    *header,
                    delta_state_record_id(header.offset, stream),
                    &history_id,
                    Vec::new(),
                    Vec::new(),
                )
            })
            .collect();
        AsmHistory::new(
            history_id,
            u64_from_index(self.history_offset),
            self.preamble,
            false,
            states,
        )
    }
}

#[derive(Debug, Clone)]
pub struct HistoryFraming {
    width: RefWidth,
    history_boundary: usize,
    preamble_offset: Option<usize>,
    pub delta_offsets: Vec<usize>,
}

impl HistoryFraming {
    pub fn scan(bytes: &[u8], width: RefWidth, history_boundary: usize) -> Self {
        let start = history_boundary
            .checked_sub(1)
            .map_or(0, |at| at.min(bytes.len()));
        let tail = &bytes[start..];
        let preamble_offset =
            cadmpeg_core::bytes::find(tail, PREAMBLE).and_then(|offset| start.checked_add(offset));
        let delta_offsets = delta_state_offsets(tail, width)
            .into_iter()
            .filter_map(|offset| start.checked_add(offset))
            .collect();
        Self {
            width,
            history_boundary,
            preamble_offset,
            delta_offsets,
        }
    }

    /// Derive the framing for `history_boundary` from a full-stream scan
    /// (boundary `0`), avoiding a second scan of `delta_state` markers while
    /// matching [`Self::scan`] bit-for-bit.
    #[must_use]
    pub fn slice_for_boundary(&self, bytes: &[u8], history_boundary: usize) -> Self {
        let start = history_boundary
            .checked_sub(1)
            .map_or(0, |at| at.min(bytes.len()));
        let preamble_offset = match self.preamble_offset {
            Some(offset) if offset >= start => Some(offset),
            None => None,
            Some(_) => cadmpeg_core::bytes::find(&bytes[start..], PREAMBLE)
                .and_then(|offset| start.checked_add(offset)),
        };
        let first = self.delta_offsets.partition_point(|&offset| offset < start);
        Self {
            width: self.width,
            history_boundary,
            preamble_offset,
            delta_offsets: self.delta_offsets[first..].to_vec(),
        }
    }

    /// The reference width that the stream was scanned with.
    #[must_use]
    pub fn width(&self) -> RefWidth {
        self.width
    }

    /// The history boundary that the stream was scanned from.
    #[must_use]
    pub fn history_boundary(&self) -> usize {
        self.history_boundary
    }

    pub fn partition_start(&self) -> Option<usize> {
        self.preamble_offset
            .or_else(|| self.delta_offsets.first().copied())
    }

    pub fn history_offset(&self) -> usize {
        self.preamble_offset.unwrap_or(0)
    }

    pub fn history_id(&self, stream: &str) -> String {
        history_record_id(self.history_offset(), stream)
    }

    pub fn preamble(&self, bytes: &[u8], width: RefWidth) -> Option<AsmPreamble> {
        let mut position = self.preamble_offset?.checked_add(PREAMBLE.len())?;
        let stream_size = take_tagged_int(bytes, &mut position, 0x04, width)?;
        let duplicate = take_tagged_int(bytes, &mut position, 0x04, width)?;
        let zero = take_tagged_int(bytes, &mut position, 0x04, width)?;
        let history_entry_count = take_tagged_int(bytes, &mut position, 0x04, width)?;
        (duplicate >= stream_size && zero == 0).then_some(AsmPreamble {
            stream_size,
            larger_duplicate: (duplicate > stream_size).then_some(duplicate),
            history_entry_count,
        })
    }
}

pub fn history_record_id(offset: usize, stream: &str) -> String {
    crate::ids::native_scoped_id(stream, "asm-history", format_args!("{offset:010}"))
}

pub fn delta_state_record_id(offset: usize, stream: &str) -> String {
    crate::ids::native_scoped_id(stream, "asm-delta-state", format_args!("{offset:010}"))
}

pub fn delta_state_from_header(
    header: DeltaStateHeader,
    id: String,
    history_id: &str,
    bulletin_boards: Vec<AsmBulletinBoard>,
    records: Vec<AsmHistoryRecord>,
) -> AsmDeltaState {
    AsmDeltaState {
        id,
        parent: history_id.to_owned(),
        byte_offset: u64_from_index(header.offset),
        state_id: header.state_id,
        version_flag: header.version_flag,
        state_flag: header.state_flag,
        previous_ref: header.previous_ref(),
        next_ref: header.next_ref(),
        node_index: header.node_index,
        partner_ref: (header.partner >= 0).then_some(header.partner),
        owner_ref: header.owner_ref,
        bulletin_boards,
        records,
        transition: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_asm::history::{ArchiveKey, ArchiveOutcome, RawSabArchive};
    use cadmpeg_asm::test_support::carrier::{
        put_fields, put_header, put_int, put_name, put_plain, put_state, REF,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn a_preamble_with_a_larger_repeated_stream_size_is_read() {
        let width = RefWidth::Four;
        let read = |words: [i64; 4]| {
            let mut bytes = PREAMBLE.to_vec();
            for word in words {
                put_int(&mut bytes, width, 0x04, word);
            }
            HistoryFraming::scan(&bytes, width, 0)
                .preamble(&bytes, width)
                .map(|preamble| (preamble.words(), preamble.larger_duplicate))
        };
        assert_eq!(read([5, 5, 0, 3]), Some(([5, 5, 0, 3], None)));
        assert_eq!(read([5, 7, 0, 3]), Some(([5, 7, 0, 3], Some(7))));
        assert_eq!(read([5, 4, 0, 3]), None);
    }

    #[test]
    fn preamble_bytes_inside_a_string_do_not_restart_mid_string() {
        let width = RefWidth::Eight;
        let mut bytes = Vec::new();
        put_header(&mut bytes, width);
        bytes[39] |= 1;
        put_plain(&mut bytes, width, "asmheader", &[]);
        // An unlexable byte precedes a string payload that contains both
        // PREAMBLE and a valid-looking delta_state record.
        bytes.push(0xff);
        let mut payload = PREAMBLE.to_vec();
        payload.push(0x11);
        put_state(&mut payload, width, (99, -1, -1, 0), &[(-1, 1)]);
        put_name(&mut bytes, "string-attrib");
        put_int(&mut bytes, width, REF, -1);
        bytes.push(0x07);
        bytes.push(u8::try_from(payload.len()).unwrap());
        bytes.extend_from_slice(&payload);
        bytes.push(0x11);

        let framing = HistoryFraming::scan(&bytes, width, 0);
        assert!(
            framing.delta_offsets.is_empty(),
            "must not restart scanning mid-string at raw PREAMBLE bytes: {:?}",
            framing.delta_offsets
        );
    }

    #[test]
    fn header_cache_preserves_boundary_zero_vs_history_boundary_and_archive_independence() {
        let width = RefWidth::Eight;
        // Stream A: solved prefix embeds a raw `\x11\x0d\x0bdelta_state` with invalid header bytes
        // inside a string token, followed by a valid history partition at `boundary`.
        let mut stream_a = Vec::new();
        put_header(&mut stream_a, width);
        stream_a[39] |= 1;
        put_plain(&mut stream_a, width, "asmheader", &[]);
        put_name(&mut stream_a, "string-attrib");
        put_int(&mut stream_a, width, REF, -1);
        let evil = b"\x11\x0d\x0bdelta_state\xff\xff";
        stream_a.push(0x07);
        stream_a.push(u8::try_from(evil.len()).unwrap());
        stream_a.extend_from_slice(evil);
        stream_a.push(0x11);
        let boundary = stream_a.len();
        put_name(&mut stream_a, "Begin-of-ASM-History-Data");
        stream_a.push(0x11);
        put_state(&mut stream_a, width, (2, -1, -1, 0), &[(-1, 1)]);
        put_name(&mut stream_a, "End-of-ASM-data");
        stream_a.push(0x11);

        let full_scan = HistoryFraming::scan(&stream_a, width, 0);
        let mut cache = HistoryHeaderCache::new();
        let key_zero = HistoryHeaderKey {
            stream: "s".to_owned(),
            width,
            boundary: 0,
        };
        let key_bound = HistoryHeaderKey {
            stream: "s".to_owned(),
            width,
            boundary,
        };
        // Both boundaries ignore the marker inside the string token and find the
        // one real state; their cache keys stay distinct.
        let found_zero = cache
            .get_or_read(key_zero.clone(), &stream_a, Some(&full_scan))
            .expect("header index at boundary 0 skips string payload")
            .clone();
        let found = cache
            .get_or_read(key_bound.clone(), &stream_a, Some(&full_scan))
            .expect("header index at history_boundary succeeds");
        assert_eq!(found_zero.state_count(), 1);
        assert_eq!(found.state_count(), 1);
        assert_eq!(found_zero, *found);
        assert_eq!(
            found,
            &HistoryHeaderIndex::read(&stream_a, width, boundary).unwrap()
        );
        assert_eq!(
            HistoryHeaderIndex::read(&stream_a, width, 0).as_ref(),
            Some(found)
        );
        assert_eq!(cache.len(), 2);

        // Stream B: valid delta_state headers with an invalid (unterminated) archived record:
        // header scan succeeds while RawSabArchive::build rejects it!
        let mut stream_b = Vec::new();
        put_header(&mut stream_b, width);
        put_plain(&mut stream_b, width, "asmheader", &[]);
        put_plain(&mut stream_b, width, "point", &[(REF, -1)]);
        put_name(&mut stream_b, "Begin-of-ASM-History-Data");
        stream_b.push(0x11);
        put_state(&mut stream_b, width, (2, -1, -1, 0), &[(2, 1)]);
        put_fields(&mut stream_b, width, "point", &[(REF, -1)]);

        assert!(HistoryHeaderIndex::read(&stream_b, width, 0).is_some());
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&stream_b, &arena, &DecodePolicy::service()).unwrap();
        let outcome = RawSabArchive::build(&ctx, ArchiveKey::new(7), &stream_b, width).unwrap();
        assert!(matches!(outcome, ArchiveOutcome::Rejected { .. }));
    }
}
