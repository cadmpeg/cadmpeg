// SPDX-License-Identifier: Apache-2.0
//! Bounded extraction of `AutoCAD` `.dwg` preview, summary, and application
//! metadata sections (`AcDb:Preview`, `AcDb:SummaryInfo`, `AcDb:AppInfo`).

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{read_r2004_uncompressed_page, OpenedDocument, SECURITY_ENCRYPT_PROPERTIES};
use crate::dialect::ContainerGeneration;
use crate::loss::DwgLossCode;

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

/// Parsed preview image inventory from `AcDb:Preview`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PreviewSummary {
    pub(crate) formats: Vec<String>,
    pub(crate) image_bytes: u64,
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
    root: View<'_>,
    opened: &OpenedDocument,
    losses: &mut Vec<LossNote>,
) -> Option<PreviewSummary> {
    if (opened.header.security_flags & SECURITY_ENCRYPT_PROPERTIES) != 0 {
        return None;
    }

    let preview_view = locate_section_view(
        root,
        opened,
        "AcDb:Preview",
        opened.header.preview_addr,
        None,
    )?;

    if preview_view.remaining() < 21 {
        losses.push(
            DwgLossCode::MetadataUnreadable
                .note("AcDb:Preview section is shorter than sentinel and header"),
        );
        return None;
    }

    let mut cursor = preview_view;
    let sentinel = cursor.array::<16>()?;
    if sentinel != PREVIEW_START_SENTINEL {
        losses.push(
            DwgLossCode::MetadataUnreadable
                .note("AcDb:Preview does not open with the expected 16-byte start sentinel"),
        );
        return None;
    }

    let overall_size = cursor.u32_le()?;
    let image_count = cursor.u8()?;
    let entry_count = usize::from(image_count).min(MAX_PREVIEW_ENTRIES);

    let mut formats = Vec::new();
    let mut image_bytes: u64 = 0;

    for _ in 0..entry_count {
        let Some(code) = cursor.u8() else {
            losses.push(
                DwgLossCode::MetadataUnreadable.note("AcDb:Preview entry table is truncated"),
            );
            return None;
        };
        let Some(start_abs) = cursor.u32_le() else {
            losses.push(
                DwgLossCode::MetadataUnreadable.note("AcDb:Preview entry offset is truncated"),
            );
            return None;
        };
        let Some(size) = cursor.u32_le() else {
            losses
                .push(DwgLossCode::MetadataUnreadable.note("AcDb:Preview entry size is truncated"));
            return None;
        };
        let label = classify_preview_entry(root, code, start_abs, size);
        if code != 1 {
            if let Some(next) = image_bytes.checked_add(u64::from(size)) {
                image_bytes = next;
            }
        }
        formats.push(label);
    }

    if !check_preview_end_sentinel(preview_view, overall_size) {
        losses.push(
            DwgLossCode::MetadataUnreadable
                .note("AcDb:Preview is missing its trailing 16-byte end sentinel"),
        );
    }

    Some(PreviewSummary {
        formats,
        image_bytes,
    })
}

/// Extracts `AcDb:SummaryInfo` fields when present and unencrypted.
pub(crate) fn extract_summary_info(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedDocument,
    losses: &mut Vec<LossNote>,
) -> Result<Option<SummaryInfo>, CodecError> {
    if opened.header.version.generation() == ContainerGeneration::R13ToR15 {
        return Ok(None);
    }
    if (opened.header.security_flags & SECURITY_ENCRYPT_PROPERTIES) != 0 {
        return Ok(None);
    }

    let Some(view) = locate_section_view(
        root,
        opened,
        "AcDb:SummaryInfo",
        opened.header.summary_info_addr,
        Some(MAX_DIRECT_METADATA_BYTES),
    ) else {
        return Ok(None);
    };

    let utf16 = opened.header.version.uses_utf16_metadata();
    let mut cursor = view;

    let mut read_field = |cur: &mut View<'_>, label: &str| -> Result<MetaString, CodecError> {
        let value = read_length_prefixed_string(ctx, cur, utf16)?;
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
    }))
}

/// Extracts `AcDb:AppInfo` application metadata when present and unencrypted.
pub(crate) fn extract_app_info(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedDocument,
) -> Result<Option<AppInfo>, CodecError> {
    if opened.header.version.generation() == ContainerGeneration::R13ToR15 {
        return Ok(None);
    }

    let Some(view) = locate_section_view(
        root,
        opened,
        "AcDb:AppInfo",
        opened.header.app_info_addr,
        Some(MAX_DIRECT_METADATA_BYTES),
    ) else {
        return Ok(None);
    };

    if let Some(parsed) = parse_app_info_utf16(ctx, view)? {
        return Ok(Some(parsed));
    }

    parse_app_info_ansi(ctx, view)
}

fn parse_app_info_utf16(
    ctx: &DecodeContext<'_>,
    mut cursor: View<'_>,
) -> Result<Option<AppInfo>, CodecError> {
    let Some(class_ver) = cursor.u32_le() else {
        return Ok(None);
    };
    if !matches!(class_ver, 2 | 3) {
        return Ok(None);
    }
    let MetaString::Value(name) = read_length_prefixed_string(ctx, &mut cursor, true)? else {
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
    let count = usize::try_from(entry_count).unwrap_or(0).min(4);
    for _ in 0..count {
        if cursor.skip(16).is_none() {
            break;
        }
        let val = read_length_prefixed_string(ctx, &mut cursor, true)?;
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
) -> Result<Option<AppInfo>, CodecError> {
    let MetaString::Value(name) = read_length_prefixed_string(ctx, &mut cursor, false)? else {
        return Ok(None);
    };
    if name != "AppInfoDataList" {
        return Ok(None);
    }
    if cursor.skip(4).is_none()
        || matches!(
            read_length_prefixed_string(ctx, &mut cursor, false)?,
            MetaString::Truncated
        )
    {
        return Ok(Some(AppInfo {
            name: Some(name),
            version: None,
            product: None,
        }));
    }
    let product = read_length_prefixed_string(ctx, &mut cursor, false)?.into_option();
    let version = read_length_prefixed_string(ctx, &mut cursor, false)?.into_option();
    Ok(Some(AppInfo {
        name: Some(name),
        version,
        product,
    }))
}

fn locate_section_view<'a>(
    root: View<'a>,
    opened: &OpenedDocument,
    section_name: &str,
    direct_addr: u32,
    direct_max_len: Option<usize>,
) -> Option<View<'a>> {
    if opened.header.version.generation() == ContainerGeneration::R2004Paged {
        if let Some(sec) = opened.sections.iter().find(|s| s.name == section_name) {
            if sec.encrypted || sec.compressed || sec.logical_size == 0 {
                return None;
            }
            if let Some(first_page) = sec.pages.first() {
                if let Some(phys) = opened.page_map.get(&first_page.page_id) {
                    if let Some(view) = read_r2004_uncompressed_page(
                        root,
                        phys.offset,
                        first_page.data_size,
                        sec.logical_size,
                    ) {
                        return Some(view);
                    }
                }
            }
        }
    }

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

fn read_length_prefixed_string(
    ctx: &DecodeContext<'_>,
    cursor: &mut View<'_>,
    utf16: bool,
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
        ctx.utf16le_lossy_text(raw, count, true, "dwg metadata string")?
    } else {
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let trimmed = raw.get(..end).unwrap_or(&[]);
        trimmed.iter().map(|&b| char::from(b)).collect::<String>()
    };
    let cleaned = decoded.trim();
    if cleaned.is_empty() {
        Ok(MetaString::Empty)
    } else {
        Ok(MetaString::Value(cleaned.to_owned()))
    }
}

/// Returns whether a section named `section_name` is present with nonzero size.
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

/// Sums the logical sizes of all discovered sections (returning `None` on overflow).
pub(crate) fn total_section_bytes(opened: &OpenedDocument) -> Option<u64> {
    let mut sum: u64 = 0;
    for sec in &opened.sections {
        sum = sum.checked_add(sec.logical_size)?;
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
