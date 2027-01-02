// SPDX-License-Identifier: Apache-2.0
//! Byte-view framing for JT file headers, tables of contents, segment headers,
//! and segment payload decompression (ZLIB and LZMA).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compression::inflate_zlib_exact_owned;
use cadmpeg_core::bytes::{assemble_u32_be, assemble_u32_le};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, ExpandWriter, View};
use cadmpeg_core::CodecError;

use crate::layout::{
    jt_document_header as jt_hdr, jt_document_header_v10 as jt_hdr10, jt_toc_entry as jt_toc,
    jt_toc_entry_v10 as jt_toc10,
};
use crate::version::JtVersionField;

/// Maximum LZMA dictionary size admitted for a JT compressed segment (64 MiB).
// resource-cap: MAX_LZMA_DICTIONARY_BYTES = 2
const MAX_LZMA_DICTIONARY_BYTES: u32 = 64 * 1024 * 1024;

/// File-wide byte order declared in the JT file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    /// Least-significant byte first (`byte_order == 0`).
    Little,
    /// Most-significant byte first (`byte_order == 1`).
    Big,
}

impl ByteOrder {
    /// Parses the single-byte endianness flag (`0` = little, `1` = big).
    #[must_use]
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Little),
            1 => Some(Self::Big),
            _ => None,
        }
    }

    /// Returns the wire flag byte (`0` = little, `1` = big).
    #[must_use]
    pub const fn as_byte(self) -> u8 {
        match self {
            Self::Little => 0,
            Self::Big => 1,
        }
    }

    /// Returns a human-readable label for inspection summaries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Little => "little-endian",
            Self::Big => "big-endian",
        }
    }

    /// Reads a `u16` at `offset` in this byte order.
    #[must_use]
    pub fn u16_at(self, bytes: &[u8], offset: usize) -> Option<u16> {
        match self {
            Self::Little => View::u16_le_at(bytes, offset),
            Self::Big => View::u16_be_at(bytes, offset),
        }
    }

    /// Reads a `u32` at `offset` in this byte order.
    #[must_use]
    pub fn u32_at(self, bytes: &[u8], offset: usize) -> Option<u32> {
        match self {
            Self::Little => View::u32_le_at(bytes, offset),
            Self::Big => View::u32_be_at(bytes, offset),
        }
    }

    /// Reads an `i32` at `offset` in this byte order.
    #[must_use]
    pub fn i32_at(self, bytes: &[u8], offset: usize) -> Option<i32> {
        match self {
            Self::Little => View::i32_le_at(bytes, offset),
            Self::Big => View::u32_be_at(bytes, offset).map(u32::cast_signed),
        }
    }

    /// Reads a `u64` at `offset` in this byte order.
    #[must_use]
    pub fn u64_at(self, bytes: &[u8], offset: usize) -> Option<u64> {
        match self {
            Self::Little => View::u64_le_at(bytes, offset),
            Self::Big => View::u64_be_at(bytes, offset),
        }
    }

    /// Reads an `f32` at `offset` in this byte order.
    #[must_use]
    pub fn f32_at(self, bytes: &[u8], offset: usize) -> Option<f32> {
        match self {
            Self::Little => View::f32_le_at(bytes, offset),
            Self::Big => View::f32_be_at(bytes, offset),
        }
    }

    /// Reads a `u16` from `view` in this byte order.
    pub fn read_u16(self, view: &mut View<'_>) -> Option<u16> {
        match self {
            Self::Little => view.u16_le(),
            Self::Big => view.u16_be(),
        }
    }

    /// Reads a `u32` from `view` in this byte order.
    pub fn read_u32(self, view: &mut View<'_>) -> Option<u32> {
        match self {
            Self::Little => view.u32_le(),
            Self::Big => view.u32_be(),
        }
    }

    /// Reads a `u64` from `view` in this byte order.
    pub fn read_u64(self, view: &mut View<'_>) -> Option<u64> {
        match self {
            Self::Little => view.u64_le(),
            Self::Big => view.u64_be(),
        }
    }
}

/// Parsed JT document file header (105 bytes for JT < 10, 109 bytes for JT >= 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JtFileHeader {
    /// Exact 80-byte version string and parsed major/minor version.
    pub version: JtVersionField,
    /// Declared file byte order.
    pub byte_order: ByteOrder,
    /// Document-relative byte offset of the table of contents.
    pub toc_offset: u64,
    /// Exact 16-byte logical scene-graph segment GUID.
    pub lsg_segment_id: [u8; 16],
    /// Fixed byte length of this header (`105` for major < 10, `109` for major >= 10).
    pub header_byte_len: usize,
}

/// Parses a JT document header from `bytes`.
///
/// Validates the 80-byte version field, byte-order flag (`0` or `1`), zero
/// reserved word, version-appropriate `toc_offset` (`u32` below major 10,
/// `u64` at major 10 and later), and 16-byte LSG segment identifier.
#[must_use]
pub fn parse_file_header(bytes: &[u8]) -> Option<JtFileHeader> {
    let version = JtVersionField::from_bytes(bytes.get(..jt_hdr::BYTE_ORDER)?).ok()?;
    let byte_order = ByteOrder::from_byte(*bytes.get(jt_hdr::BYTE_ORDER)?)?;
    if byte_order.u32_at(bytes, jt_hdr::RESERVED)? != 0 {
        return None;
    }
    if version.major() < 10 {
        let toc_offset = u64::from(byte_order.u32_at(bytes, jt_hdr::TOC_OFFSET)?);
        let lsg_segment_id =
            <[u8; 16]>::try_from(bytes.get(jt_hdr::LSG_SEGMENT_ID..jt_hdr::LEN)?).ok()?;
        Some(JtFileHeader {
            version,
            byte_order,
            toc_offset,
            lsg_segment_id,
            header_byte_len: jt_hdr::LEN,
        })
    } else {
        let toc_offset = byte_order.u64_at(bytes, jt_hdr10::TOC_OFFSET)?;
        let lsg_segment_id =
            <[u8; 16]>::try_from(bytes.get(jt_hdr10::LSG_SEGMENT_ID..jt_hdr10::LEN)?).ok()?;
        Some(JtFileHeader {
            version,
            byte_order,
            toc_offset,
            lsg_segment_id,
            header_byte_len: jt_hdr10::LEN,
        })
    }
}

/// One parsed entry from a JT table of contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JtTocEntry {
    /// Zero-based entry ordinal in serialized TOC order.
    pub ordinal: u32,
    /// Exact 16-byte segment identifier.
    pub segment_id: [u8; 16],
    /// Document-relative byte offset of the segment header.
    pub segment_offset: u64,
    /// Physical segment byte length including its 24-byte header.
    pub segment_byte_len: u32,
    /// Exact four-byte segment attributes field.
    pub attributes: [u8; 4],
    /// Document-relative offset of this TOC entry.
    pub entry_offset: u64,
}

impl JtTocEntry {
    /// Extracts the 8-bit segment type from bits 24..31 of the `U32` attributes word.
    #[must_use]
    pub const fn segment_type(self, byte_order: ByteOrder) -> u32 {
        let word = match byte_order {
            ByteOrder::Little => assemble_u32_le(self.attributes),
            ByteOrder::Big => assemble_u32_be(self.attributes),
        };
        (word >> 24) & 0xff
    }
}

/// Parsed table of contents with its document-relative byte extent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JtToc {
    /// Document-relative start offset of the TOC count word.
    pub start: usize,
    /// Document-relative end offset past the final TOC entry.
    pub end: usize,
    /// Ordered TOC entries.
    pub entries: Vec<JtTocEntry>,
}

/// Parses a JT table of contents from `document` using `header`.
///
/// Supports both 28-byte TOC entries (JT major < 10) and 32-byte TOC entries
/// (JT major >= 10), and allows the TOC to appear either before or after the
/// segment bodies as long as no segment overlaps the header or TOC table.
pub fn parse_toc(
    ctx: &DecodeContext<'_>,
    document: &[u8],
    header: &JtFileHeader,
) -> Result<Option<JtToc>, CodecError> {
    let Some(toc_start) = usize::try_from(header.toc_offset).ok() else {
        return Ok(None);
    };
    if toc_start < header.header_byte_len || toc_start >= document.len() {
        return Ok(None);
    }
    let Some(toc_count_u32) = header.byte_order.u32_at(document, toc_start) else {
        return Ok(None);
    };
    if toc_count_u32 == 0 {
        return Ok(None);
    }
    let entry_len = if header.version.major() < 10 {
        jt_toc::LEN
    } else {
        jt_toc10::LEN
    };
    let mut view = View::over_retained(document);
    let Some(entries_start) = toc_start.checked_add(4) else {
        return Ok(None);
    };
    if view.seek(entries_start).is_none() {
        return Ok(None);
    }
    let Some((toc_count, mut entries_view)) =
        view.take_counted_child(u64::from(toc_count_u32), entry_len)
    else {
        return Ok(None);
    };
    let toc_end = entries_view.end();
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(toc_count)
        .map_err(|_| CodecError::malformed("JT TOC entry allocation failed"))?;
    for ordinal in 0..toc_count {
        let entry_offset = entries_view.position();
        let Some(segment_id) = entries_view.array::<16>() else {
            return Ok(None);
        };
        let Some(segment_offset) = (if header.version.major() < 10 {
            header.byte_order.read_u32(&mut entries_view).map(u64::from)
        } else {
            header.byte_order.read_u64(&mut entries_view)
        }) else {
            return Ok(None);
        };
        let Some(segment_byte_len) = header.byte_order.read_u32(&mut entries_view) else {
            return Ok(None);
        };
        let Some(attributes) = entries_view.array::<4>() else {
            return Ok(None);
        };
        let Some(seg_start) = usize::try_from(segment_offset).ok() else {
            return Ok(None);
        };
        let Some(seg_len) = usize::try_from(segment_byte_len).ok() else {
            return Ok(None);
        };
        let Some(seg_end) = seg_start.checked_add(seg_len) else {
            return Ok(None);
        };
        if seg_len < 24
            || seg_start < header.header_byte_len
            || seg_end > document.len()
            || !(seg_end <= toc_start || seg_start >= toc_end)
        {
            return Ok(None);
        }
        ctx.charge_entities(1, "parse JT TOC entry")?;
        let ordinal_u32 = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("JT TOC entry ordinal exceeds u32"))?;
        entries.push(JtTocEntry {
            ordinal: ordinal_u32,
            segment_id,
            segment_offset,
            segment_byte_len,
            attributes,
            entry_offset: cadmpeg_core::decode::u64_from_index(entry_offset),
        });
    }
    Ok(Some(JtToc {
        start: toc_start,
        end: toc_end,
        entries,
    }))
}

/// Semantic classification of a JT data segment type code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JtSegmentType {
    /// Type 1: Logical Scene Graph.
    LogicalSceneGraph,
    /// Type 2: Legacy JT B-Rep.
    JtBrep,
    /// Type 3: PMI Data.
    PmiData,
    /// Type 4: Meta Data.
    MetaData,
    /// Type 6: Generic Shape.
    Shape,
    /// Types 7..=16: Shape Level of Detail (`0..=9`).
    ShapeLod(u8),
    /// Type 17: Parasolid XT B-Rep.
    XtBrep,
    /// Type 18: Wireframe Representation.
    Wireframe,
    /// Type 20: Ultra Lightweight Precise (ULP).
    Ulp,
    /// Type 23: Lightweight Precise Analytics (LWPA).
    Lwpa,
    /// Type 24: Multi-XT B-Rep / extended metadata.
    MultiXtBrep,
    /// Type 30: Info Segment.
    InfoSegment,
    /// Type 31: String Property Atoms (metadata).
    StringPropertyAtoms,
    /// Type 32: STEP B-Rep.
    StepBrep,
    /// Any other numeric segment type code.
    Other(u32),
}

impl JtSegmentType {
    /// Classifies a numeric JT segment type code.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Self {
        match raw {
            1 => Self::LogicalSceneGraph,
            2 => Self::JtBrep,
            3 => Self::PmiData,
            4 => Self::MetaData,
            6 => Self::Shape,
            7 => Self::ShapeLod(0),
            8 => Self::ShapeLod(1),
            9 => Self::ShapeLod(2),
            10 => Self::ShapeLod(3),
            11 => Self::ShapeLod(4),
            12 => Self::ShapeLod(5),
            13 => Self::ShapeLod(6),
            14 => Self::ShapeLod(7),
            15 => Self::ShapeLod(8),
            16 => Self::ShapeLod(9),
            17 => Self::XtBrep,
            18 => Self::Wireframe,
            20 => Self::Ulp,
            23 => Self::Lwpa,
            24 => Self::MultiXtBrep,
            30 => Self::InfoSegment,
            31 => Self::StringPropertyAtoms,
            32 => Self::StepBrep,
            other => Self::Other(other),
        }
    }

    /// Returns a stable slug label for inspection output.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::LogicalSceneGraph => "lsg",
            Self::JtBrep => "jt-brep",
            Self::PmiData => "pmi",
            Self::MetaData => "metadata",
            Self::Shape => "shape",
            Self::ShapeLod(0) => "shape-lod0",
            Self::ShapeLod(1) => "shape-lod1",
            Self::ShapeLod(2) => "shape-lod2",
            Self::ShapeLod(3) => "shape-lod3",
            Self::ShapeLod(4) => "shape-lod4",
            Self::ShapeLod(5) => "shape-lod5",
            Self::ShapeLod(6) => "shape-lod6",
            Self::ShapeLod(7) => "shape-lod7",
            Self::ShapeLod(8) => "shape-lod8",
            Self::ShapeLod(_) => "shape-lod9",
            Self::XtBrep => "xt-brep",
            Self::Wireframe => "wireframe",
            Self::Ulp => "ulp",
            Self::Lwpa => "lwpa",
            Self::MultiXtBrep => "multi-xt-brep",
            Self::InfoSegment => "info",
            Self::StringPropertyAtoms => "string-properties",
            Self::StepBrep => "step-brep",
            Self::Other(_) => "other",
        }
    }

    /// Maps this segment type to a container summary [`ContainerRole`].
    #[must_use]
    pub const fn container_role(self) -> ContainerRole {
        match self {
            Self::LogicalSceneGraph | Self::Shape | Self::ShapeLod(_) | Self::Wireframe => {
                ContainerRole::ModelData
            }
            Self::JtBrep | Self::Ulp | Self::Lwpa | Self::StepBrep => ContainerRole::Brep,
            Self::XtBrep | Self::MultiXtBrep => ContainerRole::ParasolidStream,
            Self::PmiData | Self::MetaData | Self::InfoSegment => ContainerRole::Metadata,
            Self::StringPropertyAtoms => ContainerRole::Properties,
            Self::Other(_) => ContainerRole::Other,
        }
    }

    /// Returns whether this segment type uses the JT compression envelope header
    /// (compression flag, compressed data length, and compression algorithm).
    #[must_use]
    pub const fn supports_envelope_compression(self) -> bool {
        matches!(
            self,
            Self::LogicalSceneGraph
                | Self::JtBrep
                | Self::PmiData
                | Self::MetaData
                | Self::XtBrep
                | Self::Wireframe
                | Self::Ulp
                | Self::Lwpa
                | Self::MultiXtBrep
                | Self::InfoSegment
                | Self::StringPropertyAtoms
                | Self::StepBrep
        )
    }
}

/// Parsed 24-byte header at the start of a JT data segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JtSegmentHeader {
    /// Exact 16-byte segment identifier.
    pub segment_id: [u8; 16],
    /// Numeric segment type code.
    pub segment_type: u32,
    /// Declared total physical segment byte length including the 24-byte header.
    pub segment_byte_len: u32,
}

/// Byte length of every JT data-segment header (`segment_id[16] + type:u32 + len:u32`).
pub const SEGMENT_HEADER_LEN: usize = 24;

/// Byte length of a pre-JT-10 (JT 8/9) table-of-contents entry.
pub const TOC_ENTRY_LEN_PRE_V10: usize = jt_toc::LEN;

/// Parses the 24-byte segment header at the start of `segment`.
#[must_use]
pub fn parse_segment_header(segment: &[u8], byte_order: ByteOrder) -> Option<JtSegmentHeader> {
    let segment_id = <[u8; 16]>::try_from(segment.get(..16)?).ok()?;
    let segment_type = byte_order.u32_at(segment, 16)?;
    let segment_byte_len = byte_order.u32_at(segment, 20)?;
    Some(JtSegmentHeader {
        segment_id,
        segment_type,
        segment_byte_len,
    })
}

/// Compression algorithm declared by a JT segment compression envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JtCompressionAlgorithm {
    /// Algorithm 1: stored / uncompressed inside a compression header.
    None,
    /// Algorithm 2: ZLIB deflate stream (JT 8/9/10).
    Zlib,
    /// Algorithm 3: LZMA stream (JT 10).
    Lzma,
}

/// Validated JT compressed-data envelope following a 24-byte segment header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JtCompressionEnvelope {
    /// Serialized compression flag (`2` for ZLIB, `3` for LZMA).
    pub flag: u32,
    /// Declared `compressed_data_byte_len` (algorithm byte + compressed payload bytes).
    pub compressed_data_byte_len: u32,
    /// Validated compression algorithm.
    pub algorithm: JtCompressionAlgorithm,
    /// Physical byte length of the compressed payload starting 9 bytes into the segment payload.
    pub compressed_byte_len: u32,
}

/// Byte length of the JT compression envelope prefix (`flag:u32 + len:u32 + alg:u8`).
pub const COMPRESSION_ENVELOPE_LEN: usize = 9;

impl JtCompressionEnvelope {
    /// Validates a ZLIB-only compression envelope (`flag == 2`, `algorithm == 2`).
    pub fn try_new_zlib(
        flag: u32,
        compressed_data_byte_len: u32,
        algorithm: u8,
        compressed_byte_len: u32,
    ) -> Result<Self, &'static str> {
        if flag != 2 {
            return Err("DisplayJtCompression.flag must be 2");
        }
        if algorithm != 2 {
            return Err("DisplayJtCompression.algorithm must be 2");
        }
        if compressed_byte_len.checked_add(1) != Some(compressed_data_byte_len) {
            return Err(
                "DisplayJtCompression.compressed_data_byte_len disagrees with compressed_byte_len",
            );
        }
        Ok(Self {
            flag,
            compressed_data_byte_len,
            algorithm: JtCompressionAlgorithm::Zlib,
            compressed_byte_len,
        })
    }

    /// Parses a segment payload's optional compression envelope (ZLIB or LZMA).
    ///
    /// Returns `Ok(None)` when the segment payload does not start with an
    /// active compression flag (`2` or `3`), `Ok(Some(envelope))` for a valid
    /// ZLIB or LZMA envelope covering the remaining payload bytes, and `Err`
    /// when a compression flag is present with a truncated or inconsistent
    /// envelope.
    pub fn parse_payload(
        payload: &[u8],
        byte_order: ByteOrder,
    ) -> Result<Option<Self>, &'static str> {
        let Some(flag) = byte_order.u32_at(payload, 0) else {
            return Ok(None);
        };
        if !matches!(flag, 2 | 3) {
            return Ok(None);
        }
        let compressed_data_byte_len = byte_order
            .u32_at(payload, 4)
            .ok_or("JT compression envelope truncated before length")?;
        let &algorithm_byte = payload
            .get(8)
            .ok_or("JT compression envelope truncated before algorithm")?;
        let compressed = payload
            .get(COMPRESSION_ENVELOPE_LEN..)
            .ok_or("JT compression envelope truncated before payload")?;
        let compressed_byte_len =
            u32::try_from(compressed.len()).map_err(|_| "JT compressed payload exceeds u32")?;
        if compressed_byte_len.checked_add(1) != Some(compressed_data_byte_len) {
            return Err("JT compressed_data_byte_len disagrees with compressed_byte_len");
        }
        let algorithm = match (flag, algorithm_byte) {
            (_, 1) => JtCompressionAlgorithm::None,
            (2, 2) => JtCompressionAlgorithm::Zlib,
            (3, 3) => JtCompressionAlgorithm::Lzma,
            _ => return Err("JT compression algorithm disagrees with flag or is unsupported"),
        };
        Ok(Some(Self {
            flag,
            compressed_data_byte_len,
            algorithm,
            compressed_byte_len,
        }))
    }
}

/// Inflates a compressed JT segment payload under `ctx`'s expansion limits.
pub fn inflate_segment_payload(
    ctx: &DecodeContext<'_>,
    compressed: View<'_>,
    algorithm: JtCompressionAlgorithm,
) -> Result<Vec<u8>, CodecError> {
    match algorithm {
        JtCompressionAlgorithm::None => Ok(compressed.window().to_vec()),
        JtCompressionAlgorithm::Zlib => Ok(inflate_zlib_exact_owned(
            ctx,
            compressed,
            ExpandSpec::Unknown,
        )?),
        JtCompressionAlgorithm::Lzma => inflate_lzma_bounded(ctx, compressed.window()),
    }
}

struct LzmaOutput<'ctx, 'arena> {
    expansion: ExpandWriter<'ctx, 'arena>,
    failure: Option<CodecError>,
}

impl std::io::Write for LzmaOutput<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if let Err(error) = self.expansion.write(bytes) {
            self.failure = Some(error);
            return Err(std::io::Error::other("JT LZMA expansion refused"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn inflate_lzma_bounded(ctx: &DecodeContext<'_>, compressed: &[u8]) -> Result<Vec<u8>, CodecError> {
    if compressed.len() < 5 {
        return Err(CodecError::malformed(
            "JT LZMA payload shorter than 5-byte properties header",
        ));
    }
    let dict_size = View::u32_le_at(compressed, 1)
        .ok_or_else(|| CodecError::malformed("JT LZMA dictionary header truncated"))?;
    if dict_size > MAX_LZMA_DICTIONARY_BYTES {
        return Err(CodecError::NotImplemented(format!(
            "JT LZMA dictionary size {dict_size} exceeds maximum {MAX_LZMA_DICTIONARY_BYTES}"
        )));
    }
    let memlimit = usize::try_from(dict_size.max(4096))
        .map_err(|_| CodecError::malformed("JT LZMA dictionary size exceeds address space"))?;
    let mut writer = LzmaOutput {
        expansion: ctx.begin_expand(ExpandSpec::Unknown)?,
        failure: None,
    };
    lzma_rs::lzma_decompress_with_options(
        &mut std::io::Cursor::new(compressed),
        &mut writer,
        &lzma_rs::decompress::Options {
            unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(None),
            memlimit: Some(memlimit),
            allow_incomplete: false,
        },
    )
    .map_err(|error| {
        writer.failure.take().unwrap_or_else(|| {
            CodecError::malformed(format_args!("JT LZMA segment does not decompress: {error}"))
        })
    })?;
    writer.expansion.finalize_owned()
}

/// Formats a 16-byte JT GUID as lowercase hexadecimal.
#[must_use]
pub fn format_guid_hex(guid: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(32);
    for &byte in guid {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        inflate_segment_payload, parse_file_header, parse_segment_header, parse_toc, ByteOrder,
        JtCompressionAlgorithm, JtCompressionEnvelope, JtSegmentType,
    };
    use cadmpeg_core::decode::View;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write as _;

    fn build_header(
        version: &str,
        byte_order: ByteOrder,
        toc_offset: u64,
        lsg_id: [u8; 16],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let banner = format!("{version:<80}");
        out.extend_from_slice(banner.as_bytes());
        out.push(byte_order.as_byte());
        out.extend_from_slice(&0u32.to_le_bytes());
        let is_v10 = version.contains("10.");
        match (is_v10, byte_order) {
            (false, ByteOrder::Little) => {
                out.extend_from_slice(&u32::try_from(toc_offset).unwrap().to_le_bytes());
            }
            (false, ByteOrder::Big) => {
                out.extend_from_slice(&u32::try_from(toc_offset).unwrap().to_be_bytes());
            }
            (true, ByteOrder::Little) => out.extend_from_slice(&toc_offset.to_le_bytes()),
            (true, ByteOrder::Big) => out.extend_from_slice(&toc_offset.to_be_bytes()),
        }
        out.extend_from_slice(&lsg_id);
        out
    }

    #[test]
    fn parses_v9_and_v10_headers_in_both_byte_orders() {
        let lsg = [0x11u8; 16];
        for (version, expected_len) in [("Version 9.5 JT", 105), ("Version 10.5 JT", 109)] {
            for order in [ByteOrder::Little, ByteOrder::Big] {
                let bytes = build_header(version, order, u64::try_from(expected_len).unwrap(), lsg);
                let header = parse_file_header(&bytes).expect("valid header");
                assert_eq!(header.byte_order, order);
                assert_eq!(header.toc_offset, u64::try_from(expected_len).unwrap());
                assert_eq!(header.lsg_segment_id, lsg);
                assert_eq!(header.header_byte_len, expected_len);
            }
        }
    }

    #[test]
    fn parses_toc_placed_either_before_or_after_segments() {
        let lsg = [0x22u8; 16];
        // TOC at end of file (common in standalone JT 8/9 files).
        let mut doc = build_header("Version 9.5 JT", ByteOrder::Little, 105 + 28, lsg);
        // Segment at offset 105, len 28.
        doc.extend_from_slice(&lsg);
        doc.extend_from_slice(&1u32.to_le_bytes());
        doc.extend_from_slice(&28u32.to_le_bytes());
        doc.extend_from_slice(&[0u8; 4]);
        // TOC at offset 133: 1 entry.
        doc.extend_from_slice(&1u32.to_le_bytes());
        doc.extend_from_slice(&lsg);
        doc.extend_from_slice(&105u32.to_le_bytes());
        doc.extend_from_slice(&28u32.to_le_bytes());
        doc.extend_from_slice(&[0, 0, 0, 1]);

        cadmpeg_core::decode::test_support::with_decode_context_over(
            &doc,
            |_| {},
            |ctx| {
                let header = parse_file_header(&doc).unwrap();
                let toc = parse_toc(ctx, &doc, &header).unwrap().expect("valid TOC");
                assert_eq!(toc.entries.len(), 1);
                assert_eq!(toc.entries[0].segment_offset, 105);
                assert_eq!(toc.entries[0].segment_type(ByteOrder::Little), 1);
                let seg_hdr = parse_segment_header(&doc[105..133], ByteOrder::Little).unwrap();
                assert_eq!(seg_hdr.segment_type, 1);
                assert_eq!(seg_hdr.segment_byte_len, 28);
            },
        );
    }

    #[test]
    fn parses_and_inflates_zlib_and_lzma_envelopes() {
        let raw = b"hello JT segment payload repeated repeated repeated";
        // ZLIB envelope
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(raw).unwrap();
        let compressed_zlib = encoder.finish().unwrap();
        let mut payload = Vec::new();
        payload.extend_from_slice(&2u32.to_le_bytes());
        payload.extend_from_slice(
            &u32::try_from(compressed_zlib.len() + 1)
                .unwrap()
                .to_le_bytes(),
        );
        payload.push(2);
        payload.extend_from_slice(&compressed_zlib);
        let env = JtCompressionEnvelope::parse_payload(&payload, ByteOrder::Little)
            .unwrap()
            .unwrap();
        assert_eq!(env.algorithm, JtCompressionAlgorithm::Zlib);
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &payload,
            |_| {},
            |ctx| {
                let inflated =
                    inflate_segment_payload(ctx, View::over_retained(&payload[9..]), env.algorithm)
                        .unwrap();
                assert_eq!(inflated, raw);
            },
        );

        // LZMA envelope (5-byte header + raw stream, stripping the 8-byte unpacked size written by lzma_compress)
        let mut lzma_with_size = Vec::new();
        lzma_rs::lzma_compress(
            &mut std::io::Cursor::new(raw.as_slice()),
            &mut lzma_with_size,
        )
        .unwrap();
        let mut lzma_raw = Vec::new();
        lzma_raw.extend_from_slice(&lzma_with_size[..5]);
        lzma_raw.extend_from_slice(&lzma_with_size[13..]);
        let mut lzma_payload = Vec::new();
        lzma_payload.extend_from_slice(&3u32.to_le_bytes());
        lzma_payload.extend_from_slice(&u32::try_from(lzma_raw.len() + 1).unwrap().to_le_bytes());
        lzma_payload.push(3);
        lzma_payload.extend_from_slice(&lzma_raw);
        let env_lzma = JtCompressionEnvelope::parse_payload(&lzma_payload, ByteOrder::Little)
            .unwrap()
            .unwrap();
        assert_eq!(env_lzma.algorithm, JtCompressionAlgorithm::Lzma);
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &lzma_payload,
            |_| {},
            |ctx| {
                let inflated = inflate_segment_payload(
                    ctx,
                    View::over_retained(&lzma_payload[9..]),
                    env_lzma.algorithm,
                )
                .unwrap();
                assert_eq!(inflated, raw);
            },
        );

        assert_eq!(JtSegmentType::from_raw(17), JtSegmentType::XtBrep);
        assert_eq!(JtSegmentType::from_raw(7).slug(), "shape-lod0");
    }
}
