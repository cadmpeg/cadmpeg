// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` `.vwx` outer-header detection, opening, and container summary.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect;
use crate::loss::VwxLossCode;
use crate::snappy::{self, FramingSummary};

pub(crate) const OUTER_HEADER_LEN: usize = 0x94;
pub(crate) const LEGACY_OUTER_HEADER_LEN: usize = 0x54;
const OUTER_HEADER_LEN_U32: u32 = 0x94;
const LEGACY_OUTER_HEADER_LEN_U32: u32 = 0x54;
const HEADER_TAG_0C: [u8; 2] = [0x00, 0x20];
const VECTORWORKS_MARKER: &[u8; 12] = b"VectorWorks\0";
const VERSION_BANNER_LEN: usize = 0x12;
const BUILD_FIELD_LEN: usize = 0x12;

/// Outer header framing variant identified by the length field at `0x08`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderKind {
    Modern148,
    Legacy84,
}

impl HeaderKind {
    pub(crate) const fn len(self) -> usize {
        match self {
            Self::Modern148 => OUTER_HEADER_LEN,
            Self::Legacy84 => LEGACY_OUTER_HEADER_LEN,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Modern148 => "modern-148",
            Self::Legacy84 => "legacy-84",
        }
    }
}

/// Body byte order and flags recorded at offset `0x38`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyEndianness {
    Little,
    Big,
    Unknown(u16),
}

impl BodyEndianness {
    pub(crate) fn from_flags(flags: u16) -> Self {
        match flags {
            0x0100 => Self::Little,
            0x0000 => Self::Big,
            other => Self::Unknown(other),
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Little => "little".to_owned(),
            Self::Big => "big".to_owned(),
            Self::Unknown(flag) => format!("unknown(0x{flag:04x})"),
        }
    }
}

/// Body stream compression mode recorded at offset `0x90` in 148-byte headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyCompression {
    Uncompressed,
    SnappyBlocks,
    LegacyUnspecified,
    Unknown(u16),
}

impl BodyCompression {
    pub(crate) fn label(self) -> String {
        match self {
            Self::Uncompressed => "uncompressed".to_owned(),
            Self::SnappyBlocks => "snappy".to_owned(),
            Self::LegacyUnspecified => "legacy-unspecified".to_owned(),
            Self::Unknown(flag) => format!("unknown({flag})"),
        }
    }
}

/// Parsed fields of the big-endian outer header.
///
/// Bytes `0x20..0x2e` (license/serial prefix) are intentionally never read,
/// retained, or emitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OuterHeader {
    pub(crate) kind: HeaderKind,
    pub(crate) doc_header_len: u32,
    pub(crate) version_banner: String,
    pub(crate) format_version: u32,
    pub(crate) body_flags: u16,
    pub(crate) endianness: BodyEndianness,
    pub(crate) declared_file_len: Option<u32>,
    pub(crate) build: Option<String>,
    pub(crate) compression: BodyCompression,
}

/// Validated `Vectorworks` container split into header, document record, and body.
#[derive(Debug)]
pub(crate) struct OpenedDocument<'a> {
    pub(crate) header: OuterHeader,
    pub(crate) doc_view: View<'a>,
    pub(crate) body_raw: View<'a>,
    pub(crate) snappy_framing: Option<FramingSummary>,
    pub(crate) losses: Vec<LossNote>,
}

/// Detects whether `prefix` opens with a `Vectorworks` `.vwx` outer header.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    if parse_outer_header(prefix).is_some() {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// Opens and validates the `Vectorworks` outer header, document header record,
/// and body framing without decompressing body payloads.
pub(crate) fn open<'a>(
    _ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedDocument<'a>, CodecError> {
    let header = parse_outer_header(root).ok_or_else(|| {
        CodecError::WrongFormat("input does not start with a Vectorworks `.vwx` header".into())
    })?;

    let outer_len = header.kind.len();
    let doc_len = index_from_u32(header.doc_header_len);
    let body_start = outer_len.checked_add(doc_len).ok_or_else(|| {
        CodecError::Malformed("Vectorworks document header length overflows address space".into())
    })?;
    let total_len = root.window().len();
    if body_start > total_len {
        return Err(CodecError::malformed(format_args!(
            "Vectorworks document header extends to byte {body_start} past end of {total_len}-byte input"
        )));
    }

    let doc_start = root
        .start()
        .checked_add(outer_len)
        .ok_or_else(|| CodecError::Malformed("Vectorworks header offset overflow".into()))?;
    let body_abs = root
        .start()
        .checked_add(body_start)
        .ok_or_else(|| CodecError::Malformed("Vectorworks body offset overflow".into()))?;
    let doc_view = root.child(doc_start, body_abs).ok_or_else(|| {
        CodecError::Malformed("Vectorworks document header range escapes input view".into())
    })?;
    let body_raw = root
        .child(body_abs, root.end())
        .ok_or_else(|| CodecError::Malformed("Vectorworks body range escapes input view".into()))?;

    let mut losses = Vec::new();

    if header.kind == HeaderKind::Modern148 {
        let mut doc_cursor = doc_view;
        match doc_cursor.u32_le() {
            Some(doc_len_le) if doc_len_le == header.doc_header_len => {}
            Some(doc_len_le) => losses.push(VwxLossCode::ContainerNoncanonical.note(format!(
                "document header record length ({doc_len_le}) disagrees with outer header ({})",
                header.doc_header_len
            ))),
            None => losses.push(VwxLossCode::ContainerNoncanonical.note(format!(
                "document header record ({} bytes) is shorter than its 4-byte length prefix",
                header.doc_header_len
            ))),
        }
    } else {
        losses.push(VwxLossCode::LayoutUnsupported.note(format!(
            "legacy 84-byte outer header (format version {}) framing is not yet supported for body decoding",
            header.format_version
        )));
    }

    if let Some(declared_file_len) = header.declared_file_len {
        let actual_len = u64_from_index(total_len);
        if u64::from(declared_file_len) != actual_len {
            losses.push(VwxLossCode::ContainerNoncanonical.note(format!(
                "outer header declares file length {declared_file_len} bytes for {actual_len}-byte input"
            )));
        }
    }

    let snappy_framing = match header.compression {
        BodyCompression::SnappyBlocks => {
            let framing = snappy::inspect_framing(body_raw);
            if !framing.complete {
                losses.push(VwxLossCode::ContainerNoncanonical.note(format!(
                    "Snappy body block framing is truncated or malformed after {} complete block(s)",
                    framing.block_count
                )));
            }
            Some(framing)
        }
        BodyCompression::Uncompressed
        | BodyCompression::LegacyUnspecified
        | BodyCompression::Unknown(_) => None,
    };

    Ok(OpenedDocument {
        header,
        doc_view,
        body_raw,
        snappy_framing,
        losses,
    })
}

/// Builds the container summary for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    let declared = declared_entries(&opened.header);

    let mut header_attrs = BTreeMap::new();
    header_attrs.insert(
        "header_kind".to_owned(),
        opened.header.kind.label().to_owned(),
    );
    header_attrs.insert(
        "version_banner".to_owned(),
        opened.header.version_banner.clone(),
    );
    header_attrs.insert(
        "format_version".to_owned(),
        opened.header.format_version.to_string(),
    );
    header_attrs.insert(
        "body_endianness".to_owned(),
        opened.header.endianness.label(),
    );
    header_attrs.insert("compression".to_owned(), opened.header.compression.label());
    if let Some(build) = &opened.header.build {
        header_attrs.insert("build".to_owned(), build.clone());
    }

    let mut body_attrs = BTreeMap::new();
    body_attrs.insert(
        "encoding".to_owned(),
        match opened.header.compression {
            BodyCompression::Uncompressed => "raw".to_owned(),
            BodyCompression::SnappyBlocks => "snappy-blocks".to_owned(),
            BodyCompression::LegacyUnspecified => "legacy-unspecified".to_owned(),
            BodyCompression::Unknown(flag) => format!("unknown({flag})"),
        },
    );
    if let Some(framing) = opened.snappy_framing {
        body_attrs.insert("block_count".to_owned(), framing.block_count.to_string());
        body_attrs.insert(
            "framing".to_owned(),
            if framing.complete {
                "complete".to_owned()
            } else {
                "truncated".to_owned()
            },
        );
    }

    let entries = vec![
        ContainerEntry {
            name: "outer-header".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64_from_index(opened.header.kind.len()),
            ),
            attributes: header_attrs,
        },
        ContainerEntry {
            name: "document-header".to_owned(),
            role: ContainerRole::Document,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64::from(opened.header.doc_header_len),
            ),
            attributes: BTreeMap::new(),
        },
        ContainerEntry {
            name: "body-stream".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64_from_index(opened.body_raw.window().len()),
            ),
            attributes: body_attrs,
        },
    ];

    let mut notes = vec![format!(
        "Vectorworks document ({}, header {}, format version {}, compression {})",
        opened.header.version_banner,
        opened.header.kind.label(),
        opened.header.format_version,
        opened.header.compression.label()
    )];
    if let Some(framing) = opened.snappy_framing {
        notes.push(format!(
            "Snappy body framing: {} block(s) ({})",
            framing.block_count,
            if framing.complete {
                "complete"
            } else {
                "truncated"
            }
        ));
    }

    Ok(ContainerSummary::new(
        dialect::layers(declared),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}

pub(crate) fn declared_entries(header: &OuterHeader) -> Vec<(NonBlankString, String)> {
    let mut declared = vec![
        (
            cadmpeg_core::nonblank_const!("format_version"),
            header.format_version.to_string(),
        ),
        (
            cadmpeg_core::nonblank_const!("compression"),
            header.compression.label(),
        ),
    ];
    if let Some(build) = &header.build {
        declared.push((cadmpeg_core::nonblank_const!("build"), build.clone()));
    }
    declared
}

fn parse_outer_header(mut cursor: View<'_>) -> Option<OuterHeader> {
    if cursor.remaining() < LEGACY_OUTER_HEADER_LEN {
        return None;
    }

    let doc_header_len = cursor.u32_be()?; // 0x00..0x04
    let reserved_04 = cursor.u32_be()?; // 0x04..0x08
    let outer_hdr_len = cursor.u32_be()?; // 0x08..0x0c
    let tag_0c = cursor.array::<2>()?; // 0x0c..0x0e
    let kind = match outer_hdr_len {
        OUTER_HEADER_LEN_U32 => HeaderKind::Modern148,
        LEGACY_OUTER_HEADER_LEN_U32 => HeaderKind::Legacy84,
        _ => return None,
    };
    if doc_header_len == 0 || reserved_04 != 0 || tag_0c != HEADER_TAG_0C {
        return None;
    }
    if cursor.remaining() < kind.len().checked_sub(0x0e)? {
        return None;
    }

    let banner_raw = cursor.take(VERSION_BANNER_LEN)?; // 0x0e..0x20
    let version_banner = parse_c_ascii(banner_raw)?;
    if !(version_banner.starts_with("VW") || version_banner.starts_with("VectorWorks ")) {
        return None;
    }

    // Skip 0x20..0x34 (includes 0x20..0x2e license/serial prefix; never read or retained).
    cursor.skip(0x14)?;

    let format_version = cursor.u32_be()?; // 0x34..0x38
    let body_flags = cursor.u16_be()?; // 0x38..0x3a
    let endianness = BodyEndianness::from_flags(body_flags);
    let magic = cursor.array::<12>()?; // 0x3a..0x46
    if &magic != VECTORWORKS_MARKER {
        return None;
    }

    if kind == HeaderKind::Legacy84 {
        return Some(OuterHeader {
            kind,
            doc_header_len,
            version_banner,
            format_version,
            body_flags,
            endianness,
            declared_file_len: None,
            build: None,
            compression: BodyCompression::LegacyUnspecified,
        });
    }

    // Skip 0x46..0x54.
    cursor.skip(0x0e)?;

    let declared_file_len = Some(cursor.u32_be()?); // 0x54..0x58

    // Skip 0x58..0x62.
    cursor.skip(0x0a)?;

    let build_raw = cursor.take(BUILD_FIELD_LEN)?; // 0x62..0x74
    let build = parse_build_string(build_raw);

    // Skip 0x74..0x90.
    cursor.skip(0x1c)?;

    let compression_raw = cursor.u16_be()?; // 0x90..0x92
    let compression = match compression_raw {
        0 => BodyCompression::Uncompressed,
        1 => BodyCompression::SnappyBlocks,
        other => BodyCompression::Unknown(other),
    };

    // Skip trailing 0x92..0x94.
    cursor.skip(2)?;

    Some(OuterHeader {
        kind,
        doc_header_len,
        version_banner,
        format_version,
        body_flags,
        endianness,
        declared_file_len,
        build,
        compression,
    })
}

fn parse_c_ascii(raw: &[u8]) -> Option<String> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let slice = raw.get(..end)?;
    if slice.is_empty() || !slice.iter().all(|&b| b.is_ascii_graphic() || b == b' ') {
        return None;
    }
    let text = std::str::from_utf8(slice).ok()?.trim();
    if text.is_empty() {
        return None;
    }
    Some(text.to_owned())
}

fn parse_build_string(raw: &[u8]) -> Option<String> {
    let text = parse_c_ascii(raw)?;
    let trimmed = text.strip_prefix("BUILD:")?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_owned())
}
