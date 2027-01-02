// SPDX-License-Identifier: Apache-2.0
//! `3DXML` / `3DEXPERIENCE` `.3dxc` ZIP archive and standalone `XML`
//! detection, opening, payload sniffing, and container summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, EntryRecord, PackageEvidence, ZipCompression};
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::ThreeDxmlDialect;
use crate::loss::ThreeDxmlLossCode;
use crate::xml::{self, ManifestInfo, ModelInventory};

pub(crate) const MANIFEST_MEMBER: &str = "Manifest.xml";
const THREEDXC_MANIFEST_NAMES: &[&str] = &["3dxc.xml", "3DXCManifest.xml"];
const STANDALONE_DOCUMENT_NAME: &str = "document.3dxml";

// resource-cap: MAX_MANIFEST_BYTES = 2
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

// resource-cap: MAX_ROOT_XML_BYTES = 2
pub(crate) const MAX_ROOT_XML_BYTES: u64 = 32 * 1024 * 1024;

// resource-cap: MAX_REP_XML_BYTES = 2
pub(crate) const MAX_REP_XML_BYTES: u64 = 32 * 1024 * 1024;

// resource-cap: MAX_AUX_XML_BYTES = 2
pub(crate) const MAX_AUX_XML_BYTES: u64 = 8 * 1024 * 1024;

// resource-cap: MAX_MANIFEST_PROBE_BYTES = 1
const MAX_MANIFEST_PROBE_BYTES: usize = 64 * 1024;

// resource-cap: MAX_PAYLOAD_PROBE_BYTES = 1
const MAX_PAYLOAD_PROBE_BYTES: usize = 1024;

pub(crate) enum OpenedSource<'a> {
    Archive {
        snapshot: ArchiveSnapshot<'a>,
        manifest_member: String,
        manifest: Option<Box<ManifestInfo>>,
    },
    StandaloneXml {
        view: View<'a>,
    },
}

pub(crate) struct OpenedContainer<'a> {
    pub(crate) source: OpenedSource<'a>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RepPayloadKind {
    XmlTessellated,
    XmlTechrep,
    BinaryCgr,
    BinaryCatiaV5V6,
    BinaryUvr,
    BinaryOpaque,
}

pub(crate) fn is_manifest_name(name: &str) -> bool {
    !name.contains('/') && name.eq_ignore_ascii_case(MANIFEST_MEMBER)
}

pub(crate) fn is_3dxc_manifest_name(name: &str) -> bool {
    if name.contains('/') {
        return false;
    }
    if THREEDXC_MANIFEST_NAMES
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
    {
        return true;
    }
    name.as_bytes()
        .last_chunk::<9>()
        .is_some_and(|tail| tail.eq_ignore_ascii_case(b".3dxc.xml"))
}

pub(crate) fn is_package_manifest_name(name: &str) -> bool {
    is_manifest_name(name) || is_3dxc_manifest_name(name)
}

/// Checks whether a ZIP member-name list proves a `3DXML` or `3DEXPERIENCE`
/// `.3dxc` package without colliding with `DWF`/`DWFx`, `PVZ`, `SCDOC`,
/// `F3D`, `FCStd`, or generic ZIP archives.
pub(crate) fn is_package(members: &[&str]) -> bool {
    let mut has_root_manifest = false;
    let mut has_3dxml_member = false;
    let mut has_rival_marker = false;

    for &name in members {
        if is_3dxc_manifest_name(name) || has_extension(name, "3dxc") {
            return true;
        }
        if is_manifest_name(name) {
            has_root_manifest = true;
        }
        if is_3dxml_family_member(name) {
            has_3dxml_member = true;
        }
        if is_rival_package_member(name) {
            has_rival_marker = true;
        }
    }

    has_root_manifest && (has_3dxml_member || !has_rival_marker)
}

/// Checks whether a single ZIP member's name and expanded leading bytes prove
/// a `3DXML` or `3DEXPERIENCE` `.3dxc` package.
pub(crate) fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
    let Some(bytes) = start else {
        return false;
    };
    if is_manifest_name(name) {
        return xml::looks_like_manifest_prefix(bytes);
    }
    if is_3dxc_manifest_name(name) {
        return xml::looks_like_3dxc_manifest_prefix(bytes);
    }
    if has_extension(name, "3dxc") {
        return xml::looks_like_3dxc_manifest_prefix(bytes)
            || xml::detect_standalone_xml(bytes) != Confidence::No;
    }
    if has_extension(name, "3dxml") {
        return xml::detect_standalone_xml(bytes) != Confidence::No;
    }
    false
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let evidence = PackageEvidence::read(
        ctx,
        prefix.window(),
        is_package_manifest_name,
        looks_like_package_manifest_prefix,
    )?;
    if evidence != PackageEvidence::None {
        return Ok(evidence.confidence());
    }
    Ok(xml::detect_standalone_xml(prefix.window()))
}

pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if ArchiveSnapshot::is_archive(bytes, |_| false) {
        let snapshot = match ArchiveSnapshot::new(ctx, root) {
            Ok(snapshot) => snapshot,
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(_) => return Ok(Confidence::No),
        };
        let Some(entry) = find_manifest_entry(&snapshot) else {
            return Ok(Confidence::No);
        };
        return match probe_manifest_signed(ctx, root, entry) {
            Ok(true) => Ok(Confidence::High),
            Ok(false) => Ok(Confidence::No),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
            Err(_) => Ok(Confidence::No),
        };
    }

    match xml::detect_standalone_xml(bytes) {
        Confidence::High => Ok(Confidence::High),
        Confidence::Medium => match xml::parse_model_xml(ctx, bytes) {
            Ok(_) => Ok(Confidence::High),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
            Err(_) => Ok(Confidence::No),
        },
        Confidence::Low | Confidence::No => Ok(Confidence::No),
    }
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    if !ArchiveSnapshot::is_archive(bytes, |_| false) {
        if xml::detect_standalone_xml(bytes) != Confidence::No {
            return Ok(OpenedContainer {
                source: OpenedSource::StandaloneXml { view: root },
                losses: Vec::new(),
                given_up: Vec::new(),
            });
        }
        return Err(CodecError::WrongFormat(
            "input is neither a 3DXML/3DXC ZIP archive nor a standalone Model_3dxml document"
                .into(),
        ));
    }

    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat("input is not a readable 3DXML/3DXC ZIP archive".into()),
    })?;
    let Some(manifest_entry) = find_manifest_entry(&snapshot) else {
        return Err(CodecError::WrongFormat(
            "3DXML/3DXC archive does not contain a `Manifest.xml` or `.3dxc` manifest member"
                .into(),
        ));
    };
    let manifest_name = manifest_entry.name.clone();

    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    if let Some(note) = snapshot.recovery_note() {
        losses.push(ThreeDxmlLossCode::ContainerNoncanonical.note(note));
    }

    let manifest = read_manifest(
        ctx,
        root,
        &snapshot,
        &manifest_name,
        &mut losses,
        &mut given_up,
    )?;

    Ok(OpenedContainer {
        source: OpenedSource::Archive {
            snapshot,
            manifest_member: manifest_name,
            manifest,
        },
        losses,
        given_up,
    })
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = open(ctx, root)?;
    match &opened.source {
        OpenedSource::Archive {
            snapshot,
            manifest_member,
            manifest,
        } => {
            let mut declared = Vec::new();
            let root_member = manifest
                .as_deref()
                .and_then(|info| info.root_member.as_deref());
            if let Some(info) = manifest.as_deref() {
                collect_manifest_declared(info, &mut declared);
            }
            let dialect = classify_archive_dialect(snapshot, manifest.as_deref(), None);
            let entries =
                snapshot.container_entries(|name| entry_role(name, manifest_member, root_member));
            Ok(ContainerSummary::new(
                dialect.layers(declared),
                ContainerKind::Zip,
                entries,
                opened.losses,
                Vec::new(),
            ))
        }
        OpenedSource::StandaloneXml { view } => {
            let mut declared = Vec::new();
            let size = u64_from_index(view.window().len());
            let mut parsed_inventory = None;
            if size <= MAX_ROOT_XML_BYTES {
                match xml::parse_model_xml(ctx, view.window()) {
                    Ok(inventory) => {
                        collect_model_declared(&inventory, &mut declared);
                        parsed_inventory = Some(inventory);
                    }
                    Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                        return Err(error);
                    }
                    Err(error) => {
                        opened
                            .losses
                            .push(ThreeDxmlLossCode::RootDocumentUnreadable.note(format!(
                                "standalone `Model_3dxml` document could not be parsed: {error}"
                            )));
                    }
                }
            } else {
                opened.losses.push(
                    ThreeDxmlLossCode::RootDocumentUnreadable
                        .note("standalone `Model_3dxml` document exceeds admission size bound"),
                );
            }
            let dialect = classify_standalone_dialect(parsed_inventory.as_ref());
            Ok(ContainerSummary::new(
                dialect.layers(declared),
                ContainerKind::Flat,
                vec![ContainerEntry {
                    name: STANDALONE_DOCUMENT_NAME.to_owned(),
                    role: ContainerRole::Document,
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
    }
}

pub(crate) fn classify_archive_dialect(
    snapshot: &ArchiveSnapshot<'_>,
    manifest: Option<&ManifestInfo>,
    inventory: Option<&ModelInventory>,
) -> ThreeDxmlDialect {
    let has_3dxc_member = snapshot
        .entries()
        .iter()
        .any(|entry| is_3dxc_manifest_name(&entry.name) || has_extension(&entry.name, "3dxc"));
    if has_3dxc_member
        || manifest.is_some_and(|info| info.is_3dxc_package)
        || inventory.is_some_and(ModelInventory::has_3dxc_markers)
    {
        return ThreeDxmlDialect::ThreeDxc;
    }

    let has_authored_member = snapshot.entries().iter().any(|entry| {
        is_authored_catia_member(&entry.name) || is_authoring_stream_member(&entry.name)
    });
    if has_authored_member
        || manifest.is_some_and(|info| info.has_authoring_flag)
        || inventory.is_some_and(ModelInventory::has_authored_markers)
    {
        return ThreeDxmlDialect::Authored;
    }

    ThreeDxmlDialect::Archive
}

pub(crate) fn classify_standalone_dialect(inventory: Option<&ModelInventory>) -> ThreeDxmlDialect {
    if inventory.is_some_and(ModelInventory::has_3dxc_markers) {
        return ThreeDxmlDialect::ThreeDxc;
    }
    if inventory.is_some_and(ModelInventory::has_authored_markers) {
        return ThreeDxmlDialect::Authored;
    }
    ThreeDxmlDialect::Xml
}

pub(crate) fn collect_manifest_declared(
    info: &ManifestInfo,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    if let Some(root_member) = &info.root_member {
        declared.push((
            cadmpeg_core::nonblank_const!("root_member"),
            root_member.clone(),
        ));
    }
    if let Some(date) = &info.date {
        declared.push((cadmpeg_core::nonblank_const!("manifest_date"), date.clone()));
    }
    if let Some(with_authoring) = &info.with_authoring_data {
        declared.push((
            cadmpeg_core::nonblank_const!("with_authoring_data"),
            with_authoring.clone(),
        ));
    }
    if let Some(package_format) = &info.package_format {
        declared.push((
            cadmpeg_core::nonblank_const!("package_format"),
            package_format.clone(),
        ));
    }
    if let Some(package_version) = &info.package_version {
        declared.push((
            cadmpeg_core::nonblank_const!("package_version"),
            package_version.clone(),
        ));
    }
    if let Some(platform) = &info.platform {
        declared.push((cadmpeg_core::nonblank_const!("platform"), platform.clone()));
    }
}

pub(crate) fn collect_model_declared(
    inventory: &ModelInventory,
    declared: &mut Vec<(NonBlankString, String)>,
) {
    if let Some(version) = &inventory.header.schema_version {
        declared.push((
            cadmpeg_core::nonblank_const!("schema_version"),
            version.clone(),
        ));
    }
    if let Some(generator) = &inventory.header.generator {
        declared.push((
            cadmpeg_core::nonblank_const!("generator"),
            generator.clone(),
        ));
    }
    if let Some(package_format) = &inventory.header.package_format {
        declared.push((
            cadmpeg_core::nonblank_const!("package_format"),
            package_format.clone(),
        ));
    }
    if !inventory.root_sections.is_empty() {
        declared.push((
            cadmpeg_core::nonblank_const!("sections"),
            inventory.root_sections.join(","),
        ));
    }
}

pub(crate) fn resolve_member_name<'a>(
    snapshot: &'a ArchiveSnapshot<'_>,
    target: &str,
) -> Option<&'a EntryRecord> {
    if let Some(entry) = snapshot.entry(target) {
        return Some(entry);
    }
    let normalized = target.trim_start_matches("./");
    if let Some(entry) = snapshot.entry(normalized) {
        return Some(entry);
    }
    snapshot
        .entries()
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(normalized))
}

pub(crate) fn entry_role(
    name: &str,
    manifest_member: &str,
    root_member: Option<&str>,
) -> ContainerRole {
    if name.eq_ignore_ascii_case(manifest_member) || is_manifest_name(name) {
        return ContainerRole::Manifest;
    }
    if root_member.is_some_and(|root| {
        let normalized = root.trim_start_matches("./");
        name == root || name.eq_ignore_ascii_case(normalized)
    }) {
        return ContainerRole::Document;
    }
    if is_3dxc_manifest_name(name) {
        return ContainerRole::Manifest;
    }
    if name.ends_with('/') {
        return ContainerRole::Directory;
    }
    if is_rep_member(name) || is_authored_catia_member(name) || is_authoring_stream_member(name) {
        return ContainerRole::ModelData;
    }
    if has_extension(name, "3dxml") || has_extension(name, "3dxc") {
        return ContainerRole::Auxiliary;
    }
    if is_signature_member(name) {
        return ContainerRole::Signature;
    }
    if is_image_member(name) {
        let lower = name.to_ascii_lowercase();
        if lower.contains("preview") || lower.contains("thumbnail") {
            return ContainerRole::PreviewImage;
        }
        return ContainerRole::Image;
    }
    if has_extension(name, "xml") || has_extension(name, "xsd") || has_extension(name, "plmxml") {
        return ContainerRole::Metadata;
    }
    ContainerRole::Other
}

pub(crate) fn has_extension(name: &str, ext: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(ext))
}

pub(crate) fn is_rep_member(name: &str) -> bool {
    has_extension(name, "3drep") || has_extension(name, "cgr")
}

pub(crate) fn is_authored_catia_member(name: &str) -> bool {
    has_extension(name, "catpart")
        || has_extension(name, "catshape")
        || has_extension(name, "catproduct")
        || has_extension(name, "catdrawing")
        || has_extension(name, "catmaterial")
}

pub(crate) fn is_authoring_stream_member(name: &str) -> bool {
    if name.ends_with('/')
        || has_extension(name, "xml")
        || has_extension(name, "xsd")
        || has_extension(name, "3dxml")
        || has_extension(name, "3dxc")
        || is_image_member(name)
        || is_signature_member(name)
    {
        return false;
    }
    if has_extension(name, "authoring")
        || has_extension(name, "stream")
        || has_extension(name, "bin")
    {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    lower.starts_with("authoring/") || lower.starts_with("streams/")
}

pub(crate) fn is_image_member(name: &str) -> bool {
    has_extension(name, "png")
        || has_extension(name, "jpg")
        || has_extension(name, "jpeg")
        || has_extension(name, "bmp")
        || has_extension(name, "tga")
        || has_extension(name, "tif")
        || has_extension(name, "tiff")
}

pub(crate) fn probe_rep_payload_kind(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    entry: &EntryRecord,
) -> Result<Option<RepPayloadKind>, CodecError> {
    if entry.encrypted {
        return Ok(None);
    }
    let Some(stored) = entry.evidence(root) else {
        return Ok(None);
    };
    let head = match entry.compression {
        ZipCompression::Stored => {
            let slice = stored.window();
            let len = slice.len().min(MAX_PAYLOAD_PROBE_BYTES);
            slice.get(..len).map(ToOwned::to_owned)
        }
        ZipCompression::Deflate => {
            match ctx.run_part(|| ctx.inflate_probe(stored, MAX_PAYLOAD_PROBE_BYTES, false))? {
                Ok(head) => head,
                Err(_) => None,
            }
        }
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => None,
    };
    Ok(head.as_deref().map(classify_rep_payload_bytes))
}

fn classify_rep_payload_bytes(bytes: &[u8]) -> RepPayloadKind {
    if xml::looks_like_xml_rep_prefix(bytes) {
        return RepPayloadKind::XmlTessellated;
    }
    if xml::looks_like_xml_techrep_prefix(bytes) {
        return RepPayloadKind::XmlTechrep;
    }
    if bytes.starts_with(b"V5_CFV2") {
        if contains_ascii(bytes, b"CGR") || contains_ascii(bytes, b"SceneGraph") {
            return RepPayloadKind::BinaryCgr;
        }
        return RepPayloadKind::BinaryCatiaV5V6;
    }
    if bytes.starts_with(b"UVR") || contains_ascii(bytes, b"UVR") {
        return RepPayloadKind::BinaryUvr;
    }
    if contains_ascii(bytes, b"CGR") {
        return RepPayloadKind::BinaryCgr;
    }
    RepPayloadKind::BinaryOpaque
}

fn is_signature_member(name: &str) -> bool {
    name.rsplit('/')
        .next()
        .is_some_and(|base| base.eq_ignore_ascii_case(".IntegrityCertificat"))
        || has_extension(name, "sig")
        || has_extension(name, "cert")
}

fn is_3dxml_family_member(name: &str) -> bool {
    has_extension(name, "3dxml")
        || has_extension(name, "3dxc")
        || has_extension(name, "3drep")
        || has_extension(name, "cgr")
        || is_authored_catia_member(name)
}

fn is_rival_package_member(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let basename = lower.rsplit('/').next().unwrap_or(&lower);
    // DWF / DWFx / OPC
    lower.starts_with("com.autodesk.dwf.")
        || lower.starts_with("dwf/documents/")
        || basename == "descriptor.xml"
        || has_extension(name, "w2d")
        || has_extension(name, "w3d")
        || lower == "[content_types].xml"
        || lower == "_rels/.rels"
        // PVZ
        || has_extension(name, "pvs")
        || has_extension(name, "ol")
        // SCDOC
        || lower.starts_with("spaceclaim/")
        // F3D
        || lower.contains("fusionassetname")
        || has_extension(name, "smbh")
        || has_extension(name, "smb")
        // FCStd
        || lower == "document.xml"
        || lower == "guidocument.xml"
}

fn looks_like_package_manifest_prefix(bytes: &[u8]) -> bool {
    xml::looks_like_manifest_prefix(bytes) || xml::looks_like_3dxc_manifest_prefix(bytes)
}

fn find_manifest_entry<'a>(snapshot: &'a ArchiveSnapshot<'_>) -> Option<&'a EntryRecord> {
    if let Some(entry) = snapshot.entry(MANIFEST_MEMBER) {
        return Some(entry);
    }
    if let Some(entry) = snapshot
        .entries()
        .iter()
        .find(|entry| is_manifest_name(&entry.name))
    {
        return Some(entry);
    }
    snapshot
        .entries()
        .iter()
        .find(|entry| is_3dxc_manifest_name(&entry.name))
}

fn probe_manifest_signed(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    entry: &EntryRecord,
) -> Result<bool, CodecError> {
    if entry.encrypted {
        return Ok(false);
    }
    let Some(stored) = entry.evidence(root) else {
        return Ok(false);
    };
    let is_3dxc_named = is_3dxc_manifest_name(&entry.name);
    let check = |bytes: &[u8]| {
        if is_3dxc_named {
            xml::looks_like_3dxc_manifest_prefix(bytes)
        } else {
            xml::looks_like_manifest_prefix(bytes)
        }
    };
    match entry.compression {
        ZipCompression::Stored => Ok(check(stored.window())),
        ZipCompression::Deflate => Ok(ctx
            .inflate_probe(stored, MAX_MANIFEST_PROBE_BYTES, false)?
            .is_some_and(|head| check(&head))),
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Ok(false),
    }
}

pub(crate) fn entry_part<'a>(
    root: View<'a>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
) -> Part<'a> {
    if let Some(stored) = snapshot
        .entry(member_name)
        .and_then(|entry| entry.evidence(root))
    {
        Part::new("3dxml", "archive-entry", stored, [ArenaClass::Model])
            .named(member_name.to_owned())
    } else {
        Part::at("3dxml", "archive-entry", 0, &[], [ArenaClass::Model])
            .named(member_name.to_owned())
    }
}

fn read_manifest(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<Box<ManifestInfo>>, CodecError> {
    let Some(entry) = snapshot.entry(member_name) else {
        return Ok(None);
    };
    if entry.encrypted
        || entry.uncompressed_size > MAX_MANIFEST_BYTES
        || !matches!(
            entry.compression,
            ZipCompression::Stored | ZipCompression::Deflate | ZipCompression::Zstd
        )
    {
        losses.push(ThreeDxmlLossCode::ManifestUnreadable.note(format!(
            "`{member_name}` member exceeds admission bounds or uses an unsupported method"
        )));
        return Ok(None);
    }
    let is_3dxc_named = is_3dxc_manifest_name(member_name);
    let outcome = ctx.run_part(|| {
        let view = snapshot.open(ctx, member_name)?;
        xml::parse_manifest(ctx, view.window(), member_name, is_3dxc_named)
    })?;
    match outcome {
        Ok(info) => Ok(Some(Box::new(info))),
        Err(CodecError::WrongFormat(reason)) => Err(CodecError::WrongFormat(reason)),
        Err(error) => {
            let part = entry_part(root, snapshot, member_name);
            losses.push(
                ThreeDxmlLossCode::ManifestUnreadable
                    .note(format!("`{member_name}` could not be read: {error}")),
            );
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
            Ok(None)
        }
    }
}

fn contains_ascii(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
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
