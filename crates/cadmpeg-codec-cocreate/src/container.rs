// SPDX-License-Identifier: Apache-2.0
//! Detection, transport unpacking (plain, GZIP, Unix `compress` LZW, ZIP),
//! member classification, and container summary for PTC Creo Elements/Direct
//! (`CoCreate` / `OneSpace Designer`) `.pkg`, `.bdl`, `.sdpc`, and `.sdac` files.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::{compression, ArchiveSnapshot, EntryRecord, ZipCompression};
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::CoCreateDialect;
use crate::loss::CoCreateLossCode;
use crate::lzw;
use crate::stream::{self, MemberKind, ParsedStream};

const ZIP_LOCAL_SIG: &[u8; 4] = b"PK\x03\x04";
const ZIP_LOCAL_HEADER_LEN: usize = 30;
const ZIP_FLAG_ENCRYPTED: u16 = 0x0001;
const ZIP_FLAG_DESCRIPTOR: u16 = 0x0008;

// resource-cap: MAX_PROBE_BYTES = 1
pub(crate) const MAX_PROBE_BYTES: usize = 16 * 1024;

// resource-cap: MAX_PREFIX_LOCAL_MEMBERS = 4
const MAX_PREFIX_LOCAL_MEMBERS: usize = 64;

// resource-cap: MAX_ZIP_PROBES = 4
pub(crate) const MAX_ZIP_PROBES: usize = 64;

// resource-cap: MAX_STREAM_WORK_UNITS = 4
pub(crate) const MAX_STREAM_WORK_UNITS: usize = 65_536;

// resource-cap: MAX_MEMBER_EXPAND_BYTES = 2
pub(crate) const MAX_MEMBER_EXPAND_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportKind {
    Plain,
    Gzip,
    CompressLzw,
    Zip,
}

impl TransportKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Gzip => "gzip",
            Self::CompressLzw => "compress-lzw",
            Self::Zip => "zip",
        }
    }
}

pub(crate) enum OpenedSource<'a> {
    Stream {
        transport: TransportKind,
        parsed: Box<ParsedStream>,
        raw_size: u64,
        expanded_size: u64,
    },
    Archive {
        dialect: CoCreateDialect,
        snapshot: ArchiveSnapshot<'a>,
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

fn basename_lower(name: &str) -> String {
    let normalized = normalize_path(name);
    normalized
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub(crate) fn is_sdpc_name(name: &str) -> bool {
    has_extension(name, "sdpc")
}

pub(crate) fn is_sdac_name(name: &str) -> bool {
    has_extension(name, "sdac")
}

pub(crate) fn is_pkg_name(name: &str) -> bool {
    has_extension(name, "pkg")
}

pub(crate) fn is_bdl_name(name: &str) -> bool {
    has_extension(name, "bdl")
}

pub(crate) fn is_drawing_name(name: &str) -> bool {
    has_extension(name, "mi") || has_extension(name, "ann")
}

pub(crate) fn is_contents_manifest_name(name: &str) -> bool {
    let base = basename_lower(name);
    matches!(
        base.as_str(),
        "contents" | "sd_contents" | "pkg_info" | "bundle_info" | "contents.txt"
    )
}

pub(crate) fn is_exclusive_cocreate_member_name(name: &str) -> bool {
    is_sdpc_name(name) || is_sdac_name(name)
}

pub(crate) fn is_probeable_member_name(name: &str) -> bool {
    is_sdpc_name(name)
        || is_sdac_name(name)
        || is_pkg_name(name)
        || is_bdl_name(name)
        || is_contents_manifest_name(name)
}

pub(crate) fn is_thumbnail_name(name: &str) -> bool {
    let is_img = has_extension(name, "png")
        || has_extension(name, "jpg")
        || has_extension(name, "jpeg")
        || has_extension(name, "bmp")
        || has_extension(name, "tif")
        || has_extension(name, "tiff");
    if !is_img {
        return false;
    }
    let lower = normalize_path(name).to_ascii_lowercase();
    lower.contains("thumb") || lower.contains("preview") || lower.contains("icon")
}

fn is_foreign_zip_marker(name: &str) -> bool {
    let normalized = normalize_path(name);
    let lower = normalized.to_ascii_lowercase();
    has_extension(&normalized, "3dxml")
        || has_extension(&normalized, "3drep")
        || has_extension(&normalized, "pvs")
        || has_extension(&normalized, "ol")
        || has_extension(&normalized, "w2d")
        || has_extension(&normalized, "w3d")
        || has_extension(&normalized, "smbh")
        || has_extension(&normalized, "stp")
        || has_extension(&normalized, "step")
        || has_extension(&normalized, "stpx")
        || has_extension(&normalized, "ifc")
        || lower == "spaceclaim/document.xml"
        || lower == "document.xml"
        || lower == "guidocument.xml"
        || lower == "manifest.xml"
        || lower == "[content_types].xml"
        || lower == "_rels/.rels"
        || lower == "workspace"
        || lower.starts_with("com.autodesk.dwf.")
        || lower.starts_with("dwf/")
        || lower.starts_with("fusionassetname")
}

/// Checks whether a ZIP member list proves a Creo Elements/Direct (`CoCreate`)
/// package without colliding with foreign CAD ZIP archives or generic `.pkg` ZIPs.
pub(crate) fn is_package(members: &[&str]) -> bool {
    let mut has_exclusive_sd = false;
    let mut has_pkg_or_bdl = false;
    let mut has_sd_manifest = false;

    for &name in members {
        if is_foreign_zip_marker(name) {
            return false;
        }
        if is_exclusive_cocreate_member_name(name) {
            has_exclusive_sd = true;
        } else if is_pkg_name(name) || is_bdl_name(name) {
            has_pkg_or_bdl = true;
        }
        let base = basename_lower(name);
        if matches!(base.as_str(), "sd_contents" | "pkg_info" | "bundle_info") {
            has_sd_manifest = true;
        }
    }

    has_exclusive_sd || (has_pkg_or_bdl && has_sd_manifest)
}

/// Checks whether a single ZIP member's name and leading bytes prove `CoCreate`.
pub(crate) fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
    if !is_probeable_member_name(name) {
        return false;
    }
    let Some(bytes) = start else {
        return false;
    };
    probe_stream_bytes(bytes).is_some()
}

/// Probes plain, GZIP, or Unix `compress` LZW bytes for a `CoCreate` stream header.
pub(crate) fn probe_stream_bytes(bytes: &[u8]) -> Option<(TransportKind, stream::SignatureMatch)> {
    if compression::is_gzip(bytes) {
        let head = compression::gzip_start(bytes);
        let sig = stream::probe_header_signature(&head)?;
        return Some((TransportKind::Gzip, sig));
    }
    if lzw::is_compress_lzw(bytes) {
        let head = lzw::lzw_probe(bytes, MAX_PROBE_BYTES)?;
        let sig = stream::probe_header_signature(&head)?;
        return Some((TransportKind::CompressLzw, sig));
    }
    let sig = stream::probe_header_signature(bytes)?;
    Some((TransportKind::Plain, sig))
}

/// Prefix content detection.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if probe_stream_bytes(bytes).is_some() {
        return Ok(Confidence::High);
    }

    if ArchiveSnapshot::starts_with_member(bytes) {
        return detect_zip_prefix(ctx, bytes);
    }

    if ArchiveSnapshot::footer_lists(ctx, bytes, is_exclusive_cocreate_member_name)? {
        return Ok(Confidence::Medium);
    }

    Ok(Confidence::No)
}

/// Whole-input detection for plain, GZIP, Unix `compress`, and ZIP `CoCreate` containers.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if probe_stream_bytes(bytes).is_some() {
        return Ok(Confidence::High);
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

/// Opens a plain, GZIP, Unix `compress`, or ZIP `CoCreate` container.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    let raw_size = u64_from_index(bytes.len());

    if compression::is_gzip(bytes) {
        let head = compression::gzip_start(bytes);
        if stream::probe_header_signature(&head).is_none() {
            return Err(CodecError::WrongFormat(
                "GZIP stream does not contain a Creo Elements/Direct (CoCreate) header".into(),
            ));
        }
        let inflated = compression::inflate_gzip(ctx, root)?;
        let work = WorkBudget::new(MAX_STREAM_WORK_UNITS);
        let parsed = stream::parse_stream(inflated.window(), &work)?;
        let mut losses = Vec::new();
        stream::push_noncanonical_losses(&parsed.noncanonical_notes, &mut losses);
        return Ok(OpenedContainer {
            source: OpenedSource::Stream {
                transport: TransportKind::Gzip,
                parsed: Box::new(parsed),
                raw_size,
                expanded_size: u64_from_index(inflated.window().len()),
            },
            losses,
        });
    }

    if lzw::is_compress_lzw(bytes) {
        let Some(head) = lzw::lzw_probe(bytes, MAX_PROBE_BYTES) else {
            return Err(CodecError::WrongFormat(
                "Unix compress stream does not decode to a Creo Elements/Direct (CoCreate) header"
                    .into(),
            ));
        };
        if stream::probe_header_signature(&head).is_none() {
            return Err(CodecError::WrongFormat(
                "Unix compress stream does not contain a Creo Elements/Direct (CoCreate) header"
                    .into(),
            ));
        }
        let inflated = lzw::inflate_lzw(ctx, root)?;
        let work = WorkBudget::new(MAX_STREAM_WORK_UNITS);
        let parsed = stream::parse_stream(inflated.window(), &work)?;
        let mut losses = Vec::new();
        stream::push_noncanonical_losses(&parsed.noncanonical_notes, &mut losses);
        return Ok(OpenedContainer {
            source: OpenedSource::Stream {
                transport: TransportKind::CompressLzw,
                parsed: Box::new(parsed),
                raw_size,
                expanded_size: u64_from_index(inflated.window().len()),
            },
            losses,
        });
    }

    if ArchiveSnapshot::is_archive(bytes, |_| false) {
        let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            _ => CodecError::WrongFormat(
                "input is not a readable Creo Elements/Direct (CoCreate) ZIP archive".into(),
            ),
        })?;
        let Some(dialect) = classify_zip_archive(ctx, root, &snapshot)? else {
            return Err(CodecError::WrongFormat(
                "ZIP archive does not contain verified Creo Elements/Direct (CoCreate) members"
                    .into(),
            ));
        };
        let mut losses = Vec::new();
        if let Some(note) = snapshot.recovery_note() {
            losses.push(CoCreateLossCode::ContainerNoncanonical.note(note));
        }
        return Ok(OpenedContainer {
            source: OpenedSource::Archive { dialect, snapshot },
            losses,
        });
    }

    let work = WorkBudget::new(MAX_STREAM_WORK_UNITS);
    let parsed = stream::parse_stream(bytes, &work)?;
    let mut losses = Vec::new();
    stream::push_noncanonical_losses(&parsed.noncanonical_notes, &mut losses);
    Ok(OpenedContainer {
        source: OpenedSource::Stream {
            transport: TransportKind::Plain,
            parsed: Box::new(parsed),
            raw_size,
            expanded_size: raw_size,
        },
        losses,
    })
}

/// Builds a [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    match &opened.source {
        OpenedSource::Stream {
            transport,
            parsed,
            expanded_size,
            ..
        } => {
            let mut declared = vec![(
                cadmpeg_core::nonblank_const!("transport"),
                transport.label().to_owned(),
            )];
            if let Some(version) = &parsed.metadata.version {
                declared.push((cadmpeg_core::nonblank_const!("version"), version.clone()));
            }
            if let Some(release) = &parsed.metadata.release {
                declared.push((cadmpeg_core::nonblank_const!("release"), release.clone()));
            }
            if let Some(units) = &parsed.metadata.units {
                declared.push((cadmpeg_core::nonblank_const!("units"), units.clone()));
            }
            if !parsed.members.is_empty() {
                declared.push((
                    cadmpeg_core::nonblank_const!("member_count"),
                    parsed.members.len().to_string(),
                ));
            }

            let mut entries = Vec::new();
            let stream_name = format!("stream.{}", parsed.dialect.label());
            let mut root_attrs = BTreeMap::new();
            root_attrs.insert(
                "cocreate.signature".to_owned(),
                parsed.signature.kind.label().to_owned(),
            );
            root_attrs.insert(
                "cocreate.transport".to_owned(),
                transport.label().to_owned(),
            );
            entries.push(ContainerEntry {
                name: stream_name,
                role: ContainerRole::ModelData,
                storage: EntryStorage::Verbatim {
                    label: VerbatimLabel::None,
                    size: VerbatimSize::Exact(*expanded_size),
                },
                attributes: root_attrs,
            });

            for member in &parsed.members {
                let mut attrs = BTreeMap::new();
                attrs.insert(
                    "cocreate.member_type".to_owned(),
                    member.kind.label().to_owned(),
                );
                if let Some(parent) = &member.parent {
                    attrs.insert("cocreate.parent".to_owned(), parent.clone());
                }
                if member.has_transform {
                    attrs.insert("cocreate.has_transform".to_owned(), "true".to_owned());
                }
                let size = member
                    .actual_size
                    .or(member.declared_size)
                    .map_or(VerbatimSize::Unreported, VerbatimSize::Exact);
                entries.push(ContainerEntry {
                    name: member.name.clone(),
                    role: stream_member_role(&member.kind),
                    storage: EntryStorage::Verbatim {
                        label: VerbatimLabel::None,
                        size,
                    },
                    attributes: attrs,
                });
            }

            Ok(ContainerSummary::new(
                parsed.dialect.layers(declared),
                ContainerKind::Stream,
                entries,
                opened.losses,
                Vec::new(),
            ))
        }
        OpenedSource::Archive { dialect, snapshot } => {
            let mut declared = vec![(
                cadmpeg_core::nonblank_const!("transport"),
                TransportKind::Zip.label().to_owned(),
            )];
            let file_count = snapshot
                .entries()
                .iter()
                .filter(|entry| !entry.is_folder())
                .count();
            declared.push((
                cadmpeg_core::nonblank_const!("member_count"),
                file_count.to_string(),
            ));
            let entries = snapshot.container_entries(zip_entry_role);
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

fn stream_member_role(kind: &MemberKind) -> ContainerRole {
    match kind {
        MemberKind::Part
        | MemberKind::Assembly
        | MemberKind::Package
        | MemberKind::Bundle
        | MemberKind::Brep => ContainerRole::ModelData,
        MemberKind::Drawing => ContainerRole::Document,
        MemberKind::Preview => ContainerRole::PreviewImage,
        MemberKind::Metadata => ContainerRole::Metadata,
        MemberKind::Feature | MemberKind::Relation | MemberKind::Other => ContainerRole::Other,
    }
}

/// Maps a `CoCreate` ZIP archive member path to its [`ContainerRole`].
pub(crate) fn zip_entry_role(name: &str) -> ContainerRole {
    let normalized = normalize_path(name);
    if name.ends_with('/') || normalized.ends_with('/') {
        return ContainerRole::Directory;
    }
    if is_contents_manifest_name(&normalized) {
        return ContainerRole::Manifest;
    }
    if is_sdpc_name(&normalized)
        || is_sdac_name(&normalized)
        || is_pkg_name(&normalized)
        || is_bdl_name(&normalized)
    {
        return ContainerRole::ModelData;
    }
    if is_drawing_name(&normalized) {
        return ContainerRole::Document;
    }
    if is_thumbnail_name(&normalized) {
        return ContainerRole::PreviewImage;
    }
    if has_extension(&normalized, "png")
        || has_extension(&normalized, "jpg")
        || has_extension(&normalized, "jpeg")
        || has_extension(&normalized, "bmp")
    {
        return ContainerRole::Image;
    }
    if has_extension(&normalized, "txt") || has_extension(&normalized, "xml") {
        return ContainerRole::Metadata;
    }
    ContainerRole::Other
}

/// Reads bounded leading uncompressed bytes from a ZIP member for probing.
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

/// Expands a bounded ZIP member (including optional nested GZIP or Unix
/// `compress` LZW unwrapping) and parses it as a `CoCreate` stream.
pub(crate) fn read_zip_stream_member(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    entry: &EntryRecord,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(TransportKind, ParsedStream)>, CodecError> {
    if entry.encrypted
        || entry.uncompressed_size > MAX_MEMBER_EXPAND_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        losses.push(CoCreateLossCode::MemberUnreadable.note(format!(
            "archive member `{}` exceeds admission bounds or uses an unsupported method",
            entry.name
        )));
        return Ok(None);
    }
    let view = match snapshot.open(ctx, &entry.name) {
        Ok(view) => view,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(CoCreateLossCode::MemberUnreadable.note(format!(
                "archive member `{}` could not be expanded: {error}",
                entry.name
            )));
            return Ok(None);
        }
    };

    let (transport, stream_view) = if compression::is_gzip(view.window()) {
        match compression::inflate_gzip(ctx, view) {
            Ok(inflated) => (TransportKind::Gzip, inflated),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(error) => {
                losses.push(CoCreateLossCode::MemberUnreadable.note(format!(
                    "GZIP member `{}` could not be inflated: {error}",
                    entry.name
                )));
                return Ok(None);
            }
        }
    } else if lzw::is_compress_lzw(view.window()) {
        match lzw::inflate_lzw(ctx, view) {
            Ok(inflated) => (TransportKind::CompressLzw, inflated),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(error) => {
                losses.push(CoCreateLossCode::MemberUnreadable.note(format!(
                    "Unix compress member `{}` could not be inflated: {error}",
                    entry.name
                )));
                return Ok(None);
            }
        }
    } else {
        (TransportKind::Plain, view)
    };

    let work = WorkBudget::new(MAX_STREAM_WORK_UNITS);
    match stream::parse_stream(stream_view.window(), &work) {
        Ok(parsed) => {
            stream::push_noncanonical_losses(&parsed.noncanonical_notes, losses);
            Ok(Some((transport, parsed)))
        }
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(error) => {
            let code = if is_contents_manifest_name(&entry.name) {
                CoCreateLossCode::HeaderUnreadable
            } else {
                CoCreateLossCode::MemberUnreadable
            };
            losses.push(code.note(format!(
                "member `{}` does not parse as a CoCreate header stream: {error}",
                entry.name
            )));
            Ok(None)
        }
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

fn detect_zip_prefix(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Confidence, CodecError> {
    let mut rest = bytes;
    let mut saw_exclusive_name = false;
    let mut saw_foreign_marker = false;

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
        if is_foreign_zip_marker(&name) {
            saw_foreign_marker = true;
        }
        if is_exclusive_cocreate_member_name(&name) {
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

        if !encrypted && !saw_foreign_marker && is_probeable_member_name(&name) {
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

    if saw_exclusive_name && !saw_foreign_marker {
        return Ok(Confidence::Medium);
    }
    Ok(Confidence::Low)
}

fn classify_zip_archive(
    ctx: &DecodeContext<'_>,
    archive_view: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
) -> Result<Option<CoCreateDialect>, CodecError> {
    let mut verified_count: usize = 0;
    let mut probed: usize = 0;
    let mut has_bdl_hint = false;
    let mut has_sdac_verified = false;
    let mut has_sdpc_verified = false;
    let mut has_drawing_member = false;
    let mut content_member_count: usize = 0;
    let mut first_verified_dialect: Option<CoCreateDialect> = None;

    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        if is_foreign_zip_marker(&entry.name) {
            return Ok(None);
        }
        if is_drawing_name(&entry.name) {
            has_drawing_member = true;
        }
        if is_sdpc_name(&entry.name)
            || is_sdac_name(&entry.name)
            || is_pkg_name(&entry.name)
            || is_bdl_name(&entry.name)
        {
            content_member_count = content_member_count
                .checked_add(1)
                .unwrap_or(content_member_count);
        }
        if is_bdl_name(&entry.name) || basename_lower(&entry.name) == "bundle_info" {
            has_bdl_hint = true;
        }

        if is_probeable_member_name(&entry.name) && probed < MAX_ZIP_PROBES {
            probed = probed.checked_add(1).unwrap_or(probed);
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if let Some((_, sig)) = probe_stream_bytes(&head) {
                    verified_count = verified_count.checked_add(1).unwrap_or(verified_count);
                    if sig.dialect_hint == Some(CoCreateDialect::Bdl) {
                        has_bdl_hint = true;
                    }
                    if is_sdac_name(&entry.name) || sig.dialect_hint == Some(CoCreateDialect::Sdac)
                    {
                        has_sdac_verified = true;
                    }
                    if is_sdpc_name(&entry.name) || sig.dialect_hint == Some(CoCreateDialect::Sdpc)
                    {
                        has_sdpc_verified = true;
                    }
                    if first_verified_dialect.is_none() {
                        first_verified_dialect = sig.dialect_hint;
                    }
                }
            }
        }
    }

    if verified_count == 0 {
        return Ok(None);
    }

    if has_bdl_hint || content_member_count > 1 || (content_member_count >= 1 && has_drawing_member)
    {
        return Ok(Some(CoCreateDialect::Bdl));
    }
    if has_sdac_verified {
        return Ok(Some(CoCreateDialect::Sdac));
    }
    if has_sdpc_verified {
        return Ok(Some(CoCreateDialect::Sdpc));
    }
    Ok(Some(first_verified_dialect.unwrap_or(CoCreateDialect::Pkg)))
}
