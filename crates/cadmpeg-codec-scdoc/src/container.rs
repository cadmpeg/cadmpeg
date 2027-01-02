// SPDX-License-Identifier: Apache-2.0
//! `SpaceClaim` / Discovery OPC ZIP detection, opening, member classification,
//! and bounded entry reading.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, EntryRecord, PackageEvidence, ZipCompression};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::ScdocDialect;
use crate::loss::ScdocLossCode;
use crate::xml;

pub(crate) const DOCUMENT_MEMBER: &str = "SpaceClaim/document.xml";
pub(crate) const APP_PROPS_MEMBER: &str = "docProps/app.xml";
pub(crate) const CONTENT_TYPES_MEMBER: &str = "[Content_Types].xml";
pub(crate) const VERSIONS_MEMBER: &str = "SpaceClaim/versions.xml";
pub(crate) const PACKAGE_SCHEMA_MEMBER: &str = "SpaceClaim/Schemas/package.xsd";
pub(crate) const DISCOVERY_CORE_MEMBER: &str = "SpaceClaim/Discovery/discoverycore.xml";
pub(crate) const FACETS_MEMBER: &str = "SpaceClaim/Graphics/facets.bin";
pub(crate) const THUMBNAIL_MEMBER: &str = "docProps/thumbnail.png";

// resource-cap: MAX_METADATA_XML_BYTES = 2
pub(crate) const MAX_METADATA_XML_BYTES: u64 = 1024 * 1024;

// resource-cap: MAX_DOCUMENT_XML_BYTES = 2
pub(crate) const MAX_DOCUMENT_XML_BYTES: u64 = 64 * 1024 * 1024;

// resource-cap: MAX_DOCUMENT_PROBE_BYTES = 1
const MAX_DOCUMENT_PROBE_BYTES: usize = 64 * 1024;

pub(crate) struct OpenedArchive<'a> {
    pub(crate) snapshot: ArchiveSnapshot<'a>,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn is_document_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DOCUMENT_MEMBER)
}

pub(crate) fn is_discovery_member(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("spaceclaim/discovery/") && !name.ends_with('/')
}

pub(crate) fn has_extension(name: &str, ext: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(ext))
}

pub(crate) fn is_geometry_sab(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("spaceclaim/geometry/") && has_extension(name, "sab")
}

pub(crate) fn is_geometry_xb(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("spaceclaim/geometry/") && has_extension(name, "x_b")
}

pub(crate) fn is_core_properties_member(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("package/services/metadata/core-properties/") && has_extension(name, "psmdcp")
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let evidence = PackageEvidence::read(
        ctx,
        prefix.window(),
        is_document_name,
        xml::looks_like_document_prefix,
    )?;
    Ok(match evidence {
        PackageEvidence::Signed => Confidence::High,
        PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
        PackageEvidence::Zip => Confidence::Low,
        PackageEvidence::None => Confidence::No,
    })
}

pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if !ArchiveSnapshot::starts_with_member(bytes) && !ArchiveSnapshot::has_footer(bytes) {
        return Ok(Confidence::No);
    }
    let snapshot = match ArchiveSnapshot::new(ctx, root) {
        Ok(snapshot) => snapshot,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(_) => return Ok(Confidence::No),
    };
    let Some(entry) = find_member(&snapshot, DOCUMENT_MEMBER) else {
        return Ok(Confidence::No);
    };
    match probe_document_signed(ctx, root, entry) {
        Ok(true) => Ok(Confidence::High),
        Ok(false) => Ok(Confidence::No),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(_) => Ok(Confidence::No),
    }
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedArchive<'a>, CodecError> {
    let bytes = root.window();
    if !ArchiveSnapshot::starts_with_member(bytes) && !ArchiveSnapshot::has_footer(bytes) {
        return Err(CodecError::WrongFormat(
            "input is not a SpaceClaim/Discovery OPC ZIP archive".into(),
        ));
    }
    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat(
            "input is not a readable SpaceClaim/Discovery OPC ZIP archive".into(),
        ),
    })?;
    if find_member(&snapshot, DOCUMENT_MEMBER).is_none() {
        return Err(CodecError::WrongFormat(
            "OPC archive does not contain `SpaceClaim/document.xml`".into(),
        ));
    }
    let mut losses = Vec::new();
    if let Some(reason) = snapshot.recovery_reason() {
        losses.push(
            ScdocLossCode::ContainerNoncanonical.note(format!("ZIP directory recovered: {reason}")),
        );
    }
    Ok(OpenedArchive { snapshot, losses })
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = open(ctx, root)?;
    let snapshot = &opened.snapshot;

    let mut has_discovery = false;
    let mut has_parasolid = false;
    let mut has_acis = false;
    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        if is_discovery_member(&entry.name) {
            has_discovery = true;
        } else if is_geometry_xb(&entry.name) {
            has_parasolid = true;
        } else if is_geometry_sab(&entry.name) {
            has_acis = true;
        }
    }

    let app_props = read_xml_optional(
        ctx,
        snapshot,
        APP_PROPS_MEMBER,
        MAX_METADATA_XML_BYTES,
        xml::parse_app_properties,
        &mut opened.losses,
    )?;
    let application = app_props.as_ref().and_then(|p| p.application.as_deref());
    let dialect = ScdocDialect::classify(has_discovery, application, has_parasolid, has_acis);

    let mut declared = Vec::new();
    if let Some(app) = &app_props {
        if let Some(name) = &app.application {
            declared.push((cadmpeg_core::nonblank_const!("application"), name.clone()));
        }
        if let Some(version) = &app.app_version {
            declared.push((
                cadmpeg_core::nonblank_const!("app_version"),
                version.clone(),
            ));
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

pub(crate) fn entry_role(name: &str) -> ContainerRole {
    if name.ends_with('/') {
        return ContainerRole::Directory;
    }
    if is_document_name(name) {
        return ContainerRole::Document;
    }
    if is_geometry_sab(name) {
        return ContainerRole::AcisBinary;
    }
    if is_geometry_xb(name) {
        return ContainerRole::ParasolidStream;
    }
    let lower = name.to_ascii_lowercase();
    if lower == "[content_types].xml" || lower == "_rels/.rels" || has_extension(name, "rels") {
        return ContainerRole::Manifest;
    }
    if lower == "docprops/app.xml" || is_core_properties_member(name) {
        return ContainerRole::Properties;
    }
    if lower == "docprops/thumbnail.png"
        || (lower.starts_with("docprops/")
            && (has_extension(name, "png") || has_extension(name, "jpg")))
    {
        return ContainerRole::PreviewImage;
    }
    if lower == "spaceclaim/graphics/facets.bin" {
        return ContainerRole::ModelData;
    }
    if lower.starts_with("spaceclaim/discovery/") {
        return ContainerRole::Auxiliary;
    }
    if has_extension(name, "xml") || has_extension(name, "xsd") {
        return ContainerRole::Metadata;
    }
    ContainerRole::Other
}

pub(crate) fn find_member<'a>(
    snapshot: &'a ArchiveSnapshot<'_>,
    target: &str,
) -> Option<&'a EntryRecord> {
    if let Some(entry) = snapshot.entry(target) {
        return Some(entry);
    }
    snapshot
        .entries()
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(target))
}

pub(crate) fn read_member_bytes<'ctx>(
    ctx: &DecodeContext<'ctx>,
    snapshot: &ArchiveSnapshot<'ctx>,
    entry: &EntryRecord,
    max_bytes: u64,
) -> Result<Option<View<'ctx>>, CodecError> {
    if entry.encrypted
        || entry.uncompressed_size > max_bytes
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        return Ok(None);
    }
    match snapshot.open(ctx, &entry.name) {
        Ok(view) => Ok(Some(view)),
        Err(
            error @ (CodecError::ResourceLimit(cadmpeg_core::decode::ResourceLimit {
                scope: cadmpeg_core::decode::LimitScope::Session,
                ..
            })
            | CodecError::Io(_)),
        ) => Err(error),
        Err(_) => Ok(None),
    }
}

pub(crate) fn probe_member_head(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    entry: &EntryRecord,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, CodecError> {
    if entry.encrypted {
        return Ok(None);
    }
    let Some(stored) = entry.evidence(root) else {
        return Ok(None);
    };
    match entry.compression {
        ZipCompression::Stored => {
            let slice = stored.window();
            let end = slice.len().min(max_bytes);
            Ok(slice.get(..end).map(<[u8]>::to_vec))
        }
        ZipCompression::Deflate => ctx.inflate_probe(stored, max_bytes, false),
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Ok(None),
    }
}

pub(crate) fn read_xml_optional<T>(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    target: &str,
    max_bytes: u64,
    parser: impl FnOnce(&DecodeContext<'_>, &[u8]) -> Result<T, CodecError>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<T>, CodecError> {
    let Some(entry) = find_member(snapshot, target) else {
        return Ok(None);
    };
    let view_outcome = ctx.run_part(|| {
        read_member_bytes(ctx, snapshot, entry, max_bytes)
            .and_then(|opt| opt.ok_or_else(|| CodecError::malformed("member unreadable")))
    })?;
    let view = match view_outcome {
        Ok(view) => view,
        Err(error) => {
            losses.push(ScdocLossCode::MetadataUnreadable.note(format!(
                "`{}` exceeds admission bounds, is encrypted, or uses an unsupported method: {error}",
                entry.name
            )));
            return Ok(None);
        }
    };
    match ctx.run_part(|| parser(ctx, view.window()))? {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            losses.push(
                ScdocLossCode::MetadataUnreadable
                    .note(format!("`{}` could not be parsed: {error}", entry.name)),
            );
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

fn probe_document_signed(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    entry: &EntryRecord,
) -> Result<bool, CodecError> {
    let Some(head) = probe_member_head(ctx, root, entry, MAX_DOCUMENT_PROBE_BYTES)? else {
        return Ok(false);
    };
    Ok(xml::looks_like_document_prefix(&head))
}
