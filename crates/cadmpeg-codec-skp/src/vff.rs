// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` 2021+ VFF header, embedded ZIP role mapping, and TLV metadata/model
//! framing readers.

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{index_from_u32, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{MAX_THUMBNAIL_BYTES, PNG_SIGNATURE};
use crate::loss::SkpLossCode;

pub(crate) const VFF_MAGIC: [u8; 3] = *b"VFF";
const ZIP_LOCAL_HEADER_MAGIC: [u8; 4] = *b"PK\x03\x04";

pub(crate) const META_DAT_MEMBER: &str = "meta/meta.dat";
pub(crate) const MODEL_DAT_MEMBER: &str = "model.dat";
pub(crate) const DEFAULT_PREVIEW_THUMBNAIL: &str = "meta/preview_thumbnail.png";
pub(crate) const DEFAULT_MODEL_THUMBNAIL: &str = "meta/model_thumbnail.png";

const TAG_META_ROOT: u16 = 0x0064;
const TAG_META_GUID: u16 = 0x0066;
const TAG_META_MODEL_THUMBNAIL: u16 = 0x0067;
const TAG_META_PREVIEW_THUMBNAIL: u16 = 0x0068;
const TAG_META_UNITS: u16 = 0x006D;
const TAG_META_SAVED_PATH: u16 = 0x006F;
const TAG_META_VFF_MAJOR: u16 = 0x0073;
const TAG_META_VFF_MINOR: u16 = 0x0074;
const TAG_META_VERSION: u16 = 0x0075;
const TAG_META_SCHEMA_MAJOR: u16 = 0x0076;
const TAG_META_SCHEMA_MINOR: u16 = 0x0077;
const TAG_META_SAVE_HISTORY: u16 = 0x0078;

const TAG_HISTORY_WRAPPER: u16 = 0x00C8;
const TAG_HISTORY_LIST: u16 = 0x00C9;
const TAG_HISTORY_ENTRY: u16 = 0x00CA;
const TAG_HISTORY_CLIENT: u16 = 0x00CB;
const TAG_HISTORY_TIMESTAMP: u16 = 0x00CC;

const TAG_THUMBNAIL_RECORD: u16 = 0x2328;
const TAG_THUMBNAIL_PATH: u16 = 0x232A;

const TAG_MODEL_ROOT: u16 = 0x01F4;

// resource-cap: MAX_VFF_HEADER_BYTES = 2
const MAX_VFF_HEADER_BYTES: u16 = 1024;

// resource-cap: MAX_METADATA_BYTES = 2
const MAX_METADATA_BYTES: u64 = 256 * 1024;

// resource-cap: MAX_META_TLV_NODES = 4
pub(crate) const MAX_META_TLV_NODES: usize = 4096;

// resource-cap: MAX_MODEL_SECTIONS = 4
pub(crate) const MAX_MODEL_SECTIONS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VffHeader {
    pub(crate) header_len: u16,
    pub(crate) vff_major: u16,
    pub(crate) vff_minor: u16,
    pub(crate) header_field: u32,
    pub(crate) zip_offset: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct VffMetaSummary {
    pub(crate) app_version: Option<String>,
    pub(crate) schema_major: Option<u16>,
    pub(crate) schema_minor: Option<u16>,
    pub(crate) vff_major: Option<u16>,
    pub(crate) vff_minor: Option<u16>,
    pub(crate) model_guid: Option<[u8; 16]>,
    pub(crate) units_name: Option<String>,
    pub(crate) saved_path: Option<String>,
    pub(crate) model_thumbnail_path: Option<String>,
    pub(crate) preview_thumbnail_path: Option<String>,
    pub(crate) last_saved_by: Option<String>,
    pub(crate) last_saved_timestamp: Option<u32>,
    pub(crate) scan_capped: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VffModelSummary {
    pub(crate) section_count: usize,
    pub(crate) scan_capped: bool,
}

pub(crate) fn starts_with_vff_prefix(after_preamble: View<'_>) -> bool {
    let bytes = after_preamble.unread();
    let check_len = bytes.len().min(VFF_MAGIC.len());
    bytes[..check_len] == VFF_MAGIC[..check_len]
}

pub(crate) fn is_vff_magic(after_preamble: View<'_>) -> bool {
    after_preamble.unread().starts_with(&VFF_MAGIC)
}

pub(crate) fn detect_prefix(after_preamble: View<'_>) -> Confidence {
    let mut cursor = after_preamble;
    if cursor.remaining() < VFF_MAGIC.len() {
        return if starts_with_vff_prefix(cursor) {
            Confidence::Medium
        } else {
            Confidence::No
        };
    }
    let Some(magic) = cursor.array::<3>() else {
        return Confidence::No;
    };
    if magic != VFF_MAGIC {
        return Confidence::No;
    }
    let Some(header_len) = cursor.u16_le() else {
        return Confidence::Medium;
    };
    if !(8..=MAX_VFF_HEADER_BYTES).contains(&header_len) {
        return Confidence::No;
    }
    let payload_len = usize::from(header_len);
    if cursor.remaining() < payload_len {
        return Confidence::Medium;
    }
    if cursor.skip(payload_len).is_none() {
        return Confidence::Medium;
    }
    let rest = cursor.unread();
    if rest.len() < ZIP_LOCAL_HEADER_MAGIC.len() {
        return if ZIP_LOCAL_HEADER_MAGIC.starts_with(rest) {
            Confidence::Medium
        } else {
            Confidence::No
        };
    }
    if rest.starts_with(&ZIP_LOCAL_HEADER_MAGIC) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn parse_header(after_preamble: View<'_>) -> Option<VffHeader> {
    let mut cursor = after_preamble;
    let magic = cursor.array::<3>()?;
    if magic != VFF_MAGIC {
        return None;
    }
    let header_len = cursor.u16_le()?;
    if !(8..=MAX_VFF_HEADER_BYTES).contains(&header_len) {
        return None;
    }
    let vff_major = cursor.u16_le()?;
    let vff_minor = cursor.u16_le()?;
    let header_field = cursor.u32_le()?;
    let extra = usize::from(header_len).checked_sub(8)?;
    cursor.skip(extra)?;
    Some(VffHeader {
        header_len,
        vff_major,
        vff_minor,
        header_field,
        zip_offset: cursor.position(),
    })
}

pub(crate) fn entry_role(name: &str) -> ContainerRole {
    match name {
        MODEL_DAT_MEMBER => ContainerRole::ModelData,
        META_DAT_MEMBER => ContainerRole::Metadata,
        DEFAULT_MODEL_THUMBNAIL | DEFAULT_PREVIEW_THUMBNAIL => ContainerRole::PreviewImage,
        _ if name.ends_with('/') => ContainerRole::Directory,
        _ if name.starts_with("thumbnails/") => ContainerRole::PreviewImage,
        _ if name.starts_with("materials/") => ContainerRole::MaterialTexture,
        _ if name.starts_with("styles/") || name.starts_with("watermarks/") => {
            ContainerRole::Auxiliary
        }
        _ => ContainerRole::Other,
    }
}

pub(crate) fn read_meta_dat(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<VffMetaSummary>, CodecError> {
    let Some(entry) = snapshot.entry(META_DAT_MEMBER) else {
        losses.push(
            SkpLossCode::MetadataUnreadable.note("VFF archive does not contain `meta/meta.dat`"),
        );
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_METADATA_BYTES
        || entry.uncompressed_size > ctx.per_expand_allowance()
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        losses.push(
            SkpLossCode::MetadataUnreadable
                .note("`meta/meta.dat` exceeds admission bounds or uses an unsupported method"),
        );
        return Ok(None);
    }
    let view = match snapshot.open(ctx, META_DAT_MEMBER) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                SkpLossCode::MetadataUnreadable
                    .note(format!("`meta/meta.dat` could not be expanded: {error}")),
            );
            return Ok(None);
        }
    };
    match parse_meta_tlv(ctx, view) {
        Ok(summary) => Ok(Some(summary)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            losses.push(SkpLossCode::MetadataUnreadable.note(format!(
                "`meta/meta.dat` TLV structure is unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

pub(crate) fn inspect_model_dat(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<VffModelSummary>, CodecError> {
    let Some(entry) = snapshot.entry(MODEL_DAT_MEMBER) else {
        losses.push(
            SkpLossCode::ModelStreamUnreadable.note("VFF archive does not contain `model.dat`"),
        );
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > ctx.per_expand_allowance()
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        losses.push(
            SkpLossCode::ModelStreamUnreadable
                .note("`model.dat` exceeds admission bounds or uses an unsupported method"),
        );
        return Ok(None);
    }
    let view = match snapshot.open(ctx, MODEL_DAT_MEMBER) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                SkpLossCode::ModelStreamUnreadable
                    .note(format!("`model.dat` could not be expanded: {error}")),
            );
            return Ok(None);
        }
    };
    match parse_model_sections(view) {
        Ok(summary) => Ok(Some(summary)),
        Err(error) => {
            losses.push(SkpLossCode::ModelStreamUnreadable.note(format!(
                "`model.dat` root TLV framing is unreadable: {error}"
            )));
            Ok(None)
        }
    }
}

pub(crate) fn read_preview_thumbnail<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &ArchiveSnapshot<'a>,
    meta: Option<&VffMetaSummary>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(String, View<'a>)>, CodecError> {
    let mut candidates: Vec<&str> = Vec::new();
    if let Some(meta) = meta {
        if let Some(path) = meta.preview_thumbnail_path.as_deref() {
            candidates.push(path);
        }
        if let Some(path) = meta.model_thumbnail_path.as_deref() {
            candidates.push(path);
        }
    }
    candidates.push(DEFAULT_PREVIEW_THUMBNAIL);
    candidates.push(DEFAULT_MODEL_THUMBNAIL);

    let mut chosen: Option<&str> = None;
    for candidate in candidates {
        if snapshot.entry(candidate).is_some() {
            chosen = Some(candidate);
            break;
        }
    }
    let Some(name) = chosen else {
        return Ok(None);
    };
    let Some(entry) = snapshot.entry(name) else {
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size == 0
        || entry.uncompressed_size > MAX_THUMBNAIL_BYTES
        || entry.uncompressed_size > ctx.per_expand_allowance()
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        losses.push(SkpLossCode::ThumbnailUnreadable.note(format!(
            "`{name}` exceeds thumbnail admission bounds or uses an unsupported method"
        )));
        return Ok(None);
    }
    let view = match snapshot.open(ctx, name) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                SkpLossCode::ThumbnailUnreadable
                    .note(format!("`{name}` could not be expanded: {error}")),
            );
            return Ok(None);
        }
    };
    if !view.window().starts_with(&PNG_SIGNATURE) {
        losses.push(
            SkpLossCode::ThumbnailUnreadable
                .note(format!("`{name}` does not open with a PNG signature")),
        );
        return Ok(None);
    }
    Ok(Some((name.to_owned(), view)))
}

fn next_tlv<'a>(cursor: &mut View<'a>) -> Result<Option<(u16, View<'a>)>, CodecError> {
    if cursor.is_empty() {
        return Ok(None);
    }
    let tag = cursor
        .u16_le()
        .ok_or_else(|| CodecError::malformed("TLV header truncated before tag"))?;
    let len_u32 = cursor
        .u32_le()
        .ok_or_else(|| CodecError::malformed("TLV header truncated before length"))?;
    let len = index_from_u32(len_u32);
    let start = cursor.position();
    let end = start
        .checked_add(len)
        .ok_or_else(|| CodecError::malformed("TLV payload length overflows stream position"))?;
    if cursor.skip(len).is_none() {
        return Err(CodecError::malformed("TLV payload truncated before end"));
    }
    let payload = cursor
        .child(start, end)
        .ok_or_else(|| CodecError::malformed("TLV payload escapes enclosing window"))?;
    Ok(Some((tag, payload)))
}

fn parse_meta_tlv(ctx: &DecodeContext<'_>, view: View<'_>) -> Result<VffMetaSummary, CodecError> {
    let mut cursor = view;
    let Some((root_tag, mut root_body)) = next_tlv(&mut cursor)? else {
        return Err(CodecError::malformed("meta.dat is empty"));
    };
    if root_tag != TAG_META_ROOT {
        return Err(CodecError::malformed(format_args!(
            "meta.dat root tag 0x{root_tag:04x} is not 0x{TAG_META_ROOT:04x}"
        )));
    }
    let _depth = ctx.enter_nested("skp meta.dat root")?;
    let budget = WorkBudget::new(MAX_META_TLV_NODES);
    let mut summary = VffMetaSummary::default();

    while let Some((tag, mut payload)) = next_tlv(&mut root_body)? {
        if !budget.charge() {
            summary.scan_capped = true;
            break;
        }
        match tag {
            TAG_META_VERSION => {
                if let Ok(text) = std::str::from_utf8(payload.window()) {
                    if !text.is_empty() {
                        summary.app_version = Some(text.to_owned());
                    }
                }
            }
            TAG_META_SCHEMA_MAJOR => {
                if payload.remaining() == 2 {
                    summary.schema_major = payload.u16_le();
                }
            }
            TAG_META_SCHEMA_MINOR => {
                if payload.remaining() == 2 {
                    summary.schema_minor = payload.u16_le();
                }
            }
            TAG_META_VFF_MAJOR => {
                if payload.remaining() == 2 {
                    summary.vff_major = payload.u16_le();
                }
            }
            TAG_META_VFF_MINOR => {
                if payload.remaining() == 2 {
                    summary.vff_minor = payload.u16_le();
                }
            }
            TAG_META_GUID => {
                if payload.remaining() == 16 {
                    summary.model_guid = payload.array::<16>();
                }
            }
            TAG_META_UNITS => {
                if let Ok(text) = std::str::from_utf8(payload.window()) {
                    if !text.is_empty() {
                        summary.units_name = Some(text.to_owned());
                    }
                }
            }
            TAG_META_SAVED_PATH => {
                if let Ok(text) = std::str::from_utf8(payload.window()) {
                    if !text.is_empty() {
                        summary.saved_path = Some(text.to_owned());
                    }
                }
            }
            TAG_META_MODEL_THUMBNAIL => {
                summary.model_thumbnail_path =
                    parse_thumbnail_ref(ctx, payload, &budget, &mut summary.scan_capped)?;
            }
            TAG_META_PREVIEW_THUMBNAIL => {
                summary.preview_thumbnail_path =
                    parse_thumbnail_ref(ctx, payload, &budget, &mut summary.scan_capped)?;
            }
            TAG_META_SAVE_HISTORY => {
                parse_save_history(ctx, payload, &budget, &mut summary)?;
            }
            _ => {}
        }
    }
    Ok(summary)
}

fn parse_thumbnail_ref(
    ctx: &DecodeContext<'_>,
    mut payload: View<'_>,
    budget: &WorkBudget,
    scan_capped: &mut bool,
) -> Result<Option<String>, CodecError> {
    if payload.is_empty() {
        return Ok(None);
    }
    let _depth = ctx.enter_nested("skp meta thumbnail ref")?;
    while let Some((tag, mut record)) = next_tlv(&mut payload)? {
        if !budget.charge() {
            *scan_capped = true;
            return Ok(None);
        }
        if tag != TAG_THUMBNAIL_RECORD {
            continue;
        }
        let _inner_depth = ctx.enter_nested("skp meta thumbnail record")?;
        while let Some((inner_tag, inner_payload)) = next_tlv(&mut record)? {
            if !budget.charge() {
                *scan_capped = true;
                return Ok(None);
            }
            if inner_tag == TAG_THUMBNAIL_PATH {
                if let Ok(text) = std::str::from_utf8(inner_payload.window()) {
                    if !text.is_empty() {
                        return Ok(Some(text.to_owned()));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn parse_save_history(
    ctx: &DecodeContext<'_>,
    mut payload: View<'_>,
    budget: &WorkBudget,
    summary: &mut VffMetaSummary,
) -> Result<(), CodecError> {
    if payload.is_empty() {
        return Ok(());
    }
    let _d1 = ctx.enter_nested("skp meta save history")?;
    while let Some((tag, mut wrapper)) = next_tlv(&mut payload)? {
        if !budget.charge() {
            summary.scan_capped = true;
            return Ok(());
        }
        if tag != TAG_HISTORY_WRAPPER {
            continue;
        }
        let _d2 = ctx.enter_nested("skp meta save history wrapper")?;
        while let Some((list_tag, mut list)) = next_tlv(&mut wrapper)? {
            if !budget.charge() {
                summary.scan_capped = true;
                return Ok(());
            }
            if list_tag != TAG_HISTORY_LIST {
                continue;
            }
            let _d3 = ctx.enter_nested("skp meta save history list")?;
            while let Some((entry_tag, mut entry)) = next_tlv(&mut list)? {
                if !budget.charge() {
                    summary.scan_capped = true;
                    return Ok(());
                }
                if entry_tag != TAG_HISTORY_ENTRY {
                    continue;
                }
                let _d4 = ctx.enter_nested("skp meta save history entry")?;
                let mut client: Option<String> = None;
                let mut timestamp: Option<u32> = None;
                while let Some((field_tag, mut field_payload)) = next_tlv(&mut entry)? {
                    if !budget.charge() {
                        summary.scan_capped = true;
                        return Ok(());
                    }
                    match field_tag {
                        TAG_HISTORY_CLIENT => {
                            if let Ok(text) = std::str::from_utf8(field_payload.window()) {
                                if !text.is_empty() {
                                    client = Some(text.to_owned());
                                }
                            }
                        }
                        TAG_HISTORY_TIMESTAMP if field_payload.remaining() == 4 => {
                            timestamp = field_payload.u32_le();
                        }
                        _ => {}
                    }
                }
                if let Some(client) = client {
                    summary.last_saved_by = Some(client);
                }
                if let Some(timestamp) = timestamp {
                    summary.last_saved_timestamp = Some(timestamp);
                }
            }
        }
    }
    Ok(())
}

fn parse_model_sections(view: View<'_>) -> Result<VffModelSummary, CodecError> {
    let mut cursor = view;
    let Some((root_tag, mut root_body)) = next_tlv(&mut cursor)? else {
        return Err(CodecError::malformed("model.dat is empty"));
    };
    if root_tag != TAG_MODEL_ROOT {
        return Err(CodecError::malformed(format_args!(
            "model.dat root tag 0x{root_tag:04x} is not 0x{TAG_MODEL_ROOT:04x}"
        )));
    }
    let budget = WorkBudget::new(MAX_MODEL_SECTIONS);
    let mut section_count = 0usize;
    let mut scan_capped = false;
    while next_tlv(&mut root_body)?.is_some() {
        if !budget.charge() {
            scan_capped = true;
            break;
        }
        let Some(next) = section_count.checked_add(1) else {
            scan_capped = true;
            break;
        };
        section_count = next;
    }
    Ok(VffModelSummary {
        section_count,
        scan_capped,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

    use super::{parse_header, parse_meta_tlv, parse_model_sections};
    use crate::test_support::{build_meta_dat, build_model_dat, vff_header_bytes};

    #[test]
    fn parses_vff_header_meta_tlv_and_model_sections() {
        let mut header_buf = vff_header_bytes(1, 13, 0x1234_5678);
        header_buf.extend_from_slice(b"PK\x03\x04");
        let parsed = parse_header(View::over_retained(&header_buf)).expect("header parses");
        assert_eq!(parsed.header_len, 8);
        assert_eq!(parsed.vff_major, 1);
        assert_eq!(parsed.vff_minor, 13);
        assert_eq!(parsed.header_field, 0x1234_5678);
        assert_eq!(parsed.zip_offset, 13);

        let meta_bytes = build_meta_dat(
            "23.2.0",
            23,
            3,
            1,
            13,
            "Meter",
            Some("meta/preview_thumbnail.png"),
            Some(("SketchUp Web", 1_706_606_654)),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, meta_view) = DecodeContext::from_root_bytes(&meta_bytes, &arena, &policy)
            .expect("decode context initializes");
        let meta = parse_meta_tlv(&ctx, meta_view).expect("meta.dat parses");
        assert_eq!(meta.app_version.as_deref(), Some("23.2.0"));
        assert_eq!(meta.schema_major, Some(23));
        assert_eq!(meta.schema_minor, Some(3));
        assert_eq!(meta.units_name.as_deref(), Some("Meter"));
        assert_eq!(
            meta.preview_thumbnail_path.as_deref(),
            Some("meta/preview_thumbnail.png")
        );
        assert_eq!(meta.last_saved_by.as_deref(), Some("SketchUp Web"));
        assert_eq!(meta.last_saved_timestamp, Some(1_706_606_654));
        assert!(!meta.scan_capped);

        let model_bytes = build_model_dat(&[(501, &[1, 2]), (505, &[3, 4, 5]), (520, &[])]);
        let model = parse_model_sections(View::over_retained(&model_bytes))
            .expect("model.dat sections parse");
        assert_eq!(model.section_count, 3);
        assert!(!model.scan_capped);
    }
}
