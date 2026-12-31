// SPDX-License-Identifier: Apache-2.0
//! Per-object status payloads and their derived source extents.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::state_index::{OperationStateIndex, StateIndexToken};
use super::state_link::StateLinkCode;
use super::state_message::{OperationStateMessage, StateMessage};
use cadmpeg_core::CodecError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateStatusPayload<S, B> {
    Plain,
    Linked {
        link_code: StateLinkCode,
        object_index: StateIndexToken,
    },
    Diagnostic(StateMessage<S>),
    Opaque {
        raw: B,
    },
}

impl<S, B> StateStatusPayload<S, B> {
    /// The payload with its opaque bytes in another carrier.
    pub(crate) fn map_raw<C>(self, map: impl FnOnce(B) -> C) -> StateStatusPayload<S, C> {
        match self {
            Self::Plain => StateStatusPayload::Plain,
            Self::Linked {
                link_code,
                object_index,
            } => StateStatusPayload::Linked {
                link_code,
                object_index,
            },
            Self::Diagnostic(message) => StateStatusPayload::Diagnostic(message),
            Self::Opaque { raw } => StateStatusPayload::Opaque { raw: map(raw) },
        }
    }
}

impl<S: cadmpeg_core::printable::ImmutableText, B: AsRef<[u8]>> StateStatusPayload<S, B> {
    fn byte_len(&self) -> usize {
        match self {
            Self::Plain => 1,
            Self::Linked { object_index, .. } => [3_usize, usize::from(object_index.byte_len())]
                .into_iter()
                .sum(),
            Self::Diagnostic(message) => message.byte_len(),
            Self::Opaque { raw } => raw.as_ref().len(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StateStatus<S, B> {
    pub(crate) status_code: StateIndexToken,
    pub(crate) object_index: StateIndexToken,
    pub(crate) payload: StateStatusPayload<S, B>,
}

impl<S: cadmpeg_core::printable::ImmutableText, B: AsRef<[u8]>> StateStatus<S, B> {
    pub(crate) fn byte_len(&self) -> usize {
        [
            usize::from(self.status_code.byte_len()),
            usize::from(self.object_index.byte_len()),
            self.payload.byte_len(),
        ]
        .into_iter()
        .sum()
    }
}

impl StateStatus<&str, &[u8]> {
    pub(crate) fn into_owned(self) -> Result<StateStatus<String, Vec<u8>>, CodecError> {
        let payload = match self.payload {
            StateStatusPayload::Plain => StateStatusPayload::Plain,
            StateStatusPayload::Linked {
                link_code,
                object_index,
            } => StateStatusPayload::Linked {
                link_code,
                object_index,
            },
            StateStatusPayload::Diagnostic(message) => {
                StateStatusPayload::Diagnostic(message.into_owned()?)
            }
            StateStatusPayload::Opaque { raw } => StateStatusPayload::Opaque { raw: raw.to_vec() },
        };
        Ok(StateStatus {
            status_code: self.status_code,
            object_index: self.object_index,
            payload,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::om) struct OperationStateStatus<'a> {
    end_offset: usize,
    body: StateStatus<&'a str, &'a [u8]>,
}

impl<'a> OperationStateStatus<'a> {
    pub(super) fn end_offset(self) -> usize {
        self.end_offset
    }
    pub(super) fn body(self) -> StateStatus<&'a str, &'a [u8]> {
        self.body
    }
}

pub(super) fn operation_state_opaque_lane_end_at(
    lane_starts: &[usize],
    at: usize,
    end: usize,
) -> Option<usize> {
    let index = lane_starts.binary_search(&at).unwrap_or_else(|index| index);
    let lane_start = *lane_starts.get(index)?;
    let lane_end = lane_start.checked_add(2)?;
    (lane_end <= end).then_some(lane_end)
}

fn operation_state_opaque_payload_end(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    // resource-cap: MAX_OPAQUE_STATUS_BYTES = 1
    const MAX_OPAQUE_STATUS_BYTES: usize = 64 * 1024;
    let first = *bytes.get(at)?;
    if !matches!(first, 0x02 | 0x1e | 0xff) {
        return None;
    }
    if let Some(prefix_end) = at
        .checked_add(3)
        .filter(|stop| bytes.get(at..*stop) == Some(&[0x02, 0x01, 0x11]))
    {
        return Some(prefix_end);
    }
    let search_end = end.min(at.checked_add(MAX_OPAQUE_STATUS_BYTES)?);
    for cursor in at..search_end.checked_sub(1)? {
        if let Some(marker_end) = cursor
            .checked_add(2)
            .filter(|stop| bytes.get(cursor..*stop) == Some(&[0x02, 0x11]))
        {
            return Some(marker_end);
        }
    }
    None
}

fn operation_state_link_payload(
    bytes: &[u8],
    payload_at: usize,
    end: usize,
    base_offset: usize,
) -> Option<(StateStatusPayload<&str, &[u8]>, usize)> {
    let link_code = StateLinkCode::try_from(*bytes.get(payload_at)?).ok()?;
    if payload_at.checked_add(1).and_then(|i| bytes.get(i)) != Some(&0xff) {
        return None;
    }
    let linked_at = payload_at.checked_add(2)?;
    let linked = OperationStateIndex::read_at(bytes, linked_at, base_offset)?.token()?;
    let sentinel_at = linked_at.checked_add(linked.raw().len())?;
    if bytes.get(sentinel_at) != Some(&0xff) {
        return None;
    }
    let payload_end = sentinel_at.checked_add(1)?;
    (payload_end <= end).then_some((
        StateStatusPayload::Linked {
            link_code,
            object_index: linked,
        },
        payload_end,
    ))
}

pub(super) fn operation_state_status_row_at<'a>(
    bytes: &'a [u8],
    at: usize,
    end: usize,
    base_offset: usize,
    opaque_lane_starts: Option<&[usize]>,
) -> Option<OperationStateStatus<'a>> {
    let status_code = OperationStateIndex::read_at(bytes, at, base_offset)?.token()?;
    let object_at = at.checked_add(status_code.raw().len())?;
    let object_index = OperationStateIndex::read_at(bytes, object_at, base_offset)?.token()?;
    let payload_at = object_at.checked_add(object_index.raw().len())?;
    if payload_at >= end {
        return None;
    }
    let (payload, payload_end) = match bytes[payload_at] {
        0x3f => (StateStatusPayload::Plain, payload_at.checked_add(1)?),
        0x03 => {
            let message = OperationStateMessage::read(bytes, payload_at, base_offset)?;
            let payload_end = message.end_offset().checked_sub(base_offset)?;
            (StateStatusPayload::Diagnostic(message.body()), payload_end)
        }
        0x02 | 0x1e | 0xff => {
            let precomputed_end = opaque_lane_starts
                .and_then(|starts| operation_state_opaque_lane_end_at(starts, payload_at, end));
            let payload_end = precomputed_end
                .or_else(|| operation_state_opaque_payload_end(bytes, payload_at, end))?;
            (
                StateStatusPayload::Opaque {
                    raw: bytes.get(payload_at..payload_end)?,
                },
                payload_end,
            )
        }
        _ => operation_state_link_payload(bytes, payload_at, end, base_offset)?,
    };
    let end_offset = base_offset.checked_add(payload_end)?;
    base_offset.checked_add(at)?;
    (payload_end <= end).then_some(OperationStateStatus {
        end_offset,
        body: StateStatus {
            status_code,
            object_index,
            payload,
        },
    })
}
