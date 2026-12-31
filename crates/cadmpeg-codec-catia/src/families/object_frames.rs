// SPDX-License-Identifier: Apache-2.0
//! Length-framed A8 and B5 records of an object stream
//! (`docs/formats/catia.md` §6.6 and §6.7).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::ops::Range;

use super::a5a8::records::a8_child_run_start;
use crate::wire::records::{ConsolidatedFamily, ConsolidatedFrameWidth, FrameHeader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectFrame {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) object_id: u32,
    pub(crate) family: u8,
    pub(crate) class: u8,
    payload_start: usize,
}

pub(crate) fn object_frame_lead(byte: u8) -> bool {
    matches!(byte, 0xa8 | 0xaa | 0xb5 | 0xb7)
}

impl ObjectFrame {
    pub(crate) fn at(bytes: &[u8], start: usize) -> Option<Self> {
        let header = FrameHeader::read(bytes.get(start..)?, true)?;
        if header.token.width() != ConsolidatedFrameWidth::Four {
            return None;
        }
        let family = match header.family {
            ConsolidatedFamily::A => 0xa8,
            ConsolidatedFamily::B => 0xb5,
        };
        let payload_start = start.checked_add(header.payload_at)?;
        let end = payload_start.checked_add(header.payload_len)?;
        (end <= bytes.len()).then_some(Self {
            start,
            end,
            object_id: header.token.value(),
            family,
            class: header.class,
            payload_start,
        })
    }

    pub(crate) fn payload_start(&self) -> usize {
        self.payload_start
    }

    pub(crate) fn payload<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        bytes.get(self.payload_start()..self.end)
    }

    fn stores_record_of(&self, other: &Self, bytes: &[u8]) -> bool {
        (self.object_id, self.family, self.class) == (other.object_id, other.family, other.class)
            && self.payload(bytes) == other.payload(bytes)
    }
}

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
    joined: bool,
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
        let (_, next) = next_after(self.bytes, self.position, std::mem::take(&mut self.joined));
        let (frame, _) = next?;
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

fn next_after(
    bytes: &[u8],
    position: usize,
    try_join: bool,
) -> (usize, Option<(ObjectFrame, bool)>) {
    let at = if try_join {
        after_coordinates(bytes, position)
    } else {
        position
    };
    if try_join {
        if let Some(frame) = ObjectFrame::at(bytes, at) {
            return (at, Some((frame, true)));
        }
    }
    (at, next_frame(bytes, at).map(|frame| (frame, false)))
}

fn next_frame(bytes: &[u8], position: usize) -> Option<ObjectFrame> {
    bytes
        .get(position..)?
        .iter()
        .enumerate()
        .filter(|(_, byte)| object_frame_lead(**byte))
        .find_map(|(offset, _)| {
            position
                .checked_add(offset)
                .and_then(|at| ObjectFrame::at(bytes, at))
        })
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
    let (_, mut next) = next_after(bytes, 0, true);
    while let Some((first, _)) = next {
        let mut position = first.end;
        next = loop {
            let (after, found) = next_after(bytes, position, true);
            position = after;
            match found {
                Some((frame, true)) => position = frame.end,
                other => break other,
            }
        };
        ranges.push(first.start..position);
    }
    ranges
}

#[cfg(test)]
mod tests;
