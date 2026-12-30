// SPDX-License-Identifier: Apache-2.0
//! Autodesk `DWF` / `DWFx` detection, ZIP/OPC/stream opening, member
//! classification, and container summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, EntryRecord, ZipCompression};
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::DwfDialect;
use crate::loss::DwfLossCode;
use crate::stream::{self, DwfHeaderVersion, DWF_HEADER_LEN};
use crate::xml;

pub(crate) const ROOT_MANIFEST_MEMBER: &str = "manifest.xml";
pub(crate) const CONTENT_TYPES_MEMBER: &str = "[Content_Types].xml";
pub(crate) const ROOT_RELS_MEMBER: &str = "_rels/.rels";
pub(crate) const CORE_PROPERTIES_MEMBER: &str = "docProps/core.xml";
const LEGACY_STREAM_NAME: &str = "stream.dwf";

const ZIP_LOCAL_SIG: &[u8; 4] = b"PK\x03\x04";
const ZIP_LOCAL_HEADER_LEN: usize = 30;
const ZIP_FLAG_ENCRYPTED: u16 = 0x0001;
const ZIP_FLAG_DESCRIPTOR: u16 = 0x0008;

// resource-cap: MAX_XML_MEMBER_BYTES = 2
pub(crate) const MAX_XML_MEMBER_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_PROBE_BYTES = 1
pub(crate) const MAX_PROBE_BYTES: usize = 64 * 1024;

// resource-cap: MAX_PREFIX_LOCAL_MEMBERS = 4
const MAX_PREFIX_LOCAL_MEMBERS: usize = 64;

pub(crate) enum OpenedSource<'a> {
    LegacyStream {
        header: DwfHeaderVersion,
        view: View<'a>,
    },
    Archive {
        dialect: DwfDialect,
        prefix_header: Option<DwfHeaderVersion>,
        snapshot: ArchiveSnapshot<'a>,
        archive_view: View<'a>,
    },
}

pub(crate) struct OpenedContainer<'a> {
    pub(crate) source: OpenedSource<'a>,
    pub(crate) losses: Vec<LossNote>,
}

/// Normalizes ZIP archive paths (`\` -> `/`, trims leading `./` and `/`).
pub(crate) fn normalize_path(raw: &str) -> String {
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

pub(crate) fn has_extension(name: &str, ext: &str) -> bool {
    let normalized = normalize_path(name);
    std::path::Path::new(&normalized)
        .extension()
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(ext))
}

pub(crate) fn is_root_manifest_name(name: &str) -> bool {
    let normalized = normalize_path(name);
    !normalized.contains('/') && normalized.eq_ignore_ascii_case(ROOT_MANIFEST_MEMBER)
}

pub(crate) fn is_dwfx_manifest_name(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    lower.starts_with("dwf/") && lower.ends_with("/manifest.xml")
}

pub(crate) fn is_dwfx_doc_sequence_name(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    lower.starts_with("dwf/") && has_extension(&lower, "ds")
}

pub(crate) fn is_dwf_v6_section_path(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    lower.starts_with("com.autodesk.dwf.")
}

pub(crate) fn is_dwf_subtree_member(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    lower.starts_with("dwf/") && !lower.ends_with('/')
}

pub(crate) fn is_dwf_descriptor_name(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    lower == "descriptor.xml"
        || (lower.ends_with("/descriptor.xml")
            && (lower.starts_with("com.autodesk.dwf.") || lower.starts_with("dwf/")))
}

pub(crate) fn is_any_descriptor_name(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    lower == "descriptor.xml" || lower.ends_with("/descriptor.xml")
}

pub(crate) fn is_w2d_name(name: &str) -> bool {
    has_extension(name, "w2d")
}

pub(crate) fn is_w3d_name(name: &str) -> bool {
    has_extension(name, "w3d")
}

pub(crate) fn is_xps_name(name: &str) -> bool {
    has_extension(name, "fdseq") || has_extension(name, "fdoc") || has_extension(name, "fpage")
}

pub(crate) fn is_xps_page_name(name: &str) -> bool {
    has_extension(name, "fpage")
}

pub(crate) fn is_content_types_name(name: &str) -> bool {
    normalize_path(name).eq_ignore_ascii_case(CONTENT_TYPES_MEMBER)
}

pub(crate) fn is_root_rels_name(name: &str) -> bool {
    normalize_path(name).eq_ignore_ascii_case(ROOT_RELS_MEMBER)
}

pub(crate) fn is_image_name(name: &str) -> bool {
    has_extension(name, "png")
        || has_extension(name, "jpg")
        || has_extension(name, "jpeg")
        || has_extension(name, "bmp")
        || has_extension(name, "tif")
        || has_extension(name, "tiff")
}

pub(crate) fn is_thumbnail_name(name: &str) -> bool {
    if !is_image_name(name) {
        return false;
    }
    let lower = normalize_path(name).to_ascii_lowercase();
    lower.contains("thumb") || lower.contains("preview") || lower.contains("icon")
}

pub(crate) fn is_object_data_name(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or("");
    base == "objectdefinition.xml"
        || base == "contentdefinition.xml"
        || base == "content.xml"
        || base == "presentation.xml"
        || (base.contains("objectdefinition") && has_extension(base, "xml"))
}

pub(crate) fn is_exclusive_dwf_member_name(name: &str) -> bool {
    is_dwfx_manifest_name(name)
        || is_dwfx_doc_sequence_name(name)
        || is_dwf_v6_section_path(name)
        || is_w2d_name(name)
        || is_w3d_name(name)
}

/// Checks whether a ZIP member-name list proves a DWF v6 or `DWFx` package
/// without colliding with `3DXML`, `F3D`, `FCStd`, `Shapr3D`, `SCDOC`, `PVZ`,
/// OOXML, `3MF`, plain XPS, or generic ZIP archives.
pub(crate) fn is_package(members: &[&str]) -> bool {
    let mut has_root_manifest = false;
    let mut has_any_descriptor = false;
    let mut has_opc_marker = false;
    let mut has_dwf_subtree = false;
    let mut has_3dxml_member = false;

    for &name in members {
        if is_exclusive_dwf_member_name(name) {
            return true;
        }
        if is_root_manifest_name(name) {
            has_root_manifest = true;
        } else if is_any_descriptor_name(name) {
            has_any_descriptor = true;
        } else if is_content_types_name(name) || is_root_rels_name(name) {
            has_opc_marker = true;
        } else if is_dwf_subtree_member(name) {
            has_dwf_subtree = true;
        }
        if has_extension(name, "3dxml") || has_extension(name, "3drep") {
            has_3dxml_member = true;
        }
    }

    if has_opc_marker && has_dwf_subtree {
        return true;
    }
    has_root_manifest && has_any_descriptor && !has_3dxml_member
}

/// Checks whether a single ZIP member's name and expanded leading bytes prove DWF/`DWFx`.
pub(crate) fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
    let Some(bytes) = start else {
        return false;
    };
    if is_root_manifest_name(name) || is_dwfx_manifest_name(name) {
        return xml::looks_like_dwf_manifest_prefix(bytes);
    }
    if is_root_rels_name(name) {
        return xml::looks_like_dwfx_rels_prefix(bytes);
    }
    if is_content_types_name(name) {
        return xml::looks_like_dwfx_content_types_prefix(bytes);
    }
    if is_dwf_descriptor_name(name) || is_any_descriptor_name(name) {
        return xml::looks_like_dwf_descriptor_prefix(bytes);
    }
    if is_w2d_name(name) {
        return stream::looks_like_w2d_prefix(bytes);
    }
    if is_w3d_name(name) {
        return stream::looks_like_w3d_prefix(bytes);
    }
    false
}

/// Content detection from a leading byte window (or a seekable ZIP directory image).
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if let Some(header) = stream::parse_dwf_header(bytes) {
        if header.is_legacy() {
            return Ok(Confidence::High);
        }
        let after = &bytes[DWF_HEADER_LEN..];
        if after.is_empty()
            || ArchiveSnapshot::starts_archive(after)
            || ZIP_LOCAL_SIG.starts_with(after)
            || b"PK\x05\x06".starts_with(after)
            || ArchiveSnapshot::has_footer(after)
        {
            return Ok(Confidence::High);
        }
        return Ok(Confidence::No);
    }

    if ArchiveSnapshot::starts_with_member(bytes) {
        return detect_zip_prefix(ctx, bytes);
    }

    if ArchiveSnapshot::footer_lists(ctx, bytes, is_exclusive_dwf_member_name)? {
        return Ok(Confidence::Medium);
    }

    Ok(Confidence::No)
}

/// Whole-input detection for legacy DWF, prefixed/unprefixed DWF v6, and `DWFx`.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if let Some(header) = stream::parse_dwf_header(bytes) {
        if header.is_legacy() {
            return Ok(Confidence::High);
        }
        return match open_zip_snapshot(ctx, root, true) {
            Ok(_) => Ok(Confidence::High),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
            Err(_) => Ok(Confidence::No),
        };
    }

    if !ArchiveSnapshot::is_archive(bytes, |_| false) {
        return Ok(Confidence::No);
    }

    let snapshot = match ArchiveSnapshot::new(ctx, root) {
        Ok(snapshot) => snapshot,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(_) => return Ok(Confidence::No),
    };
    match classify_zip_archive(ctx, root, &snapshot) {
        Ok(Some(_)) => Ok(Confidence::High),
        Ok(None) => Ok(Confidence::No),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(_) => Ok(Confidence::No),
    }
}

/// Opens a legacy DWF stream, a DWF v6 ZIP package, or a `DWFx` OPC ZIP package.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    if let Some(header) = stream::parse_dwf_header(bytes) {
        if header.is_legacy() {
            return Ok(OpenedContainer {
                source: OpenedSource::LegacyStream { header, view: root },
                losses: Vec::new(),
            });
        }
        let (snapshot, archive_view) = open_zip_snapshot(ctx, root, true)?;
        let mut losses = Vec::new();
        if let Some(note) = snapshot.recovery_note() {
            losses.push(DwfLossCode::ContainerNoncanonical.note(note));
        }
        let dialect = classify_zip_archive(ctx, archive_view, &snapshot)?.unwrap_or(DwfDialect::V6);
        return Ok(OpenedContainer {
            source: OpenedSource::Archive {
                dialect,
                prefix_header: Some(header),
                snapshot,
                archive_view,
            },
            losses,
        });
    }

    if !ArchiveSnapshot::is_archive(bytes, |_| false) {
        return Err(CodecError::WrongFormat(
            "input is neither a legacy DWF stream nor a DWF/DWFx ZIP archive".into(),
        ));
    }

    let (snapshot, archive_view) =
        open_zip_snapshot(ctx, root, false).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            _ => CodecError::WrongFormat("input is not a readable DWF/DWFx ZIP archive".into()),
        })?;

    let Some(dialect) = classify_zip_archive(ctx, archive_view, &snapshot)? else {
        return Err(CodecError::WrongFormat(
            "ZIP archive does not contain a DWF manifest or DWFx OPC markers".into(),
        ));
    };

    let mut losses = Vec::new();
    if let Some(note) = snapshot.recovery_note() {
        losses.push(DwfLossCode::ContainerNoncanonical.note(note));
    }

    Ok(OpenedContainer {
        source: OpenedSource::Archive {
            dialect,
            prefix_header: None,
            snapshot,
            archive_view,
        },
        losses,
    })
}

/// Builds a [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = open(ctx, root)?;
    match &opened.source {
        OpenedSource::LegacyStream { header, view } => {
            let size = u64_from_index(view.window().len());
            let mut declared = vec![(
                cadmpeg_core::nonblank_const!("version"),
                header.version_string(),
            )];
            if let Some(info) = stream::parse_legacy_dwf_stream(view.window()) {
                if let Some(units) = info.units {
                    declared.push((cadmpeg_core::nonblank_const!("units"), units));
                }
            }
            Ok(ContainerSummary::new(
                DwfDialect::Legacy.layers(declared),
                ContainerKind::Stream,
                vec![ContainerEntry {
                    name: LEGACY_STREAM_NAME.to_owned(),
                    role: ContainerRole::ModelData,
                    storage: EntryStorage::Verbatim {
                        label: VerbatimLabel::None,
                        size: VerbatimSize::Exact(size),
                    },
                    attributes: BTreeMap::new(),
                }],
                opened.losses,
                Vec::new(),
            ))
        }
        OpenedSource::Archive {
            dialect,
            prefix_header,
            snapshot,
            ..
        } => {
            let mut declared = Vec::new();
            if let Some(header) = prefix_header {
                declared.push((
                    cadmpeg_core::nonblank_const!("header_version"),
                    header.version_string(),
                ));
            }
            if let Some(manifest_entry) = find_primary_manifest(snapshot, *dialect) {
                let manifest_name = manifest_entry.name.clone();
                if let Some(info) = read_xml_member(
                    ctx,
                    snapshot,
                    &manifest_name,
                    xml::parse_dwf_manifest,
                    DwfLossCode::ManifestUnreadable,
                    &mut opened.losses,
                )? {
                    if let Some(version) = info.version {
                        declared.push((cadmpeg_core::nonblank_const!("manifest_version"), version));
                    }
                    if !info.sections.is_empty() {
                        declared.push((
                            cadmpeg_core::nonblank_const!("section_count"),
                            info.sections.len().to_string(),
                        ));
                    }
                }
            }
            let entries = snapshot.container_entries(entry_role);
            Ok(ContainerSummary::new(
                dialect.layers(declared),
                ContainerKind::Zip,
                entries,
                opened.losses,
                Vec::new(),
            ))
        }
    }
}

/// Maps a DWF/`DWFx` ZIP archive member path to its [`ContainerRole`].
pub(crate) fn entry_role(name: &str) -> ContainerRole {
    let normalized = normalize_path(name);
    if name.ends_with('/') || normalized.ends_with('/') {
        return ContainerRole::Directory;
    }
    if is_root_manifest_name(&normalized)
        || is_dwfx_manifest_name(&normalized)
        || is_dwfx_doc_sequence_name(&normalized)
        || is_content_types_name(&normalized)
        || is_root_rels_name(&normalized)
        || has_extension(&normalized, "rels")
    {
        return ContainerRole::Manifest;
    }
    if is_w2d_name(&normalized) || is_w3d_name(&normalized) {
        return ContainerRole::ModelData;
    }
    if is_xps_name(&normalized) {
        return ContainerRole::Document;
    }
    if is_any_descriptor_name(&normalized) {
        return ContainerRole::Metadata;
    }
    let lower = normalized.to_ascii_lowercase();
    if lower == "docprops/core.xml"
        || lower == "docprops/app.xml"
        || has_extension(&normalized, "psmdcp")
        || is_object_data_name(&normalized)
    {
        return ContainerRole::Properties;
    }
    if lower.starts_with("com.autodesk.dwf.signatures")
        || has_extension(&normalized, "sig")
        || has_extension(&normalized, "cer")
        || has_extension(&normalized, "p7s")
    {
        return ContainerRole::Signature;
    }
    if is_thumbnail_name(&normalized) {
        return ContainerRole::PreviewImage;
    }
    if is_image_name(&normalized) {
        return ContainerRole::Image;
    }
    if has_extension(&normalized, "xml") || has_extension(&normalized, "xsd") {
        return ContainerRole::Metadata;
    }
    ContainerRole::Other
}

/// Finds a member by normalized, ASCII-case-insensitive archive path.
pub(crate) fn resolve_member<'a>(
    snapshot: &'a ArchiveSnapshot<'_>,
    target: &str,
) -> Option<&'a EntryRecord> {
    if let Some(entry) = snapshot.entry(target) {
        return Some(entry);
    }
    let normalized = normalize_path(target);
    if let Some(entry) = snapshot.entry(&normalized) {
        return Some(entry);
    }
    snapshot
        .entries()
        .iter()
        .find(|entry| normalize_path(&entry.name).eq_ignore_ascii_case(&normalized))
}

/// Locates the primary DWF `manifest.xml` entry inside an archive.
pub(crate) fn find_primary_manifest<'a>(
    snapshot: &'a ArchiveSnapshot<'_>,
    dialect: DwfDialect,
) -> Option<&'a EntryRecord> {
    match dialect {
        DwfDialect::Dwfx => snapshot
            .entries()
            .iter()
            .find(|entry| !entry.is_folder() && is_dwfx_manifest_name(&entry.name))
            .or_else(|| {
                snapshot
                    .entries()
                    .iter()
                    .find(|entry| !entry.is_folder() && is_root_manifest_name(&entry.name))
            }),
        DwfDialect::V6 | DwfDialect::Legacy => snapshot
            .entries()
            .iter()
            .find(|entry| !entry.is_folder() && is_root_manifest_name(&entry.name))
            .or_else(|| {
                snapshot
                    .entries()
                    .iter()
                    .find(|entry| !entry.is_folder() && is_dwfx_manifest_name(&entry.name))
            }),
    }
}

/// Reads and parses a bounded XML member, recording `loss_code` on non-fatal failure.
pub(crate) fn read_xml_member<T>(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
    parser: impl FnOnce(&DecodeContext<'_>, &[u8]) -> Result<T, CodecError>,
    loss_code: DwfLossCode,
    losses: &mut Vec<LossNote>,
) -> Result<Option<T>, CodecError> {
    let Some(entry) = snapshot.entry(member_name) else {
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_XML_MEMBER_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        losses.push(loss_code.note(format!(
            "XML member `{member_name}` exceeds admission bounds or uses an unsupported method"
        )));
        return Ok(None);
    }
    let view = match snapshot.open(ctx, member_name) {
        Ok(view) => view,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(loss_code.note(format!(
                "XML member `{member_name}` could not be expanded: {error}"
            )));
            return Ok(None);
        }
    };
    match parser(ctx, view.window()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(error) => {
            losses.push(loss_code.note(format!(
                "XML member `{member_name}` could not be parsed: {error}"
            )));
            Ok(None)
        }
    }
}

/// Reads bounded leading uncompressed bytes from a ZIP member for stream header probing.
pub(crate) fn probe_member_head(
    ctx: &DecodeContext<'_>,
    archive_view: View<'_>,
    entry: &EntryRecord,
) -> Result<Option<Vec<u8>>, CodecError> {
    if entry.encrypted {
        return Ok(None);
    }
    let Some(stored) = entry.evidence(archive_view) else {
        return Ok(None);
    };
    match entry.compression {
        ZipCompression::Stored => {
            let slice = stored.window();
            let len = slice.len().min(MAX_PROBE_BYTES);
            Ok(Some(slice[..len].to_vec()))
        }
        ZipCompression::Deflate => ctx.inflate_probe(stored, MAX_PROBE_BYTES, false),
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Ok(None),
    }
}

pub(crate) fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}

fn open_zip_snapshot<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    has_dwf_prefix: bool,
) -> Result<(ArchiveSnapshot<'a>, View<'a>), CodecError> {
    match ArchiveSnapshot::new(ctx, root) {
        Ok(snapshot) => Ok((snapshot, root)),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(primary_error) => {
            if has_dwf_prefix {
                let bytes = root.window();
                if bytes.len() > DWF_HEADER_LEN
                    && ArchiveSnapshot::starts_with_member(&bytes[DWF_HEADER_LEN..])
                {
                    if let (Some(start), Some(end)) = (
                        root.start().checked_add(DWF_HEADER_LEN),
                        root.start().checked_add(bytes.len()),
                    ) {
                        if let Some(after_prefix) = root.child(start, end) {
                            return ArchiveSnapshot::new(ctx, after_prefix)
                                .map(|snapshot| (snapshot, after_prefix));
                        }
                    }
                }
            }
            Err(primary_error)
        }
    }
}

fn detect_zip_prefix(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Confidence, CodecError> {
    let mut rest = bytes;
    let mut saw_exclusive_name = false;

    for _ in 0..MAX_PREFIX_LOCAL_MEMBERS {
        if rest.len() < ZIP_LOCAL_HEADER_LEN || !rest.starts_with(ZIP_LOCAL_SIG) {
            break;
        }
        let Some(flags) = View::u16_le_at(rest, 6) else {
            break;
        };
        let Some(method) = View::u16_le_at(rest, 8) else {
            break;
        };
        let Some(compressed_u32) = View::u32_le_at(rest, 18) else {
            break;
        };
        let Some(name_len_u16) = View::u16_le_at(rest, 26) else {
            break;
        };
        let Some(extra_len_u16) = View::u16_le_at(rest, 28) else {
            break;
        };
        let name_len = usize::from(name_len_u16);
        let extra_len = usize::from(extra_len_u16);
        let Some(name_end) = ZIP_LOCAL_HEADER_LEN.checked_add(name_len) else {
            break;
        };
        let Some(name_bytes) = rest.get(ZIP_LOCAL_HEADER_LEN..name_end) else {
            break;
        };
        let name = String::from_utf8_lossy(name_bytes);
        if is_exclusive_dwf_member_name(&name) {
            saw_exclusive_name = true;
        }

        let Some(header_len) = name_end.checked_add(extra_len) else {
            break;
        };
        let data = rest.get(header_len..).unwrap_or_default();
        let has_descriptor = (flags & ZIP_FLAG_DESCRIPTOR) != 0;
        let has_wide_sizes = compressed_u32 == u32::MAX;
        let has_size = !(has_wide_sizes || (has_descriptor && compressed_u32 == 0));
        let compressed_size = if has_size {
            index_from_u32(compressed_u32)
        } else {
            0
        };
        let payload = data
            .get(..compressed_size)
            .filter(|_| has_size)
            .unwrap_or(data);
        let encrypted = (flags & ZIP_FLAG_ENCRYPTED) != 0;

        if !encrypted && is_probeable_member_name(&name) {
            if method == 0 {
                if is_package_member(&name, Some(payload)) {
                    return Ok(Confidence::High);
                }
            } else if method == 8 {
                let cap = payload.len().min(MAX_PROBE_BYTES);
                if let Some(inflated) =
                    ctx.inflate_probe(View::over_retained(&payload[..cap]), MAX_PROBE_BYTES, false)?
                {
                    if is_package_member(&name, Some(&inflated)) {
                        return Ok(Confidence::High);
                    }
                }
            }
        }

        let after = data.get(compressed_size..).unwrap_or_default();
        let Some(next) = cadmpeg_core::bytes::find(after, ZIP_LOCAL_SIG) else {
            break;
        };
        let Some(next_rest) = after.get(next..) else {
            break;
        };
        rest = next_rest;
    }

    if saw_exclusive_name {
        return Ok(Confidence::Medium);
    }
    Ok(Confidence::Low)
}

fn is_probeable_member_name(name: &str) -> bool {
    is_root_manifest_name(name)
        || is_dwfx_manifest_name(name)
        || is_root_rels_name(name)
        || is_content_types_name(name)
        || is_dwf_descriptor_name(name)
        || is_any_descriptor_name(name)
        || is_w2d_name(name)
        || is_w3d_name(name)
}

fn classify_zip_archive(
    ctx: &DecodeContext<'_>,
    archive_view: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
) -> Result<Option<DwfDialect>, CodecError> {
    let mut has_opc_content_types = false;
    let mut has_opc_rels = false;
    let mut has_dwfx_manifest = false;
    let mut has_dwfx_doc_seq = false;
    let mut has_dwf_subtree = false;
    let mut has_xps_member = false;
    let mut has_v6_section = false;
    let mut has_w2d_or_w3d = false;
    let mut has_dwfx_signed = false;
    let mut has_v6_signed = false;
    let mut has_foreign_format_marker = false;

    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        let name = entry.name.as_str();
        if has_extension(name, "3dxml")
            || has_extension(name, "3drep")
            || normalize_path(name).eq_ignore_ascii_case("SpaceClaim/document.xml")
            || normalize_path(name).eq_ignore_ascii_case("Document.xml")
        {
            has_foreign_format_marker = true;
        }
        if is_content_types_name(name) {
            has_opc_content_types = true;
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if xml::looks_like_dwfx_content_types_prefix(&head) {
                    has_dwfx_signed = true;
                }
            }
        } else if is_root_rels_name(name) {
            has_opc_rels = true;
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if xml::looks_like_dwfx_rels_prefix(&head) {
                    has_dwfx_signed = true;
                }
            }
        } else if is_dwfx_manifest_name(name) {
            has_dwfx_manifest = true;
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if xml::looks_like_dwf_manifest_prefix(&head) {
                    has_dwfx_signed = true;
                }
            }
        } else if is_dwfx_doc_sequence_name(name) {
            has_dwfx_doc_seq = true;
        } else if is_dwf_subtree_member(name) {
            has_dwf_subtree = true;
            if is_dwf_descriptor_name(name) {
                if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                    if xml::looks_like_dwf_descriptor_prefix(&head) {
                        has_dwfx_signed = true;
                    }
                }
            }
        } else if is_xps_name(name) {
            has_xps_member = true;
        } else if is_root_manifest_name(name) {
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if xml::looks_like_dwf_manifest_prefix(&head) {
                    has_v6_signed = true;
                }
            }
        } else if is_dwf_v6_section_path(name) {
            has_v6_section = true;
            if is_dwf_descriptor_name(name) {
                if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                    if xml::looks_like_dwf_descriptor_prefix(&head) {
                        has_v6_signed = true;
                    }
                }
            }
        }
        if is_w2d_name(name) {
            has_w2d_or_w3d = true;
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if stream::looks_like_w2d_prefix(&head) {
                    has_v6_signed = true;
                }
            }
        } else if is_w3d_name(name) {
            has_w2d_or_w3d = true;
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if stream::looks_like_w3d_prefix(&head) {
                    has_v6_signed = true;
                }
            }
        }
    }

    let is_opc = has_opc_content_types || has_opc_rels;
    if has_dwfx_signed
        || (is_opc && (has_dwfx_manifest || has_dwfx_doc_seq || has_dwf_subtree))
        || (is_opc && has_w2d_or_w3d && !has_foreign_format_marker)
        || (has_dwfx_manifest && has_xps_member)
    {
        return Ok(Some(DwfDialect::Dwfx));
    }

    if has_v6_signed || has_v6_section || (has_w2d_or_w3d && !has_foreign_format_marker) {
        return Ok(Some(DwfDialect::V6));
    }

    Ok(None)
}
