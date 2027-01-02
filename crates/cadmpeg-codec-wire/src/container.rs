// SPDX-License-Identifier: Apache-2.0
//! `Autodesk Alias` `.wire` header detection, opening, and container summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, AliasProduct, WireDialect};
use crate::loss::WireLossCode;

/// Length of the opaque leading prefix preceding the product banner at `0x0C`.
pub(crate) const PREFIX_LEN: usize = 0x0C;
const PREFIX_HEX_LEN: usize = PREFIX_LEN * 2;
/// Start offset of the ASCII product banner field.
pub(crate) const PRODUCT_OFFSET: usize = PREFIX_LEN;
/// Length of the product banner field (`0x0C..0x24`).
pub(crate) const PRODUCT_FIELD_LEN: usize = 0x18;
/// Start offset of the version field (`0x24`).
pub(crate) const VERSION_OFFSET: usize = PRODUCT_OFFSET + PRODUCT_FIELD_LEN;
/// Start offset of the 3-byte version signature in PRONOM `fmt/1170`, `fmt/1171`, `fmt/1175`.
pub(crate) const VERSION_SUB_OFFSET: usize = 0x25;
/// Header length for `Alias PowerAnimator` v7 (`fmt/1916`: `0x0C + 19 + 5 + 3`).
pub(crate) const HEADER_LEN_V7: usize = 0x27;
/// Header length covering the version token through `0x28` (`fmt/1170`, `fmt/1171`, `fmt/1175`).
pub(crate) const HEADER_LEN_V8_PLUS: usize = 0x28;
/// Maximum contiguous printable ASCII version bytes scanned starting at `0x24`.
// resource-cap: MAX_VERSION_SCAN_LEN = 1
const MAX_VERSION_SCAN_LEN: usize = 16;

const POWERANIMATOR_V7_MAGIC: &[u8; 27] = b"Alias PowerAnimator\0\0\0\0\x0007.";

/// Parsed `Autodesk Alias` `.wire` header fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WireHeader {
    pub(crate) dialect: WireDialect,
    pub(crate) header_len: usize,
    pub(crate) prefix: [u8; PREFIX_LEN],
    pub(crate) version_text: String,
    pub(crate) body_bytes: u64,
}

/// Validated `Autodesk Alias` `.wire` container header plus trailing payload view.
#[derive(Debug)]
pub(crate) struct OpenedDocument<'a> {
    pub(crate) header: WireHeader,
    pub(crate) _body: View<'a>,
    pub(crate) losses: Vec<LossNote>,
}

/// Detects `Autodesk Alias` `.wire` files from their offset-`0x0C` header banner.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    match classify_bytes(prefix.window()) {
        Some((dialect, _)) if dialect.is_verified() => Confidence::High,
        Some(_) => Confidence::Medium,
        None => Confidence::No,
    }
}

/// Parses and validates an `Autodesk Alias` `.wire` file header.
pub(crate) fn open<'a>(
    _ctx: &DecodeContext<'_>,
    root: View<'a>,
) -> Result<OpenedDocument<'a>, CodecError> {
    let bytes = root.window();
    let Some((dialect, header_len)) = classify_bytes(bytes) else {
        return Err(CodecError::WrongFormat(
            "missing Autodesk Alias .wire header signature at offset 0x0C".to_owned(),
        ));
    };

    let mut cursor = root;
    let prefix_slice = cursor
        .take(PREFIX_LEN)
        .ok_or_else(|| CodecError::WrongFormat("truncated .wire header prefix".to_owned()))?;
    let mut prefix = [0_u8; PREFIX_LEN];
    prefix.copy_from_slice(prefix_slice);

    let remaining_hdr = header_len
        .checked_sub(PREFIX_LEN)
        .ok_or_else(|| CodecError::WrongFormat("invalid .wire header length".to_owned()))?;
    if cursor.take(remaining_hdr).is_none() {
        return Err(CodecError::WrongFormat(
            "truncated .wire header banner".to_owned(),
        ));
    }

    let padding_noncanonical = has_noncanonical_padding(bytes, dialect);
    let version_text = extract_version_text(bytes, dialect);
    let body_bytes = u64_from_index(cursor.remaining());

    let mut losses = Vec::new();
    if !dialect.is_verified() {
        losses.push(WireLossCode::SourceDialectUnverified.note(format!(
            "recognized {} banner at offset 0x0C with unclassified version {:?}; no verified dialect grammar matches",
            dialect.product().label(),
            version_text
        )));
    }
    if padding_noncanonical {
        losses.push(WireLossCode::ContainerNoncanonical.note(
            "header padding bytes between product banner and version field contain non-NUL, non-space bytes",
        ));
    }

    Ok(OpenedDocument {
        header: WireHeader {
            dialect,
            header_len,
            prefix,
            version_text,
            body_bytes,
        },
        _body: cursor,
        losses,
    })
}

/// Builds the container summary for `inspect_impl`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    let header = &opened.header;
    let version_len = u64_from_index(
        header
            .header_len
            .checked_sub(VERSION_OFFSET)
            .ok_or_else(|| CodecError::WrongFormat("invalid .wire version offset".to_owned()))?,
    );
    let mut entries = vec![
        ContainerEntry {
            name: "header-prefix".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(PREFIX_LEN)),
            attributes: BTreeMap::from([("offset".to_owned(), "0x00".to_owned())]),
        },
        ContainerEntry {
            name: "product-header".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64_from_index(PRODUCT_FIELD_LEN),
            ),
            attributes: BTreeMap::from([
                ("offset".to_owned(), "0x0c".to_owned()),
                (
                    "product".to_owned(),
                    header.dialect.product().label().to_owned(),
                ),
            ]),
        },
        ContainerEntry {
            name: "version-banner".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, version_len),
            attributes: BTreeMap::from([
                ("offset".to_owned(), "0x24".to_owned()),
                ("version".to_owned(), header.version_text.clone()),
            ]),
        },
    ];
    if header.body_bytes > 0 {
        entries.push(ContainerEntry {
            name: "body".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, header.body_bytes),
            attributes: BTreeMap::from([
                ("offset".to_owned(), format!("0x{:x}", header.header_len)),
                ("framing".to_owned(), "unverified".to_owned()),
            ]),
        });
    }

    let notes = vec![format!(
        "Autodesk Alias .wire header ({}, version {})",
        header.dialect.product().label(),
        header.version_text
    )];
    Ok(ContainerSummary::new(
        dialect::layers(header.dialect, declared_entries(header)),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}

/// Builds dialect declared key-value pairs from parsed header fields.
pub(crate) fn declared_entries(header: &WireHeader) -> Vec<(NonBlankString, String)> {
    let mut declared = vec![
        (
            cadmpeg_core::nonblank_const!("product"),
            header.dialect.product().label().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("version"),
            header.version_text.clone(),
        ),
    ];
    if let Some(puid) = header.dialect.pronom_puid() {
        declared.push((
            cadmpeg_core::nonblank_const!("pronom_puid"),
            puid.to_owned(),
        ));
    }
    declared
}

/// Encodes the 12-byte leading header prefix as lowercase hexadecimal.
pub(crate) fn format_prefix_hex(prefix: &[u8; PREFIX_LEN]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for &byte in prefix {
        if write!(&mut out, "{byte:02x}").is_err() {
            break;
        }
    }
    out
}

fn classify_bytes(bytes: &[u8]) -> Option<(WireDialect, usize)> {
    let after_prefix = bytes.get(PRODUCT_OFFSET..)?;

    if after_prefix.starts_with(POWERANIMATOR_V7_MAGIC) {
        return Some((WireDialect::PowerAnimator7, HEADER_LEN_V7));
    }

    let product = if after_prefix.starts_with(AliasProduct::PowerAnimator.banner()) {
        AliasProduct::PowerAnimator
    } else if after_prefix.starts_with(AliasProduct::Studio.banner()) {
        AliasProduct::Studio
    } else {
        return None;
    };

    let banner_end = PRODUCT_OFFSET.checked_add(product.banner().len())?;
    let sep = *bytes.get(banner_end)?;
    if sep != 0x00 && sep != b' ' {
        return None;
    }

    if let Some(ver) = bytes.get(VERSION_SUB_OFFSET..HEADER_LEN_V8_PLUS) {
        match (product, ver) {
            (AliasProduct::Studio, b"8.5") => {
                return Some((WireDialect::Studio8_5, HEADER_LEN_V8_PLUS));
            }
            (AliasProduct::PowerAnimator, b"9.0") => {
                return Some((WireDialect::PowerAnimator9_0, HEADER_LEN_V8_PLUS));
            }
            (AliasProduct::Studio, b"9.0") => {
                return Some((WireDialect::Studio9_0, HEADER_LEN_V8_PLUS));
            }
            _ => {}
        }
    }

    let padding = bytes.get(banner_end..VERSION_OFFSET)?;
    if padding.iter().all(|&b| b == 0x00 || b == b' ')
        && is_ascii_version_prefix(bytes.get(VERSION_OFFSET..HEADER_LEN_V8_PLUS)?)
    {
        return Some((WireDialect::UnknownBanner(product), HEADER_LEN_V8_PLUS));
    }

    None
}

fn has_noncanonical_padding(bytes: &[u8], dialect: WireDialect) -> bool {
    let Some(banner_end) = PRODUCT_OFFSET.checked_add(dialect.product().banner().len()) else {
        return false;
    };
    let Some(padding) = bytes.get(banner_end..VERSION_OFFSET) else {
        return false;
    };
    !padding.iter().all(|&b| b == 0x00 || b == b' ')
}

fn is_ascii_version_prefix(slice: &[u8]) -> bool {
    let mut saw_digit = false;
    for &byte in slice {
        if byte.is_ascii_digit() {
            saw_digit = true;
        } else if !matches!(byte, b'.' | b' ' | 0x00) {
            return false;
        }
    }
    saw_digit
}

fn extract_version_text(bytes: &[u8], dialect: WireDialect) -> String {
    let start = match dialect {
        WireDialect::PowerAnimator7 => VERSION_OFFSET,
        WireDialect::Studio8_5 | WireDialect::PowerAnimator9_0 | WireDialect::Studio9_0 => {
            if let Some(leading) = bytes.get(VERSION_OFFSET).copied() {
                if leading.is_ascii_digit() && leading != b'0' {
                    VERSION_OFFSET
                } else {
                    VERSION_SUB_OFFSET
                }
            } else {
                VERSION_SUB_OFFSET
            }
        }
        WireDialect::UnknownBanner(_) => VERSION_OFFSET,
    };
    let end = start
        .checked_add(MAX_VERSION_SCAN_LEN)
        .map_or(bytes.len(), |limit| limit.min(bytes.len()));
    let Some(tail) = bytes.get(start..end) else {
        return String::new();
    };
    let valid_len = tail
        .iter()
        .take_while(|&&b| b.is_ascii_digit() || b == b'.')
        .count();
    let token = tail.get(..valid_len).unwrap_or(&[]);
    if !token.is_empty() {
        return String::from_utf8_lossy(token)
            .trim_end_matches('.')
            .to_owned();
    }
    let fallback_end = HEADER_LEN_V8_PLUS.min(bytes.len());
    let fallback = bytes.get(VERSION_SUB_OFFSET..fallback_end).unwrap_or(&[]);
    let trimmed: Vec<u8> = fallback
        .iter()
        .copied()
        .filter(|&b| b.is_ascii_graphic())
        .collect();
    String::from_utf8_lossy(&trimmed).into_owned()
}
