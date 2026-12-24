// SPDX-License-Identifier: Apache-2.0
//! The layout of an ASM history stream and the index of its state headers.

use cadmpeg_asm::history::{delta_state_offsets, read_delta_state, DeltaStateHeader};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::nurbs::reader::take_tagged_int;
use cadmpeg_core::decode::u64_from_index;

use super::{AsmBulletinBoard, AsmDeltaState, AsmHistory, AsmHistoryRecord, AsmPreamble};

pub(crate) const PREAMBLE: &[u8] = b"\x0d\x0ehistory_stream";

/// The header-only index of one ASM history stream: its preamble and the
/// identity and chain links of each state, without bulletin boards, record
/// tables or bound transitions.
#[derive(Debug, Clone)]
pub(crate) struct HistoryHeaderIndex {
    history_offset: usize,
    preamble: Option<AsmPreamble>,
    states: Vec<DeltaStateHeader>,
}

impl HistoryHeaderIndex {
    /// Read the index of the history of `bytes` at or after
    /// `history_boundary`. The index rejects a stream on the same header and
    /// bulletin-board conditions as the full decode.
    pub(crate) fn read(bytes: &[u8], width: RefWidth, history_boundary: usize) -> Option<Self> {
        let framing = HistoryFraming::scan(bytes, history_boundary);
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

    /// The history of the BREP stream `stream` that this index describes.
    pub(crate) fn history(&self, stream: &str) -> AsmHistory {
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

/// Stream-level layout of one ASM history: its preamble and `delta_state` offsets.
pub(crate) struct HistoryFraming {
    preamble_offset: Option<usize>,
    pub(crate) delta_offsets: Vec<usize>,
}

impl HistoryFraming {
    /// The layout of the history of `bytes` at or after `history_boundary`.
    pub(crate) fn scan(bytes: &[u8], history_boundary: usize) -> Self {
        let start = if history_boundary > 0 {
            history_boundary - 1
        } else {
            0
        }
        .min(bytes.len());
        let tail = &bytes[start..];
        Self {
            preamble_offset: cadmpeg_core::bytes::find(tail, PREAMBLE).map(|offset| start + offset),
            delta_offsets: delta_state_offsets(tail)
                .into_iter()
                .map(|offset| start + offset)
                .collect(),
        }
    }

    pub(crate) fn partition_start(&self) -> Option<usize> {
        self.preamble_offset
            .or_else(|| self.delta_offsets.first().copied())
    }

    pub(crate) fn history_offset(&self) -> usize {
        self.preamble_offset.unwrap_or(0)
    }

    pub(crate) fn history_id(&self, stream: &str) -> String {
        history_record_id(self.history_offset(), stream)
    }

    pub(crate) fn preamble(&self, bytes: &[u8], width: RefWidth) -> Option<AsmPreamble> {
        let mut position = self.preamble_offset? + PREAMBLE.len();
        let stream_size = take_tagged_int(bytes, &mut position, 0x04, width)?;
        let duplicate = take_tagged_int(bytes, &mut position, 0x04, width)?;
        let zero = take_tagged_int(bytes, &mut position, 0x04, width)?;
        let history_entry_count = take_tagged_int(bytes, &mut position, 0x04, width)?;
        (stream_size == duplicate && zero == 0).then_some(AsmPreamble {
            stream_size,
            history_entry_count,
        })
    }
}

pub(crate) fn history_record_id(offset: usize, stream: &str) -> String {
    crate::ids::native_scoped_id(stream, "asm-history", format_args!("{offset:010}"))
}

pub(crate) fn delta_state_record_id(offset: usize, stream: &str) -> String {
    crate::ids::native_scoped_id(stream, "asm-delta-state", format_args!("{offset:010}"))
}

pub(crate) fn delta_state_from_header(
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
