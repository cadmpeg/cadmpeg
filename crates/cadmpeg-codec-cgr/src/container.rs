// SPDX-License-Identifier: Apache-2.0
//! `V5_CFV2` outer container parsing, standalone `.cgr` detection, logical
//! stream reconstruction, `FINJPL` segment scanning, and container summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::container::is_standalone_cgr;
use std::borrow::Cow;
use std::ops::Range;

use cadmpeg_core::bytes::{find, find_from};
use cadmpeg_core::decode::{
    bounded_len, index_from_u32, u64_from_index, ArenaClass, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::loss::CgrLossCode;
use crate::metadata::{self, PreviewInfo, SummaryInformation};

/// Outer `V5_CFV2` magic header (`0x00..0x08`).
pub(crate) const OUTER_MAGIC: &[u8; 8] = b"V5_CFV2\0";
/// Outer and inner stream directory magic (`CATIA_V5 CB0001\0`).
pub(crate) const DIR_MAGIC: &[u8; 16] = b"CATIA_V5 CB0001\0";
/// Trailing sentinel closing a canonical stream directory.
const DIR_END_SENTINEL: &[u8] = b"CB__END";
/// `FINJPL  ` segment marker inside the outer body.
const FINJPL_MARKER: &[u8; 8] = b"FINJPL  ";
/// Outer header length in bytes.
pub(crate) const OUTER_HEADER_LEN: usize = 64;
/// Offset of `directory_offset` (`u32be`) in the outer header.
const OUTER_DIR_OFFSET: usize = 8;
/// Offset of `directory_length` (`u32be`) in the outer header.
const OUTER_DIR_LENGTH: usize = 12;
/// Offset of `fill_ff` (`[0xFF; 8]`) in the outer header.
const OUTER_FILL_FF: usize = 16;
/// Offset of `fill_00` (`[0x00; 32]`) in the outer header.
const OUTER_FILL_00: usize = 24;
/// Offset of `hdr_flags` (`[u8; 8]`) in the outer header.
const OUTER_HDR_FLAGS: usize = 56;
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

/// Maximum FINJPL segments retained per outer body.
// resource-cap: MAX_FINJPL_SEGMENTS = 2
const MAX_FINJPL_SEGMENTS: usize = 4_096;

/// Maximum `CATStorageProperty` blocks scanned inside one `ProjectFlags` segment.
// resource-cap: MAX_STORAGE_PROPERTIES = 2
const MAX_STORAGE_PROPERTIES: usize = 4_096;

/// Base work allowance for container and stream scanning.
// resource-cap: MAX_CONTAINER_WORK = 4
pub(crate) const MAX_CONTAINER_WORK: usize = 256 * 1024;

/// One physical extent belonging to a logical stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extent {
    pub(crate) phys_off: u32,
    pub(crate) phys_len: u32,
    pub(crate) trailing_word: u32,
}

impl Extent {
    pub(crate) fn range(self, base: usize) -> Option<Range<usize>> {
        let start = base.checked_add(index_from_u32(self.phys_off))?;
        let end = start.checked_add(index_from_u32(self.phys_len))?;
        Some(start..end)
    }
}

/// One validated stream descriptor in a `CATIA_V5 CB0001` directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamDescriptor {
    pub(crate) name: String,
    pub(crate) logical_len: u32,
    pub(crate) extents: Vec<Extent>,
}

/// Parsed `CATIA_V5 CB0001` stream directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamDirectory {
    pub(crate) base: usize,
    pub(crate) descriptors: Vec<StreamDescriptor>,
    /// Names of the streams that state bytes past the end of the file.
    pub(crate) out_of_file: Vec<String>,
    pub(crate) has_end_sentinel: bool,
    pub(crate) capped: bool,
}

/// Semantic family of a `FINJPL  ` segment's big-endian type word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinjplKind {
    Storage,
    ProjectFlags,
    Other,
}

/// One bounded `FINJPL  ` segment located inside the outer body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinjplSegment {
    pub(crate) range: Range<usize>,
    pub(crate) type_word: u32,
    pub(crate) name: Option<String>,
}

impl FinjplSegment {
    pub(crate) fn kind(&self) -> FinjplKind {
        match self.type_word {
            0x0000_0080 | 0x0000_0082 | 0x0000_0084 | 0x0000_0086 | 0x0000_008e | 0x0000_0090
            | 0x0000_0092 => FinjplKind::Storage,
            0x0101_0001..=0x0101_0003 => FinjplKind::ProjectFlags,
            _ => FinjplKind::Other,
        }
    }
}

/// Storage properties extracted from `FINJPL` `ProjectFlags` segments.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct StorageProperties {
    pub(crate) document_name: Option<String>,
    pub(crate) external_references: Vec<String>,
    pub(crate) controls_omitted: bool,
}

/// Complete parsed outer `.cgr` container state.
#[derive(Debug)]
pub(crate) struct ParsedCgr {
    pub(crate) dir_offset: u32,
    pub(crate) dir_length: u32,
    pub(crate) hdr_flags: Option<[u8; 8]>,
    pub(crate) directory: Option<StreamDirectory>,
    pub(crate) is_standalone_cgr: bool,
    pub(crate) finjpl_segments: Vec<FinjplSegment>,
    pub(crate) storage_props: StorageProperties,
    pub(crate) summary_info: Option<SummaryInformation>,
    pub(crate) preview: Option<PreviewInfo>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

/// Detects standalone CATIA V5 `.cgr` containers within `bytes`.
///
/// Requires the `V5_CFV2\0` magic and an outer `CATIA_V5 CB0001\0` directory
/// contained within `bytes` that catalogues `SceneGraph` without `Data` and
/// without `MainDataStream`.
pub(crate) fn detect(bytes: &[u8]) -> Confidence {
    if !bytes.starts_with(OUTER_MAGIC) {
        return Confidence::No;
    }
    let Some(dir) = parse_outer_directory(bytes, 0, &mut Vec::new()) else {
        return Confidence::No;
    };
    if is_standalone_cgr_directory(&dir) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn is_standalone_cgr_directory(dir: &StreamDirectory) -> bool {
    is_standalone_cgr(|name| dir.descriptors.iter().any(|d| d.name == name))
}

/// Opens and inspects a `.cgr` container from `root`.
///
/// Returns `CodecError::WrongFormat` when `root` does not start with
/// `V5_CFV2\0`. Recovers truncated or unreadable `V5_CFV2\0` containers as
/// `cgr:unknown` with explicit losses.
pub(crate) fn open(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    work: &WorkBudget,
) -> Result<ParsedCgr, CodecError> {
    let data = root.window();
    if !data.starts_with(OUTER_MAGIC) {
        return Err(CodecError::WrongFormat(
            "input does not start with V5_CFV2\\0".to_owned(),
        ));
    }
    let mut losses = Vec::new();
    let dir_offset = View::u32_be_at(data, OUTER_DIR_OFFSET).unwrap_or(0);
    let dir_length = View::u32_be_at(data, OUTER_DIR_LENGTH).unwrap_or(0);
    let hdr_flags = data
        .get(OUTER_HDR_FLAGS..OUTER_HEADER_LEN)
        .and_then(|slice| <[u8; 8]>::try_from(slice).ok());

    if data.len() < OUTER_HEADER_LEN {
        losses.push(CgrLossCode::ContainerNoncanonical.note(format!(
            "V5_CFV2 header is truncated ({} bytes; expected at least {OUTER_HEADER_LEN})",
            data.len()
        )));
    } else {
        let canonical_ff = data
            .get(OUTER_FILL_FF..OUTER_FILL_00)
            .is_some_and(|slice| slice.iter().all(|b| *b == 0xff));
        let canonical_00 = data
            .get(OUTER_FILL_00..OUTER_HDR_FLAGS)
            .is_some_and(|slice| slice.iter().all(|b| *b == 0));
        if !canonical_ff || !canonical_00 {
            losses.push(CgrLossCode::ContainerNoncanonical.note(
                "outer V5_CFV2 header fill bytes deviate from canonical FF*8 / 00*32 layout",
            ));
        }
    }

    let mut noncanonical_reasons = Vec::new();
    let directory = parse_outer_directory(data, 0, &mut noncanonical_reasons);
    for reason in noncanonical_reasons {
        losses.push(CgrLossCode::ContainerNoncanonical.note(reason));
    }

    let Some(ref dir) = directory else {
        losses.push(CgrLossCode::DirectoryUnreadable.note(format!(
            "outer CATIA_V5 CB0001 directory at offset {dir_offset} length {dir_length} is absent or unreadable"
        )));
        return Ok(ParsedCgr {
            dir_offset,
            dir_length,
            hdr_flags,
            directory: None,
            is_standalone_cgr: false,
            finjpl_segments: Vec::new(),
            storage_props: StorageProperties::default(),
            summary_info: None,
            preview: None,
            losses,
            given_up: Vec::new(),
        });
    };

    for name in &dir.out_of_file {
        losses.push(CgrLossCode::StreamOutOfFile.note(format!(
            "outer stream {name} states bytes past the end of the file and is not read"
        )));
    }
    if dir.capped {
        losses.push(
            CgrLossCode::BodyScanCapped
                .note("outer CATIA_V5 CB0001 directory scan reached its descriptor or byte bound"),
        );
    }
    if !dir.has_end_sentinel {
        losses.push(
            CgrLossCode::ContainerNoncanonical
                .note("outer CATIA_V5 CB0001 directory lacks the trailing CB__END sentinel"),
        );
    }
    let dir_end = index_from_u32(dir_offset).checked_add(index_from_u32(dir_length));
    if let Some(end) = dir_end {
        if let Some(trailing) = data.len().checked_sub(end) {
            if trailing > 0 {
                losses.push(CgrLossCode::ContainerNoncanonical.note(format!(
                    "outer file carries {trailing} trailing byte(s) after the directory"
                )));
            }
        }
    }
    if has_noncanonical_extent_words(dir) {
        losses.push(CgrLossCode::ContainerNoncanonical.note(
            "outer stream directory contains extent trailing words outside zero and 1..=k ordinal forms",
        ));
    }

    let is_cgr = is_standalone_cgr_directory(dir);
    if !is_cgr {
        losses.push(CgrLossCode::DirectoryUnreadable.note(
            "outer V5_CFV2 directory does not match standalone CGR layout (SceneGraph without Data or MainDataStream)",
        ));
    }

    let body_range = outer_body_range(data, dir_offset, dir_length);
    let finjpl_segments = if let Some(range) = body_range {
        scan_finjpl_segments(data, range, work, &mut losses)
    } else {
        Vec::new()
    };
    let storage_props = extract_storage_properties(data, &finjpl_segments, work, &mut losses);
    if storage_props.controls_omitted {
        losses.push(CgrLossCode::MetadataHeaderControlsOmitted.note(
            "control characters were omitted from CATStorageProperty document name or external reference strings",
        ));
    }

    let mut given_up = Vec::new();
    let summary_info = extract_summary_information(ctx, data, dir, &mut losses, &mut given_up)?;
    let preview = extract_preview(ctx, data, dir, &mut losses, &mut given_up)?;

    Ok(ParsedCgr {
        dir_offset,
        dir_length,
        hdr_flags,
        directory,
        is_standalone_cgr: is_cgr,
        finjpl_segments,
        storage_props,
        summary_info,
        preview,
        losses,
        given_up,
    })
}

/// Reconstructs the uniquely largest outer `SceneGraph` logical stream, if any.
pub(crate) fn scene_graph_bytes<'a>(
    ctx: &DecodeContext<'_>,
    data: &'a [u8],
    dir: &StreamDirectory,
) -> Result<Option<Cow<'a, [u8]>>, CodecError> {
    let Some(sg_desc) = unique_largest_descriptor(dir, "SceneGraph") else {
        return Ok(None);
    };
    reconstruct_stream(ctx, data, sg_desc, dir.base).map(Some)
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().checked_mul(2).unwrap_or(0));
    for &byte in bytes {
        if let Some(&hi) = HEX.get(usize::from(byte >> 4)) {
            out.push(char::from(hi));
        }
        if let Some(&lo) = HEX.get(usize::from(byte & 0x0f)) {
            out.push(char::from(lo));
        }
    }
    out
}

pub(crate) fn stream_role(name: &str) -> cadmpeg_core::container::ContainerRole {
    use cadmpeg_core::container::ContainerRole;
    match name {
        "SceneGraph" => ContainerRole::ModelData,
        "Header" | "CATPropertySets" | "CATDocumentProperty" => ContainerRole::Metadata,
        "CATPreview" => ContainerRole::Preview,
        _ => ContainerRole::Other,
    }
}

/// Parses a `CATIA_V5 CB0001\0` outer (or nested) stream directory from `data`.
pub(crate) fn parse_outer_directory(
    data: &[u8],
    base: usize,
    noncanonical: &mut Vec<String>,
) -> Option<StreamDirectory> {
    let header_slice = data.get(base..)?;
    if !header_slice.starts_with(OUTER_MAGIC) {
        return None;
    }
    let dir_off = index_from_u32(View::u32_be_at(header_slice, OUTER_DIR_OFFSET)?);
    let dir_len = index_from_u32(View::u32_be_at(header_slice, OUTER_DIR_LENGTH)?);
    if dir_len < DIR_MAGIC.len() {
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
    let mut out_of_file = Vec::new();
    let mut count_at = DESC_EXTENT_COUNT;
    while count_at < scan_len {
        let Some(desc_offset) = count_at.checked_sub(DESC_EXTENT_COUNT) else {
            break;
        };
        if let Some(extents) = parse_extents(dir_bytes, desc_offset, base) {
            if descriptors.len().checked_add(out_of_file.len()) == Some(MAX_DESCRIPTORS) {
                capped = true;
                break;
            }
            let logical_len = desc_offset
                .checked_add(DESC_LOGICAL_LEN)
                .and_then(|off| View::u32_be_at(dir_bytes, off))
                .unwrap_or(0);
            let name = descriptor_name(dir_bytes, desc_offset);
            let within = extents.iter().all(|extent| {
                extent
                    .range(base)
                    .is_some_and(|held| held.end <= data.len())
            });
            if within {
                descriptors.push(StreamDescriptor {
                    name,
                    logical_len,
                    extents,
                });
            } else if !name.is_empty() {
                out_of_file.push(name);
            }
        }
        let Some(next_count_at) = count_at.checked_add(1) else {
            break;
        };
        count_at = next_count_at;
    }

    if descriptors.is_empty() {
        return None;
    }
    let has_end_sentinel = find(dir_bytes, DIR_END_SENTINEL).is_some();
    Some(StreamDirectory {
        base,
        descriptors,
        out_of_file,
        has_end_sentinel,
        capped,
    })
}

fn parse_extents(
    dir_bytes: &[u8],
    desc_offset: usize,
    physical_base: usize,
) -> Option<Vec<Extent>> {
    let count_at = desc_offset.checked_add(DESC_EXTENT_COUNT)?;
    let count = index_from_u32(View::u32_be_at(dir_bytes, count_at)?);
    let logical_len = index_from_u32(View::u32_be_at(
        dir_bytes,
        desc_offset.checked_add(DESC_LOGICAL_LEN)?,
    )?);
    let stored = dir_bytes.len().checked_sub(count_at.checked_add(4)?)?;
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
        let entry_off = count_at
            .checked_add(4)?
            .checked_add(EXTENT_LEN.checked_mul(index)?)?;
        let phys_off = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_PHYS_OFF)?)?;
        let phys_len = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_PHYS_LEN)?)?;
        let log_len = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_LOG_LEN)?)?;
        let log_off = View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_LOG_OFF)?)?;
        let trailing_word =
            View::u32_be_at(dir_bytes, entry_off.checked_add(EXTENT_TRAILING_WORD)?)?;

        let phys_len_usize = index_from_u32(phys_len);
        let log_off_usize = index_from_u32(log_off);
        physical_base
            .checked_add(index_from_u32(phys_off))
            .and_then(|start| start.checked_add(phys_len_usize))?;
        sum_len = sum_len.checked_add(phys_len_usize)?;
        if phys_len == 0
            || log_len != phys_len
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
        if header_name
            .get(name_len)
            .is_some_and(|b| (0x20..0x7f).contains(b))
            && header_name.get(hi_idx) == Some(&0)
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
    header_name
        .get(..name_len)
        .map_or_else(String::new, decode_utf16le_ascii)
}

fn decode_utf16le_ascii(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        if let [lo, _] = *pair {
            out.push(char::from(lo));
        }
    }
    out
}

fn has_noncanonical_extent_words(dir: &StreamDirectory) -> bool {
    for desc in &dir.descriptors {
        let all_zero = desc.extents.iter().all(|e| e.trailing_word == 0);
        let ordinal = desc.extents.iter().enumerate().all(|(i, e)| {
            u64::from(e.trailing_word) == u64_from_index(i).checked_add(1).unwrap_or(0)
        });
        if !all_zero && !ordinal {
            return true;
        }
    }
    false
}

fn unique_largest_descriptor<'a>(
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

fn reconstruct_stream<'a>(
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

fn outer_body_range(data: &[u8], dir_offset: u32, dir_length: u32) -> Option<Range<usize>> {
    if data.len() < OUTER_HEADER_LEN {
        return None;
    }
    let d = index_from_u32(dir_offset);
    let p = index_from_u32(dir_length);
    let ff_and_zero = data
        .get(OUTER_FILL_FF..OUTER_FILL_00)
        .is_some_and(|s| s.iter().all(|b| *b == 0xff))
        && data
            .get(OUTER_FILL_00..OUTER_HDR_FLAGS)
            .is_some_and(|s| s.iter().all(|b| *b == 0));
    let start = if ff_and_zero || p <= OUTER_HEADER_LEN || p >= d {
        OUTER_HEADER_LEN
    } else {
        p
    };
    (start < d && d <= data.len()).then_some(start..d)
}

fn scan_finjpl_segments(
    data: &[u8],
    range: Range<usize>,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Vec<FinjplSegment> {
    let mut positions = Vec::new();
    let mut search = range.start;
    while let Some(probe_end) = search.checked_add(FINJPL_MARKER.len()) {
        if probe_end > range.end {
            break;
        }
        if !work.charge() {
            losses.push(
                CgrLossCode::BodyScanCapped
                    .note("outer FINJPL segment scan reached its work bound"),
            );
            break;
        }
        let Some(haystack) = data.get(..range.end) else {
            break;
        };
        let Some(pos) = find_from(haystack, FINJPL_MARKER, search) else {
            break;
        };
        positions.push(pos);
        if positions.len() >= MAX_FINJPL_SEGMENTS {
            losses.push(
                CgrLossCode::BodyScanCapped
                    .note("outer FINJPL segment scan reached its maximum segment count"),
            );
            break;
        }
        let Some(next_search) = pos.checked_add(FINJPL_MARKER.len()) else {
            break;
        };
        search = next_search;
    }
    let mut segments = Vec::new();
    if segments.try_reserve_exact(positions.len()).is_err() {
        losses.push(
            CgrLossCode::BodyScanCapped.note("outer FINJPL segment list allocation was refused"),
        );
        return segments;
    }
    for (idx, &pos) in positions.iter().enumerate() {
        let Some(type_word) = pos
            .checked_add(FINJPL_MARKER.len())
            .and_then(|off| View::u32_be_at(data, off))
        else {
            continue;
        };
        let end = idx
            .checked_add(1)
            .and_then(|next| positions.get(next))
            .copied()
            .unwrap_or(range.end);
        let name = finjpl_primary_name(data, pos, end);
        segments.push(FinjplSegment {
            range: pos..end,
            type_word,
            name,
        });
    }
    segments
}

fn finjpl_primary_name(data: &[u8], pos: usize, end: usize) -> Option<String> {
    let length = index_from_u32(View::u32_be_at(data, pos.checked_add(12)?)?);
    let start = pos.checked_add(17)?;
    let name_end = start.checked_add(length)?;
    if data.get(pos.checked_add(16)?) != Some(&0) || name_end > end {
        return None;
    }
    let bytes = data.get(start..name_end)?;
    if bytes.is_empty() || !bytes.iter().all(|b| matches!(b, 0x20..=0x7e)) {
        return None;
    }
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn extract_storage_properties(
    data: &[u8],
    segments: &[FinjplSegment],
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> StorageProperties {
    const STORAGE: &[u8] = b"\x34\x12CATStorageProperty";
    let mut props = StorageProperties::default();
    let mut identities = Vec::new();
    let mut scanned = 0usize;

    for segment in segments
        .iter()
        .filter(|s| s.kind() == FinjplKind::ProjectFlags)
    {
        let Some(bytes) = data.get(segment.range.clone()) else {
            continue;
        };
        let mut cursor = 0usize;
        while let Some(probe_end) = cursor.checked_add(STORAGE.len()) {
            if probe_end > bytes.len() {
                break;
            }
            if !work.charge() || scanned >= MAX_STORAGE_PROPERTIES {
                losses.push(CgrLossCode::BodyScanCapped.note(
                    "CATStorageProperty scan inside ProjectFlags segments reached its bound",
                ));
                return props;
            }
            let Some(pos) = find_from(bytes, STORAGE, cursor) else {
                break;
            };
            let Some(next_scanned) = scanned.checked_add(1) else {
                losses.push(CgrLossCode::BodyScanCapped.note(
                    "CATStorageProperty scan inside ProjectFlags segments reached its bound",
                ));
                return props;
            };
            scanned = next_scanned;
            if let Some(item) = parse_storage_property(bytes, pos) {
                match item {
                    ParsedStorageProp::Identity(raw) => {
                        let (clean, omitted) = metadata::strip_controls(&raw);
                        props.controls_omitted |= omitted;
                        identities.push(clean);
                    }
                    ParsedStorageProp::External(raw) => {
                        let (clean, omitted) = metadata::strip_controls(&raw);
                        props.controls_omitted |= omitted;
                        props.external_references.push(clean);
                    }
                }
            }
            let Some(next_cursor) = pos.checked_add(STORAGE.len()) else {
                break;
            };
            cursor = next_cursor;
        }
    }
    if let [name] = identities.as_slice() {
        if !name.is_empty() {
            props.document_name = Some(name.clone());
        }
    }
    props
}

enum ParsedStorageProp {
    Identity(String),
    External(String),
}

fn parse_storage_property(data: &[u8], start: usize) -> Option<ParsedStorageProp> {
    let mut at = start;
    (length_prefixed_ascii(data, &mut at)? == "CATStorageProperty").then_some(())?;
    (take_at(data, &mut at, 6)? == [0x80, 0x01, 0, 0, 0, 0]).then_some(())?;
    (take_at(data, &mut at, 9)? == [0x22, 0x0c, 0, 0, 0, 0x34, 0x01, 0x01, 0x00]).then_some(())?;
    (length_prefixed_ascii(data, &mut at)? == "CATUnicodeString").then_some(())?;
    (take_at(data, &mut at, 6)? == [0xa0, 0x02, 0, 0, 0, 0]).then_some(())?;
    (length_prefixed_ascii(data, &mut at)? == "CATIA").then_some(())?;
    (take_at(data, &mut at, 1)? == [0x9f]).then_some(())?;
    (take_at(data, &mut at, 6)? == [0xa0, 0x02, 0, 0, 0, 0]).then_some(())?;
    let target = length_prefixed_ascii(data, &mut at)?;
    (data.get(at) == Some(&0x9f)).then_some(())?;
    let tail = at.checked_add(1)?;
    let tail_tag_end = tail.checked_add(2)?;
    let tail_zero_end = tail.checked_add(18)?;
    if data.get(tail..tail_tag_end) == Some(&[0x3b, 0x10])
        && data
            .get(tail_tag_end..tail_zero_end)
            .is_some_and(|b| b.iter().all(|v| *v == 0))
    {
        if target.is_empty() || is_catia_document_name(target) {
            return Some(ParsedStorageProp::Identity(target.to_owned()));
        }
        return None;
    }
    if is_null_pointer(data, tail) || !is_catia_document_name(target) {
        return None;
    }
    Some(ParsedStorageProp::External(target.to_owned()))
}

fn length_prefixed_ascii<'a>(data: &'a [u8], at: &mut usize) -> Option<&'a str> {
    (data.get(*at) == Some(&0x34)).then_some(())?;
    let len = usize::from(*data.get((*at).checked_add(1)?)?);
    let mut start = (*at).checked_add(2)?;
    let slice = cadmpeg_core::bytes::take_at(data, &mut start, len)?;
    *at = start;
    slice
        .is_ascii()
        .then(|| std::str::from_utf8(slice).ok())
        .flatten()
}

fn is_null_pointer(data: &[u8], at: usize) -> bool {
    if data.get(at) != Some(&0x00) {
        return false;
    }
    let Some(mut cursor) = at.checked_add(1) else {
        return false;
    };
    length_prefixed_ascii(data, &mut cursor) == Some("__NULL_POINTER")
}

fn is_catia_document_name(value: &str) -> bool {
    [".catpart", ".catproduct", ".catshape", ".cgr"]
        .iter()
        .any(|ext| {
            value
                .len()
                .checked_sub(ext.len())
                .and_then(|start| value.get(start..))
                .is_some_and(|tail| tail.eq_ignore_ascii_case(ext))
        })
}

pub(crate) fn descriptor_part<'a>(
    data: &'a [u8],
    desc: &StreamDescriptor,
    base: usize,
) -> Part<'a> {
    let (offset, slice) = desc
        .extents
        .first()
        .and_then(|ext| {
            let range = ext.range(base)?;
            Some((u64_from_index(range.start), data.get(range)?))
        })
        .unwrap_or((0, &[]));
    Part::at("cgr", "stream", offset, slice, [ArenaClass::Model]).named(desc.name.clone())
}

fn extract_summary_information(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    dir: &StreamDirectory,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<SummaryInformation>, CodecError> {
    let mut summaries = Vec::new();
    let mut saw_stream = false;
    for desc in dir
        .descriptors
        .iter()
        .filter(|d| d.name == "CATPropertySets")
    {
        saw_stream = true;
        match ctx.run_part(|| reconstruct_stream(ctx, data, desc, dir.base))? {
            Ok(bytes) => {
                if let Some(parsed) = metadata::parse_summary(&bytes) {
                    if !summaries.contains(&parsed) {
                        summaries.push(parsed);
                    }
                }
            }
            Err(err) => {
                let part = descriptor_part(data, desc, dir.base);
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                losses.push(
                    CgrLossCode::MetadataUnreadable.note(
                        "outer CATPropertySets stream could not be reconstructed within bounds",
                    ),
                );
            }
        }
    }
    match summaries.len() {
        0 => Ok(None),
        1 => {
            let summary = summaries.remove(0);
            if summary.controls_omitted {
                losses.push(CgrLossCode::MetadataHeaderControlsOmitted.note(
                    "control characters were omitted from CATPropertySets summary text fields",
                ));
            }
            Ok(Some(summary))
        }
        _ => {
            if saw_stream {
                losses.push(CgrLossCode::MetadataUnreadable.note(
                    "outer CATPropertySets streams carry conflicting CATSummaryInformation records",
                ));
            }
            Ok(None)
        }
    }
}

fn extract_preview(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    dir: &StreamDirectory,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<PreviewInfo>, CodecError> {
    let Some(desc) = unique_largest_descriptor(dir, "CATPreview") else {
        return Ok(None);
    };
    let bytes = match ctx.run_part(|| reconstruct_stream(ctx, data, desc, dir.base))? {
        Ok(bytes) => bytes,
        Err(err) => {
            let part = descriptor_part(data, desc, dir.base);
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
            losses.push(
                CgrLossCode::PreviewUnreadable
                    .note("the CATPreview stream could not be reconstructed within bounds"),
            );
            return Ok(None);
        }
    };
    let preview = metadata::parse_preview(&bytes);
    if preview.is_none() && !metadata::preview_body(&bytes).is_empty() {
        losses.push(CgrLossCode::PreviewUnreadable.note(
            "the CATPreview stream holds no complete JPEG; the preview dimensions are not read",
        ));
    }
    Ok(preview)
}

#[cfg(test)]
mod tests {
    use super::is_catia_document_name;

    #[test]
    fn catia_document_name_handles_non_ascii_suffix_boundaries() {
        assert!(!is_catia_document_name("ééa"));
        assert!(!is_catia_document_name(""));
        assert!(is_catia_document_name("part.CGR"));
        assert!(is_catia_document_name("é.catpart"));
    }
}
