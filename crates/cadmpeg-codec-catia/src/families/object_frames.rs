// SPDX-License-Identifier: Apache-2.0
//! Length-framed A8 and B5 records of an object stream
//! (`docs/formats/catia.md` §6.6 and §6.7).

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, View};

use super::a5a8::records::a8_child_run_start;

const WORD_LEAD: u8 = 0xb7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectFrame {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) object_id: u32,
    pub(crate) family: u8,
    pub(crate) class: u8,
    /// Bytes before the payload.
    header: u8,
}

pub(crate) fn object_frame_lead(byte: u8) -> bool {
    matches!(byte, 0xa8 | 0xb5 | WORD_LEAD)
}

impl ObjectFrame {
    pub(crate) fn at(bytes: &[u8], start: usize) -> Option<Self> {
        let class = *bytes.get(start + 2)?;
        let (family, header, length, id_at) = match (*bytes.get(start)?, *bytes.get(start + 1)?) {
            (0xb5, 0x03 | 0x13 | 0x83 | 0x93) => (0xb5, 8, usize::from(*bytes.get(start + 3)?), 4),
            (WORD_LEAD, 0x0b) => (0xb5, 10, usize::from(*bytes.get(start + 3)?), 4),
            (0xa8, 0x03 | 0x13 | 0x83 | 0x93) => (
                0xa8,
                11,
                index_from_u32(View::u32_le_at(bytes, start + 3)?),
                7,
            ),
            _ => return None,
        };
        let object_id = View::u32_le_at(bytes, start + id_at)?;
        let end = start
            .checked_add(usize::from(header))?
            .checked_add(length)?;
        (end <= bytes.len()).then_some(Self {
            start,
            end,
            object_id,
            family,
            class,
            header,
        })
    }

    pub(crate) fn payload_start(&self) -> usize {
        self.start + usize::from(self.header)
    }

    pub(crate) fn payload<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        bytes.get(self.payload_start()..self.end)
    }

    /// Whether both frames store one record. A record can have several header
    /// forms.
    fn stores_record_of(&self, other: &Self, bytes: &[u8]) -> bool {
        (self.object_id, self.family, self.class) == (other.object_id, other.family, other.class)
            && self.payload(bytes) == other.payload(bytes)
    }
}

/// Keeps the first frame of an id while each frame of that id stores the same
/// record. An id with two different records has `None`.
pub(in crate::families) fn insert_frame<S: BuildHasher>(
    frames: &mut HashMap<u32, Option<ObjectFrame>, S>,
    bytes: &[u8],
    frame: ObjectFrame,
) {
    let held = frames.entry(frame.object_id).or_insert(Some(frame));
    if held.is_some_and(|held| !held.stores_record_of(&frame, bytes)) {
        *held = None;
    }
}

pub(in crate::families) fn is_child_run(bytes: &[u8], start: usize, end: usize) -> bool {
    let Some(run) = bytes.get(..end) else {
        return false;
    };
    let mut at = start;
    while at < end {
        match ObjectFrame::at(run, at) {
            Some(frame) if frame.family == 0xb5 => at = frame.end,
            _ => return false,
        }
    }
    at == end
}

struct ObjectFrames<'a> {
    bytes: &'a [u8],
    position: usize,
    /// The position is the start of the bytes or the end of a frame.
    joined: bool,
    /// The unread part of the child run in the last A8 frame.
    children: Range<usize>,
}

impl Iterator for ObjectFrames<'_> {
    type Item = ObjectFrame;

    fn next(&mut self) -> Option<Self::Item> {
        if !self.children.is_empty() {
            let child = ObjectFrame::at(&self.bytes[..self.children.end], self.children.start)?;
            self.children.start = child.end;
            return Some(child);
        }
        let joined = std::mem::take(&mut self.joined)
            .then(|| ObjectFrame::at(self.bytes, after_coordinates(self.bytes, self.position)))
            .flatten();
        let frame = joined.or_else(|| next_frame(self.bytes, self.position))?;
        self.position = frame.end;
        self.joined = true;
        if frame.family == 0xa8 {
            if let Some(start) = a8_child_run_start(self.bytes, &frame) {
                self.children = start..frame.end;
            }
        }
        Some(frame)
    }
}

pub(in crate::families) fn object_stream_frames(
    bytes: &[u8],
) -> impl Iterator<Item = ObjectFrame> + '_ {
    ObjectFrames {
        bytes,
        position: 0,
        joined: true,
        children: 0..0,
    }
}

fn next_frame(bytes: &[u8], position: usize) -> Option<ObjectFrame> {
    let after_lead = position.checked_add(1)?;
    memchr::memchr3_iter(0x03, 0x13, 0x83, bytes.get(after_lead..)?)
        .find_map(|flag| ObjectFrame::at(bytes, position + flag))
}

fn after_coordinates(bytes: &[u8], mut position: usize) -> usize {
    while let Some(end) = position.checked_add(15).filter(|&end| {
        bytes.get(position..end).is_some_and(|row| {
            crate::wire::records::scan_vertex_record_ranges(row).eq(std::iter::once(0..15))
        })
    }) {
        position = end;
    }
    position
}

pub(in crate::families) fn object_stream_run_ranges(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut next = ObjectFrame::at(bytes, 0).or_else(|| next_frame(bytes, 0));
    while let Some(first) = next {
        let mut position = first.end;
        loop {
            position = after_coordinates(bytes, position);
            let Some(frame) = ObjectFrame::at(bytes, position) else {
                break;
            };
            position = frame.end;
        }
        ranges.push(first.start..position);
        next = next_frame(bytes, position);
    }
    ranges
}

#[cfg(test)]
mod tests;
