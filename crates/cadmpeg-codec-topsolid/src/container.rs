// SPDX-License-Identifier: Apache-2.0
//! `TopSolid` 7 (`.TopPrt`, `.TopAsm`) and `TopSolid` 6 (`.top`) container
//! detection, strict ZIP/OLE2 disambiguation, archive/CFB/stream opening, and
//! member classification.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::{CompoundEntry, CompoundPrefixProbe, CompoundSnapshot};
use cadmpeg_container::{ArchiveSnapshot, EntryRecord, ZipCompression};
use cadmpeg_core::bytes;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::TopSolidDialect;
use crate::loss::TopSolidLossCode;
use crate::metadata;
use crate::parasolid;

const ZIP_LOCAL_SIG: &[u8; 4] = b"PK\x03\x04";
const ZIP_LOCAL_HEADER_LEN: usize = 30;
const ZIP_FLAG_ENCRYPTED: u16 = 0x0001;
const ZIP_FLAG_DESCRIPTOR: u16 = 0x0008;
const CFB_MAGIC: &[u8; 8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

pub(crate) const SUMMARY_INFO_STREAM: &str = "\x05SummaryInformation";
pub(crate) const DOC_SUMMARY_INFO_STREAM: &str = "\x05DocumentSummaryInformation";

// resource-cap: MAX_PREFIX_LOCAL_MEMBERS = 4
const MAX_PREFIX_LOCAL_MEMBERS: usize = 64;

// resource-cap: MAX_PROBE_BYTES = 1
pub(crate) const MAX_PROBE_BYTES: usize = 64 * 1024;

// resource-cap: MAX_HEADER_LINE_BYTES = 1
const MAX_HEADER_LINE_BYTES: usize = 1024;

// resource-cap: MAX_HEADER_TOKENS = 1
const MAX_HEADER_TOKENS: usize = 32;

// resource-cap: MAX_XML_MEMBER_BYTES = 2
pub(crate) const MAX_XML_MEMBER_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_BINARY_MEMBER_BYTES = 2
pub(crate) const MAX_BINARY_MEMBER_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_CFB_STREAM_BYTES = 2
pub(crate) const MAX_CFB_STREAM_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_CFB_STREAMS_INSPECTED = 4
pub(crate) const MAX_CFB_STREAMS_INSPECTED: usize = 64;

const TOPSOLID_CFB_MARKERS: [&str; 13] = [
    "topsolid",
    "topsolid6",
    "topsolidv6",
    "top6",
    "top6header",
    "top6document",
    "topdocument",
    "missler",
    "misslerheader",
    "misslertopsolid",
    "topsolidheader",
    "topsolidmodel",
    "topsolidbrep",
];

const FOREIGN_CFB_MARKERS: [&str; 32] = [
    // SolidWorks
    "swxmlcontents",
    "contents/swheader",
    "header2",
    "thirdpty",
    "isolidworksinformation",
    // Inventor
    "rsestorage",
    "rsemetastream",
    "designtrackingproperties",
    // Solid Edge
    "psmroots",
    "se_header",
    "solidedge",
    // Alibre
    "alibredesign",
    "ad_header",
    "alibre",
    // IronCAD
    "scenedata",
    "icscene",
    "ironcad",
    "brep data",
    "shapecontents",
    "shape contents",
    "shape data",
    "document data",
    "drawing data",
    "icdrawing",
    // Revit
    "basicfileinfo",
    "revitpreview4.0",
    "transmissiondata",
    // Navisworks
    "lcustream",
    "navisworks",
    "nwddocument",
    "nwccache",
    // MicroStation DGN
    "dgn~h",
];

const FOREIGN_OFFICE_CFB_MARKERS: [&str; 6] = [
    "worddocument",
    "workbook",
    "powerpoint document",
    "visiodocument",
    "catpart",
    "catproduct",
];

/// Generation identified from a `TopSolid` binary stream header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamGeneration {
    V7,
    V6,
}

/// Explicit `TopSolid` 7 document kind hint observed in header or archive layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentKindHint {
    Part,
    Assembly,
}

/// Parsed `TopSolid` 7 or `TopSolid` 6 native binary stream header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedStreamHeader {
    pub(crate) generation: StreamGeneration,
    pub(crate) kind_hint: Option<DocumentKindHint>,
    pub(crate) framing: &'static str,
    pub(crate) version: Option<String>,
    pub(crate) application: Option<String>,
    pub(crate) header_line: String,
    pub(crate) body_offset: usize,
}

/// One `TopSolid` 6 CFB stream retained for inspection and bounded scanning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CfbStreamRecord {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) role: ContainerRole,
    pub(crate) bytes: Option<Vec<u8>>,
}

/// Opened `TopSolid` container across all supported physical envelopes.
pub(crate) enum OpenedSource<'a> {
    /// `TopSolid` 7 ZIP package (`.TopPrt` / `.TopAsm`).
    V7Zip {
        kind_hint: Option<DocumentKindHint>,
        snapshot: ArchiveSnapshot<'a>,
    },
    /// `TopSolid` 7 or `TopSolid` 6 binary stream container.
    BinaryStream {
        header: ParsedStreamHeader,
        root: View<'a>,
    },
    /// Legacy Missler `TopSolid` 6 OLE2 Compound File Binary container (`.top`).
    V6Cfb {
        streams: Vec<CfbStreamRecord>,
        summary_info: Option<Vec<u8>>,
        doc_summary_info: Option<Vec<u8>>,
        stream_scan_capped: bool,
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

/// Checks whether a ZIP member path uniquely identifies a foreign CAD or
/// office package format (DWF, 3DXML, F3D, `FCStd`, SCDOC, `Shapr3D`, PVZ,
/// OOXML, 3MF, XPS, IFCZIP, STEP ZIP).
pub(crate) fn is_foreign_zip_member(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    // DWF / DWFx / XPS
    if lower.starts_with("com.autodesk.dwf.")
        || (lower.starts_with("dwf/")
            && (lower.ends_with("/manifest.xml") || has_extension(&lower, "ds")))
        || has_extension(&lower, "w2d")
        || has_extension(&lower, "w3d")
        || has_extension(&lower, "fdseq")
        || has_extension(&lower, "fdoc")
        || has_extension(&lower, "fpage")
    {
        return true;
    }
    // 3DXML
    if has_extension(&lower, "3dxml") || has_extension(&lower, "3drep") {
        return true;
    }
    // Autodesk Fusion F3D
    if lower.starts_with("fusionassetname[")
        || lower.contains("breps.blobparts/")
        || has_extension(&lower, "f3d")
        || has_extension(&lower, "smbh")
        || has_extension(&lower, "smb")
    {
        return true;
    }
    // FreeCAD FCStd
    if lower == "document.xml" || lower == "guidocument.xml" || has_extension(&lower, "brp") {
        return true;
    }
    // Ansys SpaceClaim SCDOC
    if lower.starts_with("spaceclaim/") {
        return true;
    }
    // Shapr3D
    if lower.starts_with("shapr3d/")
        || lower.starts_with("shapr3d.")
        || has_extension(&lower, "shapr")
    {
        return true;
    }
    // PTC Creo View PVZ
    if has_extension(&lower, "pvs")
        || has_extension(&lower, "ol")
        || has_extension(&lower, "ed")
        || has_extension(&lower, "edz")
    {
        return true;
    }
    // OOXML & 3MF
    if lower.starts_with("word/")
        || lower.starts_with("xl/")
        || lower.starts_with("ppt/")
        || lower == "3d/3dmodel.model"
    {
        return true;
    }
    // IFCZIP / STEP ZIP
    if has_extension(&lower, "ifc")
        || has_extension(&lower, "stp")
        || has_extension(&lower, "step")
        || has_extension(&lower, "stpx")
    {
        return true;
    }
    false
}

/// Checks whether a ZIP member path is exclusive to `TopSolid` 7 packages.
pub(crate) fn is_exclusive_topsolid_member(name: &str) -> bool {
    let lower = normalize_path(name).to_ascii_lowercase();
    if lower.is_empty() || lower.ends_with('/') || is_foreign_zip_member(&lower) {
        return false;
    }
    if lower.starts_with("topsolid/")
        || lower.starts_with("topsolid.cad/")
        || lower.starts_with("topsolid.kernel/")
        || lower.starts_with("topsolid.pdm/")
        || lower.starts_with("missler/")
    {
        return true;
    }
    let base = lower.rsplit('/').next().unwrap_or("");
    if matches!(
        base,
        "topsolid.manifest"
            | "topsolid.xml"
            | "topsolidmanifest.xml"
            | "missler.topsolid.xml"
            | "topsolid.header"
            | "topsolid.pdm.xml"
    ) {
        return true;
    }
    has_extension(&lower, "topprt")
        || has_extension(&lower, "topasm")
        || has_extension(&lower, "topdoc")
        || has_extension(&lower, "toppkg")
        || has_extension(&lower, "topmet")
}

fn is_probeable_member_name(name: &str) -> bool {
    if is_foreign_zip_member(name) {
        return false;
    }
    if is_exclusive_topsolid_member(name) {
        return true;
    }
    let lower = normalize_path(name).to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or("");
    matches!(
        base,
        "manifest.xml"
            | "header.xml"
            | "documentheader.xml"
            | "properties.xml"
            | "pdmproperties.xml"
            | "pdmmetadata.xml"
            | "assembly.xml"
            | "assemblyconstraints.xml"
            | "occurrences.xml"
            | "part.xml"
    )
}

/// Checks whether a ZIP member-name list proves a `TopSolid` 7 package without
/// colliding with DWF, 3DXML, F3D, `FCStd`, SCDOC, `Shapr3D`, PVZ, OOXML, or
/// generic ZIP archives.
pub(crate) fn is_package(members: &[&str]) -> bool {
    let mut has_topsolid = false;
    for &name in members {
        if is_foreign_zip_member(name) {
            return false;
        }
        if is_exclusive_topsolid_member(name) {
            has_topsolid = true;
        }
    }
    has_topsolid
}

/// Checks whether a single ZIP member's name and expanded leading bytes prove
/// `TopSolid` 7 while rejecting foreign package formats.
pub(crate) fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
    if is_foreign_zip_member(name) {
        return false;
    }
    let Some(bytes) = start else {
        return false;
    };
    if is_exclusive_topsolid_member(name) || is_probeable_member_name(name) {
        return metadata::looks_like_topsolid_member_prefix(bytes);
    }
    false
}

/// Content detection from a leading byte window.
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if bytes.len() < 8 {
        return Ok(Confidence::No);
    }

    // Never claim raw standalone Parasolid .x_t / .x_b transmits.
    if parasolid::looks_like_raw_parasolid(bytes) {
        return Ok(Confidence::No);
    }

    if ArchiveSnapshot::starts_with_member(bytes) {
        return detect_zip_prefix(ctx, bytes);
    }

    if ArchiveSnapshot::footer_lists(ctx, bytes, is_exclusive_topsolid_member)?
        && !ArchiveSnapshot::footer_lists(ctx, bytes, is_foreign_zip_member)?
    {
        return Ok(Confidence::Medium);
    }

    if bytes.starts_with(CFB_MAGIC) {
        return Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
            CompoundPrefixProbe::DirectoryEvidence { paths, .. }
                if paths.any(is_topsolid_cfb_path) && !paths.any(is_foreign_cfb_path) =>
            {
                Confidence::High
            }
            _ => Confidence::No,
        });
    }

    if parse_stream_header(bytes).is_some() {
        return Ok(Confidence::High);
    }

    Ok(Confidence::No)
}

/// Whole-input detection for `TopSolid` 7 ZIP packages, `TopSolid` 7 binary
/// streams, and `TopSolid` 6 OLE2 CFB / binary streams.
pub(crate) fn detect_whole(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = root.window();
    if bytes.len() < 8 || parasolid::looks_like_raw_parasolid(bytes) {
        return Ok(Confidence::No);
    }

    if bytes.starts_with(CFB_MAGIC) {
        let snapshot = match CompoundSnapshot::new(ctx, root) {
            Ok(snapshot) => snapshot,
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(_) => return Ok(Confidence::No),
        };
        let has_ts = has_topsolid_cfb_snapshot_evidence(&snapshot);
        return Ok(if has_ts {
            Confidence::High
        } else {
            Confidence::No
        });
    }

    if ArchiveSnapshot::is_archive(bytes, |_| false) {
        let snapshot = match ArchiveSnapshot::new(ctx, root) {
            Ok(snapshot) => snapshot,
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
            Err(_) => return Ok(Confidence::No),
        };
        return match classify_v7_zip(ctx, root, &snapshot) {
            Ok(ZipClassification::Matched(_)) => Ok(Confidence::High),
            Ok(ZipClassification::Unmatched) => Ok(Confidence::No),
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => Err(error),
            Err(_) => Ok(Confidence::No),
        };
    }

    if parse_stream_header(bytes).is_some() {
        return Ok(Confidence::High);
    }

    Ok(Confidence::No)
}

/// Opens a verified `TopSolid` 7 or `TopSolid` 6 container. Unrecognized inputs
/// fail with [`CodecError::WrongFormat`] (`topsolid:unknown` refused).
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let bytes = root.window();
    if bytes.len() < 8 {
        return Err(CodecError::WrongFormat(
            "input is too short to be a TopSolid 7 or TopSolid 6 container".to_owned(),
        ));
    }
    if parasolid::looks_like_raw_parasolid(bytes) {
        return Err(CodecError::WrongFormat(
            "raw Parasolid transmit stream is not a TopSolid container".to_owned(),
        ));
    }

    if bytes.starts_with(CFB_MAGIC) {
        return open_v6_cfb(ctx, root);
    }

    if ArchiveSnapshot::is_archive(bytes, |_| false) {
        return open_v7_zip(ctx, root);
    }

    if let Some(header) = parse_stream_header(bytes) {
        return Ok(OpenedContainer {
            source: OpenedSource::BinaryStream { header, root },
            losses: Vec::new(),
        });
    }

    Err(CodecError::WrongFormat(
        "input does not match a TopSolid 7 (.TopPrt/.TopAsm) or TopSolid 6 (.top) container"
            .to_owned(),
    ))
}

fn open_v7_zip<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let snapshot = ArchiveSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat("input is not a readable TopSolid 7 ZIP package".to_owned()),
    })?;

    let ZipClassification::Matched(kind_hint) = classify_v7_zip(ctx, root, &snapshot)? else {
        return Err(CodecError::WrongFormat(
            "ZIP archive does not contain TopSolid 7 package markers".to_owned(),
        ));
    };

    let mut losses = Vec::new();
    if let Some(note) = snapshot.recovery_note() {
        losses.push(TopSolidLossCode::ContainerNoncanonical.note(note));
    }

    Ok(OpenedContainer {
        source: OpenedSource::V7Zip {
            kind_hint,
            snapshot,
        },
        losses,
    })
}

fn open_v6_cfb<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<OpenedContainer<'a>, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root).map_err(|error| match error {
        CodecError::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        CodecError::Io(io) => CodecError::Io(io),
        _ => CodecError::WrongFormat(
            "input is not a readable Compound File Binary container".to_owned(),
        ),
    })?;

    if !has_topsolid_cfb_snapshot_evidence(&snapshot) {
        return Err(CodecError::WrongFormat(
            "Compound File Binary container lacks TopSolid 6 stream markers".to_owned(),
        ));
    }

    let mut losses = Vec::new();
    let mut streams = Vec::new();
    let mut summary_info = None;
    let mut doc_summary_info = None;
    let mut inspected = 0usize;
    let mut stream_scan_capped = false;

    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path().to_owned();
        let size = stream.logical_size();
        let role = cfb_entry_role(&path);

        let bytes = if ctx.container_only() {
            None
        } else if inspected >= MAX_CFB_STREAMS_INSPECTED {
            stream_scan_capped = true;
            None
        } else if size > MAX_CFB_STREAM_BYTES {
            stream_scan_capped = true;
            losses.push(TopSolidLossCode::ScanCapped.note(format!(
                "TopSolid 6 CFB stream `{path}` ({size} bytes) exceeds per-stream scan cap"
            )));
            None
        } else {
            let Some(next) = inspected.checked_add(1) else {
                stream_scan_capped = true;
                break;
            };
            inspected = next;
            match snapshot.open(ctx, stream) {
                Ok(data) => {
                    let owned = data.window().to_vec();
                    if path == SUMMARY_INFO_STREAM {
                        summary_info = Some(owned.clone());
                    } else if path == DOC_SUMMARY_INFO_STREAM {
                        doc_summary_info = Some(owned.clone());
                    }
                    Some(owned)
                }
                Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                    return Err(error);
                }
                Err(error) => {
                    losses.push(TopSolidLossCode::MetadataUnreadable.note(format!(
                        "TopSolid 6 CFB stream `{path}` could not be read: {error}"
                    )));
                    None
                }
            }
        };

        streams.push(CfbStreamRecord {
            path,
            size,
            role,
            bytes,
        });
    }

    Ok(OpenedContainer {
        source: OpenedSource::V6Cfb {
            streams,
            summary_info,
            doc_summary_info,
            stream_scan_capped,
        },
        losses,
    })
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

        if is_foreign_zip_member(&name) {
            return Ok(Confidence::No);
        }
        if is_exclusive_topsolid_member(&name) {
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
        let Some(next) = bytes::find(after, ZIP_LOCAL_SIG) else {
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

enum ZipClassification {
    Matched(Option<DocumentKindHint>),
    Unmatched,
}

fn classify_v7_zip(
    ctx: &DecodeContext<'_>,
    archive_view: View<'_>,
    snapshot: &ArchiveSnapshot<'_>,
) -> Result<ZipClassification, CodecError> {
    let mut has_exclusive_member = false;
    let mut has_signed_member = false;
    let mut has_asm_hint = false;
    let mut has_part_hint = false;

    for entry in snapshot.entries() {
        if entry.is_folder() {
            continue;
        }
        let name = entry.name.as_str();
        if is_foreign_zip_member(name) {
            return Ok(ZipClassification::Unmatched);
        }
        let lower = normalize_path(name).to_ascii_lowercase();
        if is_exclusive_topsolid_member(name) {
            has_exclusive_member = true;
        }
        if has_extension(&lower, "topasm")
            || lower.contains("assemblyconstraints")
            || lower.ends_with("/assembly.xml")
            || lower == "assembly.xml"
            || lower.ends_with("/occurrences.xml")
            || lower.starts_with("topsolid.cad.assembly/")
        {
            has_asm_hint = true;
        } else if has_extension(&lower, "topprt")
            || lower.ends_with("/part.xml")
            || lower == "part.xml"
            || lower.starts_with("topsolid.cad.design/")
        {
            has_part_hint = true;
        }

        if is_probeable_member_name(name) {
            if let Some(head) = probe_member_head(ctx, archive_view, entry)? {
                if metadata::looks_like_topsolid_member_prefix(&head) {
                    has_signed_member = true;
                    let mut flags = metadata::SubsystemFlags::default();
                    metadata::scan_subsystem_markers(&head, &mut flags);
                    if flags.has_assembly_document() || flags.has_assembly_constraints() {
                        has_asm_hint = true;
                    }
                    if flags.has_part_document() {
                        has_part_hint = true;
                    }
                }
            }
        }
    }

    if !has_exclusive_member && !has_signed_member {
        return Ok(ZipClassification::Unmatched);
    }

    let hint = if has_asm_hint {
        Some(DocumentKindHint::Assembly)
    } else if has_part_hint {
        Some(DocumentKindHint::Part)
    } else {
        None
    };

    Ok(ZipClassification::Matched(hint))
}

/// Reads bounded leading uncompressed bytes from a ZIP member for header probing.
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

fn has_topsolid_cfb_snapshot_evidence(snapshot: &CompoundSnapshot<'_>) -> bool {
    let mut has_topsolid = false;
    for entry in snapshot.entries() {
        let path = match entry {
            CompoundEntry::Stream(s) => s.path(),
            CompoundEntry::Storage(s) => s.path(),
        };
        if is_foreign_cfb_path(path) {
            return false;
        }
        if is_topsolid_cfb_path(path) {
            has_topsolid = true;
        }
    }
    has_topsolid
}

fn is_foreign_cfb_path(path: &str) -> bool {
    let lower = normalize_path(path).to_ascii_lowercase();
    if FOREIGN_CFB_MARKERS
        .iter()
        .chain(FOREIGN_OFFICE_CFB_MARKERS.iter())
        .any(|&marker| lower == marker || lower.starts_with(&format!("{marker}/")))
    {
        return true;
    }
    let first = lower.split('/').next().unwrap_or("");
    FOREIGN_CFB_MARKERS
        .iter()
        .chain(FOREIGN_OFFICE_CFB_MARKERS.iter())
        .any(|&marker| first == marker)
}

fn is_topsolid_cfb_path(path: &str) -> bool {
    let lower = normalize_path(path).to_ascii_lowercase();
    let first = lower.split('/').next().unwrap_or("");
    TOPSOLID_CFB_MARKERS
        .iter()
        .any(|&marker| lower == marker || first == marker)
}

/// Parses a structured `TopSolid` 7 or `TopSolid` 6 native binary stream header.
///
/// Strictly rejects plain prose text (e.g., `"TopSolid is a CAD system.\n"`).
pub(crate) fn parse_stream_header(bytes: &[u8]) -> Option<ParsedStreamHeader> {
    if bytes.len() < 12 {
        return None;
    }

    // 1. Binary magic envelopes: `TS7\0`, `TOP7`, `TOP6`, `MISSLER\0`.
    if bytes.starts_with(b"TS7\0") || bytes.starts_with(b"TOP7") {
        return parse_binary_magic_header(bytes, StreamGeneration::V7, "binary-v7");
    }
    if bytes.starts_with(b"TOP6") || bytes.starts_with(b"MISSLER\0") {
        return parse_binary_magic_header(bytes, StreamGeneration::V6, "binary-v6");
    }

    // 2. Structured text/NUL headers opening with `TopSolid` or `Missler`.
    let starts_topsolid = bytes.starts_with(b"TopSolid") || bytes.starts_with(b"TOPSOLID");
    let starts_missler = bytes.starts_with(b"Missler") || bytes.starts_with(b"MISSLER");
    if !starts_topsolid && !starts_missler {
        return None;
    }
    let prefix_len = if starts_topsolid { 8 } else { 7 };
    let sep = *bytes.get(prefix_len)?;
    if !matches!(sep, b' ' | b':' | b'-' | b'/' | b'.' | 0 | b'6' | b'7') {
        return None;
    }

    let (raw_line, body_offset, has_terminator) = extract_header_line(bytes);
    if !has_terminator {
        return None;
    }

    let tokens = tokenize_header(raw_line);
    if tokens.len() < 2 {
        return None;
    }

    // Reject prose sentences (require structured format/version markers).
    let mut generation: Option<StreamGeneration> = None;
    let mut kind_hint: Option<DocumentKindHint> = None;
    let mut version: Option<String> = None;
    let mut has_structured_tag = false;

    for token in &tokens {
        let lower = token.to_ascii_lowercase();
        if lower == "topsolid7"
            || lower == "topsolid.cad"
            || lower == "topsolid.cad.design"
            || lower == "topsolid.cad.assembly"
            || lower == "topsolid.kernel"
            || lower == "topsolid.pdm"
            || lower == "v7"
            || lower == "7"
            || lower.starts_with("7.")
            || lower.starts_with("v7.")
        {
            generation = Some(StreamGeneration::V7);
            has_structured_tag = true;
            if (lower.starts_with("7.") || lower.starts_with("v7.")) && version.is_none() {
                version = Some(token.trim_start_matches(['v', 'V']).to_owned());
            }
            if lower == "topsolid.cad.assembly" {
                kind_hint = Some(DocumentKindHint::Assembly);
            } else if lower == "topsolid.cad.design" && kind_hint.is_none() {
                kind_hint = Some(DocumentKindHint::Part);
            }
        } else if lower == "topprt" || lower == "partdocument" {
            generation.get_or_insert(StreamGeneration::V7);
            kind_hint = Some(DocumentKindHint::Part);
            has_structured_tag = true;
        } else if lower == "topasm" || lower == "assemblydocument" {
            generation.get_or_insert(StreamGeneration::V7);
            kind_hint = Some(DocumentKindHint::Assembly);
            has_structured_tag = true;
        } else if lower == "topsolid6"
            || lower == "topsolidv6"
            || lower == "top6"
            || lower == "v6"
            || lower == "6"
            || lower.starts_with("6.")
            || lower.starts_with("v6.")
        {
            generation = Some(StreamGeneration::V6);
            has_structured_tag = true;
            if (lower.starts_with("6.") || lower.starts_with("v6.")) && version.is_none() {
                version = Some(token.trim_start_matches(['v', 'V']).to_owned());
            }
        }
    }

    if !has_structured_tag {
        return None;
    }
    let generation = generation?;

    // Reject prose lines that happen to mention a version number in an English sentence.
    if tokens.iter().any(|t| {
        let l = t.to_ascii_lowercase();
        matches!(
            l.as_str(),
            "is" | "was" | "are" | "the" | "from" | "software"
        )
    }) {
        return None;
    }

    let application = match generation {
        StreamGeneration::V7 => Some("TopSolid 7".to_owned()),
        StreamGeneration::V6 => Some("Missler TopSolid 6".to_owned()),
    };

    Some(ParsedStreamHeader {
        generation,
        kind_hint,
        framing: match generation {
            StreamGeneration::V7 => "stream-v7",
            StreamGeneration::V6 => "stream-v6",
        },
        version,
        application,
        header_line: metadata::sanitize_value(&String::from_utf8_lossy(raw_line)),
        body_offset,
    })
}

fn parse_binary_magic_header(
    bytes: &[u8],
    generation: StreamGeneration,
    framing: &'static str,
) -> Option<ParsedStreamHeader> {
    let head_len = bytes.len().min(MAX_HEADER_LINE_BYTES);
    let head = &bytes[..head_len];
    let lower_ascii: String = head
        .iter()
        .map(|&b| {
            if (0x20..=0x7e).contains(&b) {
                char::from(b.to_ascii_lowercase())
            } else {
                ' '
            }
        })
        .collect();

    let has_brand = lower_ascii.contains("topsolid")
        || lower_ascii.contains("missler")
        || lower_ascii.contains("topprt")
        || lower_ascii.contains("topasm")
        || (generation == StreamGeneration::V6 && lower_ascii.contains("top6"));
    if !has_brand {
        return None;
    }

    let kind_hint = if generation == StreamGeneration::V7 {
        if lower_ascii.contains("topasm")
            || lower_ascii.contains("assemblydocument")
            || lower_ascii.contains("topsolid.cad.assembly")
        {
            Some(DocumentKindHint::Assembly)
        } else if lower_ascii.contains("topprt")
            || lower_ascii.contains("partdocument")
            || lower_ascii.contains("topsolid.cad.design")
        {
            Some(DocumentKindHint::Part)
        } else {
            None
        }
    } else {
        None
    };

    let version = extract_version_token(&lower_ascii, generation);
    let header_end = bytes::find_byte(head, b'\n')
        .and_then(|p| p.checked_add(1))
        .unwrap_or_else(|| head_len.min(64));

    let application = match generation {
        StreamGeneration::V7 => Some("TopSolid 7".to_owned()),
        StreamGeneration::V6 => Some("Missler TopSolid 6".to_owned()),
    };

    Some(ParsedStreamHeader {
        generation,
        kind_hint,
        framing,
        version,
        application,
        header_line: metadata::sanitize_value(&lower_ascii[..lower_ascii.len().min(128)]),
        body_offset: header_end,
    })
}

fn extract_version_token(lower_ascii: &str, generation: StreamGeneration) -> Option<String> {
    let prefix = match generation {
        StreamGeneration::V7 => "7.",
        StreamGeneration::V6 => "6.",
    };
    for word in lower_ascii.split_whitespace().take(MAX_HEADER_TOKENS) {
        let cleaned = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        let trimmed = cleaned.strip_prefix('v').unwrap_or(cleaned);
        if trimmed.starts_with(prefix)
            && trimmed.len() >= 3
            && trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return Some(trimmed.to_owned());
        }
    }
    None
}

fn extract_header_line(bytes: &[u8]) -> (&[u8], usize, bool) {
    let cap = bytes.len().min(MAX_HEADER_LINE_BYTES);
    let window = &bytes[..cap];

    // Check for `\n` first; otherwise handle NUL-delimited header blocks like `TopSolid\0V7.18\0TopPrt\0`.
    if let Some(nl) = bytes::find_byte(window, b'\n') {
        let end = window
            .get(..nl)
            .and_then(|s| s.strip_suffix(b"\r"))
            .map_or(nl, <[u8]>::len);
        let next = nl.checked_add(1).unwrap_or(window.len());
        return (&window[..end], next, true);
    }

    if let Some(first_nul) = bytes::find_byte(window, 0) {
        // Consume up to 4 short NUL-delimited ASCII header tokens if present.
        let mut cursor = first_nul.checked_add(1).unwrap_or(window.len());
        let mut count = 1usize;
        while count < 4 && cursor < window.len() {
            let Some(next_nul) = bytes::find_from(window, &[0], cursor) else {
                break;
            };
            let segment = &window[cursor..next_nul];
            if segment.is_empty()
                || segment.len() > 64
                || !segment.iter().all(|&b| (0x20..=0x7e).contains(&b))
            {
                break;
            }
            // Stop before key=value metadata records.
            if bytes::contains(segment, b"=") || bytes::contains(segment, b":") {
                break;
            }
            let Some(next_cursor) = next_nul.checked_add(1) else {
                break;
            };
            cursor = next_cursor;
            let Some(next_count) = count.checked_add(1) else {
                break;
            };
            count = next_count;
        }
        return (&window[..cursor], cursor, true);
    }

    (window, cap, false)
}

fn tokenize_header(line: &[u8]) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for &b in line {
        if tokens.len() >= MAX_HEADER_TOKENS {
            break;
        }
        if b == b' ' || b == b'\t' || b == 0 || b == b'/' || b == b';' || b == b',' {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else if (0x20..=0x7e).contains(&b) {
            current.push(char::from(b));
        }
    }
    if !current.is_empty() && tokens.len() < MAX_HEADER_TOKENS {
        tokens.push(current);
    }
    tokens
}

/// Maps a `TopSolid` 7 ZIP member path to its [`ContainerRole`].
pub(crate) fn zip_entry_role(name: &str) -> ContainerRole {
    let normalized = normalize_path(name);
    if name.ends_with('/') || normalized.ends_with('/') {
        return ContainerRole::Directory;
    }
    let lower = normalized.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or("");
    if base.contains("manifest") || base == "[content_types].xml" || has_extension(&lower, "rels") {
        return ContainerRole::Manifest;
    }
    if has_extension(&lower, "x_t")
        || has_extension(&lower, "x_b")
        || has_extension(&lower, "xmt_txt")
        || has_extension(&lower, "xmt_bin")
        || lower.contains("parasolid")
    {
        return ContainerRole::ParasolidStream;
    }
    if lower.contains("brep") || has_extension(&lower, "topprt") || has_extension(&lower, "topasm")
    {
        return ContainerRole::Brep;
    }
    if lower.contains("feature") || lower.contains("history") || lower.contains("operation") {
        return ContainerRole::ModelData;
    }
    if lower.contains("pdm")
        || lower.contains("properties")
        || lower == "docprops/core.xml"
        || lower == "docprops/app.xml"
    {
        return ContainerRole::Properties;
    }
    if lower.contains("preview") || lower.contains("thumb") {
        return ContainerRole::PreviewImage;
    }
    if has_extension(&lower, "png")
        || has_extension(&lower, "jpg")
        || has_extension(&lower, "jpeg")
        || has_extension(&lower, "bmp")
    {
        return ContainerRole::Image;
    }
    if lower.contains("assembly") || lower.contains("constraint") || lower.contains("occurrence") {
        return ContainerRole::Document;
    }
    if has_extension(&lower, "xml") || lower.contains("header") || lower.contains("metadata") {
        return ContainerRole::Metadata;
    }
    ContainerRole::Other
}

/// Maps a `TopSolid` 6 CFB stream path to its [`ContainerRole`].
pub(crate) fn cfb_entry_role(path: &str) -> ContainerRole {
    if path == SUMMARY_INFO_STREAM || path == DOC_SUMMARY_INFO_STREAM {
        return ContainerRole::Properties;
    }
    let lower = normalize_path(path).to_ascii_lowercase();
    if lower.contains("parasolid") || has_extension(&lower, "x_t") || has_extension(&lower, "x_b") {
        return ContainerRole::ParasolidStream;
    }
    if lower.contains("brep") || lower.contains("model") {
        return ContainerRole::Brep;
    }
    if lower.contains("preview") || lower.contains("thumb") {
        return ContainerRole::PreviewImage;
    }
    if lower.contains("header") || lower.contains("meta") {
        return ContainerRole::Metadata;
    }
    if lower.contains("pdm") || lower.contains("prop") {
        return ContainerRole::Properties;
    }
    ContainerRole::CompoundStream
}

/// Resolves the final [`TopSolidDialect`] from container framing and scanned
/// document/assembly markers.
pub(crate) fn resolve_dialect(
    source: &OpenedSource<'_>,
    flags: metadata::SubsystemFlags,
) -> TopSolidDialect {
    match source {
        OpenedSource::V6Cfb { .. } => TopSolidDialect::V6,
        OpenedSource::BinaryStream { header, .. } => match header.generation {
            StreamGeneration::V6 => TopSolidDialect::V6,
            StreamGeneration::V7 => match header.kind_hint {
                Some(DocumentKindHint::Assembly) => TopSolidDialect::V7Asm,
                Some(DocumentKindHint::Part) => TopSolidDialect::V7Part,
                None => {
                    if flags.has_assembly_document() || flags.has_assembly_constraints() {
                        TopSolidDialect::V7Asm
                    } else {
                        TopSolidDialect::V7Part
                    }
                }
            },
        },
        OpenedSource::V7Zip { kind_hint, .. } => match kind_hint {
            Some(DocumentKindHint::Assembly) => TopSolidDialect::V7Asm,
            Some(DocumentKindHint::Part) if !flags.has_assembly_document() => {
                TopSolidDialect::V7Part
            }
            _ => {
                if flags.has_assembly_document() || flags.has_assembly_constraints() {
                    TopSolidDialect::V7Asm
                } else {
                    TopSolidDialect::V7Part
                }
            }
        },
    }
}
