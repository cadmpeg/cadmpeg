// SPDX-License-Identifier: Apache-2.0
//! Admission of native cache ranges and ZIP directory ownership.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{
    bounded_len, index_from_u32, u64_from_index, DecodeContext, ResourceDimension, ResourceLimit,
    View,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::layout::zip_central_header as central;
use crate::layout::zip_eocd_header as eocd;
use crate::layout::{footer_padding_body as footer, named_padding_header as named};

use super::{
    block_hdr, cache_hdr, nibble_swap_name, outer_hdr, read_block_frame, Block, CacheCell,
    DirectoryEntry, MARKER, NATIVE_DIRECTORY_PART, SECTION_HOLDS,
};

pub(super) struct LayoutState<'a> {
    pub(super) blocks: &'a mut Vec<Block>,
    pub(super) unreadable: &'a mut Vec<UnreadableFrame>,
    pub(super) cells: &'a mut Vec<CacheCell>,
    pub(super) directory: &'a mut Vec<DirectoryEntry>,
    pub(super) given_up: &'a mut Vec<GivenUpPart>,
}

fn directory_part(bytes: &[u8], offset: usize) -> Part<'_> {
    Part::at(
        "sldprt",
        NATIVE_DIRECTORY_PART,
        u64_from_index(offset),
        bytes.get(offset..).unwrap_or_default(),
        SECTION_HOLDS,
    )
    .digest_only()
}

fn malformed() -> CodecError {
    CodecError::malformed("native ZIP directory or anchored cache-cell geometry is inconsistent")
}

fn block_end(bytes: &[u8], block: &Block) -> Option<usize> {
    read_block_frame(bytes, block.offset).map(|(_, _, end)| end)
}

pub(crate) struct Envelope {
    pub(crate) start: usize,
    pub(crate) root: usize,
    pub(crate) padding_bytes: usize,
    pub(crate) members: BTreeSet<usize>,
    pub(crate) entries: Vec<DirectoryEntry>,
    oversized_declared: Option<u64>,
}

impl Envelope {
    /// Whether a member declares more bytes than one expansion can have.
    pub(super) fn is_oversized(&self) -> bool {
        self.oversized_declared.is_some()
    }
}

/// A local frame whose payload failed DEFLATE, size or CRC validation: its
/// offset and the end of its payload.
pub(crate) type UnreadableFrame = (usize, usize);

pub(crate) type OversizedFrame = (usize, usize, u64);

fn local_member(
    bytes: &[u8],
    local: usize,
    blocks: &[Block],
    unreadable: &[UnreadableFrame],
    oversized: &[OversizedFrame],
) -> Option<(usize, Option<String>, Option<u64>)> {
    if let Some(block) = blocks.iter().find(|block| block.offset == local) {
        return Some((
            block_end(bytes, block)?,
            block.section.name().map(str::to_owned),
            None,
        ));
    }
    if let Some(&(_, end)) = unreadable.iter().find(|(offset, _)| *offset == local) {
        let (_, start, _) = read_block_frame(bytes, local)?;
        return Some((
            end,
            nibble_swap_name(bytes.get(local.checked_add(block_hdr::LEN)?..start)?),
            None,
        ));
    }
    let &(_, end, declared) = oversized.iter().find(|(offset, _, _)| *offset == local)?;
    let (_, start, _) = read_block_frame(bytes, local)?;
    Some((
        end,
        nibble_swap_name(bytes.get(local.checked_add(block_hdr::LEN)?..start)?),
        Some(declared),
    ))
}

fn central_end(
    bytes: &[u8],
    at: usize,
    (blocks, unreadable, oversized): (&[Block], &[UnreadableFrame], &[OversizedFrame]),
    seen: &mut BTreeSet<usize>,
    local_limit: usize,
) -> Option<(usize, Option<u64>)> {
    bytes.get(at..at.checked_add(central::LEN)?)?;
    let version_needed = at.checked_add(central::VERSION_NEEDED)?;
    let marker_end = version_needed.checked_add(MARKER.len())?;
    if bytes.get(version_needed..marker_end) != Some(MARKER.as_slice()) {
        return None;
    }
    let name_len = usize::from(View::u16_le_at(bytes, at.checked_add(central::NAME_LEN)?)?);
    let extra = usize::from(View::u16_le_at(bytes, at.checked_add(central::EXTRA_LEN)?)?);
    let comment = usize::from(View::u16_le_at(
        bytes,
        at.checked_add(central::COMMENT_LEN)?,
    )?);
    let relative = index_from_u32(View::u32_le_at(
        bytes,
        at.checked_add(central::LOCAL_OFFSET)?,
    )?);
    let local = relative.checked_add(outer_hdr::LEN)?.checked_add(4)?;
    let (member_end, member_name, member_oversized) =
        local_member(bytes, local, blocks, unreadable, oversized)?;
    if local >= local_limit || member_end > local_limit {
        return None;
    }
    if !seen.insert(local)
        || extra != 0
        || comment != 0
        || View::u16_le_at(bytes, at.checked_add(central::DISK_START)?) != Some(0)
    {
        return None;
    }
    let name_start = at.checked_add(central::LEN)?;
    let end = name_start.checked_add(name_len)?;
    let name = nibble_swap_name(bytes.get(name_start..end)?)?;
    let header_end = at.checked_add(central::EXTRA_LEN)?.checked_add(2)?;
    let local_header_end = local.checked_add(block_hdr::LEN)?;
    let local_name_end = local_header_end.checked_add(name_len)?;
    if member_name.as_deref() != Some(name.as_str())
        || bytes.get(version_needed..header_end) != bytes.get(local..local_header_end)
        || bytes.get(name_start..end) != bytes.get(local_header_end..local_name_end)
    {
        return None;
    }
    Some((end, member_oversized))
}

fn tail_tiles(bytes: &[u8], end: usize, root: usize, count: u16) -> bool {
    if end == root {
        return root.checked_add(eocd::LEN) == Some(bytes.len());
    }
    let Some(first) = end.checked_add(2) else {
        return false;
    };
    let Some(last_marker) = bytes.len().checked_sub(named::LEN) else {
        return false;
    };
    let mut cells = Vec::new();
    let scan_end = last_marker
        .checked_add(MARKER.len())
        .map_or(bytes.len(), |end| end.min(bytes.len()));
    if let Some(window) = bytes.get(first..scan_end) {
        for rel in memchr::memmem::find_iter(window, &MARKER) {
            let Some(marker) = first.checked_add(rel) else {
                continue;
            };
            if marker > last_marker
                || marker
                    .checked_add(named::EXTRA_LEN)
                    .and_then(|pos| View::u16_le_at(bytes, pos))
                    != Some(0)
            {
                continue;
            }
            let Some(length) = marker
                .checked_add(named::L)
                .and_then(|pos| View::u32_le_at(bytes, pos))
                .filter(|n| *n > 0)
            else {
                continue;
            };
            if marker
                .checked_add(named::TWO_L)
                .and_then(|pos| View::u32_le_at(bytes, pos))
                != length.checked_mul(2)
                || marker
                    .checked_add(named::HALF_L)
                    .and_then(|pos| View::u32_le_at(bytes, pos))
                    != length.checked_div(2)
            {
                continue;
            }
            let Some(name_len) = marker
                .checked_add(named::NAME_LEN)
                .and_then(|pos| View::u16_le_at(bytes, pos))
                .filter(|n| *n > 0)
            else {
                continue;
            };
            let Some(record_start) = marker.checked_add(named::LEN) else {
                continue;
            };
            let Some(record_end) = record_start.checked_add(usize::from(name_len)) else {
                continue;
            };
            if bytes
                .get(record_start..record_end)
                .and_then(nibble_swap_name)
                .is_none()
            {
                continue;
            }
            cells.push((marker, index_from_u32(length), record_end));
        }
    }
    let strides: BTreeSet<_> = cells
        .iter()
        .filter_map(|&(marker, length, record_end)| {
            let displacement = marker.checked_sub(first).filter(|n| *n > 0)?;
            if length.checked_rem(displacement) != Some(0) {
                return None;
            }
            let stride = length.checked_div(displacement)?;
            (first
                .checked_add(stride)
                .is_some_and(|end| record_end <= end && end <= bytes.len()))
            .then_some(stride)
        })
        .collect();
    let mut solutions = 0_usize;
    for stride in strides {
        let mut at = first;
        let mut named_count = 0_usize;
        while let Some(next) = at.checked_add(stride).filter(|next| *next <= bytes.len()) {
            let matching = cells
                .iter()
                .filter(|&&(marker, length, record_end)| {
                    marker
                        .checked_sub(at)
                        .filter(|n| *n > 0)
                        .and_then(|n| n.checked_mul(stride))
                        == Some(length)
                        && record_end <= next
                })
                .count();
            if matching != 1 {
                break;
            }
            if let Some(next_count) = named_count.checked_add(1) {
                named_count = next_count;
            }
            at = next;
        }
        if named_count == 0 {
            continue;
        }
        let Some(footer_start) = at.checked_sub(2).filter(|start| *start <= root) else {
            continue;
        };
        let ordinary = if footer_start == root {
            root.checked_add(eocd::LEN)
        } else {
            Some(footer_start)
        };
        let Some(ordinary) = ordinary else { continue };
        let mut footer_strides = BTreeSet::new();
        let Some(first_footer) = ordinary.checked_add(1) else {
            return false;
        };
        let Some(last_footer) = bytes.len().checked_sub(footer::LEN) else {
            return false;
        };
        for body in first_footer..=last_footer {
            let Some(displacement) = body.checked_sub(ordinary) else {
                continue;
            };
            let Some(five_l) = body
                .checked_add(footer::FIVE_L)
                .and_then(|pos| View::u32_le_at(bytes, pos))
                .map(index_from_u32)
            else {
                continue;
            };
            let Some(divisor) = displacement.checked_mul(5) else {
                continue;
            };
            if five_l == 0 || five_l.checked_rem(divisor) != Some(0) {
                continue;
            }
            let Some(q) = five_l.checked_div(divisor) else {
                continue;
            };
            if displacement
                .checked_add(footer::LEN)
                .is_some_and(|n| n <= q)
                && footer_fields(bytes, body, count, stride, displacement, q)
            {
                footer_strides.insert(q);
            }
        }
        for q in footer_strides {
            let mut cursor = footer_start;
            let mut roots = 0_usize;
            while cursor < bytes.len() {
                if cursor == root {
                    if let Some(next_roots) = roots.checked_add(1) {
                        roots = next_roots;
                    }
                    let Some(next_cursor) = cursor.checked_add(eocd::LEN) else {
                        break;
                    };
                    cursor = next_cursor;
                    continue;
                }
                let Some(next) = cursor.checked_add(q).filter(|next| *next <= bytes.len()) else {
                    break;
                };
                if cursor < root && root < next {
                    break;
                }
                let Some(first_body) = cursor.checked_add(1) else {
                    break;
                };
                let Some(last_body) = next.checked_sub(footer::LEN) else {
                    break;
                };
                let matching = (first_body..=last_body)
                    .filter(|body| {
                        body.checked_sub(cursor).is_some_and(|displacement| {
                            footer_fields(bytes, *body, count, stride, displacement, q)
                        })
                    })
                    .count();
                if matching != 1 {
                    break;
                }
                cursor = next;
            }
            if cursor == bytes.len() && roots == 1 {
                if let Some(next_solutions) = solutions.checked_add(1) {
                    solutions = next_solutions;
                }
                if solutions > 1 {
                    return false;
                }
            }
        }
    }
    solutions == 1
}

fn footer_fields(
    bytes: &[u8],
    body: usize,
    count: u16,
    stride: usize,
    displacement: usize,
    q: usize,
) -> bool {
    body.checked_add(footer::DISK_FIELDS)
        .and_then(|pos| View::u32_le_at(bytes, pos))
        == Some(0)
        && body
            .checked_add(footer::ENTRIES_DISK)
            .and_then(|pos| View::u16_le_at(bytes, pos))
            == Some(count)
        && body
            .checked_add(footer::ENTRIES_TOTAL)
            .and_then(|pos| View::u16_le_at(bytes, pos))
            == Some(count)
        && body
            .checked_add(footer::NAMED_STRIDE)
            .and_then(|pos| View::u32_le_at(bytes, pos))
            .map(index_from_u32)
            == Some(stride)
        && body
            .checked_add(footer::FIVE_L)
            .and_then(|pos| View::u32_le_at(bytes, pos))
            .map(index_from_u32)
            == displacement.checked_mul(q).and_then(|n| n.checked_mul(5))
        && body
            .checked_add(footer::COMMENT_LEN)
            .and_then(|pos| View::u16_le_at(bytes, pos))
            == Some(0)
}

pub(crate) fn source_envelope(
    bytes: &[u8],
    blocks: &[Block],
    unreadable: &[UnreadableFrame],
) -> Result<Option<Envelope>, CodecError> {
    envelope(bytes, blocks, unreadable, &[])
}

/// The directory and the tail of a native file. The error is a directory that names a member and
/// does not close.
pub(super) fn envelope(
    bytes: &[u8],
    blocks: &[Block],
    unreadable: &[UnreadableFrame],
    oversized: &[OversizedFrame],
) -> Result<Option<Envelope>, CodecError> {
    const MARKER_START: usize = outer_hdr::LEN + central::VERSION_NEEDED;
    const MARKER_LEN: usize = central::VERSION_NEEDED + MARKER.len();
    const CENTRAL_DISK_END: usize = eocd::CENTRAL_DISK + 2;
    const COMMENT_LEN_END: usize = eocd::COMMENT_LEN + 2;
    if blocks.is_empty() && unreadable.is_empty() && oversized.is_empty() {
        return Ok(None);
    }
    let members = (blocks, unreadable, oversized);
    let Some(last_central) = bytes.len().checked_sub(central::LEN) else {
        return Ok(None);
    };
    let mut declared = false;
    let marker_end = last_central
        .checked_add(MARKER_LEN)
        .map_or(bytes.len(), |end| end.min(bytes.len()));
    if let Some(window) = bytes.get(MARKER_START..marker_end) {
        for rel in memchr::memmem::find_iter(window, &MARKER) {
            let Some(start) = outer_hdr::LEN.checked_add(rel) else {
                continue;
            };
            if start > last_central
                || start
                    .checked_add(central::VERSION_MADE_BY)
                    .and_then(|pos| View::u16_le_at(bytes, pos))
                    != Some(0)
            {
                continue;
            }
            let Some(relative) = start
                .checked_add(central::LOCAL_OFFSET)
                .and_then(|pos| View::u32_le_at(bytes, pos))
                .map(index_from_u32)
            else {
                continue;
            };
            if relative
                .checked_add(outer_hdr::LEN)
                .and_then(|offset| offset.checked_add(4))
                .is_some_and(|offset| {
                    offset < start
                        && (blocks.iter().any(|block| block.offset == offset)
                            || unreadable.iter().any(|(frame, _)| *frame == offset))
                })
            {
                declared = true;
                break;
            }
        }
    }
    let mut selected = None;
    let last_root = bytes.len().checked_sub(eocd::LEN).ok_or_else(malformed)?;
    for root in outer_hdr::LEN..=last_root {
        let Some(record_end) = root.checked_add(eocd::LEN) else {
            continue;
        };
        let Some(record) = bytes.get(root..record_end) else {
            continue;
        };
        if record.get(eocd::DISK_NUMBER..CENTRAL_DISK_END) != Some([0u8; 4].as_slice())
            || record.get(eocd::COMMENT_LEN..COMMENT_LEN_END) != Some([0u8; 2].as_slice())
        {
            continue;
        }
        let Some(count) = root
            .checked_add(eocd::ENTRIES_TOTAL)
            .and_then(|pos| View::u16_le_at(bytes, pos))
            .filter(|count| *count > 0)
        else {
            continue;
        };
        if root
            .checked_add(eocd::ENTRIES_DISK)
            .and_then(|pos| View::u16_le_at(bytes, pos))
            != Some(count)
            || blocks
                .len()
                .checked_add(unreadable.len())
                .and_then(|n| n.checked_add(oversized.len()))
                .is_none_or(|total| usize::from(count) > total)
        {
            continue;
        }
        let Some(size) = root
            .checked_add(eocd::CENTRAL_SIZE)
            .and_then(|pos| View::u32_le_at(bytes, pos))
            .map(index_from_u32)
        else {
            continue;
        };
        let Some(offset) = root
            .checked_add(eocd::CENTRAL_OFFSET)
            .and_then(|pos| View::u32_le_at(bytes, pos))
            .map(index_from_u32)
        else {
            continue;
        };
        let Some(start) = offset.checked_add(outer_hdr::LEN) else {
            continue;
        };
        if start.checked_add(size) != Some(root)
            || start >= root
            || root
                .checked_sub(start)
                .and_then(|len| bounded_len(u64::from(count), central::LEN, len))
                .is_none()
        {
            continue;
        }
        let mut seen = BTreeSet::new();
        let mut at = start;
        let mut entries = Vec::new();
        let mut oversized_declared: Option<u64> = None;
        for _ in 0..count {
            let Some((end, member_oversized)) =
                central_end(bytes, at, members, &mut seen, start).filter(|(end, _)| *end <= root)
            else {
                break;
            };
            let Some(entry) = at
                .checked_add(central::VERSION_NEEDED)
                .and_then(|marker| full_directory_entry(bytes, marker, end))
            else {
                break;
            };
            if let Some(member_declared) = member_oversized {
                oversized_declared = Some(
                    oversized_declared.map_or(member_declared, |prev| prev.max(member_declared)),
                );
            }
            entries.push(entry);
            at = end;
        }
        if entries.len() != usize::from(count) {
            continue;
        }
        let mut additional = seen.clone();
        if central_end(bytes, at, members, &mut additional, start)
            .is_some_and(|(end, _)| end <= root)
        {
            continue;
        }
        if !tail_tiles(bytes, at, root, count) {
            continue;
        }
        if selected.is_some() {
            return Err(malformed());
        }
        let tail_pad = bytes.len().checked_sub(record_end).ok_or_else(malformed)?;
        let padding_bytes = root
            .checked_sub(at)
            .and_then(|n| n.checked_add(tail_pad))
            .ok_or_else(malformed)?;
        selected = Some(Envelope {
            start,
            root,
            padding_bytes,
            members: seen,
            entries,
            oversized_declared,
        });
    }
    if declared && selected.is_none() {
        return Err(malformed());
    }
    Ok(selected)
}

fn full_directory_entry(bytes: &[u8], marker: usize, end: usize) -> Option<DirectoryEntry> {
    let at = marker.checked_sub(central::VERSION_NEEDED)?;
    let name_start = at.checked_add(central::LEN)?;
    let descriptor = bytes
        .get(at.checked_add(central::COMMENT_LEN)?..name_start)?
        .try_into()
        .ok()?;
    bytes.get(end..end.checked_add(6)?)?;
    Some(DirectoryEntry {
        offset: marker,
        type_id: View::u32_le_at(bytes, marker.checked_add(block_hdr::TYPE_ID)?)?,
        size: View::u32_le_at(bytes, at.checked_add(central::COMP_SZ)?)?,
        name: nibble_swap_name(bytes.get(name_start..end)?)?,
        descriptor,
    })
}

fn member_extents(
    bytes: &[u8],
    blocks: &[Block],
    unreadable: &[UnreadableFrame],
) -> Vec<(usize, usize)> {
    blocks
        .iter()
        .filter_map(|block| Some((block.offset, block_end(bytes, block)?)))
        .chain(unreadable.iter().copied())
        .collect()
}

fn valid_stride(
    extents: &[(usize, usize)],
    cells: &[CacheCell],
    limit: usize,
    stride: usize,
) -> bool {
    let mut previous_end = outer_hdr::LEN;
    for cell in cells {
        let anchor = extents
            .iter()
            .map(|&(_, end)| end)
            .filter(|end| *end <= cell.offset)
            .max()
            .unwrap_or(outer_hdr::LEN);
        let base = anchor.max(previous_end);
        let Some(displacement) = index_from_u32(cell.logical_len).checked_div(stride) else {
            return false;
        };
        let Some(end) = base.checked_add(stride).filter(|end| *end <= limit) else {
            return false;
        };
        let Some(record_end) = cell
            .offset
            .checked_add(cache_hdr::LEN)
            .and_then(|at| at.checked_add(cell.name.len()))
        else {
            return false;
        };
        if base.checked_add(displacement) != Some(cell.offset)
            || record_end > end
            || extents
                .iter()
                .any(|&(offset, member_end)| offset < end && base < member_end)
        {
            return false;
        }
        previous_end = end;
    }
    true
}

pub(super) fn validate(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    per_expand: u64,
    tail: Result<Option<Envelope>, CodecError>,
    state: &mut LayoutState<'_>,
) -> Result<usize, CodecError> {
    let LayoutState {
        blocks,
        unreadable,
        cells,
        directory,
        given_up,
    } = state;
    let tail = match tail {
        Ok(tail) => tail,
        Err(error) => {
            directory.clear();
            cells.clear();
            given_up.push(ctx.give_up_part(directory_part(bytes, 0), Cause::Unreadable, error)?);
            return Ok(bytes.len());
        }
    };
    if let Some(declared) = tail.as_ref().and_then(|tail| tail.oversized_declared) {
        return Err(CodecError::ResourceLimit(ResourceLimit::budget_exceeded(
            ResourceDimension::DecompressedBytes,
            per_expand,
            0,
            declared,
            "expand SLDPRT native block",
        )));
    }
    let limit = tail.as_ref().map_or(bytes.len(), |tail| tail.start);
    cells.retain(|cell| cell.offset < limit);
    let anchored_frames = match tail {
        Some(tail) => {
            blocks.retain(|block| tail.members.contains(&block.offset));
            unreadable.retain(|(offset, _)| tail.members.contains(offset));
            **directory = tail.entries;
            unreadable.as_slice()
        }
        None => &[],
    };
    let Some(first) = cells.first() else {
        return Ok(limit);
    };
    let first_offset = first.offset;
    let mut candidates = BTreeSet::new();
    for displacement in 5..=14 {
        let logical = index_from_u32(first.logical_len);
        if logical.is_multiple_of(displacement) {
            let Some(stride) = logical.checked_div(displacement) else {
                continue;
            };
            if stride > 0
                && cells.iter().all(|cell| {
                    let logical = index_from_u32(cell.logical_len);
                    logical.is_multiple_of(stride)
                        && logical
                            .checked_div(stride)
                            .is_some_and(|d| (5..=14).contains(&d))
                })
            {
                candidates.insert(stride);
            }
        }
    }
    let extents = member_extents(bytes, blocks, anchored_frames);
    candidates.retain(|stride| valid_stride(&extents, cells, limit, *stride));
    let stride = (candidates.len() == 1)
        .then(|| candidates.first().copied())
        .flatten();
    let Some(stride) = stride else {
        cells.clear();
        given_up.push(ctx.give_up_part(
            directory_part(bytes, first_offset),
            Cause::Unreadable,
            malformed(),
        )?);
        return Ok(limit);
    };
    let mut previous_end = outer_hdr::LEN;
    for cell in cells.iter_mut() {
        let anchor = extents
            .iter()
            .map(|&(_, end)| end)
            .filter(|end| *end <= cell.offset)
            .max()
            .unwrap_or(outer_hdr::LEN);
        let base = anchor.max(previous_end);
        let Some(end) = base.checked_add(stride) else {
            return Err(malformed());
        };
        cell.physical_range = Some(base..end);
        previous_end = end;
    }
    Ok(limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::container::{
        anchored_cache_cell, make_block, make_cache_cell, outer_header,
    };
    use cadmpeg_test_support::bytes::push_fields;

    fn scan(source: &[u8]) -> Result<super::super::ContainerScan<'_>, CodecError> {
        super::super::scan(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            View::over_retained(source),
        )
    }

    fn primary_grid(fill: u8) -> Vec<u8> {
        let mut source = outer_header();
        for displacement in [6, 6, 9, 12, 11] {
            source.extend(anchored_cache_cell(100, displacement, "PreviewPNG", fill));
        }
        source
    }

    fn native_directory(with_grid: bool, fill: u8) -> (Vec<u8>, usize) {
        let mut source = outer_header();
        let mut locals = Vec::new();
        for (name, payload) in [
            ("ordinary", b"payload".as_slice()),
            ("empty", b"".as_slice()),
        ] {
            let signature = source.len();
            source.extend([0x51, 0x52, 0x53, 0x54]);
            let marker = source.len();
            let block = make_block(0x1020_3040, name, payload);
            source.extend(&block);
            locals.push((signature, marker, name, block));
        }
        let central_start = source.len();
        for (signature, _, name, block) in &locals {
            source.extend([0x61, 0x62, 0x63, 0x64, 0, 0]);
            source.extend(&block[..block_hdr::LEN]);
            source.extend([0u8; 10]);
            source.extend(
                u32::try_from(signature - outer_hdr::LEN)
                    .unwrap()
                    .to_le_bytes(),
            );
            source.extend(name.bytes().map(|byte| byte.rotate_left(4)));
        }
        if with_grid {
            source.extend([fill; 2]);
            let base = source.len();
            let stride = 105usize;
            let displacement = 9usize;
            source.extend(std::iter::repeat_n(fill, displacement));
            source.extend(MARKER);
            source.extend(0x1020_3040u32.to_le_bytes());
            for value in [1890u32, 472, 945] {
                source.extend(value.to_le_bytes());
            }
            push_fields(&mut source, "u16:1 u16:0 00*10");
            source.extend(
                u32::try_from(locals.last().unwrap().0 - outer_hdr::LEN)
                    .unwrap()
                    .to_le_bytes(),
            );
            source.push(b'X'.rotate_left(4));
            source.extend(make_cache_cell(500, "X"));
            source.resize(base + stride, fill);
            source.truncate(source.len() - 2);
        }
        let root = source.len();
        push_fields(&mut source, "71 72 73 74 00*4 u16:2 u16:2");
        source.extend(u32::try_from(root - central_start).unwrap().to_le_bytes());
        source.extend(
            u32::try_from(central_start - outer_hdr::LEN)
                .unwrap()
                .to_le_bytes(),
        );
        source.extend(0u16.to_le_bytes());
        if with_grid {
            let base = source.len();
            source.extend([fill; 5]);
            push_fields(&mut source, "00*4 u16:2 u16:2 u32:105 u32:1050 u16:0");
            source.resize(base + 42, fill);
        }
        (source, root)
    }

    #[test]
    fn anchored_grid_preserves_zero_and_ff_opaque_ranges() {
        for fill in [0, 0xff] {
            let source = primary_grid(fill);
            let parsed = scan(&source).unwrap();
            assert_eq!(parsed.cache_cells.len(), 5);
            assert_eq!(
                parsed
                    .cache_cells
                    .iter()
                    .map(|cell| cell.offset)
                    .collect::<Vec<_>>(),
                [14, 114, 217, 320, 419]
            );
            assert_eq!(parsed.source_image, source.as_slice());
        }
    }

    #[test]
    fn relationally_valid_one_byte_marker_shift_is_rejected() {
        let mut source = primary_grid(0);
        let record = source[217..253].to_vec();
        source[218..254].copy_from_slice(&record);
        source[217] = 0xaa;
        assert!(super::super::try_cache_cell(&source, 218).is_some());
        let parsed = scan(&source).expect("grid failure gives up only the grid");
        assert!(parsed.cache_cells.is_empty());
        assert_eq!(parsed.given_up.len(), 1);
        assert_eq!(parsed.given_up[0].kind(), NATIVE_DIRECTORY_PART);
    }

    #[test]
    fn validated_tail_owns_padding_and_both_directory_locators() {
        for with_grid in [false, true] {
            for fill in [0, 0xff] {
                let (source, _) = native_directory(with_grid, fill);
                let parsed = scan(&source).unwrap();
                assert_eq!(parsed.blocks.len(), 2);
                assert_eq!(parsed.directory.len(), 2);
                assert!(parsed.cache_cells.is_empty());
                assert_eq!(parsed.source_image, source.as_slice());
            }
        }
    }

    #[test]
    fn a_directory_member_that_fails_validation_costs_that_member() {
        for with_grid in [false, true] {
            let (mut source, _) = native_directory(with_grid, 0);
            let marker = outer_hdr::LEN + 4;
            let (_, payload, _) = read_block_frame(&source, marker).expect("the local frame");
            source[payload] ^= 0xff;
            let parsed = scan(&source).expect("the other member is kept");
            let [block] = parsed.blocks.as_slice() else {
                panic!("the empty member is the one block");
            };
            assert_eq!(block.section.name(), Some("empty"));
            assert_eq!(parsed.directory.len(), 2);
            assert!(parsed.cache_cells.is_empty());
            let [part] = parsed.given_up.as_slice() else {
                panic!("the damaged member is one given-up part");
            };
            assert!(part.loss().message.contains(&format!(
                "part native-block \"ordinary\" stream=\"\" offset={marker} "
            )));
        }
    }

    #[test]
    fn real_directory_count_size_and_offset_cannot_be_changed_independently() {
        for with_grid in [false, true] {
            let (source, root) = native_directory(with_grid, 0);
            for (offset, wide) in [
                (eocd::ENTRIES_DISK, false),
                (eocd::ENTRIES_TOTAL, false),
                (eocd::CENTRAL_SIZE, true),
                (eocd::CENTRAL_OFFSET, true),
            ] {
                let mut changed = source.clone();
                let at = root + offset;
                if wide {
                    let value = View::u32_le_at(&changed, at).unwrap();
                    changed[at..at + 4].copy_from_slice(&(value + 1).to_le_bytes());
                } else {
                    let value = View::u16_le_at(&changed, at).unwrap();
                    changed[at..at + 2].copy_from_slice(&(value + 1).to_le_bytes());
                }
                let parsed = scan(&changed).expect("verified local blocks are kept");
                assert_eq!(parsed.blocks.len(), 2);
                assert!(parsed.directory.is_empty());
                assert_eq!(parsed.given_up.len(), 1);
                assert_eq!(parsed.given_up[0].kind(), NATIVE_DIRECTORY_PART);
                assert!(source_envelope(&changed, &parsed.blocks, &[]).is_err());
            }
        }
    }

    #[test]
    fn terminal_empty_frame_still_has_to_validate_before_becoming_an_anchor() {
        let grid = primary_grid(0);
        let ranges = |scan: &super::super::ContainerScan<'_>| {
            scan.cache_cells
                .iter()
                .map(|cell| cell.physical_range.clone())
                .collect::<Vec<_>>()
        };
        let expected = ranges(&scan(&grid).unwrap());
        for offset in [block_hdr::CRC32, block_hdr::COMP_SZ, block_hdr::UNCOMP_SZ] {
            let mut source = grid.clone();
            let start = source.len();
            let block = make_block(1, "Contents/Empty", &[]);
            source.extend(block);
            let at = start + offset;
            let value = View::u32_le_at(&source, at).unwrap();
            source[at..at + 4].copy_from_slice(&(value + 1).to_le_bytes());
            source.push(0x45);
            let scanned = scan(&source).unwrap();
            assert!(scanned.blocks.is_empty());
            assert_eq!(ranges(&scanned), expected);
            let [part] = scanned.given_up.as_slice() else {
                panic!("the frame is one given-up part");
            };
            assert!(part.loss().message.contains(&format!(
                "part native-block \"Contents/Empty\" stream=\"\" offset={start} "
            )));
        }
    }
    #[test]
    fn directory_count_cannot_truncate_a_contiguous_verified_member_chain() {
        let (mut source, root) = native_directory(false, 0);
        source[root + eocd::ENTRIES_DISK..root + eocd::ENTRIES_DISK + 2]
            .copy_from_slice(&1u16.to_le_bytes());
        source[root + eocd::ENTRIES_TOTAL..root + eocd::ENTRIES_TOTAL + 2]
            .copy_from_slice(&1u16.to_le_bytes());
        let parsed = scan(&source).expect("verified local blocks are kept");
        assert_eq!(parsed.blocks.len(), 2);
        assert!(parsed.directory.is_empty());
        assert_eq!(parsed.given_up.len(), 1);
        assert_eq!(parsed.given_up[0].kind(), NATIVE_DIRECTORY_PART);
        assert!(source_envelope(&source, &parsed.blocks, &[]).is_err());
    }

    #[test]
    fn complete_header_patterns_in_owned_tail_residual_are_not_members() {
        for corrupt in [false, true] {
            let (mut source, root) = native_directory(true, 0);
            let mut embedded = make_block(7, "Fake", b"data");
            if corrupt {
                embedded[block_hdr::CRC32] ^= 1;
            }
            let at = root - 53;
            assert!(at + embedded.len() < root);
            source[at..at + embedded.len()].copy_from_slice(&embedded);
            let parsed = scan(&source).unwrap();
            assert_eq!(parsed.blocks.len(), 2);
            assert_eq!(parsed.directory.len(), 2);
            assert!(parsed.cache_cells.is_empty());
        }
    }
    #[test]
    fn eocd_shaped_bytes_inside_owned_named_residual_are_opaque() {
        for fill in [0, 0xff] {
            let (mut source, root) = native_directory(true, fill);
            let original_len = source.len();
            let fake = root - 26;
            let mut eocd_copy = source[root..root + eocd::LEN].to_vec();
            let start = index_from_u32(View::u32_le_at(&eocd_copy, eocd::CENTRAL_OFFSET).unwrap())
                + outer_hdr::LEN;
            eocd_copy[eocd::CENTRAL_SIZE..eocd::CENTRAL_SIZE + 4]
                .copy_from_slice(&u32::try_from(fake - start).unwrap().to_le_bytes());
            source[fake..fake + eocd::LEN].copy_from_slice(&eocd_copy);
            assert_eq!(source.len(), original_len);
            let parsed = scan(&source).unwrap();
            assert_eq!(parsed.blocks.len(), 2);
            assert_eq!(parsed.directory.len(), 2);
            assert_eq!(parsed.source_image, source.as_slice());
        }
    }

    #[test]
    fn named_and_footer_scale_relations_and_exact_eof_are_required() {
        let (source, root) = native_directory(true, 0);
        let marker = source[..root]
            .windows(MARKER.len())
            .rposition(|bytes| bytes == MARKER)
            .unwrap();
        let named_marker = (0..marker)
            .rev()
            .find(|at| View::u32_le_at(&source, *at + named::L) == Some(945))
            .unwrap();
        for at in [
            named_marker + named::TWO_L,
            root + eocd::LEN + 5 + footer::FIVE_L,
            root + eocd::LEN + 5 + footer::NAMED_STRIDE,
        ] {
            let mut changed = source.clone();
            changed[at] ^= 1;
            let parsed = scan(&changed).expect("verified local blocks are kept");
            assert_eq!(parsed.blocks.len(), 2);
            assert!(parsed.directory.is_empty());
            assert_eq!(parsed.given_up.len(), 1);
            assert_eq!(parsed.given_up[0].kind(), NATIVE_DIRECTORY_PART);
            assert!(source_envelope(&changed, &parsed.blocks, &[]).is_err());
        }
        let mut changed = source;
        changed.push(0);
        let parsed = scan(&changed).expect("verified local blocks are kept");
        assert_eq!(parsed.blocks.len(), 2);
        assert!(parsed.directory.is_empty());
        assert_eq!(parsed.given_up.len(), 1);
        assert_eq!(parsed.given_up[0].kind(), NATIVE_DIRECTORY_PART);
        assert!(source_envelope(&changed, &parsed.blocks, &[]).is_err());
    }
}
