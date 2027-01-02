// SPDX-License-Identifier: Apache-2.0
//! Bounded extraction of `AutoCAD` `.dwg` preview, summary, and application
//! metadata sections (`AcDb:Preview`, `AcDb:SummaryInfo`, `AcDb:AppInfo`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::bits::decode_codepage_bytes;
use crate::container::{read_logical_section, OpenedDocument, SECURITY_ENCRYPT_PROPERTIES};
use crate::dialect::ContainerGeneration;
use crate::loss::DwgLossCode;
use cadmpeg_core::decode::WorkBudget;

/// 16-byte start sentinel for `AcDb:Preview` (R13C3 through R2018+).
pub(crate) const PREVIEW_START_SENTINEL: [u8; 16] = [
    0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B,
];

/// 16-byte end sentinel for `AcDb:Preview` (R13C3 through R2018+).
pub(crate) const PREVIEW_END_SENTINEL: [u8; 16] = [
    0xE0, 0xDA, 0x92, 0xF8, 0x2B, 0xC9, 0xD7, 0xD7, 0x62, 0xA8, 0x35, 0xC0, 0x62, 0xBB, 0xEF, 0xD4,
];

const PNG_SIGNATURE: &[u8; 4] = b"\x89PNG";
const DIB_HEADER_SIZE_LE: &[u8; 4] = &[0x28, 0x00, 0x00, 0x00];

/// Maximum number of preview sub-records admitted in `AcDb:Preview`.
// resource-cap: MAX_PREVIEW_ENTRIES = 1
const MAX_PREVIEW_ENTRIES: usize = 32;

/// Maximum byte length of a single `AcDb:SummaryInfo` or `AcDb:AppInfo` string.
// resource-cap: MAX_METADATA_STRING_BYTES = 2
const MAX_METADATA_STRING_BYTES: usize = 16 * 1024;

/// Maximum byte slice inspected for a direct `AcDb:SummaryInfo` or
/// `AcDb:AppInfo` header pointer when no section map length is available.
// resource-cap: MAX_DIRECT_METADATA_BYTES = 2
const MAX_DIRECT_METADATA_BYTES: usize = 64 * 1024;

/// Maximum custom property pairs read from `AcDb:SummaryInfo`.
// resource-cap: MAX_CUSTOM_PROPERTIES = 2
const MAX_CUSTOM_PROPERTIES: usize = 256;

/// Maximum preview image bytes extracted for embedded CADIR asset storage.
// resource-cap: MAX_PREVIEW_ASSET_BYTES = 2
const MAX_PREVIEW_ASSET_BYTES: usize = 16 * 1024 * 1024;

/// Parsed preview image inventory from `AcDb:Preview`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PreviewSummary {
    pub(crate) formats: Vec<String>,
    pub(crate) image_bytes: u64,
    pub(crate) image: Option<(&'static str, &'static str, Vec<u8>)>,
}

/// Parsed drawing summary metadata from `AcDb:SummaryInfo`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SummaryInfo {
    pub(crate) title: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) last_saved_by: Option<String>,
    pub(crate) revision_number: Option<String>,
    pub(crate) hyperlink_base: Option<String>,
    pub(crate) custom_property_count: Option<u16>,
    pub(crate) custom_properties: Vec<(String, String)>,
}

/// Parsed application metadata from `AcDb:AppInfo`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct AppInfo {
    pub(crate) name: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) product: Option<String>,
}

enum MetaString {
    Truncated,
    Empty,
    Value(String),
}

impl MetaString {
    fn into_option(self) -> Option<String> {
        match self {
            Self::Value(s) => Some(s),
            Self::Truncated | Self::Empty => None,
        }
    }
}

/// Extracts `AcDb:Preview` metadata when present and unencrypted.
pub(crate) fn extract_preview(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedDocument,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<PreviewSummary>, CodecError> {
    if (opened.header.security_flags & SECURITY_ENCRYPT_PROPERTIES) != 0 {
        return Ok(None);
    }

    let Some(preview_view) = locate_metadata_section_view(
        ctx,
        root,
        opened,
        MetadataSectionRef {
            name: "AcDb:Preview",
            direct_addr: opened.header.preview_addr,
            direct_max_len: None,
        },
        work,
        losses,
        given_up,
    )?
    else {
        return Ok(None);
    };

    if preview_view.remaining() < 21 {
        losses.push(
            DwgLossCode::MetadataUnreadable
                .note("AcDb:Preview section is shorter than sentinel and header"),
        );
        return Ok(None);
    }

    let mut cursor = preview_view;
    let Some(sentinel) = cursor.array::<16>() else {
        return Ok(None);
    };
    if sentinel != PREVIEW_START_SENTINEL {
        losses.push(
            DwgLossCode::MetadataUnreadable
                .note("AcDb:Preview does not open with the expected 16-byte start sentinel"),
        );
        return Ok(None);
    }

    let Some(overall_size) = cursor.u32_le() else {
        return Ok(None);
    };
    let Some(image_count) = cursor.u8() else {
        return Ok(None);
    };
    if usize::from(image_count) > MAX_PREVIEW_ENTRIES {
        losses.push(DwgLossCode::MetadataUnreadable.note(format!(
            "AcDb:Preview declares {image_count} entries exceeding cap {MAX_PREVIEW_ENTRIES}"
        )));
    }
    let entry_count = usize::from(image_count).min(MAX_PREVIEW_ENTRIES);

    let mut formats = Vec::new();
    let mut image_bytes: u64 = 0;
    let mut best_entry: Option<(u8, u8, u32, u32)> = None;

    for _ in 0..entry_count {
        let Some(code) = cursor.u8() else {
            losses.push(
                DwgLossCode::MetadataUnreadable.note("AcDb:Preview entry table is truncated"),
            );
            return Ok(None);
        };
        let Some(start_abs) = cursor.u32_le() else {
            losses.push(
                DwgLossCode::MetadataUnreadable.note("AcDb:Preview entry offset is truncated"),
            );
            return Ok(None);
        };
        let Some(size) = cursor.u32_le() else {
            losses
                .push(DwgLossCode::MetadataUnreadable.note("AcDb:Preview entry size is truncated"));
            return Ok(None);
        };
        let label = classify_preview_entry(root, code, start_abs, size);
        if code != 1 {
            if let Some(next) = image_bytes.checked_add(u64::from(size)) {
                image_bytes = next;
            }
            let rank = match code {
                6 => 3,
                2 => 2,
                3 => 1,
                _ => 0,
            };
            let best_rank = best_entry.map_or(0, |e| e.0);
            if rank > 0 && size > 0 {
                if index_from_u32(size) > MAX_PREVIEW_ASSET_BYTES {
                    losses.push(DwgLossCode::MetadataUnreadable.note(format!(
                        "AcDb:Preview entry with code {code} ({size} bytes) is too large to keep"
                    )));
                } else if !preview_entry_has_valid_payload(root, code, start_abs, size) {
                    losses.push(DwgLossCode::MetadataUnreadable.note(format!(
                        "AcDb:Preview entry with code {code} does not hold the image that its \
                         code states"
                    )));
                } else if rank > best_rank {
                    best_entry = Some((rank, code, start_abs, size));
                }
            }
        }
        formats.push(label);
    }

    let image = match best_entry {
        Some((_, code, start_abs, size)) => {
            extract_preview_payload(ctx, root, code, start_abs, size, losses)
        }
        None => None,
    };

    if !check_preview_end_sentinel(preview_view, overall_size) {
        losses.push(
            DwgLossCode::MetadataUnreadable
                .note("AcDb:Preview is missing its trailing 16-byte end sentinel"),
        );
    }

    Ok(Some(PreviewSummary {
        formats,
        image_bytes,
        image,
    }))
}

/// Extracts `AcDb:SummaryInfo` fields when present and unencrypted.
pub(crate) fn extract_summary_info(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedDocument,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<SummaryInfo>, CodecError> {
    if opened.header.version.generation() == ContainerGeneration::R13ToR15 {
        return Ok(None);
    }
    if (opened.header.security_flags & SECURITY_ENCRYPT_PROPERTIES) != 0 {
        return Ok(None);
    }

    let Some(view) = locate_metadata_section_view(
        ctx,
        root,
        opened,
        MetadataSectionRef {
            name: "AcDb:SummaryInfo",
            direct_addr: opened.header.summary_info_addr,
            direct_max_len: Some(MAX_DIRECT_METADATA_BYTES),
        },
        work,
        losses,
        given_up,
    )?
    else {
        return Ok(None);
    };

    let utf16 = opened.header.version.uses_utf16_metadata();
    let codepage = opened.header.codepage;
    let mut cursor = view;

    let mut read_field = |cur: &mut View<'_>, label: &str| -> Result<MetaString, CodecError> {
        let value = read_length_prefixed_string(ctx, cur, utf16, codepage)?;
        if matches!(value, MetaString::Truncated) {
            losses.push(DwgLossCode::MetadataUnreadable.note(format!(
                "AcDb:SummaryInfo is truncated while reading {label}"
            )));
        }
        Ok(value)
    };

    let title = match read_field(&mut cursor, "title")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let subject = match read_field(&mut cursor, "subject")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let author = match read_field(&mut cursor, "author")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let keywords = match read_field(&mut cursor, "keywords")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let comments = match read_field(&mut cursor, "comments")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let last_saved_by = match read_field(&mut cursor, "last-saved-by")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let revision_number = match read_field(&mut cursor, "revision number")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };
    let hyperlink_base = match read_field(&mut cursor, "hyperlink base")? {
        MetaString::Truncated => return Ok(None),
        other => other.into_option(),
    };

    let custom_property_count = if cursor.skip(24).is_some() {
        cursor.u16_le()
    } else {
        None
    };
    let mut custom_properties = Vec::new();
    if let Some(count) = custom_property_count {
        if usize::from(count) > MAX_CUSTOM_PROPERTIES {
            losses.push(DwgLossCode::MetadataUnreadable.note(format!(
                "AcDb:SummaryInfo declares {count} custom properties exceeding cap {MAX_CUSTOM_PROPERTIES}"
            )));
        }
        let bounded = usize::from(count).min(MAX_CUSTOM_PROPERTIES);
        for _ in 0..bounded {
            let key = match read_length_prefixed_string(ctx, &mut cursor, utf16, codepage)? {
                MetaString::Value(s) => Some(s),
                MetaString::Empty => None,
                MetaString::Truncated => break,
            };
            let value = match read_length_prefixed_string(ctx, &mut cursor, utf16, codepage)? {
                MetaString::Value(s) => s,
                MetaString::Empty => String::new(),
                MetaString::Truncated => break,
            };
            if let Some(k) = key {
                custom_properties.push((k, value));
            }
        }
    }

    Ok(Some(SummaryInfo {
        title,
        subject,
        author,
        keywords,
        comments,
        last_saved_by,
        revision_number,
        hyperlink_base,
        custom_property_count,
        custom_properties,
    }))
}

/// Extracts `AcDb:AppInfo` application metadata when present and unencrypted.
pub(crate) fn extract_app_info(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedDocument,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<AppInfo>, CodecError> {
    if opened.header.version.generation() == ContainerGeneration::R13ToR15 {
        return Ok(None);
    }
    if (opened.header.security_flags & SECURITY_ENCRYPT_PROPERTIES) != 0 {
        return Ok(None);
    }

    let Some(view) = locate_metadata_section_view(
        ctx,
        root,
        opened,
        MetadataSectionRef {
            name: "AcDb:AppInfo",
            direct_addr: opened.header.app_info_addr,
            direct_max_len: Some(MAX_DIRECT_METADATA_BYTES),
        },
        work,
        losses,
        given_up,
    )?
    else {
        return Ok(None);
    };

    if let Some(parsed) = parse_app_info_utf16(ctx, view, opened.header.codepage, losses)? {
        return Ok(Some(parsed));
    }

    parse_app_info_ansi(ctx, view, opened.header.codepage)
}

fn parse_app_info_utf16(
    ctx: &DecodeContext<'_>,
    mut cursor: View<'_>,
    codepage: u16,
    losses: &mut Vec<LossNote>,
) -> Result<Option<AppInfo>, CodecError> {
    let Some(class_ver) = cursor.u32_le() else {
        return Ok(None);
    };
    if !matches!(class_ver, 2 | 3) {
        return Ok(None);
    }
    let MetaString::Value(name) = read_length_prefixed_string(ctx, &mut cursor, true, codepage)?
    else {
        return Ok(None);
    };
    if name != "AppInfoDataList" {
        return Ok(None);
    }
    let Some(entry_count) = cursor.u32_le() else {
        return Ok(Some(AppInfo {
            name: Some(name),
            version: None,
            product: None,
        }));
    };
    let mut entries = Vec::new();
    if index_from_u32(entry_count) > 4 {
        losses.push(DwgLossCode::MetadataUnreadable.note(format!(
            "AcDb:AppInfo declares {entry_count} entries exceeding cap 4"
        )));
    }
    let count = index_from_u32(entry_count).min(4);
    for _ in 0..count {
        if cursor.skip(16).is_none() {
            break;
        }
        let val = read_length_prefixed_string(ctx, &mut cursor, true, codepage)?;
        if matches!(val, MetaString::Truncated) {
            break;
        }
        entries.push(val.into_option());
    }
    let (version, product) = match entries.as_slice() {
        [first, second, third, ..] => (first.clone(), third.clone().or_else(|| second.clone())),
        [first, second] => {
            if second
                .as_deref()
                .is_some_and(|s| s.starts_with("<ProductInformation"))
            {
                (None, second.clone())
            } else {
                (first.clone(), second.clone())
            }
        }
        [first] => (first.clone(), None),
        [] => (None, None),
    };
    Ok(Some(AppInfo {
        name: Some(name),
        version,
        product,
    }))
}

fn parse_app_info_ansi(
    ctx: &DecodeContext<'_>,
    mut cursor: View<'_>,
    codepage: u16,
) -> Result<Option<AppInfo>, CodecError> {
    let MetaString::Value(name) = read_length_prefixed_string(ctx, &mut cursor, false, codepage)?
    else {
        return Ok(None);
    };
    if name != "AppInfoDataList" {
        return Ok(None);
    }
    if cursor.skip(4).is_none()
        || matches!(
            read_length_prefixed_string(ctx, &mut cursor, false, codepage)?,
            MetaString::Truncated
        )
    {
        return Ok(Some(AppInfo {
            name: Some(name),
            version: None,
            product: None,
        }));
    }
    let product = read_length_prefixed_string(ctx, &mut cursor, false, codepage)?.into_option();
    let version = read_length_prefixed_string(ctx, &mut cursor, false, codepage)?.into_option();
    Ok(Some(AppInfo {
        name: Some(name),
        version,
        product,
    }))
}

#[derive(Clone, Copy)]
struct MetadataSectionRef<'a> {
    name: &'a str,
    direct_addr: u32,
    direct_max_len: Option<usize>,
}

fn locate_metadata_section_view<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    opened: &OpenedDocument,
    spec: MetadataSectionRef<'_>,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<View<'a>>, CodecError> {
    if opened.header.version.generation() != ContainerGeneration::R13ToR15 {
        if let Some(view) =
            read_logical_section(ctx, root, opened, spec.name, work, losses, given_up)?
        {
            return Ok(Some(view));
        }
    }
    Ok(locate_direct_section_view(
        root,
        spec.direct_addr,
        spec.direct_max_len,
    ))
}

fn locate_direct_section_view(
    root: View<'_>,
    direct_addr: u32,
    direct_max_len: Option<usize>,
) -> Option<View<'_>> {
    if direct_addr == 0 {
        return None;
    }
    let start_rel = index_from_u32(direct_addr);
    let abs_start = root.start().checked_add(start_rel)?;
    if abs_start >= root.end() {
        return None;
    }
    let abs_end = match direct_max_len {
        Some(limit) => abs_start
            .checked_add(limit)
            .map_or(root.end(), |end| end.min(root.end())),
        None => root.end(),
    };
    root.child(abs_start, abs_end)
}

fn classify_preview_entry(root: View<'_>, code: u8, start_abs: u32, size: u32) -> String {
    let base = match code {
        1 => "header",
        2 => "bmp",
        3 => "wmf",
        6 => "png",
        _ => return format!("code-{code}"),
    };
    let start = index_from_u32(start_abs);
    let len = index_from_u32(size);
    let sig_ok = start
        .checked_add(len)
        .and_then(|end| root.window().get(start..end))
        .is_some_and(|slice| match code {
            2 => slice.get(..4) == Some(DIB_HEADER_SIZE_LE.as_slice()),
            6 => slice.get(..4) == Some(PNG_SIGNATURE.as_slice()),
            _ => true,
        });
    if sig_ok {
        base.to_owned()
    } else {
        format!("{base}(unverified)")
    }
}

fn check_preview_end_sentinel(preview: View<'_>, overall_size: u32) -> bool {
    let Some(end_off) = 20_usize.checked_add(index_from_u32(overall_size)) else {
        return false;
    };
    let Some(end_sentinel_end) = end_off.checked_add(16) else {
        return false;
    };
    preview.window().get(end_off..end_sentinel_end) == Some(PREVIEW_END_SENTINEL.as_slice())
}

fn preview_entry_has_valid_payload(root: View<'_>, code: u8, start_abs: u32, size: u32) -> bool {
    let start = index_from_u32(start_abs);
    let len = index_from_u32(size);
    if len == 0 || len > MAX_PREVIEW_ASSET_BYTES {
        return false;
    }
    let Some(slice) = start
        .checked_add(len)
        .and_then(|end| root.window().get(start..end))
    else {
        return false;
    };
    match code {
        6 => slice.get(..4) == Some(PNG_SIGNATURE.as_slice()),
        2 => slice.get(..4) == Some(DIB_HEADER_SIZE_LE.as_slice()),
        3 => true,
        _ => false,
    }
}

type PreviewImage = (&'static str, &'static str, Vec<u8>);

fn extract_preview_payload(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    code: u8,
    start_abs: u32,
    size: u32,
    losses: &mut Vec<LossNote>,
) -> Option<PreviewImage> {
    let start = index_from_u32(start_abs);
    let len = index_from_u32(size);
    if len == 0 {
        return None;
    }
    if len > MAX_PREVIEW_ASSET_BYTES {
        losses.push(DwgLossCode::MetadataUnreadable.note(format!(
            "AcDb:Preview entry with code {code} ({len} bytes) exceeds {MAX_PREVIEW_ASSET_BYTES} bytes"
        )));
        return None;
    }
    let Some(slice) = start
        .checked_add(len)
        .and_then(|end| root.window().get(start..end))
    else {
        losses.push(DwgLossCode::MetadataUnreadable.note(format!(
            "AcDb:Preview entry with code {code} at byte {start} ({len} bytes) passes the end of the file"
        )));
        return None;
    };
    let len_u64 = u64_from_index(slice.len());
    if len_u64 > ctx.per_expand_allowance() {
        losses.push(DwgLossCode::MetadataUnreadable.note(format!(
            "AcDb:Preview payload ({len_u64} byte(s)) exceeds the per-expand budget"
        )));
        return None;
    }
    let admit = |bytes: u64, label: &'static str, losses: &mut Vec<LossNote>| {
        if let Err(limit) = ctx.admit_optional(bytes, 1, label) {
            losses.push(DwgLossCode::MetadataUnreadable.note(format!(
                "the {} budget cannot hold the DWG preview image",
                limit.dimension.as_str()
            )));
            return false;
        }
        true
    };
    match code {
        6 if slice.get(..4) == Some(PNG_SIGNATURE.as_slice()) => {
            admit(len_u64, "dwg preview png", losses)
                .then(|| ("preview.png", "image/png", slice.to_vec()))
        }
        2 if slice.get(..4) == Some(DIB_HEADER_SIZE_LE.as_slice()) => {
            let out = match cadmpeg_ir::assets::wrap_dib_as_bmp(slice, MAX_PREVIEW_ASSET_BYTES) {
                Ok(out) => out,
                Err(error) => {
                    losses.push(
                        DwgLossCode::MetadataUnreadable
                            .note(format!("AcDb:Preview DIB entry does not read: {error}")),
                    );
                    return None;
                }
            };
            admit(u64_from_index(out.len()), "dwg preview bmp", losses).then_some((
                "preview.bmp",
                "image/bmp",
                out,
            ))
        }
        3 => admit(len_u64, "dwg preview wmf", losses)
            .then(|| ("preview.wmf", "image/wmf", slice.to_vec())),
        _ => {
            losses.push(DwgLossCode::MetadataUnreadable.note(format!(
                "AcDb:Preview entry with code {code} ({len} bytes) has an unrecognized or invalid image header"
            )));
            None
        }
    }
}

fn read_length_prefixed_string(
    ctx: &DecodeContext<'_>,
    cursor: &mut View<'_>,
    utf16: bool,
    codepage: u16,
) -> Result<MetaString, CodecError> {
    let Some(count_u16) = cursor.u16_le() else {
        return Ok(MetaString::Truncated);
    };
    let count = usize::from(count_u16);
    if count == 0 {
        return Ok(MetaString::Empty);
    }
    let byte_len = if utf16 {
        let Some(len) = count.checked_mul(2) else {
            return Ok(MetaString::Truncated);
        };
        len
    } else {
        count
    };
    if byte_len > MAX_METADATA_STRING_BYTES {
        return Ok(MetaString::Truncated);
    }
    let Some(raw) = cursor.take(byte_len) else {
        return Ok(MetaString::Truncated);
    };
    let decoded = if utf16 {
        ctx.utf16le_kept_text(raw, count, true)?
    } else {
        decode_codepage_bytes(raw, codepage)
    };
    let cleaned = decoded.trim();
    if cleaned.is_empty() {
        Ok(MetaString::Empty)
    } else {
        Ok(MetaString::Value(cleaned.to_owned()))
    }
}

/// Returns whether a section named `section_name` is present with nonzero size.
#[cfg(test)]
pub(crate) fn has_nonempty_section(opened: &OpenedDocument, section_name: &str) -> bool {
    opened
        .sections
        .iter()
        .any(|s| s.name == section_name && s.logical_size > 0)
}

/// Returns whether any section in `opened` is marked encrypted.
pub(crate) fn has_encrypted_section(opened: &OpenedDocument) -> bool {
    opened.sections.iter().any(|s| s.encrypted)
}

/// Sums the upper-bound assembled sizes of all discovered sections (returning
/// `None` on overflow), accounting for R2004+ page-aligned allocation capacity.
pub(crate) fn total_section_bytes(opened: &OpenedDocument) -> Option<u64> {
    let mut sum: u64 = 0;
    for sec in &opened.sections {
        let pages_cap = u64::try_from(sec.pages.len())
            .ok()?
            .checked_mul(sec.max_page_size)?;
        let bound = if sec.logical_size > pages_cap {
            sec.logical_size.checked_add(sec.max_page_size)?
        } else {
            sec.logical_size.max(pages_cap)
        };
        sum = sum.checked_add(bound)?;
    }
    Some(sum)
}

/// Returns `true` if `opened` contains any core database section whose object
/// decoding is pending.
pub(crate) fn has_pending_database_sections(opened: &OpenedDocument) -> bool {
    opened.sections.iter().any(|s| {
        s.logical_size > 0
            && matches!(
                s.name.as_str(),
                "AcDb:AcDbObjects" | "AcDb:Header" | "AcDb:Classes" | "AcDb:Handles"
            )
    })
}

/// Returns the logical byte count of `AcDb:AcDsPrototype_1b` when present.
pub(crate) fn acis_storage_size(opened: &OpenedDocument) -> Option<u64> {
    opened
        .sections
        .iter()
        .find(|s| s.name == "AcDb:AcDsPrototype_1b" && s.logical_size > 0)
        .map(|s| s.logical_size)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use super::*;
    use crate::container;
    use crate::test_support::{build_r2004_dwg, R2004FixtureSpec};

    #[test]
    fn detects_nonempty_sections() {
        let bytes = build_r2004_dwg(&R2004FixtureSpec::default());
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(100_000);
        let opened = container::open(&ctx, root, true, &work).unwrap();
        assert!(has_nonempty_section(&opened, "AcDb:Header"));
        assert!(!has_nonempty_section(&opened, "AcDb:Missing"));

        let mut enc_opened = opened;
        enc_opened.header.security_flags = SECURITY_ENCRYPT_PROPERTIES;
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        assert!(
            extract_app_info(&ctx, root, &enc_opened, &work, &mut losses, &mut given_up)
                .unwrap()
                .is_none()
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn unreadable_dib_preview_reports_metadata_unreadable() {
        let mut dib = DIB_HEADER_SIZE_LE.to_vec();
        dib.extend_from_slice(&[0; 8]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&dib, &arena, &DecodePolicy::default()).unwrap();
        let mut losses = Vec::new();
        assert!(extract_preview_payload(
            &ctx,
            root,
            2,
            0,
            u32::try_from(dib.len()).unwrap(),
            &mut losses
        )
        .is_none());
        assert!(losses
            .iter()
            .any(|note| DwgLossCode::MetadataUnreadable.matches(note)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn unreadable_and_unsupported_previews_report_metadata_unreadable() {
        let bad_cases: &[(&[u8], u8, u32, u32)] = &[
            (b"not a png", 6, 0, 9),
            (b"short dib", 2, 0, 9),
            (b"abcd", 99, 0, 4),
            (b"abcd", 6, 2, 10),
            (
                b"",
                6,
                0,
                u32::try_from(MAX_PREVIEW_ASSET_BYTES)
                    .unwrap()
                    .checked_add(1)
                    .unwrap(),
            ),
        ];
        for &(bytes, code, start, len) in bad_cases {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
            let mut losses = Vec::new();
            assert!(
                extract_preview_payload(&ctx, root, code, start, len, &mut losses).is_none(),
                "code {code} len {len} should be rejected"
            );
            assert!(
                losses
                    .iter()
                    .any(|note| DwgLossCode::MetadataUnreadable.matches(note)),
                "code {code} len {len} should charge MetadataUnreadable"
            );
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn empty_and_valid_previews_emit_no_metadata_unreadable() {
        let valid_png = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0];
        let cases: &[(&[u8], u8, u32, u32, bool)] = &[
            (b"", 6, 0, 0, false),
            (&valid_png, 6, 0, 10, true),
            (b"wmf!", 3, 0, 4, true),
        ];
        for &(bytes, code, start, len, expect_some) in cases {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
            let mut losses = Vec::new();
            let got = extract_preview_payload(&ctx, root, code, start, len, &mut losses);
            assert_eq!(got.is_some(), expect_some, "code {code} len {len}");
            assert!(
                !losses
                    .iter()
                    .any(|note| DwgLossCode::MetadataUnreadable.matches(note)),
                "ordinary preview code {code} len {len} should stay silent: {losses:?}"
            );
            ctx.finish_session().unwrap();
        }
    }
}
