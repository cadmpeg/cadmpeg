// SPDX-License-Identifier: Apache-2.0
//! C3D Labs geometric modeling kernel (`.c3d`) header detection, framing
//! parsing, ZIP-wrapper inspection, and strict foreign-format disambiguation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, EntryRecord, ZipCompression};
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::C3dDialect;
use crate::loss::C3dLossCode;

const BINARY_MAGIC_NUL: &[u8; 4] = b"C3D\0";
const BINARY_MAGIC_B: &[u8; 4] = b"C3DB";
const BINARY_HEADER_LEN: usize = 16;

const FLAG_BIG_ENDIAN: u8 = 0x01;
const FLAG_ZLIB_COMPRESSED: u8 = 0x02;
const FLAG_SINGLE_PRECISION: u8 = 0x04;
// Bit 3 (0x08) marks an extended ASCII build-tag header whose byte length is stored at 14..16.
const FLAG_RESERVED_MASK: u8 = 0xF0;

const MODE_BINARY: u8 = 0x01;
const MODE_ASCII: u8 = 0x02;

const PREFIX_C3D_SCHEME: &[u8] = b"c3d:";
const PREFIX_HASH_C3D: &[u8] = b"#C3D-";
const PREFIX_C3D_SPACE: &[u8] = b"C3D ";
const PREFIX_MBMODEL: &[u8] = b"MbModel";

const CFB_MAGIC: &[u8; 8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
const ZIP_LOCAL_SIG: &[u8; 4] = b"PK\x03\x04";
const ZIP_LOCAL_HEADER_LEN: usize = 30;
const ZIP_FLAG_ENCRYPTED: u16 = 0x0001;
const ZIP_FLAG_DESCRIPTOR: u16 = 0x0008;

// resource-cap: MAX_HEADER_LINE_BYTES = 1
pub(crate) const MAX_HEADER_LINE_BYTES: usize = 1024;

// resource-cap: MAX_HEADER_TOKENS = 1
const MAX_HEADER_TOKENS: usize = 32;

// resource-cap: MAX_ZIP_MEMBER_BYTES = 2
pub(crate) const MAX_ZIP_MEMBER_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_ZIP_PROBE_BYTES = 1
const MAX_ZIP_PROBE_BYTES: usize = 4096;

// resource-cap: MAX_PREFIX_LOCAL_MEMBERS = 4
const MAX_PREFIX_LOCAL_MEMBERS: usize = 64;

/// Physical envelope recognized for a C3D Labs input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderFraming {
    /// Versioned binary header (`C3D\0` / `C3DB` + flags + version fields).
    VersionedBinary,
    /// Structured labeled stream header (`c3d:*`, `#C3D-V*`, `C3D V*`, or `MbModel C3D ...`).
    LabeledStream,
    /// ZIP archive wrapping a verified `.c3d` C3D kernel model stream.
    ZipArchive,
}

impl HeaderFraming {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::VersionedBinary => "versioned-binary",
            Self::LabeledStream => "labeled-stream",
            Self::ZipArchive => "zip",
        }
    }
}

/// Byte order declared by a C3D stream header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Endianness {
    Little,
    Big,
}

impl Endianness {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Little => "little",
            Self::Big => "big",
        }
    }

    pub(crate) fn read_u16_at(self, bytes: &[u8], offset: usize) -> Option<u16> {
        match self {
            Self::Little => View::u16_le_at(bytes, offset),
            Self::Big => View::u16_be_at(bytes, offset),
        }
    }

    pub(crate) fn read_u32_at(self, bytes: &[u8], offset: usize) -> Option<u32> {
        match self {
            Self::Little => View::u32_le_at(bytes, offset),
            Self::Big => View::u32_be_at(bytes, offset),
        }
    }
}

/// Stream encoding mode declared by the inner C3D stream header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamEncoding {
    Binary,
    Ascii,
    Unknown,
}

impl StreamEncoding {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Binary => "binary",
            Self::Ascii => "ascii",
            Self::Unknown => "unknown",
        }
    }
}

/// Parsed C3D stream header fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHeader {
    pub(crate) framing: HeaderFraming,
    pub(crate) encoding: StreamEncoding,
    pub(crate) endianness: Option<Endianness>,
    pub(crate) kernel_version: Option<String>,
    pub(crate) build_tag: Option<String>,
    pub(crate) precision: Option<String>,
    pub(crate) compressed_flag: bool,
    pub(crate) declared_section_count: Option<u16>,
    pub(crate) flags_byte: Option<u8>,
    pub(crate) header_text: String,
    pub(crate) body_offset: usize,
    pub(crate) canonical: bool,
    pub(crate) refusal_reason: Option<String>,
}

/// Metadata retained for one ZIP archive entry when opening a `c3d:zip` package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZipMemberSummary {
    pub(crate) name: String,
    pub(crate) is_primary_c3d: bool,
    pub(crate) is_c3d_member: bool,
    pub(crate) compression: ZipCompression,
    pub(crate) compressed_size: u64,
    pub(crate) uncompressed_size: u64,
}

/// Opened C3D stream or ZIP-wrapped C3D container.
pub(crate) struct OpenedContainer<'a> {
    pub(crate) dialect: C3dDialect,
    pub(crate) header: ParsedHeader,
    pub(crate) payload_view: View<'a>,
    pub(crate) payload_offset: usize,
    pub(crate) zip_primary_member: Option<String>,
    pub(crate) zip_members: Vec<ZipMemberSummary>,
    pub(crate) losses: Vec<LossNote>,
}

/// Normalizes a ZIP member path for case-insensitive inspection.
fn normalize_zip_path(raw: &str) -> String {
    let replaced = raw.replace('\\', "/");
    let mut trimmed = replaced.as_str();
    loop {
        if let Some(rest) = trimmed.strip_prefix("./") {
            trimmed = rest;
        } else if let Some(rest) = trimmed.strip_prefix('/') {
            trimmed = rest;
        } else {
            break;
        }
    }
    trimmed.to_owned()
}

fn has_extension(name: &str, ext: &str) -> bool {
    let normalized = normalize_zip_path(name);
    if normalized.ends_with('/') {
        return false;
    }
    std::path::Path::new(&normalized)
        .extension()
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(ext))
}

fn is_c3d_member_name(name: &str) -> bool {
    has_extension(name, "c3d")
}

/// Returns true when a ZIP member name belongs exclusively to a known foreign
/// CAD archive format (`F3D`, `FCStd`, `3DXML`, `DWF`/`DWFx`, `PVZ`, `Shapr3D`,
/// `SCDOC`).
fn is_foreign_cad_zip_member(name: &str) -> bool {
    let lower = normalize_zip_path(name).to_ascii_lowercase();
    lower == "fusionassetname"
        || lower.starts_with("fusion/")
        || lower == "guidocument.xml"
        || lower.starts_with("com.autodesk.dwf.")
        || lower.starts_with("dwf/")
        || lower.starts_with("spaceclaim/")
        || lower == "workspace"
        || has_extension(&lower, "3dxml")
        || has_extension(&lower, "3drep")
        || has_extension(&lower, "pvs")
        || has_extension(&lower, "w2d")
        || has_extension(&lower, "w3d")
        || has_extension(&lower, "f3d")
}

/// Quick rejection for known non-C3D binary/text formats so we never confuse
/// them with C3D streams.
fn is_known_foreign_prefix(bytes: &[u8]) -> bool {
    if bytes.starts_with(CFB_MAGIC) {
        return true;
    }
    // Biomechanics / motion-capture `.c3d` files (c3d.org): 512-byte header
    // with parameter section start block in byte 0 (non-zero, < 0x20) and
    // signature key `0x50` ('P') in byte 1.
    if let (Some(&b0), Some(&b1)) = (bytes.first(), bytes.get(1)) {
        if b0 > 0 && b0 < 0x20 && b1 == 0x50 {
            return true;
        }
    }
    if bytes.starts_with(b"ISO-10303-21;")
        || bytes.starts_with(b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ")
        || bytes.starts_with(b"**PARASOLID")
        || bytes.starts_with(b"ACIS BinaryFile")
        || bytes.starts_with(b"ASM BinaryFile")
        || bytes.starts_with(b"DBRep_DrawableShape")
        || bytes.starts_with(b"CASCADE Topology")
        || bytes.starts_with(b"#LcUStream")
    {
        return true;
    }
    false
}

/// Content-based C3D detection from a leading byte window (or ZIP directory image).
///
/// Strictly rejects unrelated binary, biomechanics `.c3d`, generic ZIP,
/// foreign CAD ZIPs, OLE2/CFB, STEP, Parasolid, ACIS, `OpenCASCADE`, and plain
/// prose text, as well as unknown/unsupported C3D framing variants (`c3d:unknown`).
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if bytes.len() < 8 || is_known_foreign_prefix(bytes) {
        return Ok(Confidence::No);
    }

    if let Some(parsed) = parse_stream_header(bytes) {
        if parsed.canonical {
            return Ok(Confidence::High);
        }
        return Ok(Confidence::No);
    }

    if ArchiveSnapshot::starts_with_member(bytes) {
        return detect_zip_prefix(ctx, bytes);
    }

    if ArchiveSnapshot::has_footer(bytes) {
        return detect_zip_whole(ctx, prefix);
    }

    Ok(Confidence::No)
}

/// Whole-input content detection for standalone C3D streams and ZIP-wrapped `.c3d` containers.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if bytes.len() < 8 || is_known_foreign_prefix(bytes) {
        return Ok(Confidence::No);
    }

    if let Some(parsed) = parse_stream_header(bytes) {
        if parsed.canonical {
            return Ok(Confidence::High);
        }
        return Ok(Confidence::No);
    }

    if ArchiveSnapshot::is_archive(bytes, |_| false) {
        return detect_zip_whole(ctx, root);
    }

    Ok(Confidence::No)
}

/// Opens a C3D standalone stream or ZIP-wrapped C3D container.
///
/// Recognized canonical streams open under `c3d:binary`, `c3d:ascii`, or
/// `c3d:zip`. Unrecognized or unsupported framing carrying a C3D header prefix
/// (`C3D\0`, `C3DB`, `c3d:`, `#C3D-`) classifies as `c3d:unknown` (refused by
/// `decode` via `CodecError::UnsupportedDialect`). All unrelated inputs return
/// `CodecError::WrongFormat`.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    if bytes.is_empty() {
        return Err(CodecError::WrongFormat(
            "empty input is not a C3D Labs kernel model stream".to_owned(),
        ));
    }
    if is_known_foreign_prefix(bytes) {
        return Err(CodecError::WrongFormat(
            "input matches a non-C3D format signature (foreign CAD, OLE2, or biomechanics .c3d)"
                .to_owned(),
        ));
    }

    if ArchiveSnapshot::is_archive(bytes, |_| false) {
        return open_zip(ctx, root);
    }

    if let Some(parsed) = parse_stream_header(bytes) {
        let mut losses = Vec::new();
        let dialect = if parsed.canonical {
            match parsed.encoding {
                StreamEncoding::Binary => C3dDialect::Binary,
                StreamEncoding::Ascii => C3dDialect::Ascii,
                StreamEncoding::Unknown => C3dDialect::Unknown,
            }
        } else {
            losses.push(
                C3dLossCode::ContainerNoncanonical.note(
                    parsed
                        .refusal_reason
                        .clone()
                        .unwrap_or_else(|| "C3D stream header framing is noncanonical".to_owned()),
                ),
            );
            losses.push(C3dLossCode::HeaderUnreadable.note(
                "C3D stream header cannot be matched to a supported framing dialect (c3d:unknown)",
            ));
            C3dDialect::Unknown
        };
        return Ok(OpenedContainer {
            dialect,
            payload_offset: parsed.body_offset,
            header: parsed,
            payload_view: root,
            zip_primary_member: None,
            zip_members: Vec::new(),
            losses,
        });
    }

    Err(CodecError::WrongFormat(
        "input does not match a C3D Labs binary, ASCII, or ZIP-wrapped .c3d stream".to_owned(),
    ))
}

/// Checks whether leading bytes represent a canonical standalone C3D stream.
pub(crate) fn is_canonical_stream_prefix(bytes: &[u8]) -> bool {
    if bytes.len() < 8 || is_known_foreign_prefix(bytes) {
        return false;
    }
    parse_stream_header(bytes).is_some_and(|parsed| parsed.canonical)
}

/// Parses a standalone C3D stream header if `bytes` opens with a C3D signature.
///
/// Returns `None` for non-C3D inputs (including plain prose starting with
/// `C3D` or `MbModel`). Returns `Some(header)` with `header.canonical == false`
/// when an explicit C3D framing prefix (`C3D\0`, `C3DB`, `c3d:`, `#C3D-`) is
/// present but uses an unrecognized/unsupported mode, reserved flags, or a
/// truncated header.
pub(crate) fn parse_stream_header(bytes: &[u8]) -> Option<ParsedHeader> {
    if bytes.starts_with(BINARY_MAGIC_NUL) || bytes.starts_with(BINARY_MAGIC_B) {
        return Some(parse_versioned_binary_header(bytes));
    }
    if bytes.starts_with(PREFIX_C3D_SCHEME) {
        return Some(parse_c3d_scheme_header(bytes));
    }
    if bytes.starts_with(PREFIX_HASH_C3D) {
        return Some(parse_hash_c3d_header(bytes));
    }
    if bytes.starts_with(PREFIX_C3D_SPACE) {
        return parse_c3d_space_header(bytes);
    }
    if bytes.starts_with(PREFIX_MBMODEL) {
        return parse_mbmodel_header(bytes);
    }
    None
}

fn parse_versioned_binary_header(bytes: &[u8]) -> ParsedHeader {
    if bytes.len() < BINARY_HEADER_LEN {
        return unknown_header(
            HeaderFraming::VersionedBinary,
            None,
            "truncated C3D versioned binary header (fewer than 16 bytes)".to_owned(),
        );
    }

    let (Some(&flags), Some(&mode_byte)) = (bytes.get(4), bytes.get(5)) else {
        return unknown_header(
            HeaderFraming::VersionedBinary,
            None,
            "truncated C3D versioned binary header (fewer than 16 bytes)".to_owned(),
        );
    };
    let endianness = if (flags & FLAG_BIG_ENDIAN) != 0 {
        Endianness::Big
    } else {
        Endianness::Little
    };
    let compressed_flag = (flags & FLAG_ZLIB_COMPRESSED) != 0;
    let precision = if (flags & FLAG_SINGLE_PRECISION) != 0 {
        "float".to_owned()
    } else {
        "double".to_owned()
    };

    let (Some(major), Some(minor), Some(patch), Some(section_count), Some(extra_len_u16)) = (
        endianness.read_u16_at(bytes, 6),
        endianness.read_u16_at(bytes, 8),
        endianness.read_u16_at(bytes, 10),
        endianness.read_u16_at(bytes, 12),
        endianness.read_u16_at(bytes, 14),
    ) else {
        return unknown_header(
            HeaderFraming::VersionedBinary,
            Some(endianness),
            "truncated C3D versioned binary header".to_owned(),
        );
    };
    let extra_len = usize::from(extra_len_u16);

    if (flags & FLAG_RESERVED_MASK) != 0 {
        return unknown_header(
            HeaderFraming::VersionedBinary,
            Some(endianness),
            format!("C3D binary header sets unsupported reserved flag bits (0x{flags:02x})"),
        );
    }

    let encoding = match mode_byte {
        MODE_BINARY => StreamEncoding::Binary,
        MODE_ASCII => StreamEncoding::Ascii,
        other => {
            return unknown_header(
                HeaderFraming::VersionedBinary,
                Some(endianness),
                format!("C3D binary header declares unsupported encoding mode 0x{other:02x}"),
            );
        }
    };

    if major == 0 || major > 9999 {
        return unknown_header(
            HeaderFraming::VersionedBinary,
            Some(endianness),
            format!("C3D binary header declares invalid major version {major}"),
        );
    }

    let mut body_offset = BINARY_HEADER_LEN;
    let mut build_tag = None;
    let mut header_text = format!(
        "C3D binary v{major}.{minor}.{patch} ({}, {})",
        endianness.as_str(),
        precision
    );

    if extra_len > 0 {
        if extra_len > MAX_HEADER_LINE_BYTES {
            return unknown_header(
                HeaderFraming::VersionedBinary,
                Some(endianness),
                format!(
                    "C3D binary extended header length {extra_len} exceeds cap {MAX_HEADER_LINE_BYTES}"
                ),
            );
        }
        let Some(end) = BINARY_HEADER_LEN.checked_add(extra_len) else {
            return unknown_header(
                HeaderFraming::VersionedBinary,
                Some(endianness),
                "C3D binary extended header length overflows".to_owned(),
            );
        };
        if end > bytes.len() {
            return unknown_header(
                HeaderFraming::VersionedBinary,
                Some(endianness),
                "C3D binary extended header extends past end of input".to_owned(),
            );
        }
        let Some(tag_slice) = bytes.get(BINARY_HEADER_LEN..end) else {
            return unknown_header(
                HeaderFraming::VersionedBinary,
                Some(endianness),
                "C3D binary extended header extends past end of input".to_owned(),
            );
        };
        let trimmed = trim_nul_and_space(tag_slice);
        let sanitized = sanitize_ascii(trimmed);
        if !sanitized.is_empty() {
            build_tag = Some(sanitized.clone());
            header_text = format!("{header_text} [{sanitized}]");
        }
        body_offset = end;
    }

    ParsedHeader {
        framing: HeaderFraming::VersionedBinary,
        encoding,
        endianness: Some(endianness),
        kernel_version: Some(format!("{major}.{minor}.{patch}")),
        build_tag,
        precision: Some(precision),
        compressed_flag,
        declared_section_count: (section_count > 0).then_some(section_count),
        flags_byte: Some(flags),
        header_text,
        body_offset,
        canonical: true,
        refusal_reason: None,
    }
}

fn parse_c3d_scheme_header(bytes: &[u8]) -> ParsedHeader {
    let Some((line, body_offset)) = extract_terminated_line(bytes) else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "C3D `c3d:` header line is missing a newline or NUL terminator within 1024 bytes"
                .to_owned(),
        );
    };
    let Some(rest) = line.strip_prefix(PREFIX_C3D_SCHEME) else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "missing `c3d:` prefix".to_owned(),
        );
    };
    let text = sanitize_ascii(rest);
    let tokens: Vec<&str> = text
        .split_ascii_whitespace()
        .take(MAX_HEADER_TOKENS)
        .collect();
    if tokens.is_empty() {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "empty `c3d:` stream header declares no encoding mode".to_owned(),
        );
    }

    let Some(&first_tok) = tokens.first() else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "empty `c3d:` stream header declares no encoding mode".to_owned(),
        );
    };
    let first = first_tok.to_ascii_lowercase();
    let encoding = match first.as_str() {
        "binary" | "bin" => StreamEncoding::Binary,
        "ascii" | "text" => StreamEncoding::Ascii,
        other => {
            return unknown_header(
                HeaderFraming::LabeledStream,
                None,
                format!("unsupported `c3d:` stream mode `{other}`"),
            );
        }
    };

    let mut parsed = parse_header_tokens(
        HeaderFraming::LabeledStream,
        encoding,
        tokens.get(1..).unwrap_or(&[]),
        sanitize_ascii(line),
        body_offset,
    );
    parsed.canonical = true;
    parsed
}

fn parse_hash_c3d_header(bytes: &[u8]) -> ParsedHeader {
    let Some((line, body_offset)) = extract_terminated_line(bytes) else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "C3D `#C3D-` header line is missing a newline or NUL terminator within 1024 bytes"
                .to_owned(),
        );
    };
    let text = sanitize_ascii(line);
    let tokens: Vec<&str> = text
        .split_ascii_whitespace()
        .take(MAX_HEADER_TOKENS)
        .collect();
    let Some(first) = tokens.first() else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "empty `#C3D-` header line".to_owned(),
        );
    };
    let version_part = first
        .strip_prefix("#C3D-V")
        .or_else(|| first.strip_prefix("#C3D-v"));
    let Some(version) = version_part.filter(|v| is_version_token(v)) else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            format!("`#C3D-` header lacks a valid `V<major>.<minor>` version tag in `{first}`"),
        );
    };

    let tail = tokens.get(1..).unwrap_or(&[]);
    let Some(encoding) = detect_encoding_token(tail) else {
        return unknown_header(
            HeaderFraming::LabeledStream,
            None,
            "`#C3D-V` header declares no recognized `binary` or `ascii` encoding mode".to_owned(),
        );
    };

    let mut parsed = parse_header_tokens(
        HeaderFraming::LabeledStream,
        encoding,
        tail,
        text.clone(),
        body_offset,
    );
    if parsed.kernel_version.is_none() {
        parsed.kernel_version = Some(version.to_owned());
    }
    parsed.canonical = true;
    parsed
}

fn parse_c3d_space_header(bytes: &[u8]) -> Option<ParsedHeader> {
    let (line, body_offset) = extract_terminated_line(bytes)?;
    let text = sanitize_ascii(line);
    let tokens: Vec<&str> = text
        .split_ascii_whitespace()
        .take(MAX_HEADER_TOKENS)
        .collect();
    // Require `C3D <Vmajor.minor | BINARY | ASCII | MODEL | KERNEL> ...` plus
    // an explicit `binary`/`ascii` mode AND either a `V<num>` version or a
    // C3D framing marker (`MbModel`, `kernel=`, `version=`, `endian=`, `zlib`).
    // This strictly rejects plain English prose beginning with `C3D `.
    let [first, second, rest @ ..] = tokens.as_slice() else {
        return None;
    };
    let tail = tokens.get(1..)?;
    if *first != "C3D" || rest.is_empty() {
        return None;
    }
    let second_upper = second.to_ascii_uppercase();
    let second_is_version = second
        .strip_prefix('V')
        .or_else(|| second.strip_prefix('v'))
        .is_some_and(is_version_token);
    let second_is_tag = matches!(
        second_upper.as_str(),
        "BINARY" | "ASCII" | "MODEL" | "KERNEL"
    );
    if !second_is_version && !second_is_tag {
        return None;
    }

    let encoding = detect_encoding_token(tail)?;
    let has_c3d_evidence = second_is_version
        || tail.iter().any(|tok| {
            let lower = tok.to_ascii_lowercase();
            tok.eq_ignore_ascii_case("MbModel")
                || lower.starts_with("version=")
                || lower.starts_with("kernel=")
                || lower.starts_with("endian=")
                || lower.starts_with("c3d")
                || tok
                    .strip_prefix('V')
                    .or_else(|| tok.strip_prefix('v'))
                    .is_some_and(is_version_token)
        });
    if !has_c3d_evidence {
        return None;
    }

    let mut parsed = parse_header_tokens(
        HeaderFraming::LabeledStream,
        encoding,
        tail,
        text.clone(),
        body_offset,
    );
    if parsed.kernel_version.is_none() && second_is_version {
        if let Some(ver) = second
            .strip_prefix('V')
            .or_else(|| second.strip_prefix('v'))
        {
            parsed.kernel_version = Some(ver.to_owned());
        }
    }
    parsed.canonical = true;
    Some(parsed)
}

fn parse_mbmodel_header(bytes: &[u8]) -> Option<ParsedHeader> {
    let (line, body_offset) = extract_terminated_line(bytes)?;
    let text = sanitize_ascii(line);
    let tokens: Vec<&str> = text
        .split_ascii_whitespace()
        .take(MAX_HEADER_TOKENS)
        .collect();
    let [first, second, tail @ ..] = tokens.as_slice() else {
        return None;
    };
    if tail.is_empty() || *first != "MbModel" {
        return None;
    }
    // Require explicit `C3D` tag immediately after `MbModel` and an explicit
    // encoding mode (`binary` or `ascii`), rejecting arbitrary prose starting
    // with `MbModel`.
    if !second.eq_ignore_ascii_case("C3D") {
        return None;
    }
    let encoding = detect_encoding_token(tail)?;
    let mut parsed = parse_header_tokens(
        HeaderFraming::LabeledStream,
        encoding,
        tail,
        text.clone(),
        body_offset,
    );
    parsed.canonical = true;
    Some(parsed)
}

fn parse_header_tokens(
    framing: HeaderFraming,
    encoding: StreamEncoding,
    tokens: &[&str],
    header_text: String,
    body_offset: usize,
) -> ParsedHeader {
    let mut endianness = None;
    let mut kernel_version = None;
    let mut build_tag = None;
    let mut precision = None;
    let mut compressed_flag = false;
    let mut declared_section_count = None;

    for &tok in tokens {
        let lower = tok.to_ascii_lowercase();
        if let Some((key, value)) = tok.split_once('=') {
            let key_lower = key.to_ascii_lowercase();
            let val_trimmed = value.trim();
            if val_trimmed.is_empty() {
                continue;
            }
            match key_lower.as_str() {
                "version" | "kernel" | "kernel_version" => {
                    let clean = val_trimmed
                        .strip_prefix('V')
                        .or_else(|| val_trimmed.strip_prefix('v'))
                        .unwrap_or(val_trimmed);
                    if is_version_token(clean) {
                        kernel_version = Some(clean.to_owned());
                    }
                }
                "endian" | "endianness" | "byteorder" => {
                    endianness = parse_endian_value(val_trimmed);
                }
                "build" | "release" | "tag" => {
                    build_tag = Some(val_trimmed.to_owned());
                }
                "precision" | "float" => {
                    if val_trimmed.eq_ignore_ascii_case("double")
                        || val_trimmed.eq_ignore_ascii_case("f64")
                    {
                        precision = Some("double".to_owned());
                    } else if val_trimmed.eq_ignore_ascii_case("float")
                        || val_trimmed.eq_ignore_ascii_case("single")
                        || val_trimmed.eq_ignore_ascii_case("f32")
                    {
                        precision = Some("float".to_owned());
                    }
                }
                "compression" | "compress" => {
                    if val_trimmed.eq_ignore_ascii_case("zlib")
                        || val_trimmed.eq_ignore_ascii_case("deflate")
                        || val_trimmed.eq_ignore_ascii_case("true")
                        || val_trimmed == "1"
                    {
                        compressed_flag = true;
                    }
                }
                "sections" => {
                    if let Ok(count) = val_trimmed.parse::<u16>() {
                        if count > 0 {
                            declared_section_count = Some(count);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }

        match lower.as_str() {
            "le" | "little" | "little-endian" => endianness = Some(Endianness::Little),
            "be" | "big" | "big-endian" => endianness = Some(Endianness::Big),
            "double" | "f64" => precision = Some("double".to_owned()),
            "float" | "single" | "f32" => precision = Some("float".to_owned()),
            "zlib" | "compressed" => compressed_flag = true,
            "release" | "debug" => {
                if build_tag.is_none() {
                    build_tag = Some(lower);
                }
            }
            _ => {
                if kernel_version.is_none() {
                    if let Some(ver) = tok
                        .strip_prefix('V')
                        .or_else(|| tok.strip_prefix('v'))
                        .filter(|v| is_version_token(v))
                    {
                        kernel_version = Some(ver.to_owned());
                    }
                }
            }
        }
    }

    ParsedHeader {
        framing,
        encoding,
        endianness,
        kernel_version,
        build_tag,
        precision,
        compressed_flag,
        declared_section_count,
        flags_byte: None,
        header_text,
        body_offset,
        canonical: false,
        refusal_reason: None,
    }
}

fn unknown_header(
    framing: HeaderFraming,
    endianness: Option<Endianness>,
    reason: String,
) -> ParsedHeader {
    ParsedHeader {
        framing,
        encoding: StreamEncoding::Unknown,
        endianness,
        kernel_version: None,
        build_tag: None,
        precision: None,
        compressed_flag: false,
        declared_section_count: None,
        flags_byte: None,
        header_text: String::new(),
        body_offset: 0,
        canonical: false,
        refusal_reason: Some(reason),
    }
}

fn detect_encoding_token(tokens: &[&str]) -> Option<StreamEncoding> {
    for &tok in tokens {
        if tok.eq_ignore_ascii_case("binary") || tok.eq_ignore_ascii_case("bin") {
            return Some(StreamEncoding::Binary);
        }
        if tok.eq_ignore_ascii_case("ascii") || tok.eq_ignore_ascii_case("text") {
            return Some(StreamEncoding::Ascii);
        }
        if let Some((key, value)) = tok.split_once('=') {
            if key.eq_ignore_ascii_case("encoding") || key.eq_ignore_ascii_case("mode") {
                if value.eq_ignore_ascii_case("binary") || value.eq_ignore_ascii_case("bin") {
                    return Some(StreamEncoding::Binary);
                }
                if value.eq_ignore_ascii_case("ascii") || value.eq_ignore_ascii_case("text") {
                    return Some(StreamEncoding::Ascii);
                }
            }
        }
    }
    None
}

fn parse_endian_value(val: &str) -> Option<Endianness> {
    if val.eq_ignore_ascii_case("le")
        || val.eq_ignore_ascii_case("little")
        || val.eq_ignore_ascii_case("little-endian")
    {
        Some(Endianness::Little)
    } else if val.eq_ignore_ascii_case("be")
        || val.eq_ignore_ascii_case("big")
        || val.eq_ignore_ascii_case("big-endian")
    {
        Some(Endianness::Big)
    } else {
        None
    }
}

fn is_version_token(s: &str) -> bool {
    if s.is_empty() || s.len() > 32 {
        return false;
    }
    let mut has_digit = false;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            has_digit = true;
        } else if b != b'.' && b != b'-' && b != b'_' && !b.is_ascii_alphabetic() {
            return false;
        }
    }
    has_digit && s.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

fn extract_terminated_line(bytes: &[u8]) -> Option<(&[u8], usize)> {
    let limit = bytes.len().min(MAX_HEADER_LINE_BYTES);
    let slice = bytes.get(..limit)?;
    for (idx, &b) in slice.iter().enumerate() {
        if b == b'\n' {
            let line = slice
                .get(..idx)
                .map_or(slice, |s| s.strip_suffix(b"\r").unwrap_or(s));
            return idx.checked_add(1).map(|next| (line, next));
        }
        if b == 0 {
            let line = slice.get(..idx).unwrap_or(slice);
            return idx.checked_add(1).map(|next| (line, next));
        }
    }
    None
}

fn trim_nul_and_space(bytes: &[u8]) -> &[u8] {
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end
        && bytes
            .get(start)
            .is_some_and(|&b| b == 0 || b.is_ascii_whitespace())
    {
        let Some(next) = start.checked_add(1) else {
            break;
        };
        start = next;
    }
    while end > start {
        let Some(prev) = end.checked_sub(1) else {
            break;
        };
        if bytes
            .get(prev)
            .is_some_and(|&b| b == 0 || b.is_ascii_whitespace())
        {
            end = prev;
        } else {
            break;
        }
    }
    bytes.get(start..end).unwrap_or(&[])
}

fn sanitize_ascii(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().min(MAX_HEADER_LINE_BYTES));
    for &b in bytes.iter().take(MAX_HEADER_LINE_BYTES) {
        if b.is_ascii_graphic() || b == b' ' {
            out.push(char::from(b));
        }
    }
    out.trim().to_owned()
}

/// Prefix-only ZIP detection: scans local headers linearly (bounded by
/// `MAX_PREFIX_LOCAL_MEMBERS`), rejects foreign CAD ZIPs, and verifies that a
/// `.c3d` member's leading bytes parse as a canonical C3D stream.
fn detect_zip_prefix(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Confidence, CodecError> {
    let mut offset = 0usize;
    let mut saw_verified_c3d = false;

    for _ in 0..MAX_PREFIX_LOCAL_MEMBERS {
        let Some(header_end) = offset.checked_add(ZIP_LOCAL_HEADER_LEN) else {
            break;
        };
        let Some(header) = bytes.get(offset..header_end) else {
            break;
        };
        if header.len() < ZIP_LOCAL_HEADER_LEN || header.get(0..4) != Some(ZIP_LOCAL_SIG.as_slice())
        {
            break;
        }
        let (
            Some(flags),
            Some(method),
            Some(comp_size_u32),
            Some(name_len_u16),
            Some(extra_len_u16),
        ) = (
            View::u16_le_at(header, 6),
            View::u16_le_at(header, 8),
            View::u32_le_at(header, 18),
            View::u16_le_at(header, 26),
            View::u16_le_at(header, 28),
        )
        else {
            break;
        };
        let name_len = usize::from(name_len_u16);
        let extra_len = usize::from(extra_len_u16);

        let Some(name_start) = offset.checked_add(ZIP_LOCAL_HEADER_LEN) else {
            break;
        };
        let Some(name_end) = name_start.checked_add(name_len) else {
            break;
        };
        let Some(data_start) = name_end.checked_add(extra_len) else {
            break;
        };
        let Some(name_bytes) = bytes.get(name_start..name_end) else {
            break;
        };
        let name = String::from_utf8_lossy(name_bytes);

        if is_foreign_cad_zip_member(&name) {
            return Ok(Confidence::No);
        }

        let encrypted = (flags & ZIP_FLAG_ENCRYPTED) != 0;
        let has_descriptor = (flags & ZIP_FLAG_DESCRIPTOR) != 0;

        if is_c3d_member_name(&name) && !encrypted && !saw_verified_c3d {
            if let Some(payload_slice) = bytes.get(data_start..) {
                let probe_slice = if !has_descriptor && comp_size_u32 > 0 {
                    let comp_len = index_from_u32(comp_size_u32);
                    payload_slice
                        .get(..comp_len.min(payload_slice.len()))
                        .unwrap_or(payload_slice)
                } else {
                    payload_slice
                };
                if probe_zip_member_is_canonical_c3d(ctx, method, probe_slice)? {
                    saw_verified_c3d = true;
                }
            }
        }

        if has_descriptor {
            // Cannot advance safely past data-descriptor members in prefix scan.
            break;
        }
        let comp_size = index_from_u32(comp_size_u32);
        let Some(next) = data_start.checked_add(comp_size) else {
            break;
        };
        if next <= offset || next > bytes.len() {
            break;
        }
        offset = next;
    }

    Ok(if saw_verified_c3d {
        Confidence::High
    } else {
        Confidence::No
    })
}

fn probe_zip_member_is_canonical_c3d(
    ctx: &DecodeContext<'_>,
    method: u16,
    stored: &[u8],
) -> Result<bool, CodecError> {
    match method {
        0 => Ok(is_canonical_stream_prefix(
            stored.get(..MAX_ZIP_PROBE_BYTES).unwrap_or(stored),
        )),
        8 => {
            let cap = MAX_ZIP_PROBE_BYTES;
            let sample = stored.get(..cap).unwrap_or(stored);
            let Some(head) = ctx.inflate_probe(View::over_retained(sample), cap, false)? else {
                return Ok(false);
            };
            Ok(is_canonical_stream_prefix(&head))
        }
        _ => Ok(false),
    }
}

/// Whole-input ZIP detection via `ArchiveSnapshot`.
fn detect_zip_whole(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Confidence, CodecError> {
    let snapshot = match ArchiveSnapshot::new(ctx, root) {
        Ok(snapshot) => snapshot,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(_) => return Ok(Confidence::No),
    };

    for entry in snapshot.entries() {
        if is_foreign_cad_zip_member(&entry.name) {
            return Ok(Confidence::No);
        }
    }

    for entry in snapshot.entries() {
        if entry.is_folder() || entry.encrypted || !is_c3d_member_name(&entry.name) {
            continue;
        }
        if let Some(head) = snapshot.member_start(ctx, entry)? {
            if is_canonical_stream_prefix(&head) {
                return Ok(Confidence::High);
            }
        }
    }

    Ok(Confidence::No)
}

fn open_zip<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat("input is not a readable C3D ZIP archive".to_owned()),
    })?;

    for entry in snapshot.entries() {
        if is_foreign_cad_zip_member(&entry.name) {
            return Err(CodecError::WrongFormat(format!(
                "ZIP archive contains foreign CAD member `{}` and is not a C3D package",
                entry.name
            )));
        }
    }

    let mut losses = Vec::new();
    if let Some(note) = snapshot.recovery_note() {
        losses.push(C3dLossCode::ContainerNoncanonical.note(note));
    }

    let primary_entry: &EntryRecord = snapshot
        .entries()
        .iter()
        .find(|entry| !entry.is_folder() && is_c3d_member_name(&entry.name))
        .ok_or_else(|| {
            CodecError::WrongFormat("ZIP archive does not contain a `.c3d` model member".to_owned())
        })?;

    if primary_entry.encrypted {
        return Err(CodecError::WrongFormat(
            "ZIP `.c3d` member is encrypted and cannot be read".to_owned(),
        ));
    }
    if primary_entry.uncompressed_size > MAX_ZIP_MEMBER_BYTES {
        return Err(CodecError::Malformed(format!(
            "ZIP `.c3d` member `{}` declares {} bytes, exceeding cap of {MAX_ZIP_MEMBER_BYTES} bytes",
            primary_entry.name, primary_entry.uncompressed_size
        )));
    }

    let primary_name = primary_entry.name.clone();
    let payload_view = snapshot.open(ctx, &primary_name)?;
    let Some(mut parsed) = parse_stream_header(payload_view.window()) else {
        return Err(CodecError::WrongFormat(format!(
            "ZIP `.c3d` member `{primary_name}` does not open with a C3D Labs kernel stream header"
        )));
    };
    parsed.framing = HeaderFraming::ZipArchive;

    let dialect = if parsed.canonical {
        C3dDialect::Zip
    } else {
        losses.push(
            C3dLossCode::ContainerNoncanonical.note(
                parsed
                    .refusal_reason
                    .clone()
                    .unwrap_or_else(|| "ZIP-wrapped C3D stream header is noncanonical".to_owned()),
            ),
        );
        losses.push(C3dLossCode::HeaderUnreadable.note(
            "ZIP-wrapped C3D stream header cannot be matched to a supported framing dialect (c3d:unknown)",
        ));
        C3dDialect::Unknown
    };

    let zip_members = snapshot
        .entries()
        .iter()
        .filter(|entry| !entry.is_folder())
        .map(|entry| ZipMemberSummary {
            name: entry.name.clone(),
            is_primary_c3d: entry.name == primary_name,
            is_c3d_member: is_c3d_member_name(&entry.name),
            compression: entry.compression,
            compressed_size: entry.compressed_size,
            uncompressed_size: entry.uncompressed_size,
        })
        .collect();

    Ok(OpenedContainer {
        dialect,
        payload_offset: parsed.body_offset,
        header: parsed,
        payload_view,
        zip_primary_member: Some(primary_name),
        zip_members,
        losses,
    })
}

/// Converts a retained ZIP member summary into a [`ContainerEntry`].
pub(crate) fn zip_member_entry(member: &ZipMemberSummary) -> ContainerEntry {
    let role = if member.is_c3d_member {
        ContainerRole::PartPayload
    } else {
        ContainerRole::Metadata
    };
    let storage = member
        .compression
        .storage(member.compressed_size, member.uncompressed_size)
        .unwrap_or(EntryStorage::Verbatim {
            label: VerbatimLabel::Stored,
            size: VerbatimSize::Exact(member.uncompressed_size),
        });
    let mut attributes = BTreeMap::new();
    if member.is_primary_c3d {
        attributes.insert("primary_c3d_stream".to_owned(), "true".to_owned());
    }
    ContainerEntry {
        name: format!("zip/{}", member.name),
        role,
        storage,
        attributes,
    }
}

/// Builds a [`ContainerEntry`] for the parsed C3D stream header.
pub(crate) fn header_entry(opened: &OpenedContainer<'_>) -> Option<ContainerEntry> {
    if opened.payload_offset == 0 {
        return None;
    }
    let mut attrs = BTreeMap::new();
    attrs.insert(
        "framing".to_owned(),
        opened.header.framing.as_str().to_owned(),
    );
    attrs.insert(
        "encoding".to_owned(),
        opened.header.encoding.as_str().to_owned(),
    );
    if let Some(endian) = opened.header.endianness {
        attrs.insert("endianness".to_owned(), endian.as_str().to_owned());
    }
    if let Some(ver) = &opened.header.kernel_version {
        attrs.insert("kernel_version".to_owned(), ver.clone());
    }
    Some(ContainerEntry {
        name: "header".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(opened.payload_offset)),
        attributes: attrs,
    })
}
