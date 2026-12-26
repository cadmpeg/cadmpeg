// SPDX-License-Identifier: Apache-2.0
//! `3DXML` ZIP archive and standalone `XML` detection, opening, and container
//! summary.

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, EntryRecord, PackageEvidence, ZipCompression};
use cadmpeg_core::container::{
    ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::ThreeDxmlDialect;
use crate::loss::ThreeDxmlLossCode;
use crate::xml::{self, ManifestInfo, ModelInventory};

pub(crate) const MANIFEST_MEMBER: &str = "Manifest.xml";
const STANDALONE_DOCUMENT_NAME: &str = "document.3dxml";

// resource-cap: MAX_MANIFEST_BYTES = 2
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

// resource-cap: MAX_ROOT_XML_BYTES = 2
pub(crate) const MAX_ROOT_XML_BYTES: u64 = 32 * 1024 * 1024;

// resource-cap: MAX_MANIFEST_PROBE_BYTES = 1
const MAX_MANIFEST_PROBE_BYTES: usize = 64 * 1024;

pub(crate) enum OpenedSource<'a> {
    Archive {
        snapshot: ArchiveSnapshot<'a>,
        manifest: Option<ManifestInfo>,
    },
    StandaloneXml {
        view: View<'a>,
    },
}

pub(crate) struct OpenedContainer<'a> {
    pub(crate) source: OpenedSource<'a>,
    pub(crate) losses: Vec<LossNote>,
}

pub(crate) fn is_manifest_name(name: &str) -> bool {
    !name.contains('/') && name.eq_ignore_ascii_case(MANIFEST_MEMBER)
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let evidence = PackageEvidence::read(
        ctx,
        prefix.window(),
        is_manifest_name,
        xml::looks_like_manifest_prefix,
    )?;
    if evidence != PackageEvidence::None {
        return Ok(match evidence {
            PackageEvidence::Signed => Confidence::High,
            PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
            PackageEvidence::Zip => Confidence::Low,
            PackageEvidence::None => Confidence::No,
        });
    }
    Ok(xml::detect_standalone_xml(prefix.window()))
}

pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if ArchiveSnapshot::starts_with_member(bytes) || ArchiveSnapshot::has_footer(bytes) {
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
    if !ArchiveSnapshot::starts_with_member(bytes) && !ArchiveSnapshot::has_footer(bytes) {
        if xml::detect_standalone_xml(bytes) != Confidence::No {
            return Ok(OpenedContainer {
                source: OpenedSource::StandaloneXml { view: root },
                losses: Vec::new(),
            });
        }
        return Err(CodecError::WrongFormat(
            "input is neither a 3DXML ZIP archive nor a standalone Model_3dxml document".into(),
        ));
    }

    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat("input is not a readable 3DXML ZIP archive".into()),
    })?;
    let Some(manifest_entry) = find_manifest_entry(&snapshot) else {
        return Err(CodecError::WrongFormat(
            "3DXML archive does not contain a `Manifest.xml` member".into(),
        ));
    };
    let manifest_name = manifest_entry.name.clone();

    let mut losses = Vec::new();
    if let Some(reason) = snapshot.recovery_reason() {
        losses.push(
            ThreeDxmlLossCode::ContainerNoncanonical
                .note(format!("ZIP directory recovered: {reason}")),
        );
    }

    let manifest = read_manifest(ctx, &snapshot, &manifest_name, &mut losses)?;

    Ok(OpenedContainer {
        source: OpenedSource::Archive { snapshot, manifest },
        losses,
    })
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = open(ctx, root)?;
    match &opened.source {
        OpenedSource::Archive { snapshot, manifest } => {
            let mut declared = Vec::new();
            let root_member = manifest.as_ref().map(|info| info.root_member.as_str());
            if let Some(info) = manifest {
                declared.push((
                    cadmpeg_core::nonblank_const!("root_member"),
                    info.root_member.clone(),
                ));
                if let Some(date) = &info.date {
                    declared.push((cadmpeg_core::nonblank_const!("manifest_date"), date.clone()));
                }
                if let Some(with_authoring) = &info.with_authoring_data {
                    declared.push((
                        cadmpeg_core::nonblank_const!("with_authoring_data"),
                        with_authoring.clone(),
                    ));
                }
            }
            let entries = snapshot.container_entries(|name| entry_role(name, root_member));
            Ok(ContainerSummary::classified(
                ThreeDxmlDialect::Archive.layers(declared),
                ContainerKind::Zip,
                entries,
                opened.losses,
                Vec::new(),
            ))
        }
        OpenedSource::StandaloneXml { view } => {
            let mut declared = Vec::new();
            let size = u64_from_index(view.window().len());
            if size <= MAX_ROOT_XML_BYTES {
                match xml::parse_model_xml(ctx, view.window()) {
                    Ok(inventory) => {
                        collect_model_declared(&inventory, &mut declared);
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
            Ok(ContainerSummary::classified(
                ThreeDxmlDialect::Xml.layers(declared),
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

pub(crate) fn entry_role(name: &str, root_member: Option<&str>) -> ContainerRole {
    if is_manifest_name(name) {
        return ContainerRole::Manifest;
    }
    if root_member.is_some_and(|root| {
        let normalized = root.trim_start_matches("./");
        name == root || name.eq_ignore_ascii_case(normalized)
    }) {
        return ContainerRole::Document;
    }
    if name.ends_with('/') {
        return ContainerRole::Directory;
    }
    if is_rep_member(name) {
        return ContainerRole::ModelData;
    }
    if has_extension(name, "3dxml") {
        return ContainerRole::Auxiliary;
    }
    if name
        .rsplit('/')
        .next()
        .is_some_and(|base| base.eq_ignore_ascii_case(".IntegrityCertificat"))
        || has_extension(name, "sig")
        || has_extension(name, "cert")
    {
        return ContainerRole::Signature;
    }
    if is_image_member(name) {
        if name.to_ascii_lowercase().contains("preview") {
            return ContainerRole::PreviewImage;
        }
        return ContainerRole::Image;
    }
    if has_extension(name, "xml") || has_extension(name, "xsd") {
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

pub(crate) fn is_image_member(name: &str) -> bool {
    has_extension(name, "png")
        || has_extension(name, "jpg")
        || has_extension(name, "jpeg")
        || has_extension(name, "bmp")
        || has_extension(name, "tga")
        || has_extension(name, "tif")
        || has_extension(name, "tiff")
}

fn find_manifest_entry<'a>(snapshot: &'a ArchiveSnapshot<'_>) -> Option<&'a EntryRecord> {
    if let Some(entry) = snapshot.entry(MANIFEST_MEMBER) {
        return Some(entry);
    }
    snapshot
        .entries()
        .iter()
        .find(|entry| is_manifest_name(&entry.name))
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
    match entry.compression {
        ZipCompression::Stored => Ok(xml::looks_like_manifest_prefix(stored.window())),
        ZipCompression::Deflate => Ok(ctx
            .inflate_probe(stored, MAX_MANIFEST_PROBE_BYTES, false)?
            .is_some_and(|head| xml::looks_like_manifest_prefix(&head))),
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Ok(false),
    }
}

fn read_manifest(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ManifestInfo>, CodecError> {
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
        losses.push(
            ThreeDxmlLossCode::ManifestUnreadable.note(
                "`Manifest.xml` member exceeds admission bounds or uses an unsupported method",
            ),
        );
        return Ok(None);
    }
    let view = match snapshot.open(ctx, member_name) {
        Ok(view) => view,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(ThreeDxmlLossCode::ManifestUnreadable.note(format!(
                "`Manifest.xml` member could not be expanded: {error}"
            )));
            return Ok(None);
        }
    };
    match xml::parse_manifest(ctx, view.window()) {
        Ok(info) => Ok(Some(info)),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(error) => {
            losses.push(
                ThreeDxmlLossCode::ManifestUnreadable
                    .note(format!("`Manifest.xml` could not be parsed: {error}")),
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
