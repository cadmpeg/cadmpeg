// SPDX-License-Identifier: Apache-2.0
//! The `V5_CFV2` container's `CATIA_V5 CB0001` stream directory and the
//! logical streams that its extents store.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::ops::Range;

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{
    bounded_len, index_from_u32, u64_from_index, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::CodecError;

/// Outer `V5_CFV2` magic header (`0x00..0x08`).
pub const OUTER_MAGIC: &[u8; 8] = b"V5_CFV2\0";

/// Outer `V5_CFV3` magic header (`0x00..0x08`).
pub const CFV3_MAGIC: &[u8; 8] = b"V5_CFV3\0";

/// Outer and inner stream directory magic (`CATIA_V5 CB0001\0`).
pub const DIR_MAGIC: &[u8; 16] = b"CATIA_V5 CB0001\0";

/// Trailing sentinel closing a canonical stream directory.
const DIR_END_SENTINEL: &[u8] = b"CB__END";

/// Offset of `directory_offset` (`u32be`) in the outer header.
pub const OUTER_DIR_OFFSET: usize = 8;

/// Offset of `directory_length` (`u32be`) in the outer header.
pub const OUTER_DIR_LENGTH: usize = 12;

/// Offset of `logical_stream_length` (`u32be`) within a descriptor header.
const DESC_LOGICAL_LEN: usize = 12;

/// Offset of `extent_count` (`u32be`) within a descriptor header.
const DESC_EXTENT_COUNT: usize = 80;

/// Size of one extent record in bytes.
const EXTENT_LEN: usize = 20;

/// Offset of `phys_off` within an extent record.
const EXTENT_PHYS_OFF: usize = 0;

/// Offset of `phys_len` within an extent record.
const EXTENT_PHYS_LEN: usize = 4;

/// Offset of `log_len` within an extent record.
const EXTENT_LOG_LEN: usize = 8;

/// Offset of `log_off` within an extent record.
const EXTENT_LOG_OFF: usize = 12;

/// Offset of `trailing_word` within an extent record.
const EXTENT_TRAILING_WORD: usize = 16;

/// Maximum directory bytes scanned for stream descriptors.
// resource-cap: MAX_DIRECTORY_SCAN_BYTES = 2
const MAX_DIRECTORY_SCAN_BYTES: usize = 16 * 1024 * 1024;

/// Maximum stream descriptors admitted per directory.
// resource-cap: MAX_DESCRIPTORS = 2
const MAX_DESCRIPTORS: usize = 8_192;

/// Fixed prefix of the extent-bearing header inside a `V5_CFV3` directory entry.
const CFV3_ENTRY_HEADER: [u8; 6] = [0x00, 0x02, 0x00, 0x00, 0x00, 0x02];

/// Bytes of a `V5_CFV3` entry payload outside the extent table: stream
/// identifier (4), entry header (26) and trailing word (4).
const CFV3_PAYLOAD_FIXED: usize = 34;

/// Maximum extents admitted in one `V5_CFV3` stream descriptor.
// resource-cap: MAX_CFV3_EXTENTS = 2
const MAX_CFV3_EXTENTS: usize = 4_096;

/// One physical extent belonging to a logical stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    /// Offset of the extent from the container start.
    pub phys_off: u32,
    /// Bytes of the extent.
    pub phys_len: u32,
    /// The trailing word of the extent record.
    pub trailing_word: u32,
}

impl Extent {
    /// The bytes of the extent in a container that starts at `base`.
    pub fn range(self, base: usize) -> Option<Range<usize>> {
        let start = base.checked_add(index_from_u32(self.phys_off))?;
        let end = start.checked_add(index_from_u32(self.phys_len))?;
        Some(start..end)
    }
}

/// One validated stream descriptor in a `CATIA_V5 CB0001` directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDescriptor {
    /// The stream name, empty when none is stored.
    pub name: String,
    /// Bytes of the logical stream.
    pub logical_len: u32,
    /// The extents in logical order.
    pub extents: Vec<Extent>,
}

/// Parsed `CATIA_V5 CB0001` stream directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDirectory {
    /// Offset of the container that the directory describes.
    pub base: usize,
    /// The descriptors in directory order.
    pub descriptors: Vec<StreamDescriptor>,
    /// Whether the directory ends with its sentinel.
    pub has_end_sentinel: bool,
    /// Whether the scan reached its byte or descriptor bound.
    pub capped: bool,
}

/// Parses a `CATIA_V5 CB0001\0` outer (or nested) stream directory from `data`.
pub fn parse_directory(
    data: &[u8],
    base: usize,
    work: &WorkBudget,
    noncanonical: &mut Vec<String>,
) -> Option<StreamDirectory> {
    let header_slice = data.get(base..)?;
    if !header_slice.starts_with(OUTER_MAGIC) {
        return None;
    }
    let dir_off = index_from_u32(View::u32_be_at(header_slice, OUTER_DIR_OFFSET)?);
    let dir_len = index_from_u32(View::u32_be_at(header_slice, OUTER_DIR_LENGTH)?);
    if dir_off < 16 || dir_len < DIR_MAGIC.len() {
        return None;
    }
    let dir_start = base.checked_add(dir_off)?;
    let dir_end = dir_start.checked_add(dir_len)?;
    if dir_end > data.len() {
        let declared_end = u64_from_index(dir_off)
            .checked_add(u64_from_index(dir_len))
            .map_or_else(|| "overflow".to_owned(), |end| end.to_string());
        noncanonical.push(format!(
            "declared directory range [{dir_off}, {declared_end}) exceeds container length {}",
            header_slice.len()
        ));
        return None;
    }
    let dir_bytes = data.get(dir_start..dir_end)?;
    if !dir_bytes.starts_with(DIR_MAGIC) {
        return None;
    }

    let scan_len = dir_bytes.len().min(MAX_DIRECTORY_SCAN_BYTES);
    let mut capped = scan_len < dir_bytes.len();
    let mut descriptors = Vec::new();
    let min_offset = base.checked_add(16)?;
    let mut count_at = DESC_EXTENT_COUNT;
    while count_at < scan_len {
        if !work.charge() {
            capped = true;
            break;
        }
        let Some(desc_offset) = count_at.checked_sub(DESC_EXTENT_COUNT) else {
            break;
        };
        let layout = ExtentBounds {
            physical_base: base,
            min_offset,
            file_len: data.len(),
            forbidden: Some((dir_start, dir_end)),
        };
        if let Some(extents) = parse_extents(dir_bytes, desc_offset, layout, work, &mut capped) {
            if descriptors.len() >= MAX_DESCRIPTORS {
                capped = true;
                break;
            }
            let logical_len = desc_offset
                .checked_add(DESC_LOGICAL_LEN)
                .and_then(|off| View::u32_be_at(dir_bytes, off))
                .unwrap_or(0);
            let name = descriptor_name(dir_bytes, desc_offset);
            descriptors.push(StreamDescriptor {
                name,
                logical_len,
                extents,
            });
        }
        if capped {
            break;
        }
        let Some(next_count_at) = count_at.checked_add(1) else {
            break;
        };
        count_at = next_count_at;
    }

    if descriptors.is_empty() && !capped {
        return None;
    }
    let has_end_sentinel = find(dir_bytes, DIR_END_SENTINEL).is_some();
    Some(StreamDirectory {
        base,
        descriptors,
        has_end_sentinel,
        capped,
    })
}

/// Parses the stream directory of a `V5_CFV3` container from `data`.
///
/// Each named entry ends with a UTF-16BE ASCII NUL-terminated name preceded by
/// its `u32` BE byte length, followed by `payload_len: u32 BE`,
/// `stream_id: u32 BE`, `00 02 00 00 00 02`, `logical_len: u32 BE`, `0: u32 BE`,
/// a `u64` BE timestamp, `extent_count: u32 BE`, `extent_count` 20-byte big-endian
/// extent records and a 4-byte trailing field.
pub fn parse_cfv3_directory(data: &[u8], work: &WorkBudget) -> Option<StreamDirectory> {
    if !data.starts_with(CFV3_MAGIC) {
        return None;
    }
    let dir_off = index_from_u32(View::u32_be_at(data, OUTER_DIR_OFFSET)?);
    let dir_len = index_from_u32(View::u32_be_at(data, OUTER_DIR_LENGTH)?);
    if dir_off < 16 || dir_len < DIR_END_SENTINEL.len() {
        return None;
    }
    let dir_end = dir_off.checked_add(dir_len)?;
    let dir_bytes = data.get(dir_off..dir_end)?;
    find(dir_bytes, DIR_END_SENTINEL)?;

    let scan_len = dir_bytes.len().min(MAX_DIRECTORY_SCAN_BYTES);
    let mut capped = scan_len < dir_bytes.len();
    let mut descriptors = Vec::new();
    let mut at = 0usize;
    while at.checked_add(30).is_some_and(|end| end <= scan_len) {
        if dir_bytes.get(at..at.checked_add(6).unwrap_or(0)) == Some(&CFV3_ENTRY_HEADER) {
            if !work.charge() {
                capped = true;
                break;
            }
            if let Some((descriptor, payload_end)) =
                parse_cfv3_entry(dir_bytes, at, scan_len, dir_off, work, &mut capped)
            {
                if descriptors.len() >= MAX_DESCRIPTORS {
                    capped = true;
                    break;
                }
                descriptors.push(descriptor);
                at = payload_end;
                continue;
            }
            if capped {
                break;
            }
        }
        let Some(next) = at.checked_add(1) else {
            break;
        };
        at = next;
    }

    (!descriptors.is_empty() || capped).then_some(StreamDirectory {
        base: 0,
        descriptors,
        has_end_sentinel: true,
        capped,
    })
}

fn parse_cfv3_entry(
    dir_bytes: &[u8],
    header_at: usize,
    scan_len: usize,
    data_limit: usize,
    work: &WorkBudget,
    capped: &mut bool,
) -> Option<(StreamDescriptor, usize)> {
    let logical_len_u32 = View::u32_be_at(dir_bytes, header_at.checked_add(6)?)?;
    let logical_len = index_from_u32(logical_len_u32);
    if View::u32_be_at(dir_bytes, header_at.checked_add(10)?)? != 0 {
        return None;
    }
    let ext_count = index_from_u32(View::u32_be_at(dir_bytes, header_at.checked_add(22)?)?);
    if ext_count == 0 || ext_count > MAX_CFV3_EXTENTS {
        return None;
    }
    let payload_len = index_from_u32(View::u32_be_at(dir_bytes, header_at.checked_sub(8)?)?);
    let table_bytes = ext_count.checked_mul(EXTENT_LEN)?;
    let expected_payload = CFV3_PAYLOAD_FIXED.checked_add(table_bytes)?;
    if payload_len != expected_payload {
        return None;
    }
    let entries_start = header_at.checked_add(26)?;
    let payload_end = entries_start.checked_add(table_bytes)?.checked_add(4)?;
    if payload_end > scan_len {
        return None;
    }
    if !work.charge_by(ext_count) {
        *capped = true;
        return None;
    }
    let extents = parse_extent_records(
        dir_bytes,
        entries_start,
        ext_count,
        logical_len,
        ExtentBounds {
            physical_base: 0,
            min_offset: 16,
            file_len: data_limit,
            forbidden: None,
        },
    )?;
    let name = cfv3_descriptor_name(dir_bytes, header_at.checked_sub(8)?)?;
    Some((
        StreamDescriptor {
            name,
            logical_len: logical_len_u32,
            extents,
        },
        payload_end,
    ))
}

fn cfv3_descriptor_name(dir_bytes: &[u8], name_end: usize) -> Option<String> {
    let nul_start = name_end.checked_sub(2)?;
    if dir_bytes.get(nul_start..name_end) != Some(&[0, 0]) {
        return None;
    }
    let mut name_start = nul_start;
    while let Some(pair_start) = name_start.checked_sub(2) {
        let hi = *dir_bytes.get(pair_start)?;
        let lo = *dir_bytes.get(pair_start.checked_add(1)?)?;
        if hi == 0 && (0x20..0x7f).contains(&lo) {
            name_start = pair_start;
        } else {
            break;
        }
    }
    let byte_len = name_end.checked_sub(name_start)?;
    if byte_len < 4 {
        return None;
    }
    let stored_len = View::u32_be_at(dir_bytes, name_start.checked_sub(4)?)?;
    if index_from_u32(stored_len) != byte_len {
        return None;
    }
    let chars = dir_bytes.get(name_start..nul_start)?;
    let mut out = String::with_capacity(chars.len() / 2);
    for pair in chars.chunks_exact(2) {
        out.push(char::from(pair[1]));
    }
    Some(out)
}

#[derive(Clone, Copy)]
struct ExtentBounds {
    physical_base: usize,
    min_offset: usize,
    file_len: usize,
    forbidden: Option<(usize, usize)>,
}

fn parse_extents(
    dir_bytes: &[u8],
    desc_offset: usize,
    bounds: ExtentBounds,
    work: &WorkBudget,
    capped: &mut bool,
) -> Option<Vec<Extent>> {
    let count_at = desc_offset.checked_add(DESC_EXTENT_COUNT)?;
    let count = index_from_u32(View::u32_be_at(dir_bytes, count_at)?);
    let logical_len = index_from_u32(View::u32_be_at(
        dir_bytes,
        desc_offset.checked_add(DESC_LOGICAL_LEN)?,
    )?);
    let entries_start = count_at.checked_add(4)?;
    let stored = dir_bytes.len().checked_sub(entries_start)?;
    if count == 0
        || count
            .checked_mul(EXTENT_LEN)
            .is_none_or(|needed| needed > stored)
    {
        return None;
    }
    if !work.charge_by(count) {
        *capped = true;
        return None;
    }
    parse_extent_records(dir_bytes, entries_start, count, logical_len, bounds)
}

fn parse_extent_records(
    dir_bytes: &[u8],
    entries_start: usize,
    count: usize,
    logical_len: usize,
    bounds: ExtentBounds,
) -> Option<Vec<Extent>> {
    let stored = dir_bytes.len().checked_sub(entries_start)?;
    if count == 0
        || count
            .checked_mul(EXTENT_LEN)
            .is_none_or(|needed| needed > stored)
    {
        return None;
    }
    let mut placed = Vec::new();
    let mut sum_len = 0usize;
    for index in 0..count {
        let entry_off = entries_start.checked_add(EXTENT_LEN.checked_mul(index)?)?;
        let phys_off = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_PHYS_OFF)?)?;
        let phys_len = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_PHYS_LEN)?)?;
        let log_len = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_LOG_LEN)?)?;
        let log_off = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_LOG_OFF)?)?;
        let trailing_word =
            View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_TRAILING_WORD)?)?;

        let phys_len_usize = index_from_u32(phys_len);
        let log_off_usize = index_from_u32(log_off);
        let phys_start = bounds.physical_base.checked_add(index_from_u32(phys_off))?;
        let phys_end = phys_start.checked_add(phys_len_usize)?;
        let overlaps_forbidden = bounds
            .forbidden
            .is_some_and(|(f_start, f_end)| phys_start < f_end && phys_end > f_start);
        sum_len = sum_len.checked_add(phys_len_usize)?;
        if phys_len == 0
            || log_len != phys_len
            || phys_start < bounds.min_offset
            || phys_end > bounds.file_len
            || overlaps_forbidden
            || sum_len > logical_len
            || log_off_usize.checked_add(phys_len_usize)? > logical_len
        {
            return None;
        }
        placed.push((
            log_off_usize,
            Extent {
                phys_off,
                phys_len,
                trailing_word,
            },
        ));
    }
    placed.sort_by_key(|(log_off, _)| *log_off);
    let mut cursor = 0usize;
    for (log_off, extent) in &placed {
        if *log_off != cursor {
            return None;
        }
        cursor = cursor.checked_add(index_from_u32(extent.phys_len))?;
    }
    (cursor == logical_len).then(|| placed.into_iter().map(|(_, ext)| ext).collect())
}

fn descriptor_name(dir_bytes: &[u8], ds: usize) -> String {
    if let Some(tail_start) = ds.checked_sub(3) {
        if dir_bytes.get(tail_start..ds) == Some(&[0, 0, 0]) {
            let mut name_start = tail_start;
            while let Some(pair_start) = name_start.checked_sub(2) {
                let Some(hi_idx) = pair_start.checked_add(1) else {
                    break;
                };
                if dir_bytes
                    .get(pair_start)
                    .is_some_and(|b| (0x20..0x7f).contains(b))
                    && dir_bytes.get(hi_idx) == Some(&0)
                {
                    name_start = pair_start;
                } else {
                    break;
                }
            }
            if let Some(len) = tail_start.checked_sub(name_start) {
                if len > 0
                    && View::u16_le_at(dir_bytes, name_start)
                        .is_some_and(|cell| usize::from(cell) == len)
                {
                    if let Some(after_len) = name_start.checked_add(2) {
                        name_start = after_len;
                    }
                }
            }
            if let Some(name_bytes) = dir_bytes.get(name_start..tail_start) {
                if name_bytes.len() >= 6 {
                    return decode_utf16le_ascii(name_bytes);
                }
            }
        }
    }

    let Some(header_name_start) = ds.checked_add(0x10) else {
        return String::new();
    };
    let Some(header_end) = ds.checked_add(DESC_EXTENT_COUNT) else {
        return String::new();
    };
    let Some(header_name) = dir_bytes.get(header_name_start..header_end) else {
        return String::new();
    };
    let mut name_len = 0usize;
    while let (Some(hi_idx), Some(next_len)) = (name_len.checked_add(1), name_len.checked_add(2)) {
        if hi_idx < header_name.len()
            && (0x20..0x7f).contains(&header_name[name_len])
            && header_name[hi_idx] == 0
        {
            name_len = next_len;
        } else {
            break;
        }
    }
    let Some(after_nul) = name_len.checked_add(2) else {
        return String::new();
    };
    if name_len < 6
        || header_name.get(name_len..after_nul) != Some(&[0, 0])
        || header_name
            .get(after_nul..)
            .is_none_or(|rest| rest.iter().any(|byte| *byte != 0))
    {
        return String::new();
    }
    decode_utf16le_ascii(&header_name[..name_len])
}

fn decode_utf16le_ascii(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push(char::from(pair[0]));
    }
    out
}

/// The one descriptor named `name` that has the largest logical length.
pub fn unique_largest_descriptor<'a>(
    dir: &'a StreamDirectory,
    name: &str,
) -> Option<&'a StreamDescriptor> {
    let mut best: Option<&'a StreamDescriptor> = None;
    let mut tied = false;
    for desc in dir.descriptors.iter().filter(|d| d.name == name) {
        match best {
            None => {
                best = Some(desc);
                tied = false;
            }
            Some(current) if desc.logical_len > current.logical_len => {
                best = Some(desc);
                tied = false;
            }
            Some(current) if desc.logical_len == current.logical_len => {
                tied = true;
            }
            Some(_) => {}
        }
    }
    (!tied).then_some(best).flatten()
}

/// The logical stream of `descriptor`, borrowed when one extent holds it.
pub fn reconstruct_stream<'a>(
    ctx: &DecodeContext<'_>,
    data: &'a [u8],
    descriptor: &StreamDescriptor,
    base: usize,
) -> Result<Cow<'a, [u8]>, CodecError> {
    if let [single] = descriptor.extents.as_slice() {
        if let Some(range) = single.range(base) {
            if let Some(slice) = data.get(range) {
                return Ok(Cow::Borrowed(slice));
            }
        }
    }
    let total = bounded_len(u64::from(descriptor.logical_len), 1, data.len())
        .ok_or_else(|| CodecError::malformed("logical stream length exceeds container"))?;
    let mut out = ctx.alloc_filled(total, 0_u8, "cgr.logical_stream")?;
    let mut cursor = 0usize;
    for extent in &descriptor.extents {
        let range = extent
            .range(base)
            .ok_or_else(|| CodecError::malformed("stream extent offset overflow"))?;
        let slice = data
            .get(range)
            .ok_or_else(|| CodecError::malformed("stream extent out of bounds"))?;
        let next = cursor
            .checked_add(slice.len())
            .ok_or_else(|| CodecError::malformed("logical stream cursor overflow"))?;
        cadmpeg_core::bytes::overwrite(&mut out, cursor, slice)
            .map_err(|_| CodecError::malformed("logical stream length mismatch"))?;
        cursor = next;
    }
    Ok(Cow::Owned(out))
}

/// Whether the directory of `data` is the layout of a standalone graphical
/// representation: a `SceneGraph` stream, no `Data` stream, and no
/// `MainDataStream` except one that holds a scene tree.
pub fn is_standalone_representation(data: &[u8], directory: &StreamDirectory) -> bool {
    let has = |name: &str| directory.descriptors.iter().any(|d| d.name == name);
    let main_holds_tree = || {
        unique_largest_descriptor(directory, "MainDataStream")
            .and_then(|main| main.extents.first())
            .and_then(|extent| data.get(extent.range(directory.base)?))
            .is_some_and(|start| crate::tree::root_offset(start).is_some())
    };
    has("SceneGraph") && !has("Data") && (!has("MainDataStream") || main_holds_tree())
}
