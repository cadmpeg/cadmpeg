// SPDX-License-Identifier: Apache-2.0
//! State-block path selection and ordered status/message phases.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::state_message::{OperationStateMessage, StateMessage};
use super::state_slot_lane::StateSlotLane;
use super::state_status::{operation_state_opaque_lane_end_at, operation_state_status_row_at};
use super::state_table::{OperationStateStatusTable, StateTableEntry};
use cadmpeg_core::nonempty::NonEmpty;
use std::num::NonZeroUsize;

pub(super) struct OperationStateBlock<'a> {
    offset: usize,
    status_end_offset: usize,
    body: BlockBody<'a>,
}

enum BlockBody<'a> {
    Statuses {
        entries: NonEmpty<StateTableEntry<'a>>,
        messages: Vec<StateMessage<&'a str>>,
    },
    Messages(NonEmpty<StateMessage<&'a str>>),
}

impl<'a> OperationStateBlock<'a> {
    fn new(
        offset: usize,
        entries: Vec<StateTableEntry<'a>>,
        messages: Vec<StateMessage<&'a str>>,
    ) -> Option<Self> {
        let after_status = entries
            .iter()
            .try_fold(offset, |end, entry| end.checked_add(entry.byte_len()))?;
        messages.iter().try_fold(after_status, |end, message| {
            end.checked_add(message.byte_len())
        })?;
        let body = match NonEmpty::from_admitted_vec(entries) {
            Some(entries) => BlockBody::Statuses { entries, messages },
            None => BlockBody::Messages(NonEmpty::from_admitted_vec(messages)?),
        };
        Some(Self {
            offset,
            status_end_offset: after_status,
            body,
        })
    }
    pub(super) fn into_status_table(self) -> Option<OperationStateStatusTable<'a>> {
        match self.body {
            BlockBody::Statuses { entries, .. } => {
                OperationStateStatusTable::new(self.offset, entries)
            }
            BlockBody::Messages(_) => None,
        }
    }
    fn status_end_offset(&self) -> usize {
        self.status_end_offset
    }
    pub(super) fn into_messages(self) -> Option<Vec<OperationStateMessage<'a>>> {
        let offset = self.status_end_offset();
        match self.body {
            BlockBody::Statuses { messages, .. } => locate_messages(offset, messages),
            BlockBody::Messages(messages) => locate_messages(offset, messages),
        }
    }
    #[cfg(test)]
    fn offset(&self) -> usize {
        self.offset
    }
    #[cfg(test)]
    fn rows(&self) -> Vec<&super::state_status::StateStatus<&'a str, &'a [u8]>> {
        match &self.body {
            BlockBody::Statuses { entries, .. } => entries
                .iter()
                .filter_map(|entry| match entry {
                    StateTableEntry::Status(row) => Some(row),
                    StateTableEntry::Slots(_) => None,
                })
                .collect(),
            BlockBody::Messages(_) => Vec::new(),
        }
    }
    #[cfg(test)]
    fn messages(&self) -> Vec<&StateMessage<&'a str>> {
        match &self.body {
            BlockBody::Statuses { messages, .. } => messages.iter().collect(),
            BlockBody::Messages(messages) => messages.iter().collect(),
        }
    }
}

fn locate_messages<'a>(
    mut offset: usize,
    messages: impl IntoIterator<Item = StateMessage<&'a str>>,
) -> Option<Vec<OperationStateMessage<'a>>> {
    let mut located = Vec::new();
    for body in messages {
        let message = OperationStateMessage::new(offset, body)?;
        offset = message.end_offset();
        located.push(message);
    }
    Some(located)
}

fn operation_state_status_end_at(
    bytes: &[u8],
    at: usize,
    end: usize,
    base_offset: usize,
    opaque_lane_starts: Option<&[usize]>,
) -> Option<usize> {
    if at.checked_add(3).and_then(|stop| bytes.get(at..stop)) == Some(&[0x02, 0x01, 0x11]) {
        let precomputed_end = opaque_lane_starts
            .and_then(|starts| operation_state_opaque_lane_end_at(starts, at, end));
        precomputed_end.or_else(|| StateSlotLane::end_at(bytes, at, end))
    } else {
        operation_state_status_row_at(bytes, at, end, base_offset, opaque_lane_starts)
            .and_then(|row| row.end_offset().checked_sub(base_offset))
    }
}

#[derive(Clone, Copy)]
struct OperationStatePath {
    length: NonZeroUsize,
    end: usize,
}

fn operation_state_path_at(
    paths: &[(usize, OperationStatePath)],
    at: usize,
) -> Option<OperationStatePath> {
    paths
        .binary_search_by(|(offset, _)| offset.cmp(&at).reverse())
        .ok()
        .map(|index| paths[index].1)
}

pub(super) fn operation_state_block_before_boundary(
    bytes: &[u8],
    start: usize,
    end: usize,
    base_offset: usize,
) -> Option<OperationStateBlock<'_>> {
    // resource-cap: MAX_STATE_BLOCK_TAIL_BYTES = 1
    const MAX_STATE_BLOCK_TAIL_BYTES: usize = 64 * 1024;

    if start >= end || end > bytes.len() {
        return None;
    }

    let mut opaque_lane_starts = Vec::new();
    let last_pair = end.checked_sub(1)?;
    for at in start..last_pair {
        if at.checked_add(2).and_then(|stop| bytes.get(at..stop)) == Some(&[0x02, 0x11]) {
            opaque_lane_starts.push(at);
        }
    }

    let mut status_paths = Vec::new();
    let mut message_paths = Vec::new();
    for at in (start..end).rev() {
        if let Some(message) = OperationStateMessage::read(bytes, at, base_offset) {
            if let Some(next) = message.end_offset().checked_sub(base_offset) {
                if next > at && next <= end {
                    let continuation = (next < end)
                        .then(|| operation_state_path_at(&message_paths, next))
                        .flatten();
                    let length = continuation
                        .map_or(Some(NonZeroUsize::MIN), |path| path.length.checked_add(1));
                    let length = length?;
                    let path_end = continuation.map_or(next, |path| path.end);
                    message_paths.push((
                        at,
                        OperationStatePath {
                            length,
                            end: path_end,
                        },
                    ));
                }
            }
        }

        let status_path =
            operation_state_status_end_at(bytes, at, end, base_offset, Some(&opaque_lane_starts))
                .filter(|next| *next > at && *next <= end)
                .and_then(|next| {
                    let continuation = (next < end)
                        .then(|| operation_state_path_at(&status_paths, next))
                        .flatten();
                    let length = continuation
                        .map_or(Some(NonZeroUsize::MIN), |path| path.length.checked_add(1))?;
                    Some(OperationStatePath {
                        length,
                        end: continuation.map_or(next, |path| path.end),
                    })
                });
        let message_path = operation_state_path_at(&message_paths, at);
        let best_path = status_path
            .filter(|status| message_path.is_none_or(|message| status.length >= message.length))
            .or(message_path);
        if let Some(path) = best_path {
            status_paths.push((at, path));
        }
    }

    let has_exact_boundary_path = status_paths.iter().any(|(_, path)| path.end == end);
    let selected = status_paths
        .iter()
        .filter(|(at, path)| {
            if has_exact_boundary_path {
                path.end == end
            } else {
                path.end >= *at
                    && end
                        .checked_sub(path.end)
                        .is_some_and(|tail| tail <= MAX_STATE_BLOCK_TAIL_BYTES)
            }
        })
        .max_by_key(|(at, path)| (path.length, std::cmp::Reverse(*at)))
        .map(|(at, path)| (*at, *path));
    let (offset, path) = selected?;
    let path_end = path.end;
    let mut entries = Vec::new();
    let mut messages = Vec::new();
    let mut at = offset;
    while at < path_end {
        let status_candidate =
            operation_state_status_end_at(bytes, at, end, base_offset, Some(&opaque_lane_starts))
                .filter(|next| {
                    *next > at
                        && *next <= path_end
                        && (*next == path_end
                            || (*next < end
                                && operation_state_path_at(&status_paths, *next)
                                    .is_some_and(|path| path.end == path_end)))
                })
                .and_then(|next| {
                    let length = if next == path_end {
                        NonZeroUsize::MIN
                    } else {
                        operation_state_path_at(&status_paths, next)?
                            .length
                            .checked_add(1)?
                    };
                    Some((next, length))
                });
        let message_candidate = operation_state_path_at(&message_paths, at)
            .filter(|path| path.end == path_end)
            .and_then(|path| {
                OperationStateMessage::read(bytes, at, base_offset)
                    .map(|message| (message, path.length))
            });

        if let Some((next, _)) = status_candidate.filter(|(_, length)| {
            message_candidate
                .as_ref()
                .is_none_or(|(_, message_length)| length >= message_length)
        }) {
            if at.checked_add(3).and_then(|stop| bytes.get(at..stop)) == Some(&[0x02, 0x01, 0x11]) {
                let lane = StateSlotLane::read(bytes, at, end, base_offset)?;
                let lane_end = lane.end_offset().checked_sub(base_offset)?;
                if lane_end != next {
                    return None;
                }
                entries.push(StateTableEntry::Slots(lane.into_slots()));
                at = next;
            } else {
                let row = operation_state_status_row_at(
                    bytes,
                    at,
                    end,
                    base_offset,
                    Some(&opaque_lane_starts),
                )?;
                let row_end = row.end_offset().checked_sub(base_offset)?;
                if row_end != next {
                    return None;
                }
                entries.push(StateTableEntry::Status(row.body()));
                at = next;
            }
        } else {
            let (message, _) = message_candidate?;
            let next = message.end_offset().checked_sub(base_offset)?;
            if next <= at || next > path_end {
                return None;
            }
            messages.push(message.body());
            at = next;
            break;
        }
    }
    while at < path_end {
        let message = OperationStateMessage::read(bytes, at, base_offset)?;
        let next = message.end_offset().checked_sub(base_offset)?;
        if next <= at || next > path_end {
            return None;
        }
        messages.push(message.body());
        at = next;
    }
    let offset = base_offset.checked_add(offset)?;
    OperationStateBlock::new(offset, entries, messages)
}

#[cfg(test)]
mod tests {
    use super::operation_state_block_before_boundary;
    use cadmpeg_test_support::bytes::push_fields;

    #[test]
    fn operation_state_block_keeps_a_large_opaque_prefix_sparse() {
        const OPAQUE_PREFIX_BYTES: usize = 128 * 1024;
        let mut bytes = vec![0xf0; OPAQUE_PREFIX_BYTES];
        let status_start = bytes.len();
        push_fields(&mut bytes, "41 83 20 3f 44 83 21 4b ff 83 22 ff");
        let boundary = bytes.len();

        let block = operation_state_block_before_boundary(&bytes, 0, boundary, 500)
            .expect("status chain after large opaque prefix");
        assert_eq!(block.offset(), 500 + status_start);
        assert_eq!(block.rows().len(), 2);
        assert!(block.messages().is_empty());
        assert_eq!(block.status_end_offset(), 500 + boundary);
    }
}
