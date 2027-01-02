// SPDX-License-Identifier: Apache-2.0
//! Autodesk Navisworks (`.nwd`, `.nwc`) header detection, framing parsing,
//! and Compound File Binary (OLE2) wrapper disambiguation.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{
    CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::loss::NwdLossCode;

const LCUSTREAM_PREFIX: &[u8] = b"#LcUStream-V";
const LCUSTREAM_BARE_PREFIX: &[u8] = b"#LcUStream";
const NAVISWORKS_CAMEL: &[u8] = b"NavisWorks";
const NAVISWORKS_LOWER: &[u8] = b"Navisworks";
const CFB_MAGIC: &[u8; 8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

const NAVISWORKS_CFB_STREAMS: [&str; 5] = [
    "LcUStream",
    "NavisWorks",
    "Navisworks",
    "NwdDocument",
    "NwcCache",
];

const FOREIGN_CFB_STREAMS: [&str; 6] = [
    "BasicFileInfo",
    "SwXmlContents",
    "RSeStorage",
    "PSMroots",
    "Contents/SwHeader",
    "Dgn~H",
];

pub(crate) const SUMMARY_INFO_STREAM: &str = "\x05SummaryInformation";
pub(crate) const PUBLISH_INFO_STREAM: &str = "PublishInfo";

// resource-cap: MAX_HEADER_LINE_BYTES = 1
pub(crate) const MAX_HEADER_LINE_BYTES: usize = 1024;

// resource-cap: MAX_HEADER_TOKENS = 1
const MAX_HEADER_TOKENS: usize = 32;

// resource-cap: MAX_CFB_STREAM_BYTES = 2
pub(crate) const MAX_CFB_STREAM_BYTES: u64 = 16 * 1024 * 1024;

/// High-level physical envelope recognized for a Navisworks input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderFraming {
    /// Native `#LcUStream-V<major>.<minor>` binary stream container (PRONOM `fmt/857`..`fmt/860`).
    LcUStream,
    /// Explicit `NavisWorks`/`Navisworks` labeled binary container header.
    LabeledBinary,
    /// Compound File Binary (OLE2) container carrying a Navisworks-exclusive root stream.
    CompoundFile,
}

impl HeaderFraming {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::LcUStream => "lcustream",
            Self::LabeledBinary => "labeled-binary",
            Self::CompoundFile => "cfb",
        }
    }
}

/// Explicit `.nwd` vs `.nwc` hint observed directly in container header tokens
/// or CFB stream names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExplicitKind {
    Nwd,
    Nwc,
}

/// Parsed Navisworks stream or binary header fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHeader {
    pub(crate) framing: HeaderFraming,
    pub(crate) stream_version: Option<String>,
    pub(crate) mode: Option<String>,
    pub(crate) precision: Option<String>,
    pub(crate) build: Option<String>,
    pub(crate) locale: Option<String>,
    pub(crate) chunk_format: Option<String>,
    pub(crate) product_schema: Option<String>,
    pub(crate) has_lizlib: bool,
    pub(crate) explicit_kind: Option<ExplicitKind>,
    pub(crate) header_line: String,
    pub(crate) body_offset: usize,
    pub(crate) canonical: bool,
}

/// One CFB directory stream summary retained when opening an OLE2 wrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CfbStreamInfo {
    pub(crate) path: String,
    pub(crate) size: u64,
}

/// Opened Navisworks container with bounded payload and optional CFB metadata.
pub(crate) struct OpenedContainer<'a> {
    pub(crate) header: ParsedHeader,
    pub(crate) payload_view: View<'a>,
    pub(crate) payload_offset: usize,
    pub(crate) cfb_streams: Vec<CfbStreamInfo>,
    pub(crate) summary_info_bytes: Option<Vec<u8>>,
    pub(crate) publish_info_bytes: Option<Vec<u8>>,
    pub(crate) losses: Vec<LossNote>,
    /// The compound streams whose sector chain does not read.
    pub(crate) given_up: Vec<GivenUpPart>,
}

fn has_navisworks_cfb_evidence(has: impl Fn(&str) -> bool) -> bool {
    let has_nwd = NAVISWORKS_CFB_STREAMS.iter().any(|name| has(name));
    if !has_nwd {
        return false;
    }
    !FOREIGN_CFB_STREAMS.iter().any(|name| has(name))
}

/// Content-based Navisworks container detection.
///
/// Strictly rejects unrelated binary, ZIP, and OLE2 formats (Revit,
/// `SolidWorks`, Inventor, Solid Edge, DWG, DWF, DGN, generic ZIP/CFB, and
/// plain prose text).
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if bytes.len() < 12 {
        return Ok(Confidence::No);
    }

    if bytes.starts_with(LCUSTREAM_PREFIX) {
        if let Some(parsed) = parse_lcustream_header(bytes) {
            if parsed.canonical {
                return Ok(Confidence::High);
            }
        }
        return Ok(Confidence::No);
    }

    if bytes.starts_with(NAVISWORKS_CAMEL) || bytes.starts_with(NAVISWORKS_LOWER) {
        if let Some(parsed) = parse_labeled_binary_header(bytes) {
            if parsed.canonical {
                return Ok(Confidence::High);
            }
        }
        return Ok(Confidence::No);
    }

    if bytes.starts_with(CFB_MAGIC) {
        return Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
            CompoundPrefixProbe::DirectoryEvidence { paths, .. }
                if has_navisworks_cfb_evidence(|path| paths.has(path)) =>
            {
                Confidence::High
            }
            _ => Confidence::No,
        });
    }

    Ok(Confidence::No)
}

/// Opens a Navisworks container from `root`.
///
/// Recognized canonical `#LcUStream`, explicit `NavisWorks`/`Navisworks`
/// binary headers, and Navisworks CFB wrappers open directly. Damaged or
/// truncated `#LcUStream` / `NavisWorks` prefixes recover with
/// `header.canonical == false` and explicit losses so `decode` can report
/// `nwd:unknown`. Unrelated inputs return `CodecError::WrongFormat`.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    if bytes.is_empty() {
        return Err(CodecError::WrongFormat(
            "empty input is not an Autodesk Navisworks file".to_owned(),
        ));
    }

    if bytes.starts_with(CFB_MAGIC) {
        return open_cfb(ctx, root);
    }

    if bytes.starts_with(LCUSTREAM_PREFIX) {
        if let Some(parsed) = parse_lcustream_header(bytes) {
            let mut losses = Vec::new();
            if !parsed.canonical {
                losses
                    .push(NwdLossCode::ContainerNoncanonical.note(
                        "Navisworks #LcUStream header lacks canonical version/format tokens",
                    ));
                losses.push(NwdLossCode::HeaderUnreadable.note(
                    "could not verify canonical #LcUStream framing tokens; recovering under nwd:unknown",
                ));
            }
            return Ok(OpenedContainer {
                payload_offset: parsed.body_offset,
                header: parsed,
                payload_view: root,
                cfb_streams: Vec::new(),
                summary_info_bytes: None,
                publish_info_bytes: None,
                losses,
                given_up: Vec::new(),
            });
        }
    }

    if bytes.starts_with(LCUSTREAM_BARE_PREFIX) {
        let losses = vec![
            NwdLossCode::ContainerNoncanonical.note(
                "Navisworks #LcUStream header prefix is truncated or missing version specifier",
            ),
            NwdLossCode::HeaderUnreadable
                .note("truncated #LcUStream header cannot be parsed; recovering under nwd:unknown"),
        ];
        let (line, body_offset) = extract_header_line(bytes);
        return Ok(OpenedContainer {
            header: ParsedHeader {
                framing: HeaderFraming::LcUStream,
                stream_version: None,
                mode: None,
                precision: None,
                build: None,
                locale: None,
                chunk_format: None,
                product_schema: None,
                has_lizlib: false,
                explicit_kind: None,
                header_line: sanitize_ascii(line),
                body_offset,
                canonical: false,
            },
            payload_view: root,
            payload_offset: body_offset,
            cfb_streams: Vec::new(),
            summary_info_bytes: None,
            publish_info_bytes: None,
            losses,
            given_up: Vec::new(),
        });
    }

    if bytes.starts_with(NAVISWORKS_CAMEL) || bytes.starts_with(NAVISWORKS_LOWER) {
        if let Some(parsed) = parse_labeled_binary_header(bytes) {
            let mut losses = Vec::new();
            if !parsed.canonical {
                losses.push(
                    NwdLossCode::ContainerNoncanonical
                        .note("Navisworks labeled binary header is truncated or noncanonical"),
                );
                losses.push(NwdLossCode::HeaderUnreadable.note(
                    "Navisworks labeled header lacks complete framing; recovering under nwd:unknown",
                ));
            }
            return Ok(OpenedContainer {
                payload_offset: parsed.body_offset,
                header: parsed,
                payload_view: root,
                cfb_streams: Vec::new(),
                summary_info_bytes: None,
                publish_info_bytes: None,
                losses,
                given_up: Vec::new(),
            });
        }
    }

    Err(CodecError::WrongFormat(
        "input does not match an Autodesk Navisworks #LcUStream, labeled binary, or CFB container"
            .to_owned(),
    ))
}

fn open_cfb<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    if !has_navisworks_cfb_evidence(|path| snapshot.entry(path).is_some()) {
        return Err(CodecError::WrongFormat(
            "Compound File Binary container lacks Autodesk Navisworks stream markers".to_owned(),
        ));
    }

    let mut ledger = StreamLedger::default();
    ledger.inventory_damaged(&snapshot, "nwd", &cadmpeg_ir::stream_name!("nwd:"))?;
    let mut losses = Vec::new();
    let mut cfb_streams = Vec::new();
    for entry in snapshot.entries() {
        if let CompoundEntry::Stream(stream) = entry {
            cfb_streams.push(CfbStreamInfo {
                path: stream.path().to_owned(),
                size: stream.logical_size(),
            });
        }
    }

    let explicit_cfb_kind = if snapshot.stream("NwcCache").is_some() {
        Some(ExplicitKind::Nwc)
    } else if snapshot.stream("NwdDocument").is_some() {
        Some(ExplicitKind::Nwd)
    } else {
        None
    };

    let primary_entry = NAVISWORKS_CFB_STREAMS
        .iter()
        .find_map(|name| snapshot.stream(name));

    let mut payload_view = root;
    let mut payload_offset = root.window().len();
    let mut header = ParsedHeader {
        framing: HeaderFraming::CompoundFile,
        stream_version: None,
        mode: None,
        precision: None,
        build: None,
        locale: None,
        chunk_format: None,
        product_schema: None,
        has_lizlib: false,
        explicit_kind: explicit_cfb_kind,
        header_line: String::new(),
        body_offset: 0,
        canonical: true,
    };

    if let Some(entry) = primary_entry {
        match read_bounded_cfb_stream(ctx, &snapshot, entry, MAX_CFB_STREAM_BYTES)? {
            Ok(stream_view) => {
                let inner_bytes = stream_view.window();
                if let Some(inner) = parse_lcustream_header(inner_bytes)
                    .or_else(|| parse_labeled_binary_header(inner_bytes))
                {
                    let merged_kind = inner.explicit_kind.or(explicit_cfb_kind);
                    header = ParsedHeader {
                        framing: HeaderFraming::CompoundFile,
                        explicit_kind: merged_kind,
                        canonical: true,
                        ..inner
                    };
                    payload_view = stream_view;
                    payload_offset = header.body_offset;
                } else {
                    payload_view = stream_view;
                    payload_offset = 0;
                }
            }
            Err(reason) => {
                losses.push(NwdLossCode::StreamUnreadable.note(reason));
            }
        }
    }

    let summary_info_bytes = if let Some(entry) = snapshot.stream(SUMMARY_INFO_STREAM) {
        match read_bounded_cfb_stream(ctx, &snapshot, entry, MAX_CFB_STREAM_BYTES)? {
            Ok(view) => Some(view.window().to_vec()),
            Err(reason) => {
                losses.push(NwdLossCode::StreamUnreadable.note(reason));
                None
            }
        }
    } else {
        None
    };

    let publish_info_bytes = if let Some(entry) = snapshot.stream(PUBLISH_INFO_STREAM) {
        match read_bounded_cfb_stream(ctx, &snapshot, entry, MAX_CFB_STREAM_BYTES)? {
            Ok(view) => Some(view.window().to_vec()),
            Err(reason) => {
                losses.push(NwdLossCode::StreamUnreadable.note(reason));
                None
            }
        }
    } else {
        None
    };

    Ok(OpenedContainer {
        header,
        payload_view,
        payload_offset,
        cfb_streams,
        summary_info_bytes,
        publish_info_bytes,
        losses,
        given_up: ledger.give_ups(ctx, false)?,
    })
}

fn read_bounded_cfb_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    max_bytes: u64,
) -> Result<Result<View<'a>, String>, CodecError> {
    let length = entry.logical_size();
    if length > max_bytes {
        return Ok(Err(format!(
            "CFB stream `{}` ({length} bytes) exceeds admission bound ({max_bytes} bytes)",
            entry.path()
        )));
    }
    if let Some(chain_err) = entry.chain_error() {
        return Ok(Err(format!(
            "CFB stream `{}` has a damaged sector chain ({chain_err})",
            entry.path()
        )));
    }
    match ctx.run_part(|| snapshot.open(ctx, entry))? {
        Ok(view) => Ok(Ok(view)),
        Err(error) => Ok(Err(format!(
            "CFB stream `{}` could not be opened: {error}",
            entry.path()
        ))),
    }
}

/// Parses a `#LcUStream-V<major>.<minor> ...` header line starting at offset 0.
pub(crate) fn parse_lcustream_header(bytes: &[u8]) -> Option<ParsedHeader> {
    if !bytes.starts_with(LCUSTREAM_PREFIX) {
        return None;
    }
    let (raw_line, body_offset) = extract_header_line(bytes);
    let line = std::str::from_utf8(raw_line).ok()?;
    let after_prefix = line.strip_prefix("#LcUStream-V")?;

    let mut tokens = after_prefix.split_ascii_whitespace();
    let version_token = tokens.next()?;
    if !is_dotted_version(version_token) {
        return None;
    }

    let mut mode = None;
    let mut precision = None;
    let mut build = None;
    let mut locale = None;
    let mut chunk_format = None;
    let mut product_schema = None;
    let mut has_lizlib = false;
    let mut explicit_kind = None;

    for token in tokens.take(MAX_HEADER_TOKENS) {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "binary" | "ascii" => mode = Some(lower),
            "double" | "float" => precision = Some(lower),
            "release" | "debug" => build = Some(lower),
            "c" if token == "C" => locale = Some("C".to_owned()),
            "lizlib" => has_lizlib = true,
            "nwd" | "lcnwd" => explicit_kind = Some(ExplicitKind::Nwd),
            "nwc" | "lcnwc" | "cache" => explicit_kind = Some(ExplicitKind::Nwc),
            _ if lower.starts_with("lichunk-") && token.len() > "lichunk-".len() => {
                chunk_format = Some(token.to_owned());
            }
            _ if lower.starts_with("navisworks:") && token.len() > "navisworks:".len() => {
                product_schema = Some(token.to_owned());
            }
            _ if lower.starts_with("nwd:") && token.len() > "nwd:".len() => {
                product_schema = Some(token.to_owned());
                explicit_kind = Some(ExplicitKind::Nwd);
            }
            _ if lower.starts_with("nwc:") && token.len() > "nwc:".len() => {
                product_schema = Some(token.to_owned());
                explicit_kind = Some(ExplicitKind::Nwc);
            }
            _ => {}
        }
    }

    let canonical = chunk_format.is_some()
        || product_schema.is_some()
        || has_lizlib
        || explicit_kind.is_some()
        || (mode.is_some() && precision.is_some());

    Some(ParsedHeader {
        framing: HeaderFraming::LcUStream,
        stream_version: Some(version_token.to_owned()),
        mode,
        precision,
        build,
        locale,
        chunk_format,
        product_schema,
        has_lizlib,
        explicit_kind,
        header_line: sanitize_ascii(raw_line),
        body_offset,
        canonical,
    })
}

/// Parses an explicit `NavisWorks` / `Navisworks` labeled binary header.
///
/// Accepts headers such as:
/// - `NavisWorks NWD V2024\n...`
/// - `Navisworks NWC 2023\0...`
/// - `NavisWorks\0NWD\0...`
/// - `NavisWorks-NWD:1.0\n...`
///
/// Strictly rejects plain English prose (for example `"Navisworks is a tool"`).
pub(crate) fn parse_labeled_binary_header(bytes: &[u8]) -> Option<ParsedHeader> {
    let prefix_len = if bytes.starts_with(NAVISWORKS_CAMEL) {
        NAVISWORKS_CAMEL.len()
    } else if bytes.starts_with(NAVISWORKS_LOWER) {
        NAVISWORKS_LOWER.len()
    } else {
        return None;
    };

    let sep = *bytes.get(prefix_len)?;
    if !matches!(sep, b' ' | b':' | b'-' | b'/' | b'\0') {
        return None;
    }

    // NUL-framed binary header: e.g. `NavisWorks\0NWD\0V1.0\0<payload>`
    if sep == b'\0' {
        let scan_end = bytes.len().min(MAX_HEADER_LINE_BYTES);
        let rest_start = prefix_len.checked_add(1)?;
        let rest = bytes.get(rest_start..scan_end)?;
        let kind_end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        let kind_bytes = rest.get(..kind_end)?;
        let kind_str = std::str::from_utf8(kind_bytes).ok()?;
        let explicit_kind = parse_kind_token(kind_str)?;

        let mut cursor = rest_start.checked_add(kind_end)?;
        let mut version = None;
        let mut has_lizlib = false;
        let mut canonical = false;

        if cursor < scan_end && bytes.get(cursor) == Some(&0) {
            cursor = cursor.checked_add(1)?;
            canonical = true;
            if let Some(after_kind) = bytes.get(cursor..scan_end) {
                if let Some(ver_end) = after_kind.iter().position(|&b| b == 0) {
                    if let Some(ver_bytes) = after_kind.get(..ver_end) {
                        if let Ok(ver_str) = std::str::from_utf8(ver_bytes) {
                            if let Some(v) = parse_version_token(ver_str) {
                                version = Some(v);
                                cursor = cursor.checked_add(ver_end)?.checked_add(1)?;
                            } else if ver_str.eq_ignore_ascii_case("lizlib") {
                                has_lizlib = true;
                                cursor = cursor.checked_add(ver_end)?.checked_add(1)?;
                            }
                        }
                    }
                }
            }
        }

        let header_preview = format!("NavisWorks {kind_str}");
        return Some(ParsedHeader {
            framing: HeaderFraming::LabeledBinary,
            stream_version: version,
            mode: Some("binary".to_owned()),
            precision: None,
            build: None,
            locale: None,
            chunk_format: None,
            product_schema: None,
            has_lizlib,
            explicit_kind: Some(explicit_kind),
            header_line: header_preview,
            body_offset: cursor,
            canonical,
        });
    }

    let (raw_line, body_offset) = extract_header_line(bytes);
    let line = std::str::from_utf8(raw_line).ok()?;
    let after_sep = line.get(prefix_len.checked_add(1)?..)?;

    let mut raw_tokens = after_sep
        .split(|c: char| c.is_ascii_whitespace() || c == ':' || c == '-' || c == '/')
        .filter(|t| !t.is_empty());

    let first_token = raw_tokens.next()?;
    let explicit_kind = parse_kind_token(first_token)?;

    let mut stream_version = None;
    let mut has_lizlib = false;
    let mut chunk_format = None;
    for token in raw_tokens.take(MAX_HEADER_TOKENS) {
        if token.eq_ignore_ascii_case("lizlib") {
            has_lizlib = true;
        } else if token.to_ascii_lowercase().starts_with("lichunk-") {
            chunk_format = Some(token.to_owned());
        } else if stream_version.is_none() {
            if let Some(v) = parse_version_token(token) {
                stream_version = Some(v);
            }
        }
    }

    // Require an explicit terminator (\r\n, \n, or \0) or explicit version/lizlib
    // token so bare strings like "Navisworks Document" without framing do not
    // false-positive on plain prose.
    let has_terminator = body_offset > raw_line.len();
    let canonical = has_terminator && (stream_version.is_some() || has_lizlib || sep != b' ');
    let has_nwd_or_nwc_acronym =
        first_token.eq_ignore_ascii_case("nwd") || first_token.eq_ignore_ascii_case("nwc");

    if !canonical && !has_nwd_or_nwc_acronym {
        return None;
    }

    Some(ParsedHeader {
        framing: HeaderFraming::LabeledBinary,
        stream_version,
        mode: Some("binary".to_owned()),
        precision: None,
        build: None,
        locale: None,
        chunk_format,
        product_schema: None,
        has_lizlib,
        explicit_kind: Some(explicit_kind),
        header_line: sanitize_ascii(raw_line),
        body_offset,
        canonical: canonical || (has_terminator && has_nwd_or_nwc_acronym),
    })
}

fn parse_kind_token(token: &str) -> Option<ExplicitKind> {
    if token.eq_ignore_ascii_case("nwd") || token.eq_ignore_ascii_case("document") {
        Some(ExplicitKind::Nwd)
    } else if token.eq_ignore_ascii_case("nwc") || token.eq_ignore_ascii_case("cache") {
        Some(ExplicitKind::Nwc)
    } else {
        None
    }
}

fn parse_version_token(token: &str) -> Option<String> {
    let trimmed = token
        .strip_prefix('V')
        .or_else(|| token.strip_prefix('v'))
        .unwrap_or(token);
    if is_dotted_version(trimmed)
        || (trimmed.len() == 4 && trimmed.bytes().all(|b| b.is_ascii_digit()))
    {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn is_dotted_version(s: &str) -> bool {
    let Some((major, minor)) = s.split_once('.') else {
        return false;
    };
    !major.is_empty()
        && !minor.is_empty()
        && major.len() <= 6
        && minor.len() <= 6
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit())
}

fn extract_header_line(bytes: &[u8]) -> (&[u8], usize) {
    let limit = bytes.len().min(MAX_HEADER_LINE_BYTES);
    let window = bytes.get(..limit).unwrap_or(bytes);
    for (idx, &b) in window.iter().enumerate() {
        if b == b'\n' {
            let line_end = match idx.checked_sub(1) {
                Some(prev) if window.get(prev) == Some(&b'\r') => prev,
                _ => idx,
            };
            let next = idx.checked_add(1).unwrap_or(window.len());
            return (window.get(..line_end).unwrap_or(window), next);
        }
        if b == 0 {
            let next = idx.checked_add(1).unwrap_or(window.len());
            return (window.get(..idx).unwrap_or(window), next);
        }
    }
    (window, window.len())
}

fn sanitize_ascii(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &b in bytes.iter().take(256) {
        if (0x20..=0x7e).contains(&b) {
            out.push(char::from(b));
        } else if b == b'\t' {
            out.push(' ');
        }
    }
    out.trim().to_owned()
}
