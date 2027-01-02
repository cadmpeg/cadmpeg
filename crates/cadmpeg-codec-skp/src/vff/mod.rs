// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` 2021+ VFF header, embedded ZIP role mapping, `meta/meta.dat`,
//! `model.dat` TLV decoding into [`SkpModel`], and material/style XML readers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

mod model;
mod resolve;
mod tags;
mod tlv;
mod xml;

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, ZipCompression};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, Rollback, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::image_media_type_from_bytes;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SkpLossCode;
use crate::model::{ModelMetadata, SkpFamily, SkpModel};
use crate::thumbnail::MAX_THUMBNAIL_BYTES;

/// One chronological save-history entry recorded in `meta/meta.dat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaveHistoryEntry {
    pub(crate) client: String,
    pub(crate) timestamp: Option<u32>,
    pub(crate) token: Option<[u8; 8]>,
}

use self::model::{summarize_diagnostics, VffBuilder};
use self::tlv::parse_meta_tlv;
use self::xml::{load_material_xmls, load_style_xmls};

pub(crate) const VFF_MAGIC: [u8; 3] = *b"VFF";
const ZIP_LOCAL_HEADER_MAGIC: [u8; 4] = *b"PK\x03\x04";

pub(crate) const META_DAT_MEMBER: &str = "meta/meta.dat";
pub(crate) const MODEL_DAT_MEMBER: &str = "model.dat";
pub(crate) const DEFAULT_PREVIEW_THUMBNAIL: &str = "meta/preview_thumbnail.png";
pub(crate) const DEFAULT_MODEL_THUMBNAIL: &str = "meta/model_thumbnail.png";

// resource-cap: MAX_VFF_HEADER_BYTES = 2
pub(super) const MAX_VFF_HEADER_BYTES: u16 = 1024;
// resource-cap: MAX_METADATA_BYTES = 2
pub(super) const MAX_METADATA_BYTES: u64 = 256 * 1024;
// resource-cap: MAX_META_TLV_NODES = 4
pub(crate) const MAX_META_TLV_NODES: usize = 4096;
// resource-cap: MAX_MODEL_SECTIONS = 4
pub(crate) const MAX_MODEL_SECTIONS: usize = 4096;
// resource-cap: MAX_MODEL_TLV_NODES = 4
pub(crate) const MAX_MODEL_TLV_NODES: usize = 16_000_000;
// resource-cap: MAX_UNKNOWN_TLV_RECORDS = 4
pub(crate) const MAX_UNKNOWN_TLV_RECORDS: usize = 4_096;
// resource-cap: MAX_UNMAPPED_TAG_KINDS = 4
pub(super) const MAX_UNMAPPED_TAG_KINDS: usize = 256;
// resource-cap: MAX_VFF_TLV_DEPTH = 2
pub(crate) const MAX_VFF_TLV_DEPTH: usize = 64;
// resource-cap: MAX_XML_BYTES = 2
pub(super) const MAX_XML_BYTES: u64 = 4 * 1024 * 1024;
// resource-cap: MAX_XML_MEMBERS = 4
pub(crate) const MAX_XML_MEMBERS: usize = 1024;
// resource-cap: MAX_XML_NODES = 4
pub(crate) const MAX_XML_NODES: usize = 65_536;
// resource-cap: MAX_TEXTURE_BYTES = 2
pub(super) const MAX_TEXTURE_BYTES: u64 = 32 * 1024 * 1024;
// resource-cap: MAX_TEXTURE_MEMBERS = 4
pub(crate) const MAX_TEXTURE_MEMBERS: usize = 1024;
// resource-cap: MAX_ID_LIST_ITEMS = 4
pub(crate) const MAX_ID_LIST_ITEMS: usize = 65_536;
// resource-cap: MAX_ATTR_ARRAY_DEPTH = 2
pub(super) const MAX_ATTR_ARRAY_DEPTH: usize = 16;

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
    pub(crate) model_guid: Option<[u8; 16]>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) units_name: Option<String>,
    pub(crate) saved_path: Option<String>,
    pub(crate) model_thumbnail_path: Option<String>,
    pub(crate) preview_thumbnail_path: Option<String>,
    pub(crate) last_saved_by: Option<String>,
    pub(crate) last_saved_timestamp: Option<u32>,
    pub(crate) save_history: Vec<SaveHistoryEntry>,
    pub(crate) scan_capped: bool,
    pub(crate) unmapped_tags: BTreeMap<(&'static str, u16), u64>,
    pub(super) unmapped_overflow_count: u64,
    pub(super) native_flag_0070_count: u64,
}

/// Decoded archive member payload held either borrowed from a stored slice or
/// owned after bounded decompression.
pub(crate) enum MemberBytes<'a> {
    Borrowed(View<'a>),
    Owned(Vec<u8>),
}

impl MemberBytes<'_> {
    pub(crate) fn as_slice(&self) -> &[u8] {
        match self {
            Self::Borrowed(view) => view.window(),
            Self::Owned(bytes) => bytes.as_slice(),
        }
    }

    pub(super) fn view(&self) -> View<'_> {
        match self {
            Self::Borrowed(view) => *view,
            Self::Owned(bytes) => View::over_retained(bytes),
        }
    }
}

/// Preview thumbnail bytes returned with the media type detected from leading
/// image signature bytes.
pub(crate) struct PreviewImage<'a> {
    pub(crate) name: String,
    pub(crate) bytes: MemberBytes<'a>,
    pub(crate) mime: &'static str,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VffModelSummary {
    pub(crate) section_count: usize,
    pub(crate) scan_capped: bool,
}

pub(crate) fn starts_with_vff_prefix(after_preamble: View<'_>) -> bool {
    let bytes = after_preamble.unread();
    let check_len = bytes.len().min(VFF_MAGIC.len());
    bytes.get(..check_len) == VFF_MAGIC.get(..check_len)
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

pub(super) enum MemberOpenError {
    Rejected(String),
    OverBudget(String),
    Fatal(CodecError),
}

pub(super) fn open_optional_member<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &ArchiveSnapshot<'a>,
    name: &str,
    max_bytes: u64,
    require_nonempty: bool,
    check_retained: bool,
) -> Result<MemberBytes<'a>, MemberOpenError> {
    let Some(entry) = snapshot.entry(name) else {
        return Err(MemberOpenError::Rejected(format!(
            "`{name}` is missing from archive"
        )));
    };
    if entry.encrypted
        || (require_nonempty && entry.uncompressed_size == 0)
        || entry.uncompressed_size > max_bytes
        || entry.uncompressed_size > ctx.per_expand_allowance()
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate
        )
    {
        return Err(MemberOpenError::Rejected(format!(
            "`{name}` exceeds admission bounds or uses an unsupported method"
        )));
    }
    if entry.compression == ZipCompression::Deflate
        && entry.uncompressed_size > ctx.policy().limits.max_decompressed_bytes_total
    {
        return Err(MemberOpenError::Rejected(format!(
            "`{name}` exceeds total decompression budget"
        )));
    }
    if check_retained && entry.uncompressed_size > ctx.retained_bytes_available() {
        return Err(MemberOpenError::OverBudget(format!(
            "`{name}` exceeds remaining retained-byte allowance"
        )));
    }
    match entry.compression {
        ZipCompression::Stored => match ctx.run_part(|| snapshot.open(ctx, name)) {
            Ok(Ok(view)) => Ok(MemberBytes::Borrowed(view)),
            Ok(Err(error)) => Err(MemberOpenError::Rejected(format!(
                "`{name}` could not be read: {error}"
            ))),
            Err(error) => Err(MemberOpenError::Fatal(error)),
        },
        ZipCompression::Deflate => {
            let local_arena = DecodeArena::new();
            match ctx.run_part(|| {
                match ctx.try_transaction(&local_arena, |task| snapshot.open_owned(task, name)) {
                    Ok(bytes) => Ok(bytes),
                    Err(Rollback::Unfit) => Err(CodecError::NotImplemented(format!(
                        "`{name}` exceeds remaining decompression budget"
                    ))),
                    Err(Rollback::Failed(error)) => Err(error),
                }
            }) {
                Ok(Ok(bytes)) => Ok(MemberBytes::Owned(bytes)),
                Ok(Err(error)) => Err(MemberOpenError::Rejected(format!(
                    "`{name}` could not be expanded: {error}"
                ))),
                Err(error) => Err(MemberOpenError::Fatal(error)),
            }
        }
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Err(MemberOpenError::Rejected(
            format!("`{name}` uses an unsupported compression method"),
        )),
    }
}

pub(crate) fn read_meta_dat(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<VffMetaSummary>, CodecError> {
    if snapshot.entry(META_DAT_MEMBER).is_none() {
        losses.push(
            SkpLossCode::MetadataUnreadable.note("VFF archive does not contain `meta/meta.dat`"),
        );
        return Ok(None);
    }
    let payload = match open_optional_member(
        ctx,
        snapshot,
        META_DAT_MEMBER,
        MAX_METADATA_BYTES,
        false,
        false,
    ) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Fatal(error)) => return Err(error),
        Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
            losses.push(SkpLossCode::MetadataUnreadable.note(reason));
            return Ok(None);
        }
    };
    match ctx.run_part(|| parse_meta_tlv(ctx, payload.view()))? {
        Ok(summary) => {
            for ((scope, tag), count) in &summary.unmapped_tags {
                if *scope == "meta-tail" {
                    losses.push(SkpLossCode::RecordMalformed.note(
                        "`meta/meta.dat` has trailing bytes after root TLV record".to_owned(),
                    ));
                } else {
                    losses.push(SkpLossCode::RecordUnsupported.note(format!(
                        "{scope} tag 0x{tag:04x}: {count} record(s) skipped"
                    )));
                }
            }
            if summary.unmapped_overflow_count > 0 {
                losses.push(
                    SkpLossCode::RecordUnsupported
                        .note(format!(
                            "{} additional unmapped `meta/meta.dat` TLV record(s) skipped",
                            summary.unmapped_overflow_count
                        ))
                        .with_count(summary.unmapped_overflow_count),
                );
            }
            Ok(Some(summary))
        }
        Err(error) => {
            losses.push(SkpLossCode::MetadataUnreadable.note(format!(
                "`meta/meta.dat` TLV structure is unreadable: {error}"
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
) -> Result<Option<PreviewImage<'a>>, CodecError> {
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

    let chosen = candidates
        .into_iter()
        .find(|candidate| snapshot.entry(candidate).is_some());
    let Some(name) = chosen else {
        return Ok(None);
    };
    let bytes = match open_optional_member(ctx, snapshot, name, MAX_THUMBNAIL_BYTES, true, true) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Fatal(error)) => return Err(error),
        Err(MemberOpenError::OverBudget(reason)) => {
            losses.push(SkpLossCode::ThumbnailOverBudget.note(reason));
            return Ok(None);
        }
        Err(MemberOpenError::Rejected(reason)) => {
            losses.push(SkpLossCode::ThumbnailUnreadable.note(reason));
            return Ok(None);
        }
    };
    let Some(mime) = image_media_type_from_bytes(bytes.as_slice()) else {
        losses.push(SkpLossCode::ThumbnailUnreadable.note(format!(
            "`{name}` does not open with a PNG, JPEG, BMP, WebP, GIF, or TIFF signature"
        )));
        return Ok(None);
    };
    Ok(Some(PreviewImage {
        name: name.to_owned(),
        bytes,
        mime,
    }))
}

/// Reads `model.dat`, `materials/*/material.xml`, and `styles/*/style.xml`
/// into a unified [`SkpModel`].
pub(crate) fn read_vff_model(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    version: &str,
    header: &VffHeader,
    meta: Option<&VffMetaSummary>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(SkpModel, VffModelSummary)>, CodecError> {
    if snapshot.entry(MODEL_DAT_MEMBER).is_none() {
        losses.push(
            SkpLossCode::ModelStreamUnreadable.note("VFF archive does not contain `model.dat`"),
        );
        return Ok(None);
    }
    let payload = match open_optional_member(
        ctx,
        snapshot,
        MODEL_DAT_MEMBER,
        ctx.per_expand_allowance(),
        false,
        false,
    ) {
        Ok(bytes) => bytes,
        Err(MemberOpenError::Fatal(error)) => return Err(error),
        Err(MemberOpenError::Rejected(reason) | MemberOpenError::OverBudget(reason)) => {
            losses.push(SkpLossCode::ModelStreamUnreadable.note(reason));
            return Ok(None);
        }
    };

    let mut metadata = ModelMetadata::new(SkpFamily::Vff, version);
    metadata.vff_version = Some((header.vff_major, header.vff_minor));
    if let Some(meta) = meta {
        metadata.schema_version = match (meta.schema_major, meta.schema_minor) {
            (Some(maj), Some(min)) => Some((maj, min)),
            _ => None,
        };
        metadata.guid = meta.model_guid;
        metadata.name.clone_from(&meta.name);
        metadata.description.clone_from(&meta.description);
        metadata.saved_path.clone_from(&meta.saved_path);
        metadata.saved_timestamp = meta.last_saved_timestamp;
        metadata.units_name.clone_from(&meta.units_name);
    }

    let mut state = VffBuilder::new(SkpModel::new(metadata));
    let section_budget = WorkBudget::new(MAX_MODEL_SECTIONS);
    let summary =
        match ctx.run_part(|| state.parse_model_dat(ctx, payload.view(), &section_budget))? {
            Ok(summary) => summary,
            Err(error) => {
                losses.push(SkpLossCode::ModelStreamUnreadable.note(format!(
                    "`model.dat` root TLV framing is unreadable: {error}"
                )));
                return Ok(None);
            }
        };

    state.resolve_all_refs(ctx)?;
    state.eliminate_definition_cycles(ctx)?;
    let mut xml_count = 0usize;
    let mut texture_count = 0usize;
    load_material_xmls(
        ctx,
        snapshot,
        &mut state.model,
        &mut xml_count,
        &mut texture_count,
    )?;
    load_style_xmls(
        ctx,
        snapshot,
        &mut state.model,
        state.working_style_name.as_deref(),
        &mut xml_count,
    )?;
    summarize_diagnostics(&state, meta, losses);

    Ok(Some((state.model, summary)))
}

#[cfg(test)]
mod tests;
