// SPDX-License-Identifier: Apache-2.0
//! ZW3D and legacy VX preamble detection, bounded marker/preview scanning,
//! and container summary construction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, Zw3dFamily};
use crate::loss::Zw3dLossCode;

/// Full standard ZW3D / legacy VX preamble length (`0x300` bytes).
pub(crate) const PREAMBLE_LEN: usize = 0x300;
/// Length of lines 1 through 4 in the 768-byte preamble (`0x80` bytes).
pub(crate) const LINE_LEN: usize = 0x80;
/// Offset of the newline terminating line 1 in the 768-byte preamble.
const LINE1_NL: usize = LINE_LEN - 1;
/// Fixed 2-byte prefix on line 2 of the 768-byte preamble.
pub(crate) const LINE2_TAG: &[u8; 2] = b"@,";
/// Exclusive end offset of the fixed 2-byte tag on line 2.
const LINE2_TAG_END: usize = LINE_LEN + 2;
/// Minimum prefix shared by variant `Z3` part containers.
pub(crate) const Z3_VARIANT_MAGIC: &[u8; 8] = b"Z3******";
/// Minimum contiguous `*` count after `Z3` to accept a variant header without
/// a trailing known marker in the detection prefix.
const MIN_VARIANT_STARS_NO_MARKER: usize = 14;
/// Reserved byte ranges for `*` padding in the 768-byte preamble.
pub(crate) const LINE2_VAR_END: usize = 0x0B3;
pub(crate) const LINE2_NL: usize = 0x0FF;
pub(crate) const LINE3_START: usize = 0x100;
pub(crate) const LINE3_VAR_END: usize = 0x11E;
pub(crate) const LINE3_NL: usize = 0x17F;
pub(crate) const LINE4_START: usize = 0x180;
pub(crate) const LINE4_VAR_END: usize = 0x18A;
pub(crate) const LINE4_NL: usize = 0x1FF;
pub(crate) const LINE5_START: usize = 0x200;
pub(crate) const LINE5_NL: usize = 0x2FF;

/// Known internal ASCII marker tokens scanned in ZW3D bodies.
pub(crate) const KNOWN_MARKERS: &[&str] = &["CGAT", "DMAT", "PMIDMAT", "WINDOWSNT", "ZWSOFT"];

use cadmpeg_ir::assets::PNG_MAGIC as PNG_SIG;
const PNG_MIN_LEN: usize = PNG_SIG.len() + 25;
const BMP_MIN_FILE_LEN: usize = 54;

/// Maximum prefix bytes inspected for marker confirmation during `detect()`.
// resource-cap: MAX_DETECT_SCAN_BYTES = 1
const MAX_DETECT_SCAN_BYTES: usize = 64 * 1024;

/// Maximum byte span walked during body marker and preview scanning.
// resource-cap: MAX_BODY_SCAN_BYTES = 4
pub(crate) const MAX_BODY_SCAN_BYTES: usize = 64 * 1024 * 1024;

/// Maximum embedded preview images recorded from a single body scan.
// resource-cap: MAX_PREVIEW_ENTRIES = 2
const MAX_PREVIEW_ENTRIES: usize = 16;

/// Maximum PNG chunks validated per candidate signature.
// resource-cap: MAX_PNG_CHUNKS = 2
const MAX_PNG_CHUNKS: usize = 4_096;

/// Maximum length accepted for a variant preamble first line before `\n`.
// resource-cap: MAX_VARIANT_LINE_LEN = 1
const MAX_VARIANT_LINE_LEN: usize = 256;

/// Maximum printable length kept per preamble line field.
// resource-cap: MAX_FIELD_LEN = 1
const MAX_FIELD_LEN: usize = 64;

/// Validated embedded standard image payload found in the container body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmbeddedPreview {
    pub(crate) format: &'static str,
    pub(crate) offset: u64,
    pub(crate) len: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Result of parsing a ZW3D / legacy VX outer preamble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHeader {
    pub(crate) family: Zw3dFamily,
    pub(crate) preamble_len: usize,
    pub(crate) line2_field: Option<String>,
    pub(crate) line3_field: Option<String>,
    pub(crate) line4_field: Option<String>,
    pub(crate) noncanonical_reasons: Vec<String>,
}

/// Result of opening a ZW3D container and optionally scanning its body.
#[derive(Debug, Clone)]
pub(crate) struct OpenedDocument {
    pub(crate) header: ParsedHeader,
    pub(crate) body_len: usize,
    pub(crate) marker_counts: BTreeMap<&'static str, u64>,
    pub(crate) previews: Vec<EmbeddedPreview>,
    pub(crate) scan_capped: bool,
    pub(crate) losses: Vec<LossNote>,
}

/// Detects ZW3D (`.z3`, `.z3prt`, `.z3asm`) and legacy VX preambles.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    if bytes.len() < Z3_VARIANT_MAGIC.len() {
        return Confidence::No;
    }

    if is_full_768_line1(bytes, *b"Z3") {
        if bytes.get(LINE_LEN..LINE2_TAG_END) == Some(LINE2_TAG.as_slice()) {
            return Confidence::High;
        }
        return Confidence::Medium;
    }

    if is_full_768_header(bytes, *b"VX") {
        return Confidence::High;
    }

    if bytes.starts_with(Z3_VARIANT_MAGIC) {
        let scan_end = bytes.len().min(MAX_DETECT_SCAN_BYTES);
        if has_known_marker(bytes.get(..scan_end).unwrap_or(bytes)) {
            return Confidence::High;
        }
        let star_run = bytes
            .get(2..)
            .map_or(0, |tail| tail.iter().take_while(|&&b| b == b'*').count());
        if star_run >= MIN_VARIANT_STARS_NO_MARKER {
            if let Some(after_stars) = 2_usize.checked_add(star_run) {
                if bytes.get(after_stars) == Some(&b'\n') {
                    return Confidence::Medium;
                }
            }
            if star_run >= 32 {
                return Confidence::Medium;
            }
        }
    }

    Confidence::No
}

/// Parses the preamble and optionally performs bounded marker and preview scanning.
pub(crate) fn open(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
    scan_body: bool,
    work: &WorkBudget,
) -> Result<OpenedDocument, CodecError> {
    let bytes = root.window();
    let header = parse_header(bytes).ok_or_else(|| {
        CodecError::WrongFormat("input does not match ZW3D or legacy VX container framing".into())
    })?;
    let mut losses = Vec::new();
    for reason in &header.noncanonical_reasons {
        losses.push(Zw3dLossCode::ContainerNoncanonical.note(reason.clone()));
    }

    let body_start = header.preamble_len.min(bytes.len());
    let body = bytes.get(body_start..).unwrap_or(&[]);
    let mut marker_counts = BTreeMap::new();
    let mut previews = Vec::new();
    let mut scan_capped = false;

    if scan_body && !body.is_empty() {
        let scan_limit = body.len().min(MAX_BODY_SCAN_BYTES);
        if scan_limit < body.len() {
            scan_capped = true;
        }
        let budget_step = scan_limit;
        let scan_slice = if work.charge_by(budget_step) {
            body.get(..scan_limit).unwrap_or(body)
        } else {
            scan_capped = true;
            &[]
        };

        for &marker in KNOWN_MARKERS {
            let count = count_subslice(scan_slice, marker.as_bytes());
            if count > 0 {
                marker_counts.insert(marker, count);
            }
        }
        previews = find_embedded_previews(scan_slice, u64_from_index(body_start));
    }

    if scan_capped {
        losses.push(Zw3dLossCode::BodyScanCapped.note(format!(
            "body scan capped before end of {}-byte body",
            body.len()
        )));
    }

    Ok(OpenedDocument {
        header,
        body_len: body.len(),
        marker_counts,
        previews,
        scan_capped,
        losses,
    })
}

/// Returns declared dialect entries from a parsed header.
pub(crate) fn declared_entries(header: &ParsedHeader) -> Vec<(NonBlankString, String)> {
    vec![
        (
            cadmpeg_core::nonblank_const!("header_family"),
            header.family.label().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("magic"),
            header.family.magic_tag().to_owned(),
        ),
        (
            cadmpeg_core::nonblank_const!("preamble_bytes"),
            header.preamble_len.to_string(),
        ),
    ]
}

/// Builds the container summary for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work = WorkBudget::new(MAX_BODY_SCAN_BYTES.min(root.window().len().max(1)));
    let opened = open(ctx, root, true, &work)?;

    let mut header_attrs = BTreeMap::new();
    header_attrs.insert(
        "header_family".to_owned(),
        opened.header.family.label().to_owned(),
    );
    header_attrs.insert(
        "magic".to_owned(),
        opened.header.family.magic_tag().to_owned(),
    );
    if let Some(ref field) = opened.header.line2_field {
        header_attrs.insert("line2".to_owned(), field.clone());
    }
    if let Some(ref field) = opened.header.line3_field {
        header_attrs.insert("line3".to_owned(), field.clone());
    }
    if let Some(ref field) = opened.header.line4_field {
        header_attrs.insert("line4".to_owned(), field.clone());
    }

    let mut body_attrs = BTreeMap::new();
    if !opened.marker_counts.is_empty() {
        let joined: Vec<&str> = opened.marker_counts.keys().copied().collect();
        body_attrs.insert("markers".to_owned(), joined.join(","));
    }
    if opened.scan_capped {
        body_attrs.insert("scan_capped".to_owned(), "true".to_owned());
    }

    let mut entries = vec![
        ContainerEntry {
            name: "preamble".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64_from_index(opened.header.preamble_len),
            ),
            attributes: header_attrs,
        },
        ContainerEntry {
            name: "body".to_owned(),
            role: ContainerRole::ModelData,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(opened.body_len)),
            attributes: body_attrs,
        },
    ];

    for (idx, preview) in opened.previews.iter().enumerate() {
        let mut attrs = BTreeMap::new();
        attrs.insert("format".to_owned(), preview.format.to_owned());
        attrs.insert("offset".to_owned(), preview.offset.to_string());
        attrs.insert("width".to_owned(), preview.width.to_string());
        attrs.insert("height".to_owned(), preview.height.to_string());
        entries.push(ContainerEntry {
            name: format!("preview-{idx}.{}", preview.format),
            role: ContainerRole::PreviewImage,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, preview.len),
            attributes: attrs,
        });
    }

    let mut notes = vec![format!(
        "ZW3D container ({}, preamble {} bytes, body {} bytes)",
        opened.header.family.label(),
        opened.header.preamble_len,
        opened.body_len
    )];
    if !opened.marker_counts.is_empty() {
        let markers: Vec<&str> = opened.marker_counts.keys().copied().collect();
        notes.push(format!("Detected markers: {}", markers.join(", ")));
    }
    if !opened.previews.is_empty() {
        notes.push(format!(
            "Detected {} embedded preview image(s)",
            opened.previews.len()
        ));
    }

    let declared = declared_entries(&opened.header);
    Ok(ContainerSummary::new(
        dialect::layers(opened.header.family, declared),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}

fn parse_header(bytes: &[u8]) -> Option<ParsedHeader> {
    if bytes.len() < Z3_VARIANT_MAGIC.len() {
        return None;
    }

    if is_full_768_line1(bytes, *b"Z3") {
        let mut noncanonical_reasons = Vec::new();
        let (line2_field, line3_field, line4_field, preamble_len) =
            parse_768_lines(bytes, &mut noncanonical_reasons);
        return Some(ParsedHeader {
            family: Zw3dFamily::Z3,
            preamble_len,
            line2_field,
            line3_field,
            line4_field,
            noncanonical_reasons,
        });
    }

    if is_full_768_header(bytes, *b"VX") {
        let mut noncanonical_reasons = Vec::new();
        let (line2_field, line3_field, line4_field, preamble_len) =
            parse_768_lines(bytes, &mut noncanonical_reasons);
        return Some(ParsedHeader {
            family: Zw3dFamily::VxLegacy,
            preamble_len,
            line2_field,
            line3_field,
            line4_field,
            noncanonical_reasons,
        });
    }

    if bytes.starts_with(Z3_VARIANT_MAGIC) {
        let scan_end = bytes.len().min(MAX_DETECT_SCAN_BYTES);
        let has_marker = has_known_marker(bytes.get(..scan_end).unwrap_or(bytes));
        let star_run = bytes
            .get(2..)
            .map_or(0, |tail| tail.iter().take_while(|&&b| b == b'*').count());
        let after_stars = 2_usize.checked_add(star_run)?;
        let line_nl = after_stars <= MAX_VARIANT_LINE_LEN && bytes.get(after_stars) == Some(&b'\n');
        if has_marker || (star_run >= MIN_VARIANT_STARS_NO_MARKER && (line_nl || star_run >= 32)) {
            let preamble_len = if line_nl {
                after_stars.checked_add(1)?
            } else {
                after_stars.min(MAX_VARIANT_LINE_LEN).min(bytes.len())
            };
            return Some(ParsedHeader {
                family: Zw3dFamily::Z3Variant,
                preamble_len,
                line2_field: None,
                line3_field: None,
                line4_field: None,
                noncanonical_reasons: Vec::new(),
            });
        }
    }

    None
}

fn parse_768_lines(
    bytes: &[u8],
    reasons: &mut Vec<String>,
) -> (Option<String>, Option<String>, Option<String>, usize) {
    if bytes.len() < PREAMBLE_LEN {
        reasons.push(format!(
            "768-byte preamble is truncated to {} byte(s)",
            bytes.len()
        ));
    } else {
        if bytes.get(LINE_LEN..LINE2_TAG_END) != Some(LINE2_TAG.as_slice()) {
            reasons.push("line 2 of 768-byte preamble does not start with '@,'".to_owned());
        }
        if !bytes.get(LINE2_VAR_END..LINE2_NL).is_some_and(all_stars)
            || bytes.get(LINE2_NL) != Some(&b'\n')
        {
            reasons.push("line 2 padding or newline delimiter is noncanonical".to_owned());
        }
        if !bytes.get(LINE3_VAR_END..LINE3_NL).is_some_and(all_stars)
            || bytes.get(LINE3_NL) != Some(&b'\n')
        {
            reasons.push("line 3 padding or newline delimiter is noncanonical".to_owned());
        }
        if !bytes.get(LINE4_VAR_END..LINE4_NL).is_some_and(all_stars)
            || bytes.get(LINE4_NL) != Some(&b'\n')
        {
            reasons.push("line 4 padding or newline delimiter is noncanonical".to_owned());
        }
        if !bytes.get(LINE5_START..LINE5_NL).is_some_and(all_stars)
            || bytes.get(LINE5_NL) != Some(&b'\n')
        {
            reasons.push("line 5 padding or newline delimiter is noncanonical".to_owned());
        }
    }

    let line2_field = bytes
        .get(LINE2_TAG_END..LINE2_VAR_END)
        .and_then(extract_header_field);
    let line3_field = bytes
        .get(LINE3_START..LINE3_VAR_END)
        .and_then(extract_header_field);
    let line4_field = bytes
        .get(LINE4_START..LINE4_VAR_END)
        .and_then(extract_header_field);

    let preamble_len = bytes.len().min(PREAMBLE_LEN);
    (line2_field, line3_field, line4_field, preamble_len)
}

fn is_full_768_line1(bytes: &[u8], magic: [u8; 2]) -> bool {
    bytes.len() >= LINE_LEN
        && bytes.get(..2) == Some(magic.as_slice())
        && bytes.get(2..LINE1_NL).is_some_and(all_stars)
        && bytes.get(LINE1_NL) == Some(&b'\n')
}

fn is_full_768_header(bytes: &[u8], magic: [u8; 2]) -> bool {
    bytes.len() >= PREAMBLE_LEN
        && is_full_768_line1(bytes, magic)
        && bytes.get(LINE_LEN..LINE2_TAG_END) == Some(LINE2_TAG.as_slice())
        && bytes.get(LINE2_VAR_END..LINE2_NL).is_some_and(all_stars)
        && bytes.get(LINE2_NL) == Some(&b'\n')
        && bytes.get(LINE3_VAR_END..LINE3_NL).is_some_and(all_stars)
        && bytes.get(LINE3_NL) == Some(&b'\n')
        && bytes.get(LINE4_VAR_END..LINE4_NL).is_some_and(all_stars)
        && bytes.get(LINE4_NL) == Some(&b'\n')
        && bytes.get(LINE5_START..LINE5_NL).is_some_and(all_stars)
        && bytes.get(LINE5_NL) == Some(&b'\n')
}

fn all_stars(slice: &[u8]) -> bool {
    slice.iter().all(|&b| b == b'*')
}

fn extract_header_field(slice: &[u8]) -> Option<String> {
    let mut trimmed = slice;
    while let Some((&last, rest)) = trimmed.split_last() {
        if matches!(last, b'*' | b'\0' | b' ' | b'\t' | b'\r' | b'\n') {
            trimmed = rest;
        } else {
            break;
        }
    }
    if trimmed.is_empty() || trimmed.len() > MAX_FIELD_LEN {
        return None;
    }
    if !trimmed.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
        return None;
    }
    String::from_utf8(trimmed.to_vec()).ok()
}

fn has_known_marker(haystack: &[u8]) -> bool {
    KNOWN_MARKERS
        .iter()
        .any(|marker| contains_subslice(haystack, marker.as_bytes()))
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn count_subslice(haystack: &[u8], needle: &[u8]) -> u64 {
    if needle.is_empty() {
        return 0;
    }
    let mut count = 0_u64;
    let mut rest = haystack;
    while let Some(rel) = rest.windows(needle.len()).position(|w| w == needle) {
        let Some(next_count) = count.checked_add(1) else {
            break;
        };
        count = next_count;
        let Some(next) = rel
            .checked_add(needle.len())
            .and_then(|skip| rest.get(skip..))
        else {
            break;
        };
        rest = next;
    }
    count
}

fn find_embedded_previews(body: &[u8], body_base_offset: u64) -> Vec<EmbeddedPreview> {
    let mut previews = Vec::new();
    let mut pos = 0_usize;
    while let Some(tail) = body.get(pos..) {
        if tail.len() < 2 || previews.len() >= MAX_PREVIEW_ENTRIES {
            break;
        }
        if tail.starts_with(&PNG_SIG) {
            if let Some((len, width, height)) = parse_png(tail) {
                let Some(offset) = body_base_offset.checked_add(u64_from_index(pos)) else {
                    break;
                };
                previews.push(EmbeddedPreview {
                    format: "png",
                    offset,
                    len: u64_from_index(len),
                    width,
                    height,
                });
                let Some(next) = pos.checked_add(len) else {
                    break;
                };
                pos = next;
                continue;
            }
        } else if tail.starts_with(b"BM") {
            if let Some((len, width, height)) = parse_bmp(tail) {
                let Some(offset) = body_base_offset.checked_add(u64_from_index(pos)) else {
                    break;
                };
                previews.push(EmbeddedPreview {
                    format: "bmp",
                    offset,
                    len: u64_from_index(len),
                    width,
                    height,
                });
                let Some(next) = pos.checked_add(len) else {
                    break;
                };
                pos = next;
                continue;
            }
        }
        let Some(next) = pos.checked_add(1) else {
            break;
        };
        pos = next;
    }
    previews
}

fn parse_png(bytes: &[u8]) -> Option<(usize, u32, u32)> {
    if bytes.len() < PNG_MIN_LEN || !bytes.starts_with(&PNG_SIG) {
        return None;
    }
    let mut pos = PNG_SIG.len();
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut saw_ihdr = false;

    for _ in 0..MAX_PNG_CHUNKS {
        let type_start = pos.checked_add(4)?;
        let type_end = pos.checked_add(8)?;
        let height_off = pos.checked_add(12)?;
        if height_off > bytes.len() {
            return None;
        }
        let chunk_len = usize::try_from(View::u32_be_at(bytes, pos)?).ok()?;
        let chunk_type = bytes.get(type_start..type_end)?;
        let chunk_end = height_off.checked_add(chunk_len)?;
        if chunk_end > bytes.len() {
            return None;
        }
        if !saw_ihdr {
            if chunk_type != b"IHDR" || chunk_len != 13 {
                return None;
            }
            width = View::u32_be_at(bytes, type_end)?;
            height = View::u32_be_at(bytes, height_off)?;
            if width == 0 || height == 0 {
                return None;
            }
            saw_ihdr = true;
        } else if chunk_type == b"IEND" && chunk_len == 0 {
            return Some((chunk_end, width, height));
        }
        pos = chunk_end;
    }
    None
}

fn parse_bmp(bytes: &[u8]) -> Option<(usize, u32, u32)> {
    if bytes.len() < BMP_MIN_FILE_LEN || !bytes.starts_with(b"BM") {
        return None;
    }
    let file_size = usize::try_from(View::u32_le_at(bytes, 2)?).ok()?;
    let reserved = View::u32_le_at(bytes, 6)?;
    let data_offset = usize::try_from(View::u32_le_at(bytes, 10)?).ok()?;
    let dib_size = View::u32_le_at(bytes, 14)?;
    let min_data_offset = 14_usize.checked_add(usize::try_from(dib_size).ok()?)?;

    if reserved != 0
        || file_size < BMP_MIN_FILE_LEN
        || file_size > bytes.len()
        || data_offset < min_data_offset
        || data_offset >= file_size
    {
        return None;
    }

    let (width, height, planes, bpp) = match dib_size {
        12 => {
            let w = u32::from(View::u16_le_at(bytes, 18)?);
            let h = u32::from(View::u16_le_at(bytes, 20)?);
            let pl = View::u16_le_at(bytes, 22)?;
            let bp = View::u16_le_at(bytes, 24)?;
            (w, h, pl, bp)
        }
        40 | 52 | 56 | 108 | 124 => {
            let w_i32 = View::i32_le_at(bytes, 18)?;
            let h_i32 = View::i32_le_at(bytes, 22)?;
            let pl = View::u16_le_at(bytes, 26)?;
            let bp = View::u16_le_at(bytes, 28)?;
            if w_i32 <= 0 || h_i32 == 0 {
                return None;
            }
            (u32::try_from(w_i32).ok()?, h_i32.unsigned_abs(), pl, bp)
        }
        _ => return None,
    };

    if width == 0 || height == 0 || planes != 1 || !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    Some((file_size, width, height))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use super::{find_embedded_previews, open, parse_bmp, parse_png, PNG_SIG};
    use crate::loss::Zw3dLossCode;
    use crate::test_support::build_768_container;

    #[test]
    fn exhausted_work_budget_emits_body_scan_capped() {
        let file = build_768_container(*b"Z3", b"HDR", b"", b"", b"CGAT DMAT");
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&file, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(0);
        let opened = open(&ctx, root, true, &work).unwrap();
        ctx.finish_session().unwrap();
        assert!(opened.scan_capped);
        assert!(opened
            .losses
            .iter()
            .any(|l| Zw3dLossCode::BodyScanCapped.matches(l)));
    }

    #[test]
    fn parse_bmp_rejects_overflowing_dib_size() {
        let mut bmp = vec![0_u8; 60];
        bmp[0..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&60_u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54_u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_bmp(&bmp), None);
    }

    #[test]
    fn parse_png_rejects_overflowing_chunk_length() {
        let mut png = Vec::from(PNG_SIG);
        png.extend_from_slice(&u32::MAX.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.resize(40, 0);
        assert_eq!(parse_png(&png), None);
    }

    #[test]
    fn find_embedded_previews_handles_base_offset_overflow() {
        let mut body = vec![0_u8; 61];
        body[1..3].copy_from_slice(b"BM");
        body[3..7].copy_from_slice(&60_u32.to_le_bytes());
        body[11..15].copy_from_slice(&54_u32.to_le_bytes());
        body[15..19].copy_from_slice(&40_u32.to_le_bytes());
        body[19..23].copy_from_slice(&1_i32.to_le_bytes());
        body[23..27].copy_from_slice(&1_i32.to_le_bytes());
        body[27..29].copy_from_slice(&1_u16.to_le_bytes());
        body[29..31].copy_from_slice(&24_u16.to_le_bytes());
        assert!(find_embedded_previews(&body, u64::MAX).is_empty());
    }
}
