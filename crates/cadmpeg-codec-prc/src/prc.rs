// SPDX-License-Identifier: Apache-2.0
//! Bounded ISO 14739-1 PRC binary header, file-structure table, section
//! framing, and `ModelFileData` bitstream metadata reader.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, ParseError, View};
use cadmpeg_core::CodecError;

/// Three-byte ASCII signature at the start of every PRC stream and
/// `FileStructureHeader`.
pub(crate) const PRC_MAGIC: &[u8; 3] = b"PRC";

/// Minimum byte length of the fixed prefix of a PRC `FileHeader` or
/// `FileStructureHeader` (`3 + 4 + 4 + 16 + 16 + 4`).
pub(crate) const MIN_HEADER_PREFIX_LEN: usize = 47;
const MIN_HEADER_PREFIX_LEN_U32: u32 = 47;

/// Entity type identifier for `PRC_TYPE_ASM_ModelFile` (ISO 14739-1).
pub(crate) const PRC_TYPE_ASM_MODEL_FILE: u32 = 301;

/// Entity type identifier for `PRC_TYPE_MISC_Attribute` (ISO 14739-1).
const PRC_TYPE_MISC_ATTRIBUTE: u32 = 201;

/// Attribute title carrying the internal PRC authoring version.
const INTERNAL_VERSION_ATTRIBUTE: &str = "__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion";

/// Maximum `FileStructureInformation` entries admitted in one PRC header.
// resource-cap: MAX_FILE_STRUCTURES = 2
pub(crate) const MAX_FILE_STRUCTURES: usize = 16_384;

/// Maximum section offset slots admitted per `FileStructureInformation`.
// resource-cap: MAX_SECTIONS_PER_STRUCTURE = 2
pub(crate) const MAX_SECTIONS_PER_STRUCTURE: usize = 64;

/// Maximum uncompressed auxiliary files admitted in one header block.
// resource-cap: MAX_UNCOMPRESSED_FILES = 2
pub(crate) const MAX_UNCOMPRESSED_FILES: usize = 1_024;

/// Maximum attribute groups read from `ModelFileData`.
// resource-cap: MAX_MODEL_FILE_ATTRIBUTES = 2
const MAX_MODEL_FILE_ATTRIBUTES: usize = 256;

/// Maximum key-value pairs read from one `ModelFileData` attribute group.
// resource-cap: MAX_MODEL_FILE_PAIRS = 2
const MAX_MODEL_FILE_PAIRS: usize = 256;

/// Maximum byte length of a single string decoded from a PRC bitstream.
// resource-cap: MAX_BITSTREAM_STRING_BYTES = 2
const MAX_BITSTREAM_STRING_BYTES: usize = 4_096;

/// Maximum schema entries skipped before `PRC_TYPE_ASM_ModelFile`.
// resource-cap: MAX_SCHEMA_ENTRIES = 2
const MAX_SCHEMA_ENTRIES: usize = 256;

/// Local parse error converted into [`CodecError`].
struct PrcParseError(String);

impl From<ParseError> for PrcParseError {
    fn from(error: ParseError) -> Self {
        Self(CodecError::from(error).to_string())
    }
}

impl From<PrcParseError> for CodecError {
    fn from(error: PrcParseError) -> Self {
        Self::Malformed(error.0)
    }
}

/// Ordered section roles inside one ISO 14739-1 `FileStructure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionKind {
    /// Section 0: uncompressed `FileStructureHeader`.
    Header,
    /// Section 1: compressed `FileStructureGlobals` (`303`).
    Globals,
    /// Section 2: compressed `FileStructureTree` (`304`).
    Tree,
    /// Section 3: compressed `FileStructureTessellation` (`305`).
    Tessellation,
    /// Section 4: compressed `FileStructureGeometry` (`306`).
    Geometry,
    /// Section 5: compressed `FileStructureExtraGeometry` (`307`).
    ExtraGeometry,
    /// Section 6+: extension section slot.
    Extra(usize),
}

impl SectionKind {
    pub(crate) const fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Header,
            1 => Self::Globals,
            2 => Self::Tree,
            3 => Self::Tessellation,
            4 => Self::Geometry,
            5 => Self::ExtraGeometry,
            other => Self::Extra(other),
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Header => "header".to_owned(),
            Self::Globals => "globals".to_owned(),
            Self::Tree => "tree".to_owned(),
            Self::Tessellation => "tessellation".to_owned(),
            Self::Geometry => "geometry".to_owned(),
            Self::ExtraGeometry => "extra-geometry".to_owned(),
            Self::Extra(index) => format!("section-{index}"),
        }
    }
}

/// One uncompressed auxiliary file block stored in a PRC header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UncompressedBlock {
    pub(crate) offset: usize,
    pub(crate) size: u32,
}

/// One `FileStructureInformation` descriptor from the PRC `FileHeader`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStructureInfo {
    pub(crate) uuid: [u32; 4],
    pub(crate) reserved: u32,
    pub(crate) section_offsets: Vec<u32>,
}

/// Parsed global `FileHeader` of an ISO 14739-1 PRC stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrcHeader {
    pub(crate) minimal_version_for_read: u32,
    pub(crate) authoring_version: u32,
    pub(crate) file_structure_uuid: [u32; 4],
    pub(crate) application_uuid: [u32; 4],
    pub(crate) file_structures: Vec<FileStructureInfo>,
    pub(crate) model_file_offset: u32,
    pub(crate) file_size: u32,
    pub(crate) uncompressed_files: Vec<UncompressedBlock>,
    pub(crate) header_end: usize,
}

/// Parsed `FileStructureHeader` (section 0 of a `FileStructure`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStructureHeader {
    pub(crate) minimal_version_for_read: u32,
    pub(crate) authoring_version: u32,
    pub(crate) file_structure_uuid: [u32; 4],
    pub(crate) application_uuid: [u32; 4],
    pub(crate) uncompressed_files: Vec<UncompressedBlock>,
    pub(crate) header_len: usize,
}

/// One framed section byte span inside a PRC stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SectionSpan {
    pub(crate) kind: SectionKind,
    pub(crate) start: usize,
    pub(crate) end: usize,
    len: usize,
}

impl SectionSpan {
    pub(crate) const fn len(self) -> usize {
        self.len
    }
}

/// Metadata extracted from the compressed `ModelFileData` bitstream.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ModelFileMetadata {
    pub(crate) schema_entry_count: u32,
    pub(crate) entity_type: u32,
    pub(crate) internal_version: Option<i32>,
    pub(crate) model_name: Option<String>,
}

/// Returns whether `bytes` begins with a structurally valid ISO 14739-1 PRC
/// global header prefix.
pub(crate) fn looks_like_prc_header(bytes: &[u8]) -> bool {
    if bytes.len() < MIN_HEADER_PREFIX_LEN {
        return false;
    }
    if bytes.get(..3) != Some(PRC_MAGIC.as_slice()) {
        return false;
    }
    let Some(min_ver) = View::u32_le_at(bytes, 3) else {
        return false;
    };
    let Some(auth_ver) = View::u32_le_at(bytes, 7) else {
        return false;
    };
    let Some(file_structure_count) = View::u32_le_at(bytes, 43) else {
        return false;
    };
    if min_ver == 0 || auth_ver < min_ver {
        return false;
    }
    let Ok(fs_count) = usize::try_from(file_structure_count) else {
        return false;
    };
    if fs_count == 0 || fs_count > MAX_FILE_STRUCTURES {
        return false;
    }

    // Validate the first FileStructureInformation table whenever present in the
    // available prefix to reject accidental 3-byte ASCII coincidences.
    let mut cursor = MIN_HEADER_PREFIX_LEN;
    let mut first_section_offset = None;
    for index in 0..fs_count {
        let Some(n_sec_offset) = cursor.checked_add(20) else {
            return false;
        };
        let Some(after_n_sec) = n_sec_offset.checked_add(4) else {
            return false;
        };
        if after_n_sec > bytes.len() {
            return index > 0 || fs_count == 1;
        }
        let Some(n_sec_u32) = View::u32_le_at(bytes, n_sec_offset) else {
            return false;
        };
        let Ok(n_sec) = usize::try_from(n_sec_u32) else {
            return false;
        };
        if n_sec == 0 || n_sec > MAX_SECTIONS_PER_STRUCTURE {
            return false;
        }
        let Some(offsets_bytes) = n_sec.checked_mul(4) else {
            return false;
        };
        let Some(next_cursor) = after_n_sec.checked_add(offsets_bytes) else {
            return false;
        };
        if next_cursor > bytes.len() {
            return true;
        }
        let mut prev_offset = None;
        for slot in 0..n_sec {
            let Some(slot_offset) = slot.checked_mul(4) else {
                return false;
            };
            let Some(pos) = after_n_sec.checked_add(slot_offset) else {
                return false;
            };
            let Some(offset) = View::u32_le_at(bytes, pos) else {
                return false;
            };
            if offset < MIN_HEADER_PREFIX_LEN_U32 {
                return false;
            }
            if let Some(prev) = prev_offset {
                if offset < prev {
                    return false;
                }
            } else if index == 0 {
                first_section_offset = usize::try_from(offset).ok();
            }
            prev_offset = Some(offset);
        }
        cursor = next_cursor;
    }

    let Some(trailer_end) = cursor.checked_add(12) else {
        return false;
    };
    if trailer_end <= bytes.len() {
        let Some(model_file_offset) = View::u32_le_at(bytes, cursor) else {
            return false;
        };
        let Some(file_size_offset) = cursor.checked_add(4) else {
            return false;
        };
        let Some(file_size) = View::u32_le_at(bytes, file_size_offset) else {
            return false;
        };
        if file_size == 0 || model_file_offset >= file_size {
            return false;
        }
        if let Ok(trailer_u32) = u32::try_from(trailer_end) {
            if file_size < trailer_u32 {
                return false;
            }
        }
    }

    if let Some(first_offset) = first_section_offset {
        if let Some(magic_end) = first_offset.checked_add(3) {
            if magic_end <= bytes.len() && bytes.get(first_offset..magic_end) != Some(PRC_MAGIC) {
                return false;
            }
        }
    }
    true
}

/// Slices a sub-view using offsets relative to `view.start()`.
pub(crate) fn relative_child(view: View<'_>, rel_start: usize, rel_end: usize) -> Option<View<'_>> {
    let abs_start = view.start().checked_add(rel_start)?;
    let abs_end = view.start().checked_add(rel_end)?;
    view.child(abs_start, abs_end)
}

/// Parses the global ISO 14739-1 PRC `FileHeader` from `root`.
pub(crate) fn parse_header(root: View<'_>) -> Result<PrcHeader, CodecError> {
    parse_header_inner(root).map_err(CodecError::from)
}

fn parse_header_inner(mut view: View<'_>) -> Result<PrcHeader, PrcParseError> {
    let magic = view.req_take(3)?;
    if magic != PRC_MAGIC {
        return Err(PrcParseError(
            "input does not open with the PRC signature".into(),
        ));
    }
    let minimal_version_for_read = view.req_u32_le()?;
    let authoring_version = view.req_u32_le()?;
    if minimal_version_for_read == 0 || authoring_version < minimal_version_for_read {
        return Err(PrcParseError(format!(
            "invalid PRC version pair ({minimal_version_for_read}, {authoring_version})"
        )));
    }
    let file_structure_uuid = read_uuid(&mut view)?;
    let application_uuid = read_uuid(&mut view)?;
    let fs_count_u32 = view.req_u32_le()?;
    let fs_count = usize::try_from(fs_count_u32)
        .map_err(|_| PrcParseError("PRC file_structure count overflows usize".into()))?;
    if fs_count == 0 {
        return Err(PrcParseError(
            "PRC header declares zero file structures".into(),
        ));
    }
    if fs_count > MAX_FILE_STRUCTURES {
        return Err(PrcParseError(format!(
            "PRC header declares {fs_count} file structures, exceeding {MAX_FILE_STRUCTURES}"
        )));
    }
    let counted = view
        .counted(u64::from(fs_count_u32), 24)
        .ok_or_else(|| PrcParseError("PRC file structure table exceeds remaining bytes".into()))?;
    let mut file_structures = Vec::with_capacity(counted.get());
    for _ in 0..counted.get() {
        let uuid = read_uuid(&mut view)?;
        let reserved = view.req_u32_le()?;
        let n_offsets_u32 = view.req_u32_le()?;
        let n_offsets = usize::try_from(n_offsets_u32)
            .map_err(|_| PrcParseError("PRC section count overflows usize".into()))?;
        if n_offsets == 0 || n_offsets > MAX_SECTIONS_PER_STRUCTURE {
            return Err(PrcParseError(format!(
                "PRC file structure declares {n_offsets} sections (expected 1..={MAX_SECTIONS_PER_STRUCTURE})"
            )));
        }
        let sec_counted = view.counted(u64::from(n_offsets_u32), 4).ok_or_else(|| {
            PrcParseError("PRC section offset table exceeds remaining bytes".into())
        })?;
        let mut section_offsets = Vec::with_capacity(sec_counted.get());
        for _ in 0..sec_counted.get() {
            section_offsets.push(view.req_u32_le()?);
        }
        file_structures.push(FileStructureInfo {
            uuid,
            reserved,
            section_offsets,
        });
    }
    let model_file_offset = view.req_u32_le()?;
    let file_size = view.req_u32_le()?;
    let uncompressed_files = read_uncompressed_blocks(&mut view)?;
    let header_end = view.read_len();
    let header_end_u64 = u64_from_index(header_end);
    if u64::from(file_size) < header_end_u64 {
        return Err(PrcParseError(format!(
            "PRC file_size ({file_size}) is smaller than header length ({header_end})"
        )));
    }
    if u64::from(model_file_offset) < header_end_u64 || model_file_offset >= file_size {
        return Err(PrcParseError(format!(
            "PRC model_file_offset ({model_file_offset}) lies outside header..file_size ({header_end}..{file_size})"
        )));
    }
    Ok(PrcHeader {
        minimal_version_for_read,
        authoring_version,
        file_structure_uuid,
        application_uuid,
        file_structures,
        model_file_offset,
        file_size,
        uncompressed_files,
        header_end,
    })
}

/// Parses one `FileStructureHeader` at `start..end` within `stream`.
pub(crate) fn parse_structure_header(
    stream: View<'_>,
    start: usize,
    end: usize,
) -> Result<FileStructureHeader, CodecError> {
    let slice = relative_child(stream, start, end).ok_or_else(|| {
        CodecError::Malformed("FileStructureHeader span lies outside stream".into())
    })?;
    parse_structure_header_inner(slice).map_err(CodecError::from)
}

fn parse_structure_header_inner(mut view: View<'_>) -> Result<FileStructureHeader, PrcParseError> {
    let magic = view.req_take(3)?;
    if magic != PRC_MAGIC {
        return Err(PrcParseError(
            "FileStructureHeader does not open with the PRC signature".into(),
        ));
    }
    let minimal_version_for_read = view.req_u32_le()?;
    let authoring_version = view.req_u32_le()?;
    let file_structure_uuid = read_uuid(&mut view)?;
    let application_uuid = read_uuid(&mut view)?;
    let uncompressed_files = read_uncompressed_blocks(&mut view)?;
    let header_len = view.read_len();
    Ok(FileStructureHeader {
        minimal_version_for_read,
        authoring_version,
        file_structure_uuid,
        application_uuid,
        uncompressed_files,
        header_len,
    })
}

/// Computes bounded section byte spans for file structure `index` within a
/// stream of length `stream_len`.
pub(crate) fn structure_section_spans(
    header: &PrcHeader,
    index: usize,
    stream_len: usize,
) -> Result<Vec<SectionSpan>, CodecError> {
    let info = header.file_structures.get(index).ok_or_else(|| {
        CodecError::Malformed(format!("PRC file structure index {index} out of range"))
    })?;
    let effective_limit = usize::try_from(header.file_size)
        .unwrap_or(stream_len)
        .min(stream_len);
    let structure_end = if let Some(next) = index
        .checked_add(1)
        .and_then(|next_idx| header.file_structures.get(next_idx))
    {
        let next_start = next.section_offsets.first().copied().ok_or_else(|| {
            CodecError::Malformed("next PRC file structure has no sections".into())
        })?;
        usize::try_from(next_start)
            .map_err(|_| CodecError::Malformed("PRC section offset overflows usize".into()))?
    } else {
        usize::try_from(header.model_file_offset)
            .map_err(|_| CodecError::Malformed("PRC model_file_offset overflows usize".into()))?
    };
    if structure_end > effective_limit {
        return Err(CodecError::Malformed(format!(
            "PRC file structure {index} end ({structure_end}) exceeds stream length ({effective_limit})"
        )));
    }
    let mut spans = Vec::with_capacity(info.section_offsets.len());
    for (slot, &raw_start) in info.section_offsets.iter().enumerate() {
        let start = usize::try_from(raw_start)
            .map_err(|_| CodecError::Malformed("PRC section offset overflows usize".into()))?;
        let end = if let Some(&raw_next) = slot
            .checked_add(1)
            .and_then(|next_slot| info.section_offsets.get(next_slot))
        {
            usize::try_from(raw_next)
                .map_err(|_| CodecError::Malformed("PRC section offset overflows usize".into()))?
        } else {
            structure_end
        };
        let Some(len) = end.checked_sub(start) else {
            return Err(CodecError::Malformed(format!(
                "PRC file structure {index} section {slot} span {start}..{end} is invalid for stream length {effective_limit}"
            )));
        };
        if start < header.header_end || end > effective_limit {
            return Err(CodecError::Malformed(format!(
                "PRC file structure {index} section {slot} span {start}..{end} is invalid for stream length {effective_limit}"
            )));
        }
        spans.push(SectionSpan {
            kind: SectionKind::from_index(slot),
            start,
            end,
            len,
        });
    }
    Ok(spans)
}

/// Computes the byte span of `ModelFileData` within a stream of length
/// `stream_len`.
pub(crate) fn model_file_span(
    header: &PrcHeader,
    stream_len: usize,
) -> Result<(usize, usize), CodecError> {
    let start = usize::try_from(header.model_file_offset)
        .map_err(|_| CodecError::Malformed("PRC model_file_offset overflows usize".into()))?;
    let declared_end = usize::try_from(header.file_size)
        .map_err(|_| CodecError::Malformed("PRC file_size overflows usize".into()))?;
    if start >= stream_len || declared_end > stream_len || declared_end <= start {
        return Err(CodecError::Malformed(format!(
            "PRC ModelFileData span {start}..{declared_end} lies outside stream length {stream_len}"
        )));
    }
    Ok((start, declared_end))
}

/// Formats a 4-word PRC UUID as hyphen-separated lowercase hexadecimal.
pub(crate) fn format_uuid(uuid: [u32; 4]) -> String {
    format!(
        "{:08x}-{:08x}-{:08x}-{:08x}",
        uuid[0], uuid[1], uuid[2], uuid[3]
    )
}

/// Reads the header, internal version attribute, and model name from an
/// inflated `ModelFileData` bitstream (ISO 14739-1 §6.3 / §7.1).
pub(crate) fn read_model_file_metadata(bytes: &[u8]) -> Result<ModelFileMetadata, CodecError> {
    let mut reader = BitReader::new(bytes);
    let schema_entry_count = reader.read_u32()?;
    let Ok(schema_count) = usize::try_from(schema_entry_count) else {
        return Err(CodecError::Malformed(
            "PRC ModelFileData schema count overflows usize".into(),
        ));
    };
    if schema_count > MAX_SCHEMA_ENTRIES {
        return Err(CodecError::Malformed(format!(
            "PRC ModelFileData declares {schema_entry_count} schema entries"
        )));
    }
    if schema_entry_count > 0 {
        // Schema patching precedes the entity stream when non-empty; record
        // the schema count without speculating past unknown schema tokens.
        return Ok(ModelFileMetadata {
            schema_entry_count,
            entity_type: 0,
            internal_version: None,
            model_name: None,
        });
    }

    let entity_type = reader.read_u32()?;
    if entity_type != PRC_TYPE_ASM_MODEL_FILE {
        return Err(CodecError::Malformed(format!(
            "PRC ModelFileData starts with entity type {entity_type}, expected {PRC_TYPE_ASM_MODEL_FILE}"
        )));
    }

    let attr_count_u32 = reader.read_u32()?;
    let attr_count = usize::try_from(attr_count_u32)
        .map_err(|_| CodecError::Malformed("PRC attribute count overflows usize".into()))?;
    if attr_count > MAX_MODEL_FILE_ATTRIBUTES {
        return Err(CodecError::Malformed(format!(
            "PRC ModelFileData declares {attr_count} attributes, exceeding {MAX_MODEL_FILE_ATTRIBUTES}"
        )));
    }

    let mut internal_version = None;
    let mut skipped_unknown_pair = false;
    for _ in 0..attr_count {
        let attr_type = reader.read_u32()?;
        if attr_type != PRC_TYPE_MISC_ATTRIBUTE {
            return Err(CodecError::Malformed(format!(
                "unexpected PRC attribute type {attr_type}"
            )));
        }
        let title_is_int = reader.read_bit()?;
        let attr_title = if title_is_int {
            reader.skip_u32()?;
            None
        } else {
            Some(reader.read_string()?)
        };
        let pair_count_u32 = reader.read_u32()?;
        let pair_count = usize::try_from(pair_count_u32).map_err(|_| {
            CodecError::Malformed("PRC attribute pair count overflows usize".into())
        })?;
        if pair_count > MAX_MODEL_FILE_PAIRS {
            return Err(CodecError::Malformed(format!(
                "PRC attribute declares {pair_count} pairs, exceeding {MAX_MODEL_FILE_PAIRS}"
            )));
        }
        for _ in 0..pair_count {
            let pair_title_is_int = reader.read_bit()?;
            if pair_title_is_int {
                reader.skip_u32()?;
            } else {
                reader.skip_string()?;
            }
            let pair_type = reader.read_u32()?;
            match pair_type {
                1 => {
                    let value = reader.read_i32()?;
                    if attr_title.as_deref() == Some(INTERNAL_VERSION_ATTRIBUTE)
                        && internal_version.is_none()
                    {
                        internal_version = Some(value);
                    }
                }
                3 => {
                    reader.skip_u32()?;
                }
                4 => {
                    reader.skip_string()?;
                }
                _ => {
                    // Pair type 2 (ISO 14739-1 compressed IEEE double) or an
                    // unrecognized pair type requires full float bitstream
                    // decoding; stop before reading the model name.
                    skipped_unknown_pair = true;
                    break;
                }
            }
        }
        if skipped_unknown_pair {
            break;
        }
    }

    let model_name = if skipped_unknown_pair {
        None
    } else {
        let same_as_current = reader.read_bit()?;
        if same_as_current {
            None
        } else {
            let text = reader.read_string()?;
            if text.is_empty() {
                None
            } else {
                Some(text)
            }
        }
    };

    Ok(ModelFileMetadata {
        schema_entry_count,
        entity_type,
        internal_version,
        model_name,
    })
}

fn read_uuid(view: &mut View<'_>) -> Result<[u32; 4], PrcParseError> {
    Ok([
        view.req_u32_le()?,
        view.req_u32_le()?,
        view.req_u32_le()?,
        view.req_u32_le()?,
    ])
}

fn read_uncompressed_blocks(view: &mut View<'_>) -> Result<Vec<UncompressedBlock>, PrcParseError> {
    let count_u32 = view.req_u32_le()?;
    let count = usize::try_from(count_u32)
        .map_err(|_| PrcParseError("PRC uncompressed file count overflows usize".into()))?;
    if count > MAX_UNCOMPRESSED_FILES {
        return Err(PrcParseError(format!(
            "PRC header declares {count} uncompressed files, exceeding {MAX_UNCOMPRESSED_FILES}"
        )));
    }
    let counted = view.counted(u64::from(count_u32), 4).ok_or_else(|| {
        PrcParseError("PRC uncompressed file list exceeds remaining bytes".into())
    })?;
    let mut blocks = Vec::with_capacity(counted.get());
    for _ in 0..counted.get() {
        let size = view.req_u32_le()?;
        let size_usize = usize::try_from(size)
            .map_err(|_| PrcParseError("PRC uncompressed block size overflows usize".into()))?;
        let offset = view.read_len();
        view.req_take(size_usize)?;
        blocks.push(UncompressedBlock { offset, size });
    }
    Ok(blocks)
}

/// MSB-first ISO 14739-1 bitstream reader over an in-memory buffer.
struct BitReader<'a> {
    bytes: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_pos: 0 }
    }

    fn read_bit(&mut self) -> Result<bool, CodecError> {
        const BIT_MASKS: [u8; 8] = [0x80, 0x40, 0x20, 0x10, 0x08, 0x04, 0x02, 0x01];
        let byte_index = self.bit_pos >> 3;
        let mask = BIT_MASKS
            .get(self.bit_pos & 7)
            .copied()
            .ok_or_else(|| CodecError::Malformed("PRC bit offset out of range".into()))?;
        let byte = *self
            .bytes
            .get(byte_index)
            .ok_or_else(|| CodecError::Malformed("truncated PRC bitstream".into()))?;
        self.bit_pos = self
            .bit_pos
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("PRC bitstream position overflow".into()))?;
        Ok((byte & mask) != 0)
    }

    fn read_byte(&mut self) -> Result<u8, CodecError> {
        let mut value = 0_u8;
        for _ in 0..8 {
            value <<= 1;
            if self.read_bit()? {
                value |= 1;
            }
        }
        Ok(value)
    }

    fn read_u32(&mut self) -> Result<u32, CodecError> {
        let mut value = 0_u32;
        let mut shift = 0_u32;
        while self.read_bit()? {
            if shift >= 32 {
                return Err(CodecError::Malformed(
                    "PRC unsigned integer exceeds 32 bits".into(),
                ));
            }
            let byte = self.read_byte()?;
            let shifted = u32::from(byte).checked_shl(shift).ok_or_else(|| {
                CodecError::Malformed("PRC unsigned integer exceeds 32 bits".into())
            })?;
            value |= shifted;
            shift = shift.checked_add(8).ok_or_else(|| {
                CodecError::Malformed("PRC unsigned integer exceeds 32 bits".into())
            })?;
        }
        Ok(value)
    }

    fn skip_u32(&mut self) -> Result<(), CodecError> {
        self.read_u32().map(|_| ())
    }

    fn read_i32(&mut self) -> Result<i32, CodecError> {
        let mut raw = 0_u32;
        let mut shift = 0_u32;
        let mut last = 0_u8;
        while self.read_bit()? {
            if shift >= 32 {
                return Err(CodecError::Malformed(
                    "PRC signed integer exceeds 32 bits".into(),
                ));
            }
            last = self.read_byte()?;
            let shifted = u32::from(last).checked_shl(shift).ok_or_else(|| {
                CodecError::Malformed("PRC signed integer exceeds 32 bits".into())
            })?;
            raw |= shifted;
            shift = shift.checked_add(8).ok_or_else(|| {
                CodecError::Malformed("PRC signed integer exceeds 32 bits".into())
            })?;
        }
        if shift > 0 && shift < 32 && (last & 0x80) != 0 {
            let sign_mask = (!0_u32)
                .checked_shl(shift)
                .ok_or_else(|| CodecError::Malformed("PRC signed integer shift overflow".into()))?;
            raw |= sign_mask;
        }
        let signed = if (raw & 0x8000_0000) != 0 {
            i64::from(raw)
                .checked_sub(1_i64 << 32)
                .ok_or_else(|| CodecError::Malformed("PRC signed integer overflow".into()))?
        } else {
            i64::from(raw)
        };
        i32::try_from(signed)
            .map_err(|_| CodecError::Malformed("PRC signed integer out of i32 range".into()))
    }

    fn skip_string(&mut self) -> Result<(), CodecError> {
        self.read_string().map(|_| ())
    }

    fn read_string(&mut self) -> Result<String, CodecError> {
        if !self.read_bit()? {
            return Ok(String::new());
        }
        let length_u32 = self.read_u32()?;
        let length = usize::try_from(length_u32)
            .map_err(|_| CodecError::Malformed("PRC string length overflows usize".into()))?;
        if length > MAX_BITSTREAM_STRING_BYTES {
            return Err(CodecError::Malformed(format!(
                "PRC string length {length} exceeds {MAX_BITSTREAM_STRING_BYTES}"
            )));
        }
        let mut buf = Vec::with_capacity(length);
        for _ in 0..length {
            buf.push(self.read_byte()?);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;

    use super::{
        format_uuid, looks_like_prc_header, model_file_span, parse_header, parse_structure_header,
        read_model_file_metadata, structure_section_spans, SectionKind, PRC_TYPE_ASM_MODEL_FILE,
    };
    use crate::test_support::{
        build_minimal_prc, build_model_file_bitstream, build_prc_with_uncompressed_file,
    };

    #[test]
    fn parses_header_sections_and_structure_header_of_synthetic_prc() {
        let bytes = build_minimal_prc(8137, 8137, "SyntheticCube");
        assert!(looks_like_prc_header(&bytes));
        let view = View::over_retained(&bytes);
        let header = parse_header(view).expect("header parses");
        assert_eq!(header.minimal_version_for_read, 8137);
        assert_eq!(header.authoring_version, 8137);
        assert_eq!(header.file_structures.len(), 1);
        assert_eq!(usize::try_from(header.file_size).unwrap(), bytes.len());
        assert_eq!(
            format_uuid(header.file_structure_uuid),
            "01020304-05060708-00000002-a5a55a5a"
        );

        let spans = structure_section_spans(&header, 0, bytes.len()).expect("spans");
        assert_eq!(spans.len(), 6);
        assert_eq!(spans[0].kind, SectionKind::Header);
        assert_eq!(spans[1].kind, SectionKind::Globals);
        assert_eq!(spans[2].kind, SectionKind::Tree);
        assert_eq!(spans[3].kind, SectionKind::Tessellation);
        assert_eq!(spans[4].kind, SectionKind::Geometry);
        assert_eq!(spans[5].kind, SectionKind::ExtraGeometry);

        let fs_hdr = parse_structure_header(view, spans[0].start, spans[0].end).expect("fs header");
        assert_eq!(fs_hdr.minimal_version_for_read, 8137);
        assert_eq!(fs_hdr.authoring_version, 8137);
        assert_eq!(fs_hdr.header_len, spans[0].len());

        let (mf_start, mf_end) = model_file_span(&header, bytes.len()).expect("mf span");
        assert!(mf_start < mf_end && mf_end == bytes.len());
    }

    #[test]
    fn reads_uncompressed_auxiliary_files_from_header() {
        let bytes = build_prc_with_uncompressed_file(b"aux-payload");
        let header = parse_header(View::over_retained(&bytes)).expect("header parses");
        assert_eq!(header.uncompressed_files.len(), 1);
        assert_eq!(header.uncompressed_files[0].size, 11);
    }

    #[test]
    fn decodes_model_file_bitstream_internal_version_and_name() {
        let bitstream = build_model_file_bitstream(Some(15082), "SyntheticAssembly");
        let meta = read_model_file_metadata(&bitstream).expect("metadata decodes");
        assert_eq!(meta.schema_entry_count, 0);
        assert_eq!(meta.entity_type, PRC_TYPE_ASM_MODEL_FILE);
        assert_eq!(meta.internal_version, Some(15082));
        assert_eq!(meta.model_name.as_deref(), Some("SyntheticAssembly"));
    }

    #[test]
    fn rejects_invalid_prc_prefixes_and_version_inversions() {
        use cadmpeg_core::CodecError;

        assert!(!looks_like_prc_header(b"PRC"));
        let mut inverted = build_minimal_prc(8137, 8137, "Part");
        // Set authoring_version < minimal_version_for_read.
        inverted[7..11].copy_from_slice(&7000_u32.to_le_bytes());
        assert!(!looks_like_prc_header(&inverted));
        assert!(matches!(
            parse_header(View::over_retained(&inverted)),
            Err(CodecError::Malformed(_))
        ));

        // Set number_of_file_structures = 0.
        let mut zero_fs = build_minimal_prc(8137, 8137, "Part");
        zero_fs[43..47].copy_from_slice(&0_u32.to_le_bytes());
        assert!(!looks_like_prc_header(&zero_fs));
        assert!(matches!(
            parse_header(View::over_retained(&zero_fs)),
            Err(CodecError::Malformed(_))
        ));
    }
}
