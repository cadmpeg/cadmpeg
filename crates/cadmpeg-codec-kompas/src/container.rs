// SPDX-License-Identifier: Apache-2.0
//! ASCON KOMPAS-3D container detection, ZIP and OLE2 CFBF opening,
//! cross-format disambiguation, stream classification, and `ContainerSummary`.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{
    CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry, MAGIC as CFB_MAGIC,
};
use cadmpeg_container::{ArchiveSnapshot, EntryRecord, ZipCompression};
use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{KompasDialect, KompasDocKind};
use crate::loss::KompasLossCode;
use crate::ole2;
use crate::xml::{self, KompasMetadata};

// resource-cap: MAX_XML_MEMBER_BYTES = 2
pub(crate) const MAX_XML_MEMBER_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_PROBE_BYTES = 1
pub(crate) const MAX_PROBE_BYTES: usize = 16 * 1024;

// resource-cap: MAX_PREFIX_LOCAL_MEMBERS = 4
const MAX_PREFIX_LOCAL_MEMBERS: usize = 64;

// resource-cap: MAX_STREAM_PROBES = 4
const MAX_STREAM_PROBES: usize = 64;

/// Foreign OLE2 CFBF stream/storage names owned by other CAD or Office formats.
const FOREIGN_CFB_MARKERS: [&str; 26] = [
    // SolidWorks
    "SwXmlContents",
    "Contents/SwHeader",
    "Header2",
    "Config-0",
    // Inventor
    "RSeStorage",
    "RSeDb",
    "Design Tracking Properties",
    // Alibre
    "SAB_DATA",
    "STEP_DATA",
    "CONSTITUENTS",
    // IronCAD
    "Brep Data",
    "Document Data",
    "Shared Objects",
    "ICDrawing",
    "DrawingDocument",
    // Solid Edge
    "JSitesList",
    "PSMroots",
    "JDraftViewerInfo/JDraftDocumentInfo",
    // Revit
    "BasicFileInfo",
    "RevitPreview4.0",
    "TransmissionData",
    // Navisworks
    "LcUStream",
    "NavisWorks",
    "NwdDocument",
    "NwcCache",
    // DGN v8
    "Dgn~H",
];

const OFFICE_CFB_MARKERS: [&str; 7] = [
    "WordDocument",
    "Workbook",
    "PowerPoint Document",
    "VisioDocument",
    "Book",
    "1Table",
    "Current User",
];

const EXPLICIT_KOMPAS_CFB_STREAMS: [&str; 9] = [
    "MetaProductInfo",
    "Kompas",
    "KompasHeader",
    "KompasDocument",
    "KompasModel",
    "KompasDrawing",
    "KompasPart",
    "KompasAssembly",
    "Kompas3D",
];

const KOMPAS_COMPANION_STREAMS: [&str; 10] = [
    "Model",
    "Graphic",
    "Part",
    "Assembly",
    "Drawing",
    "C3D",
    "Stamp",
    "Sheets",
    "FileHeader",
    "MetaInfo",
];

/// Opened KOMPAS-3D container (either modern v17+ ZIP or legacy OLE2 CFBF).
pub(crate) enum OpenedSource<'a> {
    Zip {
        dialect: KompasDialect,
        doc_kind: KompasDocKind,
        snapshot: ArchiveSnapshot<'a>,
        archive_view: View<'a>,
    },
    Ole2 {
        snapshot: Box<CompoundSnapshot<'a>>,
    },
}

pub(crate) struct OpenedContainer<'a> {
    pub(crate) source: OpenedSource<'a>,
    pub(crate) losses: Vec<LossNote>,
}

/// Inventory of classified streams/members inside a KOMPAS-3D container.
#[derive(Debug, Default)]
pub(crate) struct StreamInventory {
    pub(crate) total_members: u64,
    pub(crate) metadata_members: Vec<String>,
    pub(crate) model_members: Vec<String>,
    pub(crate) c3d_members: Vec<String>,
    pub(crate) graphic_members: Vec<String>,
    pub(crate) sheet_members: Vec<String>,
    pub(crate) preview_members: Vec<String>,
    pub(crate) feature_members: Vec<String>,
    pub(crate) sketch_members: Vec<String>,
    pub(crate) c3d_markers: BTreeSet<String>,
    pub(crate) probe_capped: bool,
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

pub(crate) fn is_meta_product_info_name(name: &str) -> bool {
    let normalized = normalize_path(name);
    !normalized.contains('/')
        && (normalized.eq_ignore_ascii_case("MetaProductInfo")
            || normalized.eq_ignore_ascii_case("MetaProductInfo.xml"))
}

pub(crate) fn is_meta_info_name(name: &str) -> bool {
    let normalized = normalize_path(name);
    !normalized.contains('/')
        && (normalized.eq_ignore_ascii_case("MetaInfo")
            || normalized.eq_ignore_ascii_case("MetaInfo.xml"))
}

fn is_kompas_zip_companion_name(name: &str) -> bool {
    let normalized = normalize_path(name);
    let top = normalized.split('/').next().unwrap_or(&normalized);
    if has_extension(&normalized, "c3d") {
        return true;
    }
    [
        "Model",
        "Graphic",
        "C3D",
        "Stamp",
        "FileHeader",
        "Sheets",
        "Drawing",
        "Part",
        "Assembly",
        "Preview",
        "Kompas",
        "KompasHeader",
        "KompasModel",
        "KompasDrawing",
    ]
    .iter()
    .any(|candidate| top.eq_ignore_ascii_case(candidate))
        || top.eq_ignore_ascii_case("Preview.png")
        || top.eq_ignore_ascii_case("Preview.bmp")
        || top.eq_ignore_ascii_case("Preview.jpg")
}

fn is_foreign_zip_marker(name: &str) -> bool {
    let normalized = normalize_path(name);
    let lower = normalized.to_ascii_lowercase();
    lower == "[content_types].xml"
        || lower == "_rels/.rels"
        || lower == "document.xml"
        || lower == "guidocument.xml"
        || lower == "spaceclaim/document.xml"
        || lower == "3d/3dmodel.model"
        || lower == "manifest.xml"
        || lower.starts_with("com.autodesk.dwf.")
        || lower.starts_with("dwf/")
        || lower.starts_with("word/")
        || lower.starts_with("xl/")
        || lower.starts_with("ppt/")
        || lower.starts_with("fusionassetname")
        || lower.contains("breps.blobparts")
        || has_extension(&normalized, "3dxml")
        || has_extension(&normalized, "3drep")
        || has_extension(&normalized, "w2d")
        || has_extension(&normalized, "w3d")
        || has_extension(&normalized, "pvs")
        || has_extension(&normalized, "ol")
        || has_extension(&normalized, "fcstd")
        || has_extension(&normalized, "shapr")
        || has_extension(&normalized, "x_b")
        || has_extension(&normalized, "x_t")
        || has_extension(&normalized, "ifc")
        || has_extension(&normalized, "stp")
        || has_extension(&normalized, "step")
}

/// Checks whether a ZIP member-name list proves an ASCON KOMPAS-3D v17+ ZIP
/// package without colliding with DWF, 3DXML, F3D, `FCStd`, SCDOC, `Shapr3D`, PVZ,
/// OOXML, 3MF, STEPZ, `IFCZip`, or generic ZIP archives.
pub(crate) fn is_package(members: &[&str]) -> bool {
    let mut has_meta_product_info = false;
    let mut has_meta_info = false;
    let mut has_companion = false;

    for &name in members {
        if is_foreign_zip_marker(name) {
            return false;
        }
        if is_meta_product_info_name(name) {
            has_meta_product_info = true;
        } else if is_meta_info_name(name) {
            has_meta_info = true;
        } else if is_kompas_zip_companion_name(name) {
            has_companion = true;
        }
    }

    has_meta_product_info || (has_meta_info && has_companion)
}

/// Checks whether a single ZIP member's name and expanded leading bytes prove
/// ASCON KOMPAS-3D.
pub(crate) fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
    let Some(bytes) = start else {
        return false;
    };
    if is_meta_product_info_name(name) {
        return xml::looks_like_meta_product_info_prefix(bytes);
    }
    if is_meta_info_name(name) {
        return xml::looks_like_meta_info_prefix(bytes);
    }
    false
}

fn has_foreign_cfb_marker(has: impl Fn(&str) -> bool) -> bool {
    FOREIGN_CFB_MARKERS.iter().any(|name| has(name))
        || OFFICE_CFB_MARKERS.iter().any(|name| has(name))
}

fn has_strong_kompas_cfb_evidence(has: impl Fn(&str) -> bool) -> bool {
    if has_foreign_cfb_marker(&has) {
        return false;
    }
    if EXPLICIT_KOMPAS_CFB_STREAMS.iter().any(|name| has(name)) {
        return true;
    }
    let has_file_header = has("FileHeader");
    let has_meta_info = has("MetaInfo") || has("MetaInfo.xml");
    let has_payload = [
        "Model", "Graphic", "Part", "Assembly", "Drawing", "C3D", "Stamp", "Sheets",
    ]
    .iter()
    .any(|name| has(name));

    (has_file_header && (has_meta_info || has_payload)) || (has_meta_info && has_payload)
}

fn has_any_kompas_cfb_candidate(has: impl Fn(&str) -> bool) -> bool {
    if has_foreign_cfb_marker(&has) {
        return false;
    }
    EXPLICIT_KOMPAS_CFB_STREAMS.iter().any(|name| has(name))
        || KOMPAS_COMPANION_STREAMS.iter().any(|name| has(name))
}

/// Content detection from a leading byte window (or a seekable ZIP directory image).
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if bytes.starts_with(&CFB_MAGIC) {
        return Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
            CompoundPrefixProbe::DirectoryEvidence { paths, .. }
                if has_strong_kompas_cfb_evidence(|path| paths.has(path)) =>
            {
                Confidence::High
            }
            _ => Confidence::No,
        });
    }

    if ArchiveSnapshot::starts_with_member(bytes) {
        return detect_zip_prefix(ctx, bytes);
    }

    if ArchiveSnapshot::footer_lists(ctx, bytes, is_foreign_zip_marker)? {
        return Ok(Confidence::No);
    }

    if ArchiveSnapshot::footer_lists(ctx, bytes, is_meta_product_info_name)? {
        return Ok(Confidence::Medium);
    }

    Ok(Confidence::No)
}

/// Whole-input detection for both modern KOMPAS-3D ZIP archives and legacy
/// KOMPAS-3D OLE2 CFBF containers.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if bytes.starts_with(&CFB_MAGIC) {
        let snapshot = match CompoundSnapshot::new(ctx, root) {
            Ok(snapshot) => snapshot,
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(_) => return Ok(Confidence::No),
        };
        return Ok(if is_kompas_cfb_snapshot(ctx, &snapshot)? {
            Confidence::High
        } else {
            Confidence::No
        });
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

/// Opens a modern KOMPAS-3D ZIP container or legacy OLE2 CFBF container.
/// Unrecognized inputs are refused with `CodecError::WrongFormat` (`kompas:unknown` refused).
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    if bytes.starts_with(&CFB_MAGIC) {
        let snapshot = CompoundSnapshot::new(ctx, root).map_err(|error| match error {
            CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            CodecError::Io(io) => CodecError::Io(io),
            _ => CodecError::WrongFormat(
                "input is not a readable KOMPAS-3D OLE2 compound container".into(),
            ),
        })?;
        if !is_kompas_cfb_snapshot(ctx, &snapshot)? {
            return Err(CodecError::WrongFormat(
                "OLE2 compound file does not carry KOMPAS-3D stream or metadata markers".into(),
            ));
        }
        return Ok(OpenedContainer {
            source: OpenedSource::Ole2 {
                snapshot: Box::new(snapshot),
            },
            // The deviations follow the reads: see `deviation_losses`.
            losses: Vec::new(),
        });
    }

    if !ArchiveSnapshot::is_archive(bytes, |_| false) {
        return Err(CodecError::WrongFormat(
            "input is neither a KOMPAS-3D v17+ ZIP container nor a legacy KOMPAS-3D OLE2 container"
                .into(),
        ));
    }

    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat("input is not a readable KOMPAS-3D ZIP container".into()),
    })?;

    let Some(doc_kind) = classify_zip_archive(ctx, root, &snapshot)? else {
        return Err(CodecError::WrongFormat(
            "ZIP archive does not contain KOMPAS-3D MetaInfo / MetaProductInfo markers".into(),
        ));
    };

    let mut losses = Vec::new();
    if let Some(note) = snapshot.recovery_note() {
        losses.push(KompasLossCode::ContainerNoncanonical.note(note));
    }

    Ok(OpenedContainer {
        source: OpenedSource::Zip {
            dialect: KompasDialect::from_zip_kind(doc_kind),
            doc_kind,
            snapshot,
            archive_view: root,
        },
        losses,
    })
}

/// The compound deviations, less the broken chains of the streams that `ledger`
/// gives up.
pub(crate) fn deviation_losses<'s>(
    snapshot: &'s CompoundSnapshot<'_>,
    ledger: &'s StreamLedger<'_>,
) -> impl Iterator<Item = LossNote> + 's {
    snapshot
        .deviation_notes(|id| ledger.failure(id).is_some())
        .map(|note| KompasLossCode::ContainerNoncanonical.note(note))
}

/// Builds a [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<ContainerSummary, CodecError> {
    let mut opened = open(ctx, root)?;
    match &opened.source {
        OpenedSource::Zip {
            dialect,
            doc_kind,
            snapshot,
            ..
        } => {
            let meta = read_zip_metadata(ctx, snapshot, &mut opened.losses)?;
            let effective_kind = meta.doc_kind.unwrap_or(*doc_kind);
            let effective_dialect = KompasDialect::from_zip_kind(effective_kind);
            let mut declared = vec![(
                cadmpeg_core::nonblank_const!("kind"),
                effective_kind.label().to_owned(),
            )];
            if let Some(ver) = &meta.kompas_version {
                declared.push((cadmpeg_core::nonblank_const!("version"), ver.clone()));
            }
            let entries = snapshot.container_entries(entry_role);
            let mut notes = vec![format!(
                "ASCON KOMPAS-3D ZIP container (dialect: {}, kind: {}, members: {})",
                effective_dialect.as_str(),
                effective_kind.label(),
                entries.len(),
            )];
            if *dialect != effective_dialect {
                notes.push(format!(
                    "refined dialect from {} to {} via manifest metadata",
                    dialect.as_str(),
                    effective_dialect.as_str()
                ));
            }
            if !meta.external_refs.is_empty() {
                notes.push(format!(
                    "declares {} external document reference(s)",
                    meta.external_refs.len()
                ));
            }
            Ok(ContainerSummary::new(
                effective_dialect.layers(declared),
                ContainerKind::Zip,
                entries,
                opened.losses,
                notes,
            ))
        }
        OpenedSource::Ole2 { snapshot } => {
            let mut ledger = StreamLedger::default();
            let meta = ole2::extract_ole2_metadata(ctx, snapshot, &mut ledger, &mut opened.losses)?;
            opened.losses.extend(deviation_losses(snapshot, &ledger));
            opened
                .losses
                .extend(ledger.give_ups(ctx, false)?.iter().map(GivenUpPart::loss));
            let mut declared = Vec::new();
            if let Some(kind) = meta.doc_kind {
                declared.push((
                    cadmpeg_core::nonblank_const!("kind"),
                    kind.label().to_owned(),
                ));
            }
            if let Some(ver) = &meta.kompas_version {
                declared.push((cadmpeg_core::nonblank_const!("version"), ver.clone()));
            }
            let entries = ole2_container_entries(snapshot);
            let kind_label = meta.doc_kind.map_or("unknown", KompasDocKind::label);
            let mut notes = vec![format!(
                "ASCON KOMPAS-3D legacy OLE2 CFBF container (kind: {}, entries: {})",
                kind_label,
                entries.len(),
            )];
            if !meta.external_refs.is_empty() {
                notes.push(format!(
                    "declares {} external document reference(s)",
                    meta.external_refs.len()
                ));
            }
            Ok(ContainerSummary::new(
                KompasDialect::Ole2.layers(declared),
                ContainerKind::Cfb,
                entries,
                opened.losses,
                notes,
            ))
        }
    }
}

/// Reads `MetaInfo` and `MetaProductInfo` XML members from a KOMPAS-3D ZIP
/// archive, recording bounded non-fatal losses on unreadable members.
pub(crate) fn read_zip_metadata(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<KompasMetadata, CodecError> {
    let mut combined = KompasMetadata::default();
    let mut ordered: Vec<String> = snapshot
        .entries()
        .iter()
        .filter(|entry| {
            !entry.is_folder()
                && (is_meta_product_info_name(&entry.name) || is_meta_info_name(&entry.name))
        })
        .map(|entry| entry.name.clone())
        .collect();

    // Parse `MetaProductInfo` before `MetaInfo` so explicit product metadata takes priority,
    // then fill missing fields from `MetaInfo`.
    ordered.sort_by_key(|name| usize::from(!is_meta_product_info_name(name)));

    for member_name in ordered {
        if let Some(parsed) = read_xml_member(ctx, snapshot, &member_name, losses)? {
            combined.merge_from(parsed);
        }
    }
    Ok(combined)
}

/// Inventories and classifies members of a KOMPAS-3D ZIP archive and probes
/// leading bytes of embedded C3D/model streams.
pub(crate) fn inventory_zip(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    archive_view: View<'_>,
    probe_streams: bool,
) -> Result<StreamInventory, CodecError> {
    let mut inv = StreamInventory::default();
    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        let Some(next_total) = inv.total_members.checked_add(1) else {
            inv.probe_capped = true;
            break;
        };
        inv.total_members = next_total;
        classify_member_into_inventory(&entry.name, &mut inv);
    }

    if probe_streams {
        let candidates: Vec<String> = inv
            .c3d_members
            .iter()
            .chain(inv.model_members.iter())
            .cloned()
            .collect();
        for (probed, member_name) in candidates.into_iter().enumerate() {
            if probed >= MAX_STREAM_PROBES {
                inv.probe_capped = true;
                break;
            }
            let Some(entry) = snapshot.entry(&member_name) else {
                continue;
            };
            if let Some(head) = probe_zip_member_head(ctx, archive_view, entry)? {
                probe_c3d_bytes(&head, &mut inv.c3d_markers);
            }
        }
    }

    Ok(inv)
}

/// Inventories and classifies streams of a legacy KOMPAS-3D OLE2 container and
/// probes leading bytes of embedded C3D/model streams.
pub(crate) fn inventory_ole2(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    probe_streams: bool,
) -> Result<StreamInventory, CodecError> {
    let mut inv = StreamInventory::default();
    for entry in snapshot.entries() {
        if let CompoundEntry::Stream(stream) = entry {
            let Some(next_total) = inv.total_members.checked_add(1) else {
                inv.probe_capped = true;
                break;
            };
            inv.total_members = next_total;
            classify_member_into_inventory(stream.path(), &mut inv);
        }
    }

    if probe_streams {
        let candidates: Vec<String> = inv
            .c3d_members
            .iter()
            .chain(inv.model_members.iter())
            .cloned()
            .collect();
        for (probed, stream_path) in candidates.into_iter().enumerate() {
            if probed >= MAX_STREAM_PROBES {
                inv.probe_capped = true;
                break;
            }
            let Some(stream) = snapshot.stream(&stream_path) else {
                continue;
            };
            if let Some(head) = probe_ole2_stream_head(ctx, snapshot, stream)? {
                probe_c3d_bytes(&head, &mut inv.c3d_markers);
            }
        }
    }

    Ok(inv)
}

/// Maps a KOMPAS-3D ZIP member or OLE2 stream path to its [`ContainerRole`].
pub(crate) fn entry_role(name: &str) -> ContainerRole {
    let normalized = normalize_path(name);
    if name.ends_with('/') || normalized.ends_with('/') {
        return ContainerRole::Directory;
    }
    if is_meta_info_name(&normalized) || is_meta_product_info_name(&normalized) {
        return ContainerRole::Manifest;
    }
    if name == ole2::SUMMARY_INFO_STREAM || name == ole2::DOC_SUMMARY_INFO_STREAM {
        return ContainerRole::Properties;
    }
    let lower = normalized.to_ascii_lowercase();
    let top = lower.split('/').next().unwrap_or(&lower);

    if has_extension(&normalized, "c3d")
        || matches!(
            top,
            "model"
                | "c3d"
                | "body"
                | "part"
                | "assembly"
                | "kompasmodel"
                | "kompaspart"
                | "kompasassembly"
        )
    {
        return ContainerRole::ModelData;
    }
    if matches!(
        top,
        "graphic" | "drawing" | "kompasdrawing" | "sheets" | "stamp"
    ) || top.starts_with("sheet")
    {
        return ContainerRole::Document;
    }
    if top.starts_with("preview")
        || top.starts_with("thumb")
        || top.starts_with("screenshot")
        || has_extension(&normalized, "png")
        || has_extension(&normalized, "bmp")
        || has_extension(&normalized, "jpg")
        || has_extension(&normalized, "jpeg")
    {
        return ContainerRole::PreviewImage;
    }
    if matches!(
        top,
        "fileheader" | "header" | "kompas" | "kompasheader" | "kompasdocument" | "kompas3d"
    ) || has_extension(&normalized, "xml")
    {
        return ContainerRole::Metadata;
    }
    if matches!(top, "properties" | "variables" | "spec" | "specification") {
        return ContainerRole::Properties;
    }
    ContainerRole::Other
}

fn classify_member_into_inventory(name: &str, inv: &mut StreamInventory) {
    let normalized = normalize_path(name);
    let lower = normalized.to_ascii_lowercase();
    let top = lower.split('/').next().unwrap_or(&lower);

    if is_meta_info_name(&normalized)
        || is_meta_product_info_name(&normalized)
        || name == ole2::SUMMARY_INFO_STREAM
        || name == ole2::DOC_SUMMARY_INFO_STREAM
        || top == "fileheader"
        || top == "kompasheader"
    {
        inv.metadata_members.push(name.to_owned());
        return;
    }
    if has_extension(&normalized, "c3d") || top == "c3d" {
        inv.c3d_members.push(name.to_owned());
        return;
    }
    if matches!(
        top,
        "model" | "body" | "part" | "assembly" | "kompasmodel" | "kompaspart" | "kompasassembly"
    ) {
        inv.model_members.push(name.to_owned());
        return;
    }
    if top == "sheets" || top.starts_with("sheet") {
        inv.sheet_members.push(name.to_owned());
        return;
    }
    if matches!(top, "graphic" | "drawing" | "kompasdrawing" | "stamp") {
        inv.graphic_members.push(name.to_owned());
        return;
    }
    if top.starts_with("preview")
        || top.starts_with("thumb")
        || top.starts_with("screenshot")
        || has_extension(&normalized, "png")
        || has_extension(&normalized, "bmp")
        || has_extension(&normalized, "jpg")
    {
        inv.preview_members.push(name.to_owned());
        return;
    }
    if matches!(
        top,
        "history" | "tree" | "features" | "variables" | "constraints" | "mates"
    ) {
        inv.feature_members.push(name.to_owned());
        return;
    }
    if top == "sketches" || top.starts_with("sketch") {
        inv.sketch_members.push(name.to_owned());
    }
}

fn ole2_container_entries(snapshot: &CompoundSnapshot<'_>) -> Vec<ContainerEntry> {
    let mut entries = Vec::new();
    for entry in snapshot.entries() {
        match entry {
            CompoundEntry::Storage(storage) => {
                entries.push(ContainerEntry {
                    name: storage.path().to_owned(),
                    role: ContainerRole::Directory,
                    storage: EntryStorage::Directory,
                    attributes: BTreeMap::new(),
                });
            }
            CompoundEntry::Stream(stream) => {
                entries.push(ContainerEntry {
                    name: stream.path().to_owned(),
                    role: entry_role(stream.path()),
                    storage: EntryStorage::verbatim(VerbatimLabel::None, stream.logical_size()),
                    attributes: BTreeMap::new(),
                });
            }
        }
    }
    entries
}

fn read_xml_member(
    ctx: &DecodeContext<'_>,
    snapshot: &ArchiveSnapshot<'_>,
    member_name: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<KompasMetadata>, CodecError> {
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
        losses.push(KompasLossCode::ManifestUnreadable.note(format!(
            "XML member `{member_name}` exceeds admission bounds or uses an unsupported method"
        )));
        return Ok(None);
    }
    let view = match ctx.run_part(|| snapshot.open(ctx, member_name))? {
        Ok(view) => view,
        Err(error) => {
            losses.push(KompasLossCode::ManifestUnreadable.note(format!(
                "XML member `{member_name}` could not be expanded: {error}"
            )));
            return Ok(None);
        }
    };
    match xml::parse_kompas_xml(ctx, view.window(), member_name) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
        Err(error) => {
            losses.push(KompasLossCode::ManifestUnreadable.note(format!(
                "XML member `{member_name}` could not be parsed: {error}"
            )));
            Ok(None)
        }
    }
}

fn probe_zip_member_head(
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
            Ok(slice.get(..len).map(<[u8]>::to_vec))
        }
        ZipCompression::Deflate => {
            match ctx.run_part(|| ctx.inflate_probe(stored, MAX_PROBE_BYTES, false))? {
                Ok(head) => Ok(head),
                Err(_) => Ok(None),
            }
        }
        ZipCompression::Zstd | ZipCompression::Unsupported(_) => Ok(None),
    }
}

fn probe_ole2_stream_head(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    entry: &CompoundStreamEntry,
) -> Result<Option<Vec<u8>>, CodecError> {
    if entry.logical_size() == 0
        || entry.logical_size() > ole2::MAX_OLE_STREAM_BYTES
        || entry.chain_error().is_some()
    {
        return Ok(None);
    }
    let Ok(view) = ctx.run_part(|| snapshot.open(ctx, entry))? else {
        return Ok(None);
    };
    let slice = view.window();
    let len = slice.len().min(MAX_PROBE_BYTES);
    Ok(slice.get(..len).map(<[u8]>::to_vec))
}

fn probe_c3d_bytes(bytes: &[u8], markers: &mut BTreeSet<String>) {
    if xml::contains_ci(bytes, b"c3d") {
        markers.insert("C3D".to_owned());
    }
    if xml::contains_ci(bytes, b"math3d") {
        markers.insert("Math3D".to_owned());
    }
    if xml::contains_ci(bytes, b"mbsolid") {
        markers.insert("MbSolid".to_owned());
    }
    if xml::contains_ci(bytes, b"mbmodel") {
        markers.insert("MbModel".to_owned());
    }
    if let (Some(&cmf), Some(&flg)) = (bytes.first(), bytes.get(1)) {
        if (cmf & 0x0f) == 8
            && (cmf >> 4) <= 7
            && ((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31)
        {
            markers.insert("zlib".to_owned());
        }
    }
}

fn is_kompas_cfb_snapshot(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
) -> Result<bool, CodecError> {
    let has = |path: &str| snapshot.entry(path).is_some();
    if has_foreign_cfb_marker(has) {
        return Ok(false);
    }
    if has_strong_kompas_cfb_evidence(has) {
        return Ok(true);
    }
    if !has_any_kompas_cfb_candidate(has) {
        return Ok(false);
    }

    // Check content-level markers inside `MetaInfo`, `FileHeader`, or `\x05SummaryInformation`.
    for stream_name in ["MetaInfo", "MetaInfo.xml", "FileHeader"] {
        if let Some(entry) = snapshot.stream(stream_name) {
            if let Some(head) = probe_ole2_stream_head(ctx, snapshot, entry)? {
                if ole2::stream_bytes_mention_kompas(&head) {
                    return Ok(true);
                }
            }
        }
    }
    if let Some(summary_entry) = snapshot.stream(ole2::SUMMARY_INFO_STREAM) {
        if summary_entry.logical_size() > 0
            && summary_entry.logical_size() <= ole2::MAX_OLE_STREAM_BYTES
            && summary_entry.chain_error().is_none()
        {
            if let Ok(view) = ctx.run_part(|| snapshot.open(ctx, summary_entry))? {
                if ole2::summary_info_mentions_kompas(view) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn detect_zip_prefix(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Confidence, CodecError> {
    let mut saw_meta_product_info = false;
    let mut saw_meta_info = false;
    let mut saw_companion = false;
    for member in
        cadmpeg_container::PackageEvidence::local_members(bytes).take(MAX_PREFIX_LOCAL_MEMBERS)
    {
        let name = member.name();
        if is_foreign_zip_marker(name) {
            return Ok(Confidence::No);
        }
        if is_meta_product_info_name(name) {
            saw_meta_product_info = true;
        } else if is_meta_info_name(name) {
            saw_meta_info = true;
        } else if is_kompas_zip_companion_name(name) {
            saw_companion = true;
        }
        if is_meta_product_info_name(name) || is_meta_info_name(name) {
            if let Some(probe) = member.probe(ctx, MAX_PROBE_BYTES)? {
                if is_package_member(name, Some(&probe)) {
                    return Ok(Confidence::High);
                }
            }
        }
    }
    if saw_meta_product_info || (saw_meta_info && saw_companion) {
        return Ok(Confidence::Medium);
    }
    Ok(Confidence::Low)
}

fn classify_zip_archive(
    ctx: &DecodeContext<'_>,
    archive_view: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
) -> Result<Option<KompasDocKind>, CodecError> {
    let mut has_meta_product_info = false;
    let mut has_meta_info = false;
    let mut has_companion = false;
    let mut confirmed_xml = false;
    let mut has_graphic = false;
    let mut has_assembly_member = false;
    let mut has_model_member = false;
    let mut inferred_kind = None;

    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        let name = entry.name.as_str();
        if is_foreign_zip_marker(name) {
            return Ok(None);
        }

        let normalized = normalize_path(name);
        let top = normalized
            .split('/')
            .next()
            .unwrap_or(&normalized)
            .to_ascii_lowercase();

        if is_meta_product_info_name(name) {
            has_meta_product_info = true;
            if let Some(head) = probe_zip_member_head(ctx, archive_view, entry)? {
                if xml::looks_like_meta_product_info_prefix(&head) {
                    confirmed_xml = true;
                }
                if inferred_kind.is_none() {
                    if let Ok(parsed) = xml::parse_kompas_xml(ctx, &head, name) {
                        inferred_kind = parsed.doc_kind.or_else(|| {
                            (!parsed.external_refs.is_empty()).then_some(KompasDocKind::Assembly)
                        });
                    }
                }
            }
        } else if is_meta_info_name(name) {
            has_meta_info = true;
            if let Some(head) = probe_zip_member_head(ctx, archive_view, entry)? {
                if xml::looks_like_meta_info_prefix(&head) {
                    confirmed_xml = true;
                }
                if inferred_kind.is_none() {
                    if let Ok(parsed) = xml::parse_kompas_xml(ctx, &head, name) {
                        inferred_kind = parsed.doc_kind;
                    }
                }
            }
        } else if is_kompas_zip_companion_name(name) {
            has_companion = true;
        }

        if matches!(top.as_str(), "graphic" | "drawing" | "sheets" | "stamp")
            || top.starts_with("sheet")
        {
            has_graphic = true;
        } else if top == "assembly" || top == "kompasassembly" {
            has_assembly_member = true;
        } else if matches!(top.as_str(), "model" | "part" | "c3d") || has_extension(name, "c3d") {
            has_model_member = true;
        }
    }

    let is_kompas = confirmed_xml || has_meta_product_info || (has_meta_info && has_companion);
    if !is_kompas {
        return Ok(None);
    }

    let kind = inferred_kind.unwrap_or(if has_graphic && !has_model_member {
        KompasDocKind::Drawing
    } else if has_assembly_member {
        KompasDocKind::Assembly
    } else {
        KompasDocKind::Part
    });
    Ok(Some(kind))
}
