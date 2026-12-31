// SPDX-License-Identifier: Apache-2.0
//! Native `lo_array` frame and row retention.
//!
//! The loop-array body carries a native loop roster, but its joins to faces,
//! contours, and curve topology are not established. This module therefore
//! stops at exact frame and row boundaries and does not construct neutral
//! loops.
#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from as find;
use cadmpeg_core::decode::{bounded_len, View};

use crate::psb;

const LO_ARRAY_LABEL: &[u8] = b"lo_array\0";
const PROTOTYPE_FIELDS: [&[u8]; 8] = [
    b"lo_id",
    b"lo_type",
    b"lo_subtype",
    b"feat_id",
    b"attributes",
    b"direction",
    b"next_lo_ptr",
    b"object_data",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayoutMarker {
    /// The `f2` marker.
    F2,
    /// The `f3` marker.
    F3,
}

impl serde::Serialize for LayoutMarker {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(match self {
            Self::F2 => 0xf2,
            Self::F3 => 0xf3,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoopArrayFrame {
    pub(crate) offset: usize,
    /// Optional layout marker immediately after the label: `f2` or `f3`.
    /// Older frames omit this marker and begin directly with `f8`.
    pub(crate) variant: Option<LayoutMarker>,
    pub(crate) declared_count: u32,
    pub(crate) class_id: u32,
    pub(crate) prototype_end: usize,
    pub(crate) end: usize,
    /// The number of rows of a frame that holds more than it declares.
    pub(crate) overfull_rows: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoopArrayRecord {
    pub(crate) frame_offset: usize,
    pub(crate) lo_id: u32,
    pub(crate) lo_type: u32,
    pub(crate) lo_subtype: u32,
    pub(crate) feature_id: u32,
    pub(crate) attributes: u32,
    pub(crate) direction: u32,
    pub(crate) next_lo_ptr: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
    pub(crate) body_offset: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LoopArrayScan {
    pub(crate) frames: Vec<LoopArrayFrame>,
    pub(crate) records: Vec<LoopArrayRecord>,
}

fn find_named_field(data: &[u8], start: usize, end: usize, name: &[u8]) -> Option<usize> {
    let window = data.get(start..end)?;
    cadmpeg_core::bytes::find_iter(window, name)
        .find_map(|relative| {
            let prefix = relative.checked_sub(2)?;
            let nul_at = relative.checked_add(name.len())?;
            (window.get(prefix) == Some(&0xe0) && window.get(nul_at) == Some(&0)).then_some(prefix)
        })
        .and_then(|prefix| start.checked_add(prefix))
}

fn compact_at(data: &[u8], offset: usize, end: usize) -> Option<(u32, usize)> {
    let one_byte = offset.checked_add(1)?;
    crate::psb::compact_int(data, offset).filter(|&(_, next)| next == one_byte || next <= end)
}

fn prototype_close(data: &[u8], start: usize, end: usize, class_id: u32) -> Option<usize> {
    let close_end = end.checked_sub(4)?;
    for offset in start..=close_end {
        let ref_start = offset.checked_add(2)?;
        if data.get(offset..ref_start) != Some(&[0xf1, 0xf7]) {
            continue;
        }
        let Ok((reference, after_reference)) = psb::reference_id(data, ref_start) else {
            continue;
        };
        if reference == class_id && after_reference < end && data[after_reference] == 0xe3 {
            return after_reference.checked_add(1);
        }
    }
    None
}

fn named_prototype_end(data: &[u8], start: usize, end: usize, class_id: u32) -> Option<usize> {
    let close_end = prototype_close(data, start, end, class_id)?;
    let mut cursor = start;
    for field in PROTOTYPE_FIELDS {
        cursor = find_named_field(data, cursor, close_end, field)?
            .checked_add(field.len().checked_add(3)?)?;
    }
    Some(close_end)
}

#[derive(Debug, Clone, Copy)]
struct Prefix {
    lo_id: u32,
    lo_type: u32,
    lo_subtype: u32,
    feature_id: u32,
    attributes: u32,
    direction: u32,
    next_lo_ptr: u32,
    body_offset: usize,
}

fn row_prefix(data: &[u8], offset: usize, end: usize) -> Option<Prefix> {
    let (lo_id, cursor) = compact_at(data, offset, end)?;
    let (lo_type, cursor) = compact_at(data, cursor, end)?;
    let (lo_subtype, cursor) = compact_at(data, cursor, end)?;
    let (feature_id, cursor) = compact_at(data, cursor, end)?;
    let (attributes, cursor) = compact_at(data, cursor, end)?;
    let (direction, cursor) = compact_at(data, cursor, end)?;
    let (next_lo_ptr, body_offset) = compact_at(data, cursor, end)?;
    (body_offset <= end).then_some(Prefix {
        lo_id,
        lo_type,
        lo_subtype,
        feature_id,
        attributes,
        direction,
        next_lo_ptr,
        body_offset,
    })
}

fn row_end(data: &[u8], body_start: usize, end: usize) -> Option<usize> {
    let mut cursor = body_start;
    let mut depth = 0_usize;
    let opened = matches!(
        psb::token_at(data, body_start).map(|token| token.kind),
        Some(psb::TokenKind::CompoundOpen)
    );
    while cursor < end {
        let token = psb::token_at(data, cursor)?;
        match token.kind {
            psb::TokenKind::CompoundOpen => {
                depth = depth.checked_add(1)?;
            }
            psb::TokenKind::CompoundClose => {
                if !opened && depth == 0 {
                    return Some(cursor);
                }
                // The open of a row that starts with one is closed before the row ends.
                depth = depth.checked_sub(1).unwrap_or_default();
                if opened && depth == 0 {
                    let after = cursor.checked_add(1)?;
                    if after == end
                        || row_prefix(data, after, end).is_some_and(|next| {
                            matches!(
                                psb::token_at(data, next.body_offset).map(|t| t.kind),
                                Some(psb::TokenKind::CompoundOpen)
                            )
                        })
                    {
                        return Some(cursor);
                    }
                }
            }
            _ => {}
        }
        cursor = cursor.checked_add(std::num::NonZeroUsize::new(token.length)?.get())?;
    }
    None
}

fn parse_frame(data: &[u8], offset: usize) -> Option<(LoopArrayFrame, Vec<LoopArrayRecord>)> {
    let mut view = View::over_retained(data);
    view.seek(offset.checked_add(LO_ARRAY_LABEL.len())?)?;
    let variant = if psb::consume_if(&mut view, 0xf2)? {
        Some(LayoutMarker::F2)
    } else if psb::consume_if(&mut view, 0xf3)? {
        Some(LayoutMarker::F3)
    } else {
        None
    };
    let header = psb::raw_array_header(&mut view, psb::complete_compact, psb::reference)?;
    let (declared_count, class_id) = (header.count, header.class);
    (class_id != 0).then_some(())?;
    psb::expect(&mut view, &[0xe3])?;
    let header_end = view.position();
    let end = psb::first_label_in(data, &psb::GEOMETRY_ARRAY_LABELS, header_end, data.len());

    let prototype_end = named_prototype_end(data, header_end, end, class_id)?;
    let remaining = end.checked_sub(prototype_end)?;
    let Some(max_records) = bounded_len(u64::from(declared_count), 1, remaining) else {
        return Some((
            LoopArrayFrame {
                offset,
                variant,
                declared_count,
                class_id,
                prototype_end,
                end,
                overfull_rows: None,
            },
            Vec::new(),
        ));
    };
    let mut cursor = prototype_end;
    let mut records = Vec::new();
    while cursor < end && records.len() < max_records {
        let Some(prefix) = row_prefix(data, cursor, end) else {
            break;
        };
        let Some(close) = row_end(data, prefix.body_offset, end) else {
            break;
        };
        let body = data[prefix.body_offset..=close].to_vec();
        records.push(LoopArrayRecord {
            frame_offset: offset,
            lo_id: prefix.lo_id,
            lo_type: prefix.lo_type,
            lo_subtype: prefix.lo_subtype,
            feature_id: prefix.feature_id,
            attributes: prefix.attributes,
            direction: prefix.direction,
            next_lo_ptr: prefix.next_lo_ptr,
            body,
            offset: cursor,
            body_offset: prefix.body_offset,
        });
        let Some(next_cursor) = close.checked_add(1) else {
            break;
        };
        cursor = next_cursor;
    }
    let overfull_rows = (records.len() == max_records && row_prefix(data, cursor, end).is_some())
        .then(|| {
            let starts = std::iter::successors(Some(cursor), |&at| {
                let prefix = row_prefix(data, at, end)?;
                row_end(data, prefix.body_offset, end)?.checked_add(1)
            });
            (records.len()..).zip(starts).last().map(|(rows, _)| rows)
        })
        .flatten();
    if overfull_rows.is_some() {
        records.clear();
    }
    Some((
        LoopArrayFrame {
            offset,
            variant,
            declared_count,
            class_id,
            prototype_end,
            end,
            overfull_rows,
        },
        records,
    ))
}

pub(crate) fn scan(data: &[u8]) -> LoopArrayScan {
    let mut result = LoopArrayScan::default();
    let mut search = 0;
    while let Some(offset) = find(data, LO_ARRAY_LABEL, search) {
        let Some(next_search) = offset.checked_add(LO_ARRAY_LABEL.len()) else {
            break;
        };
        search = next_search;
        let Some((frame, records)) = parse_frame(data, offset) else {
            continue;
        };
        result.frames.push(frame);
        result.records.extend(records);
        search = search.max(result.frames.last().map_or(search, |frame| frame.end));
    }
    result.frames.as_mut_slice().sort_by_key(|left| left.offset);
    result
        .records
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    result
}

#[cfg(test)]
mod tests;
