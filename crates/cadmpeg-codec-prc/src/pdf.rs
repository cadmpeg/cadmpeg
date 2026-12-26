// SPDX-License-Identifier: Apache-2.0
//! Bounded 3D PDF container detection and embedded PRC stream extraction.

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use memchr::memmem;

use crate::loss::PrcLossCode;
use crate::prc;

/// PDF header scan window per ISO 32000-1 §7.5.2.
// resource-cap: MAX_PDF_HEADER_OFFSET = 1
const MAX_PDF_HEADER_OFFSET: usize = 1_024;

/// Maximum backward byte window searched for a stream dictionary before
/// `stream`.
// resource-cap: MAX_PDF_DICT_BYTES = 2
const MAX_PDF_DICT_BYTES: usize = 16_384;

/// Maximum nested dictionary depth accepted while matching `<< ... >>`.
// resource-cap: MAX_PDF_DICT_DEPTH = 2
const MAX_PDF_DICT_DEPTH: usize = 32;

/// Maximum embedded PRC streams collected from one PDF container.
// resource-cap: MAX_PDF_STREAMS = 2
const MAX_PDF_STREAMS: usize = 4_096;

/// Decompressed prefix window probed during PDF stream detection.
// resource-cap: MAX_PDF_PROBE_BYTES = 1
const MAX_PDF_PROBE_BYTES: usize = 128;

/// Local work budget capping stream-dictionary scans per PDF input.
// resource-cap: MAX_PDF_SCAN_WORK = 4
pub(crate) const MAX_PDF_SCAN_WORK: usize = 1 << 20;

/// Parsed `%PDF-M.m` header signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdfHeader {
    pub(crate) version: String,
    pub(crate) header_offset: usize,
}

/// How a PRC stream is attached inside a PDF document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrcEmbedding {
    /// Standard PDF 3D stream dictionary carrying `/Subtype /PRC`.
    Annotation3d,
    /// Embedded file / `RichMedia` stream whose payload opens with a valid PRC
    /// header.
    EmbeddedFile,
}

impl PrcEmbedding {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Annotation3d => "3d-annotation",
            Self::EmbeddedFile => "embedded-file",
        }
    }
}

/// Filter classification for a PDF stream dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PdfFilter {
    None,
    FlateDecode,
    Unsupported(String),
}

/// One PRC stream extracted from a 3D PDF container.
pub(crate) struct ExtractedPrcStream<'a> {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) embedding: PrcEmbedding,
    pub(crate) compressed: bool,
    pub(crate) stored_len: usize,
    pub(crate) stream_offset: usize,
    pub(crate) payload: View<'a>,
}

/// Extracted 3D PDF container state.
pub(crate) struct PdfDocument<'a> {
    pub(crate) header: PdfHeader,
    pub(crate) prc_streams: Vec<ExtractedPrcStream<'a>>,
    pub(crate) declared_prc_annotations: usize,
}

/// Parses a `%PDF-M.m` header within the leading header window.
pub(crate) fn parse_pdf_header(bytes: &[u8]) -> Option<PdfHeader> {
    let window = &bytes[..bytes.len().min(MAX_PDF_HEADER_OFFSET)];
    let offset = memmem::find(window, b"%PDF-")?;
    // Allow only optional UTF-8 BOM and ASCII whitespace before `%PDF-`.
    let leading = &window[..offset];
    let leading = leading.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(leading);
    if !leading.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let version_bytes = bytes.get(offset + 5..offset + 8)?;
    if !version_bytes[0].is_ascii_digit()
        || version_bytes[1] != b'.'
        || !version_bytes[2].is_ascii_digit()
    {
        return None;
    }
    let version = String::from_utf8(version_bytes.to_vec()).ok()?;
    Some(PdfHeader {
        version,
        header_offset: offset,
    })
}

/// Detects whether `view` is a 3D PDF carrying an embedded PRC stream.
///
/// Ordinary 2D PDFs and U3D-only 3D PDFs return [`Confidence::No`].
pub(crate) fn detect_pdf(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = view.window();
    if parse_pdf_header(bytes).is_none() {
        return Ok(Confidence::No);
    }
    let budget = WorkBudget::new(MAX_PDF_SCAN_WORK);
    let mut best = Confidence::No;
    let mut cursor = 0_usize;
    let finder = memmem::Finder::new(b"stream");

    while let Some(rel) = finder.find(&bytes[cursor..]) {
        if !budget.charge() {
            break;
        }
        let kw_pos = cursor + rel;
        let Some(body_start) = stream_body_start(bytes, kw_pos) else {
            cursor = kw_pos + 6;
            continue;
        };
        let Some((dict_start, dict_end)) = find_preceding_dictionary(bytes, kw_pos) else {
            cursor = body_start;
            continue;
        };
        let dict = &bytes[dict_start..dict_end];
        let is_subtype_prc = has_top_level_name_pair(dict, b"Subtype", b"PRC");
        let is_type_3d = has_top_level_name_pair(dict, b"Type", b"3D");
        let filter = parse_filter(dict);
        let declared_len = parse_direct_length(dict);

        let body_available = &bytes[body_start..];
        let next_cursor = advance_past_stream(bytes, body_start, declared_len);

        if is_subtype_prc {
            if matches_prc_payload_prefix(ctx, view, body_start, &filter)? {
                return Ok(Confidence::High);
            }
            if is_type_3d && body_available.len() < prc::MIN_HEADER_PREFIX_LEN {
                best = best.max(Confidence::High);
            } else if body_available.len() < prc::MIN_HEADER_PREFIX_LEN
                || matches!(filter, PdfFilter::Unsupported(_))
            {
                best = best.max(Confidence::Medium);
            }
        } else if matches_prc_payload_prefix(ctx, view, body_start, &filter)? {
            return Ok(Confidence::High);
        }

        cursor = next_cursor;
    }

    Ok(best)
}

/// Extracts all embedded PRC streams from a PDF document using the default
/// [`MAX_PDF_SCAN_WORK`] budget.
pub(crate) fn extract_prc_streams<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<PdfDocument<'a>, CodecError> {
    extract_prc_streams_with_budget(ctx, root, &WorkBudget::new(MAX_PDF_SCAN_WORK), losses)
}

/// Extracts all embedded PRC streams from a PDF document under `budget`.
pub(crate) fn extract_prc_streams_with_budget<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Result<PdfDocument<'a>, CodecError> {
    let bytes = root.window();
    let header = parse_pdf_header(bytes)
        .ok_or_else(|| CodecError::WrongFormat("input does not open with a %PDF- header".into()))?;

    let mut prc_streams = Vec::new();
    let mut declared_prc_annotations = 0_usize;
    let mut cursor = header.header_offset;
    let finder = memmem::Finder::new(b"stream");

    while let Some(rel) = finder.find(&bytes[cursor..]) {
        if !budget.charge() {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF stream scan stopped at work budget ({MAX_PDF_SCAN_WORK} stream steps)"
            )));
            break;
        }
        let kw_pos = cursor + rel;
        let Some(body_start) = stream_body_start(bytes, kw_pos) else {
            cursor = kw_pos + 6;
            continue;
        };
        let Some((dict_start, dict_end)) = find_preceding_dictionary(bytes, kw_pos) else {
            cursor = body_start;
            continue;
        };
        let dict = &bytes[dict_start..dict_end];
        let is_subtype_prc = has_top_level_name_pair(dict, b"Subtype", b"PRC");
        let filter = parse_filter(dict);
        let declared_len = parse_direct_length(dict);
        let object_id = parse_preceding_object_id(bytes, dict_start);

        if is_subtype_prc {
            declared_prc_annotations += 1;
        }

        let next_cursor = advance_past_stream(bytes, body_start, declared_len);

        if !is_subtype_prc && !matches_prc_payload_prefix(ctx, root, body_start, &filter)? {
            cursor = next_cursor;
            continue;
        }

        if prc_streams.len() >= MAX_PDF_STREAMS {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF PRC stream count reached limit ({MAX_PDF_STREAMS})"
            )));
            break;
        }

        match filter {
            PdfFilter::Unsupported(ref name) => {
                if is_subtype_prc {
                    losses.push(PrcLossCode::PdfStreamFilterUnsupported.note(format!(
                        "PDF /Subtype /PRC stream at offset {body_start} uses unsupported filter `{name}`"
                    )));
                }
            }
            PdfFilter::None => {
                let raw_end = resolve_raw_stream_end(bytes, body_start, declared_len);
                let Some(payload) = prc::relative_child(root, body_start, raw_end) else {
                    if is_subtype_prc {
                        losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                            "PDF /Subtype /PRC stream span {body_start}..{raw_end} lies outside input"
                        )));
                    }
                    cursor = next_cursor;
                    continue;
                };
                let effective_payload = trim_to_declared_prc_size(payload);
                if prc::looks_like_prc_header(effective_payload.window()) {
                    prc_streams.push(ExtractedPrcStream {
                        object_id,
                        embedding: if is_subtype_prc {
                            PrcEmbedding::Annotation3d
                        } else {
                            PrcEmbedding::EmbeddedFile
                        },
                        compressed: false,
                        stored_len: effective_payload.window().len(),
                        stream_offset: body_start,
                        payload: effective_payload,
                    });
                } else if is_subtype_prc {
                    losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                        "PDF /Subtype /PRC stream at offset {body_start} does not open with a valid PRC header"
                    )));
                }
            }
            PdfFilter::FlateDecode => {
                let raw_end = resolve_raw_stream_end(bytes, body_start, declared_len);
                let Some(encoded_view) = prc::relative_child(root, body_start, raw_end) else {
                    if is_subtype_prc {
                        losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                            "PDF /Subtype /PRC FlateDecode stream span {body_start}..{raw_end} lies outside input"
                        )));
                    }
                    cursor = next_cursor;
                    continue;
                };
                match inflate_zlib_member(ctx, encoded_view, ExpandSpec::Unknown) {
                    Ok((expanded, consumed)) => {
                        let effective_payload = trim_to_declared_prc_size(expanded);
                        if prc::looks_like_prc_header(effective_payload.window()) {
                            prc_streams.push(ExtractedPrcStream {
                                object_id,
                                embedding: if is_subtype_prc {
                                    PrcEmbedding::Annotation3d
                                } else {
                                    PrcEmbedding::EmbeddedFile
                                },
                                compressed: true,
                                stored_len: declared_len.unwrap_or(consumed),
                                stream_offset: body_start,
                                payload: effective_payload,
                            });
                        } else if is_subtype_prc {
                            losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                                "decompressed PDF /Subtype /PRC stream at offset {body_start} does not open with a valid PRC header"
                            )));
                        }
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        if is_subtype_prc {
                            losses.push(PrcLossCode::PdfStreamUnreadable.note(format!(
                                "PDF /Subtype /PRC FlateDecode stream at offset {body_start} failed decompression: {error}"
                            )));
                        }
                    }
                }
            }
        }

        cursor = next_cursor;
    }

    Ok(PdfDocument {
        header,
        prc_streams,
        declared_prc_annotations,
    })
}

fn trim_to_declared_prc_size(view: View<'_>) -> View<'_> {
    if let Ok(header) = prc::parse_header(view) {
        if let Ok(declared) = usize::try_from(header.file_size) {
            if declared <= view.window().len() {
                if let Some(trimmed) = prc::relative_child(view, 0, declared) {
                    return trimmed;
                }
            }
        }
    }
    view
}

fn matches_prc_payload_prefix(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    body_start: usize,
    filter: &PdfFilter,
) -> Result<bool, CodecError> {
    let bytes = view.window();
    let Some(rest) = bytes.get(body_start..) else {
        return Ok(false);
    };
    match filter {
        PdfFilter::None => Ok(prc::looks_like_prc_header(rest)),
        PdfFilter::FlateDecode => {
            if !is_zlib_header(rest) {
                return Ok(false);
            }
            let Some(slice) = prc::relative_child(view, body_start, bytes.len()) else {
                return Ok(false);
            };
            let Some(inflated) = ctx.inflate_probe(slice, MAX_PDF_PROBE_BYTES, true)? else {
                return Ok(false);
            };
            Ok(prc::looks_like_prc_header(&inflated))
        }
        PdfFilter::Unsupported(_) => Ok(false),
    }
}

fn is_zlib_header(bytes: &[u8]) -> bool {
    let Some(&[cmf, flg]) = bytes.get(..2) else {
        return false;
    };
    (cmf & 0x0f) == 8 && (cmf >> 4) <= 7 && ((u16::from(cmf) << 8) | u16::from(flg)) % 31 == 0
}

fn stream_body_start(bytes: &[u8], kw_pos: usize) -> Option<usize> {
    // Reject `endstream` or identifiers ending in `stream`.
    if kw_pos > 0 {
        let prev = bytes[kw_pos - 1];
        if !is_pdf_whitespace(prev) && prev != b'>' {
            return None;
        }
    }
    let after = kw_pos.checked_add(6)?;
    if bytes.get(after..after + 2) == Some(b"\r\n") {
        Some(after + 2)
    } else if matches!(bytes.get(after), Some(b'\n' | b'\r')) {
        Some(after + 1)
    } else {
        None
    }
}

fn advance_past_stream(bytes: &[u8], body_start: usize, declared_len: Option<usize>) -> usize {
    if let Some(len) = declared_len {
        if let Some(after_body) = body_start.checked_add(len) {
            if after_body <= bytes.len() {
                if let Some(rel) = memmem::find(
                    &bytes[after_body..bytes.len().min(after_body + 32)],
                    b"endstream",
                ) {
                    return after_body + rel + 9;
                }
                return after_body;
            }
        }
    }
    body_start
}

fn resolve_raw_stream_end(bytes: &[u8], body_start: usize, declared_len: Option<usize>) -> usize {
    if let Some(len) = declared_len {
        if let Some(end) = body_start.checked_add(len) {
            if end <= bytes.len() {
                return end;
            }
        }
    }
    if let Some(rel) = memmem::find(&bytes[body_start..], b"endstream") {
        let mut end = body_start + rel;
        if end > body_start && bytes[end - 1] == b'\n' {
            end -= 1;
            if end > body_start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
        } else if end > body_start && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        return end;
    }
    bytes.len()
}

/// Finds the balanced `<< ... >>` dictionary immediately preceding `stream`.
fn find_preceding_dictionary(bytes: &[u8], kw_pos: usize) -> Option<(usize, usize)> {
    let mut end = kw_pos;
    while end > 0 && is_pdf_whitespace(bytes[end - 1]) {
        end -= 1;
    }
    if end < 2 || bytes.get(end - 2..end) != Some(b">>") {
        return None;
    }
    let window_start = window_floor(end, MAX_PDF_DICT_BYTES);
    let mut pos = end - 2;
    let mut depth = 1_usize;
    let mut paren_depth = 0_usize;

    while pos > window_start {
        pos -= 1;
        let ch = bytes[pos];
        // Track unescaped literal string parentheses in reverse so `<<` or `>>`
        // inside a PDF string does not corrupt dictionary depth.
        if ch == b')' && !is_escaped_in_reverse(bytes, pos) {
            paren_depth += 1;
            continue;
        }
        if ch == b'(' && !is_escaped_in_reverse(bytes, pos) {
            if let Some(next) = paren_depth.checked_sub(1) {
                paren_depth = next;
            }
            continue;
        }
        if paren_depth > 0 {
            continue;
        }
        if pos > window_start && bytes[pos - 1] == b'>' && ch == b'>' {
            depth += 1;
            if depth > MAX_PDF_DICT_DEPTH {
                return None;
            }
            pos -= 1;
        } else if pos > window_start && bytes[pos - 1] == b'<' && ch == b'<' {
            depth -= 1;
            pos -= 1;
            if depth == 0 {
                return Some((pos, end));
            }
        }
    }
    None
}

fn is_escaped_in_reverse(bytes: &[u8], pos: usize) -> bool {
    let mut backslashes = 0_usize;
    let mut idx = pos;
    while idx > 0 && bytes[idx - 1] == b'\\' {
        backslashes += 1;
        idx -= 1;
    }
    (backslashes & 1) == 1
}

fn window_floor(end: usize, span: usize) -> usize {
    end - end.min(span)
}

fn parse_preceding_object_id(bytes: &[u8], dict_start: usize) -> Option<(u32, u32)> {
    let mut end = dict_start;
    while end > 0 && is_pdf_whitespace(bytes[end - 1]) {
        end -= 1;
    }
    if end < 3 || bytes.get(end - 3..end) != Some(b"obj") {
        return None;
    }
    let window_start = window_floor(end, 48);
    let prefix = std::str::from_utf8(&bytes[window_start..end - 3]).ok()?;
    let mut parts = prefix.split_ascii_whitespace().rev();
    let gen_num = parts.next()?.parse::<u32>().ok()?;
    let obj_num = parts.next()?.parse::<u32>().ok()?;
    Some((obj_num, gen_num))
}

/// Checks whether a top-level dictionary entry `/<key> /<value>` is present.
fn has_top_level_name_pair(dict: &[u8], key: &[u8], value: &[u8]) -> bool {
    let Some(val_start) = find_top_level_key(dict, key) else {
        return false;
    };
    let mut pos = skip_pdf_ws(dict, val_start);
    if dict.get(pos) != Some(&b'/') {
        return false;
    }
    pos += 1;
    let name_end = scan_pdf_name_end(dict, pos);
    &dict[pos..name_end] == value
}

/// Parses a direct non-negative integer `/Length N` (ignoring indirect `N G R`).
fn parse_direct_length(dict: &[u8]) -> Option<usize> {
    let val_start = find_top_level_key(dict, b"Length")?;
    let pos = skip_pdf_ws(dict, val_start);
    let (first, after_first) = read_ascii_usize(dict, pos)?;
    let next_pos = skip_pdf_ws(dict, after_first);
    if let Some((_, after_second)) = read_ascii_usize(dict, next_pos) {
        let r_pos = skip_pdf_ws(dict, after_second);
        if dict.get(r_pos) == Some(&b'R') {
            return None;
        }
    }
    Some(first)
}

/// Parses the top-level `/Filter` entry of a PDF stream dictionary.
fn parse_filter(dict: &[u8]) -> PdfFilter {
    let Some(val_start) = find_top_level_key(dict, b"Filter") else {
        return PdfFilter::None;
    };
    let pos = skip_pdf_ws(dict, val_start);
    match dict.get(pos) {
        Some(&b'/') => {
            let end = scan_pdf_name_end(dict, pos + 1);
            classify_single_filter(&dict[pos + 1..end])
        }
        Some(&b'[') => {
            let mut cursor = pos + 1;
            let mut filters = Vec::new();
            while cursor < dict.len() {
                cursor = skip_pdf_ws(dict, cursor);
                match dict.get(cursor) {
                    Some(&b']') => break,
                    Some(&b'/') => {
                        let end = scan_pdf_name_end(dict, cursor + 1);
                        filters.push(&dict[cursor + 1..end]);
                        cursor = end;
                    }
                    _ => return PdfFilter::Unsupported("non-name filter array".into()),
                }
            }
            match filters.as_slice() {
                [] => PdfFilter::None,
                [single] => classify_single_filter(single),
                many => {
                    let joined = many
                        .iter()
                        .map(|name| String::from_utf8_lossy(name).into_owned())
                        .collect::<Vec<_>>()
                        .join(",");
                    PdfFilter::Unsupported(joined)
                }
            }
        }
        _ => PdfFilter::Unsupported("indirect-or-invalid".into()),
    }
}

fn classify_single_filter(name: &[u8]) -> PdfFilter {
    if name == b"FlateDecode" || name == b"Fl" {
        PdfFilter::FlateDecode
    } else {
        PdfFilter::Unsupported(String::from_utf8_lossy(name).into_owned())
    }
}

/// Finds the byte offset immediately after a top-level `/<key>` token inside
/// `dict` (`<< ... >>`), skipping nested dictionaries, arrays, and strings.
fn find_top_level_key(dict: &[u8], key: &[u8]) -> Option<usize> {
    if dict.len() < 4 || dict.get(..2) != Some(b"<<") || dict.get(dict.len() - 2..) != Some(b">>") {
        return None;
    }
    let inner = &dict[2..dict.len() - 2];
    let mut pos = 0_usize;
    let mut dict_depth = 0_usize;
    let mut array_depth = 0_usize;

    while pos < inner.len() {
        let ch = inner[pos];
        if is_pdf_whitespace(ch) {
            pos += 1;
            continue;
        }
        if ch == b'%' {
            while pos < inner.len() && inner[pos] != b'\n' && inner[pos] != b'\r' {
                pos += 1;
            }
            continue;
        }
        if ch == b'(' {
            pos = skip_pdf_literal_string(inner, pos);
            continue;
        }
        if inner.get(pos..pos + 2) == Some(b"<<") {
            dict_depth += 1;
            pos += 2;
            continue;
        }
        if inner.get(pos..pos + 2) == Some(b">>") {
            if let Some(next) = dict_depth.checked_sub(1) {
                dict_depth = next;
            }
            pos += 2;
            continue;
        }
        if ch == b'<' {
            pos += 1;
            while pos < inner.len() && inner[pos] != b'>' {
                pos += 1;
            }
            if pos < inner.len() {
                pos += 1;
            }
            continue;
        }
        if ch == b'[' {
            array_depth += 1;
            pos += 1;
            continue;
        }
        if ch == b']' {
            if let Some(next) = array_depth.checked_sub(1) {
                array_depth = next;
            }
            pos += 1;
            continue;
        }
        if ch == b'/' {
            let name_end = scan_pdf_name_end(inner, pos + 1);
            if dict_depth == 0 && array_depth == 0 && &inner[pos + 1..name_end] == key {
                return Some(2 + name_end);
            }
            pos = name_end;
            continue;
        }
        pos += 1;
    }
    None
}

fn skip_pdf_literal_string(bytes: &[u8], start: usize) -> usize {
    let mut pos = start + 1;
    let mut depth = 1_usize;
    while pos < bytes.len() && depth > 0 {
        match bytes[pos] {
            b'\\' => {
                pos = pos.checked_add(2).unwrap_or(bytes.len()).min(bytes.len());
            }
            b'(' => {
                depth += 1;
                pos += 1;
            }
            b')' => {
                depth -= 1;
                pos += 1;
            }
            _ => pos += 1,
        }
    }
    pos
}

fn skip_pdf_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && is_pdf_whitespace(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn scan_pdf_name_end(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && !is_pdf_whitespace(bytes[pos]) && !is_pdf_delimiter(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn read_ascii_usize(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut pos = start;
    let mut value = 0_usize;
    let mut digits = 0_usize;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        let digit = usize::from(bytes[pos] - b'0');
        value = value.checked_mul(10)?.checked_add(digit)?;
        pos += 1;
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    Some((value, pos))
}

const fn is_pdf_whitespace(byte: u8) -> bool {
    matches!(byte, 0x00 | 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}

const fn is_pdf_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
    use cadmpeg_ir::codec::Confidence;

    use super::{detect_pdf, extract_prc_streams_with_budget, parse_pdf_header, PrcEmbedding};
    use crate::loss::PrcLossCode;
    use crate::test_support::{
        build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_embedded_file, build_3d_pdf_u3d_only,
        build_minimal_prc,
    };

    #[test]
    fn rejects_ordinary_2d_pdf_and_u3d_only_3d_pdf() {
        for bytes in [build_2d_pdf(), build_3d_pdf_u3d_only()] {
            assert!(parse_pdf_header(&bytes).is_some());
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(detect_pdf(&ctx, root).unwrap(), Confidence::No);
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn detects_and_extracts_raw_and_flate_3d_pdf_prc_streams() {
        let prc = build_minimal_prc(7094, 15083, "Bracket");
        for compressed in [false, true] {
            let pdf = build_3d_pdf_annotation(&prc, compressed);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(detect_pdf(&ctx, root).unwrap(), Confidence::High);
            let mut losses = Vec::new();
            let doc =
                extract_prc_streams_with_budget(&ctx, root, &WorkBudget::new(64), &mut losses)
                    .unwrap();
            assert!(losses.is_empty(), "{losses:?}");
            assert_eq!(doc.header.version, "1.7");
            assert_eq!(doc.prc_streams.len(), 1);
            assert_eq!(doc.prc_streams[0].embedding, PrcEmbedding::Annotation3d);
            assert_eq!(doc.prc_streams[0].compressed, compressed);
            assert_eq!(doc.prc_streams[0].payload.window(), prc.as_slice());
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn detects_and_extracts_embedded_file_prc_stream_inside_pdf() {
        let prc = build_minimal_prc(8137, 8137, "Sphere");
        let pdf = build_3d_pdf_embedded_file(&prc);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(detect_pdf(&ctx, root).unwrap(), Confidence::High);
        let mut losses = Vec::new();
        let doc =
            extract_prc_streams_with_budget(&ctx, root, &WorkBudget::new(64), &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(doc.prc_streams.len(), 1);
        assert_eq!(doc.prc_streams[0].embedding, PrcEmbedding::EmbeddedFile);
        assert_eq!(doc.prc_streams[0].payload.window(), prc.as_slice());
        ctx.finish_session().unwrap();
    }

    #[test]
    fn reports_pdf_scan_capped_when_work_budget_is_exhausted() {
        let prc = build_minimal_prc(8137, 8137, "Capped");
        let pdf = build_3d_pdf_annotation(&prc, false);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        let mut losses = Vec::new();
        let doc =
            extract_prc_streams_with_budget(&ctx, root, &WorkBudget::new(0), &mut losses).unwrap();
        assert!(doc.prc_streams.is_empty());
        assert!(losses
            .iter()
            .any(|note| PrcLossCode::PdfScanCapped.matches(note)));
        ctx.finish_session().unwrap();
    }
}
