// SPDX-License-Identifier: Apache-2.0
//! Kubotek `KeyCreator` / CADKEY (`.ckd`) container detection, strict
//! disambiguation, CFB directory inspection, and binary header parsing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_container::compound::ledger::{stream_part, StreamLedger};
use cadmpeg_container::compound::{
    CompoundClassId, CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
};
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::acis::{self, AcisSegment};
use crate::loss::CkdLossCode;
use crate::metadata::{self, CkdMetadata, DOC_SUMMARY_INFO_STREAM, SUMMARY_INFO_STREAM};

/// The units that the scale of a header can name, and how far the rounded
/// scale can be from the factor of its unit, as a share of the factor.
const HEADER_UNITS: [UnitSymbol; 4] = [
    UnitSymbol::Mm,
    UnitSymbol::In,
    UnitSymbol::Cm,
    UnitSymbol::M,
];
const EPS_HEADER_SCALE: f64 = 1.0e-4;

const CFB_MAGIC: &[u8; 8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

// IronCAD root CLSIDs excluded explicitly during CFB disambiguation.
const IRONCAD_SCENE_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x0002_c52b,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);
const IRONCAD_DRAWING_CLASS: CompoundClassId = CompoundClassId::from_guid(
    0x0002_c52c,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

// Solid Edge document / family CLSIDs excluded explicitly.
const SOLIDEDGE_CLASSES: [CompoundClassId; 4] = [
    CompoundClassId::from_guid(
        0x23c5_2e80,
        0x4698,
        0x11ce,
        [0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e, 0x02],
    ),
    CompoundClassId::from_guid(
        0xdd85_22e0,
        0x2375,
        0x11d0,
        [0xac, 0x05, 0x08, 0x00, 0x36, 0xfd, 0x18, 0x02],
    ),
    CompoundClassId::from_guid(
        0x00c6_bf00,
        0x483b,
        0x11ce,
        [0x95, 0x1a, 0x08, 0x00, 0x36, 0x01, 0xbe, 0x52],
    ),
    CompoundClassId::from_guid(
        0x04d6_13a0,
        0xa322,
        0x40b5,
        [0xa2, 0xa4, 0x36, 0xca, 0x0d, 0xe6, 0xf5, 0xd9],
    ),
];

/// Foreign OLE2 storage/stream markers that MUST never classify as CKD.
const FOREIGN_CFB_MARKERS: &[&str] = &[
    // SolidWorks
    "SwXmlContents",
    "Contents/SwHeader",
    "Header2",
    "ThirdPty",
    "PreviewPNG",
    "DesignBinder",
    "SwDocMgr",
    // Autodesk Inventor
    "RSeStorage",
    "RSeMetaStream",
    "RSeDb",
    "DesignTrackingProperties",
    "InventorSummaryInformation",
    "InventorDocumentSummaryInformation",
    // Alibre Design
    "SAB_DATA",
    "STEP_DATA",
    "DESIGN_PARAMETER_DATA",
    "AUTOGRAPH_DATA",
    "PROP_DATA",
    "DRAWING_SHEET_DATA",
    "DRAWING_WORKSPACE_DATA",
    // IronCAD
    "Shape Data",
    "Document Data",
    "Brep Data",
    "Shape Contents",
    "ICDrawing",
    "DrawingDocument",
    "Drawing Data",
    // Solid Edge
    "JSitesList",
    "PSMroots",
    "FamilyInfo",
    "FOAPublishData",
    "JDraftViewerInfo",
    // Autodesk Revit
    "BasicFileInfo",
    "RevitPreview4.0",
    "TransmissionData",
    "ProjectInformation",
    "PartAtom",
    // Autodesk Navisworks
    "LcUStream",
    "NavisWorks",
    "Navisworks",
    "NwdDocument",
    "NwcCache",
    // Bentley MicroStation DGN v8
    "Dgn~H",
    "Dgn^H",
    "Dgn~Mf",
    "Dgn-Md",
    "Dgn-Mh",
    "Dgn^Nm",
    "Dgn^Ix",
    // Siemens NX legacy CFB
    "UG_PART",
    // Microsoft Office / Visio / generic OLE packages
    "WordDocument",
    "Workbook",
    "Book",
    "PowerPoint Document",
    "Current User",
    "VisioDocument",
    "1Table",
    "0Table",
    "Equation Native",
    "Package",
];

/// Tier-1 exclusive `KeyCreator` / CADKEY OLE2 storage or stream names.
const EXCLUSIVE_CKD_CFB_MARKERS: &[&str] = &[
    "CADKEY",
    "KeyCreator",
    "Kubotek",
    "CKD",
    "CKDHeader",
    "CKDData",
    "CKDModel",
    "CKDPart",
    "CADKEYData",
    "CADKEYPart",
    "KeyCreatorData",
    "KeyCreatorPart",
    "KubotekData",
];

/// Tier-2 `KeyCreator` / CADKEY companion stream names that require
/// corroboration from a Tier-1 marker or vendor `SummaryInformation` metadata.
const COMPANION_CKD_CFB_MARKERS: &[&str] = &[
    "PartData",
    "ModelData",
    "ACIS",
    "ACISData",
    "AcisBodies",
    "EntityTable",
    "LevelTable",
    "LayoutData",
    "NotesData",
];

// resource-cap: MAX_HEADER_LINE_BYTES = 1
const MAX_HEADER_LINE_BYTES: usize = 1024;

// resource-cap: MAX_HEADER_TOKENS = 1
const MAX_HEADER_TOKENS: usize = 32;

// resource-cap: MAX_CFB_STREAM_BYTES = 2
const MAX_CFB_STREAM_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_CFB_STREAMS_SCANNED = 2
const MAX_CFB_STREAMS_SCANNED: usize = 128;

// resource-cap: MAX_CONTAINER_WORK = 4
const MAX_CONTAINER_WORK: usize = 256 * 1024;

// resource-cap: MAX_PROPERTY_SET_BYTES = 2
const MAX_PROPERTY_SET_BYTES: u64 = 2 * 1024 * 1024;

/// Physical framing of a `KeyCreator` / CADKEY `.ckd` container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerFraming {
    Cfb,
    Binary,
}

impl ContainerFraming {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Cfb => "cfb",
            Self::Binary => "binary",
        }
    }
}

/// One OLE2 CFBF directory entry summary retained for inspection/decode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CfbEntryInfo {
    pub(crate) path: String,
    pub(crate) is_storage: bool,
    pub(crate) size: u64,
}

/// Subsystem presence flags discovered from directory names and bounded body
/// scans.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubsystemFlags(u8);

impl SubsystemFlags {
    const ENTITY_TABLES: u8 = 1 << 0;
    const ACIS_BREP: u8 = 1 << 1;
    const LAYERS: u8 = 1 << 2;
    const LAYOUTS: u8 = 1 << 3;
    const NOTES: u8 = 1 << 4;

    pub(crate) const fn has_entity_tables(self) -> bool {
        (self.0 & Self::ENTITY_TABLES) != 0
    }

    pub(crate) const fn has_acis_brep(self) -> bool {
        (self.0 & Self::ACIS_BREP) != 0
    }

    pub(crate) const fn has_layers(self) -> bool {
        (self.0 & Self::LAYERS) != 0
    }

    pub(crate) const fn has_layouts(self) -> bool {
        (self.0 & Self::LAYOUTS) != 0
    }

    pub(crate) const fn has_notes(self) -> bool {
        (self.0 & Self::NOTES) != 0
    }

    fn set(&mut self, bit: u8) {
        self.0 |= bit;
    }
}

/// Parsed native binary `.ckd` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BinaryHeader {
    pub(crate) vendor: &'static str,
    pub(crate) version: Option<String>,
    pub(crate) header_line: String,
    pub(crate) body_offset: usize,
}

/// Opened and scanned `KeyCreator` / CADKEY container.
#[derive(Debug)]
pub(crate) struct OpenedCkd {
    pub(crate) framing: ContainerFraming,
    pub(crate) binary_header: Option<BinaryHeader>,
    pub(crate) cfb_entries: Vec<CfbEntryInfo>,
    pub(crate) metadata: CkdMetadata,
    pub(crate) acis_segments: Vec<AcisSegment>,
    pub(crate) subsystems: SubsystemFlags,
    pub(crate) payload_bytes: usize,
    pub(crate) scan_capped: bool,
    pub(crate) losses: Vec<LossNote>,
    /// The compound streams that are read and do not give their bytes.
    pub(crate) given_up: Vec<GivenUpPart>,
}

fn path_matches_marker(path: &str, marker: &str) -> bool {
    if path.eq_ignore_ascii_case(marker) {
        return true;
    }
    if path
        .get(..marker.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(marker))
        && path.as_bytes().get(marker.len()) == Some(&b'/')
    {
        return true;
    }
    path.split('/')
        .any(|segment| segment.eq_ignore_ascii_case(marker))
}

fn has_foreign_cfb_marker(
    any_path: impl Fn(&dyn Fn(&str) -> bool) -> bool,
    class: CompoundClassId,
) -> bool {
    if class == IRONCAD_SCENE_CLASS
        || class == IRONCAD_DRAWING_CLASS
        || SOLIDEDGE_CLASSES.contains(&class)
    {
        return true;
    }
    any_path(&|path| {
        if path
            .len()
            .checked_sub("-ResolvedFeatures".len())
            .and_then(|start| path.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case("-ResolvedFeatures"))
        {
            return true;
        }
        FOREIGN_CFB_MARKERS
            .iter()
            .any(|marker| path_matches_marker(path, marker))
    })
}

fn has_exclusive_ckd_marker(any_path: impl Fn(&dyn Fn(&str) -> bool) -> bool) -> bool {
    any_path(&|path| {
        EXCLUSIVE_CKD_CFB_MARKERS
            .iter()
            .any(|marker| path_matches_marker(path, marker))
    })
}

fn has_companion_ckd_marker(any_path: impl Fn(&dyn Fn(&str) -> bool) -> bool) -> bool {
    any_path(&|path| {
        COMPANION_CKD_CFB_MARKERS
            .iter()
            .any(|marker| path_matches_marker(path, marker))
    })
}

/// Content-based `KeyCreator` / CADKEY `.ckd` detection.
///
/// Strictly rejects `SolidWorks`, Inventor, Alibre, `IronCAD`, Solid Edge,
/// Revit, Navisworks, DGN v8, generic Office OLE2, ZIP archives, bare ACIS
/// streams, and plain prose text (`ckd:unknown` is refused).
pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let bytes = prefix.window();
    if bytes.len() < 8 {
        return Ok(Confidence::No);
    }

    if bytes.starts_with(CFB_MAGIC) {
        return detect_cfb(ctx, prefix);
    }

    if parse_binary_header(bytes).is_some() {
        return Ok(Confidence::High);
    }

    Ok(Confidence::No)
}

fn detect_cfb(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    let CompoundPrefixProbe::DirectoryEvidence { paths, root_class } =
        CompoundPrefixProbe::inspect(ctx, prefix)?
    else {
        return Ok(Confidence::No);
    };

    if has_foreign_cfb_marker(|pred| paths.any(pred), root_class) {
        return Ok(Confidence::No);
    }

    if has_exclusive_ckd_marker(|pred| paths.any(pred)) {
        return Ok(Confidence::High);
    }

    // Tier-2 companion streams (`PartData`, `ModelData`, `ACIS`, etc.) require
    // vendor corroboration in `\x05SummaryInformation` / `\x05DocumentSummaryInformation`.
    if has_companion_ckd_marker(|pred| paths.any(pred))
        && (paths.has(SUMMARY_INFO_STREAM) || paths.has(DOC_SUMMARY_INFO_STREAM))
    {
        match CompoundSnapshot::new(ctx, prefix) {
            Ok(snapshot) => {
                let meta = probe_cfb_summary_metadata(ctx, &snapshot, None)?;
                if meta.has_vendor_identity() {
                    return Ok(Confidence::High);
                }
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => {}
        }
    }

    Ok(Confidence::No)
}

/// Opens a `KeyCreator` / CADKEY `.ckd` container and optionally scans streams
/// and embedded ACIS segments when `!container_only`.
pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    container_only: bool,
) -> Result<OpenedCkd, CodecError> {
    let bytes = root.window();
    if bytes.len() < 8 {
        return Err(CodecError::WrongFormat(
            "input is too short to be a Kubotek KeyCreator / CADKEY (.ckd) file".to_owned(),
        ));
    }

    if bytes.starts_with(CFB_MAGIC) {
        return open_cfb(ctx, root, container_only);
    }

    if let Some(header) = parse_binary_header(bytes) {
        return Ok(open_binary(header, bytes, container_only));
    }

    Err(CodecError::WrongFormat(
        "input does not match a Kubotek KeyCreator / CADKEY OLE2 or binary .ckd container"
            .to_owned(),
    ))
}

fn open_cfb<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    container_only: bool,
) -> Result<OpenedCkd, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    let any_path =
        |pred: &dyn Fn(&str) -> bool| snapshot.entries().iter().any(|entry| pred(entry.path()));

    if has_foreign_cfb_marker(any_path, snapshot.root_class()) {
        return Err(CodecError::WrongFormat(
            "Compound File Binary container matches a non-KeyCreator format".to_owned(),
        ));
    }

    let has_exclusive = has_exclusive_ckd_marker(any_path);
    let has_companion = has_companion_ckd_marker(any_path);
    if !has_exclusive && !has_companion {
        return Err(CodecError::WrongFormat(
            "Compound File Binary container lacks KeyCreator / CADKEY directory markers".to_owned(),
        ));
    }

    let mut losses = Vec::new();
    let mut ledger = StreamLedger::default();
    let mut meta = probe_cfb_summary_metadata(ctx, &snapshot, Some((&mut ledger, &mut losses)))?;
    if !has_exclusive && !meta.has_vendor_identity() {
        return Err(CodecError::WrongFormat(
            "Compound File Binary container lacks KeyCreator / CADKEY vendor evidence".to_owned(),
        ));
    }

    let mut cfb_entries = Vec::new();
    let mut subsystems = SubsystemFlags::default();
    let mut total_stream_bytes = 0usize;

    for entry in snapshot.entries() {
        match entry {
            CompoundEntry::Storage(storage) => {
                classify_name_subsystems(storage.path(), &mut subsystems);
                cfb_entries.push(CfbEntryInfo {
                    path: storage.path().to_owned(),
                    is_storage: true,
                    size: 0,
                });
            }
            CompoundEntry::Stream(stream) => {
                classify_name_subsystems(stream.path(), &mut subsystems);
                if let Ok(len) = usize::try_from(stream.logical_size()) {
                    if let Some(sum) = total_stream_bytes.checked_add(len) {
                        total_stream_bytes = sum;
                    }
                }
                cfb_entries.push(CfbEntryInfo {
                    path: stream.path().to_owned(),
                    is_storage: false,
                    size: stream.logical_size(),
                });
            }
        }
    }

    let mut acis_segments = Vec::new();
    let mut scan_capped = false;

    if !container_only {
        let budget_floor = total_stream_bytes
            .min(acis::MAX_ACIS_SCAN_BYTES)
            .checked_mul(2)
            .unwrap_or(MAX_CONTAINER_WORK);
        let work = WorkBudget::new(MAX_CONTAINER_WORK.max(budget_floor));
        let mut scanned_streams = 0usize;

        for entry in snapshot.entries() {
            let CompoundEntry::Stream(stream) = entry else {
                continue;
            };
            let path = stream.path();
            if path == SUMMARY_INFO_STREAM || path == DOC_SUMMARY_INFO_STREAM {
                continue;
            }
            if scanned_streams >= MAX_CFB_STREAMS_SCANNED {
                scan_capped = true;
                break;
            }
            let Some(next_scanned) = scanned_streams.checked_add(1) else {
                scan_capped = true;
                break;
            };
            scanned_streams = next_scanned;

            match read_bounded_stream(ctx, &snapshot, stream, MAX_CFB_STREAM_BYTES)? {
                Ok(view) => {
                    let data = view.window();
                    scan_payload_subsystems(data, &mut subsystems);
                    let mut stream_meta = CkdMetadata::default();
                    metadata::extract_key_value_metadata(data, &mut stream_meta);
                    meta.merge_missing(&stream_meta);
                    if acis::probe_stream(path, data, &work, &mut acis_segments) {
                        scan_capped = true;
                    }
                }
                Err(reason) => give_up(&mut ledger, &snapshot, stream, reason)?,
            }
        }

        if !acis_segments.is_empty() {
            subsystems.set(SubsystemFlags::ACIS_BREP);
            infer_units_from_acis(&acis_segments, &mut meta);
        }
        if scan_capped {
            losses.push(CkdLossCode::ScanCapped.note(
                "KeyCreator / CADKEY stream or embedded ACIS scan hit its bounded work/stream cap",
            ));
        }
    }

    let deviations: Vec<LossNote> = snapshot
        .deviation_notes(|id| ledger.failure(id).is_some())
        .map(|note| CkdLossCode::ContainerNoncanonical.note(note))
        .collect();
    losses.splice(0..0, deviations);
    let given_up = ledger.give_ups(ctx, false)?;

    Ok(OpenedCkd {
        framing: ContainerFraming::Cfb,
        binary_header: None,
        cfb_entries,
        metadata: meta,
        acis_segments,
        subsystems,
        payload_bytes: total_stream_bytes,
        scan_capped,
        losses,
        given_up,
    })
}

fn open_binary(header: BinaryHeader, bytes: &[u8], container_only: bool) -> OpenedCkd {
    let body_start = header.body_offset.min(bytes.len());
    let body = bytes.get(body_start..).unwrap_or(&[]);
    let mut meta = CkdMetadata {
        application: Some(header.vendor.to_owned()),
        application_version: header.version.clone(),
        ..CkdMetadata::default()
    };

    let mut acis_segments = Vec::new();
    let mut subsystems = SubsystemFlags::default();
    let mut scan_capped = false;
    let mut losses = Vec::new();

    if !container_only {
        metadata::extract_key_value_metadata(body, &mut meta);
        scan_payload_subsystems(body, &mut subsystems);

        let budget_floor = body
            .len()
            .min(acis::MAX_ACIS_SCAN_BYTES)
            .checked_mul(2)
            .unwrap_or(MAX_CONTAINER_WORK);
        let work = WorkBudget::new(MAX_CONTAINER_WORK.max(budget_floor));
        if acis::probe_stream("body", body, &work, &mut acis_segments) {
            scan_capped = true;
        }
        if !acis_segments.is_empty() {
            subsystems.set(SubsystemFlags::ACIS_BREP);
            infer_units_from_acis(&acis_segments, &mut meta);
        }
        if scan_capped {
            losses.push(CkdLossCode::ScanCapped.note(
                "KeyCreator / CADKEY binary body scan hit its bounded work or ACIS segment cap",
            ));
        }
    }

    OpenedCkd {
        framing: ContainerFraming::Binary,
        binary_header: Some(header),
        cfb_entries: Vec::new(),
        metadata: meta,
        acis_segments,
        subsystems,
        payload_bytes: body.len(),
        scan_capped,
        losses,
        given_up: Vec::new(),
    }
}

fn probe_cfb_summary_metadata<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    mut reports: Option<(&mut StreamLedger<'a>, &mut Vec<LossNote>)>,
) -> Result<CkdMetadata, CodecError> {
    let mut meta = CkdMetadata::default();
    for stream_name in [SUMMARY_INFO_STREAM, DOC_SUMMARY_INFO_STREAM] {
        let Some(entry) = snapshot.stream(stream_name) else {
            continue;
        };
        match read_bounded_stream(ctx, snapshot, entry, MAX_PROPERTY_SET_BYTES)? {
            Ok(view) => {
                metadata::parse_ole_property_set(
                    stream_name,
                    view,
                    &mut meta,
                    reports.as_mut().map(|(_, losses)| &mut **losses),
                );
            }
            Err(reason) => {
                if let Some((ledger, _)) = reports.as_mut() {
                    give_up(ledger, snapshot, entry, reason)?;
                }
            }
        }
    }
    Ok(meta)
}

/// Gives up the stream `entry`, which does not give its bytes because of `reason`.
fn give_up<'a>(
    ledger: &mut StreamLedger<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    reason: String,
) -> Result<(), CodecError> {
    let part = |bytes| stream_part("ckd", cadmpeg_ir::stream_name!("ckd:"), entry, bytes);
    ledger.inventory(
        snapshot,
        entry,
        part,
        Some(&CodecError::NotImplemented(reason)),
    )
}

fn read_bounded_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    max_bytes: u64,
) -> Result<Result<View<'a>, String>, CodecError> {
    let length = entry.logical_size();
    if length > max_bytes {
        return Ok(Err(format!(
            "CFB stream `{}` ({length} bytes) exceeds admission bound ({max_bytes} bytes)",
            entry.path()
        )));
    }
    if let Some(chain_err) = entry.chain_error() {
        return Ok(Err(format!(
            "CFB stream `{}` has a damaged sector chain ({chain_err})",
            entry.path()
        )));
    }
    match ctx.run_part(|| snapshot.open(ctx, entry))? {
        Ok(view) => Ok(Ok(view)),
        Err(error) => Ok(Err(format!(
            "CFB stream `{}` could not be opened: {error}",
            entry.path()
        ))),
    }
}

/// Parses an explicit CADKEY / `KeyCreator` / Kubotek native binary `.ckd`
/// header at offset 0.
///
/// Accepts structured binary framing signatures such as:
/// - `KeyCreator CKD V2024\n...`
/// - `KeyCreator\0CKD\02024.0\0...`
/// - `CADKEY CKD V19.0\0...`
/// - `CADKEY-CKD:21.0\n...`
/// - `Kubotek KeyCreator CKD 2024\0...`
/// - `CKD\0CADKEY\0...` / `CKD\0KeyCreator\0...`
///
/// Strictly rejects plain English prose and unrelated formats.
pub(crate) fn parse_binary_header(bytes: &[u8]) -> Option<BinaryHeader> {
    if bytes.starts_with(b"CKD\0") {
        return parse_ckd_nul_binary_header(bytes);
    }

    let (vendor, prefix_len) =
        if bytes.starts_with(b"KeyCreator") || bytes.starts_with(b"KEYCREATOR") {
            ("Kubotek KeyCreator", "KeyCreator".len())
        } else if bytes.starts_with(b"CADKEY") {
            ("CADKEY", "CADKEY".len())
        } else if bytes.starts_with(b"Kubotek") || bytes.starts_with(b"KUBOTEK") {
            ("Kubotek KeyCreator", "Kubotek".len())
        } else {
            return None;
        };

    let sep = *bytes.get(prefix_len)?;
    if !matches!(sep, b' ' | b'-' | b'_' | b':' | b'/' | b'\0') {
        return None;
    }

    // NUL-framed binary header: e.g. `KeyCreator\0CKD\0V2024\0<payload>`
    if sep == b'\0' {
        return parse_vendor_nul_header(bytes, vendor, prefix_len);
    }

    let (raw_line, body_offset) = extract_header_line(bytes);
    // Require an explicit terminator (\n, \r\n, or \0) so bare prose lines do
    // not match without framing.
    if body_offset <= raw_line.len() {
        return None;
    }
    let line = std::str::from_utf8(raw_line).ok()?;
    let after_sep = line.get(prefix_len.checked_add(1)?..)?;

    let tokens: Vec<&str> = after_sep
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ':' | '-' | '_' | '/'))
        .filter(|t| !t.is_empty())
        .take(MAX_HEADER_TOKENS)
        .collect();

    if tokens.is_empty() {
        return None;
    }

    let mut has_ckd_tag = false;
    let mut has_secondary_vendor = false;
    let mut version = None;

    for (idx, token) in tokens.iter().enumerate() {
        if token.eq_ignore_ascii_case("ckd")
            || (idx == 0
                && (token.eq_ignore_ascii_case("prt") || token.eq_ignore_ascii_case("part")))
        {
            has_ckd_tag = true;
        } else if token.eq_ignore_ascii_case("keycreator")
            || token.eq_ignore_ascii_case("cadkey")
            || token.eq_ignore_ascii_case("kubotek")
        {
            has_secondary_vendor = true;
        } else if version.is_none() {
            let trimmed = token.strip_prefix(['v', 'V']).unwrap_or(token);
            if metadata::is_version_token(trimmed) {
                version = Some(trimmed.to_owned());
            }
        }
    }

    // For `Kubotek`, require either `CKD` or `KeyCreator`/`CADKEY` alongside a
    // CKD tag or version token. For `CADKEY` / `KeyCreator`, require an
    // explicit `CKD`/`PRT`/`PART` tag OR a version token immediately at token 0
    // (e.g. `CADKEY V19.0\0` or `KeyCreator CKD 2024\n`), rejecting prose like
    // `"CADKEY is a 3D CAD system.\n"`.
    let first_is_version = tokens.first().is_some_and(|t| {
        let trimmed = t.strip_prefix(['v', 'V']).unwrap_or(t);
        metadata::is_version_token(trimmed)
    });
    let valid = if bytes.starts_with(b"Kubotek") || bytes.starts_with(b"KUBOTEK") {
        has_ckd_tag || (has_secondary_vendor && version.is_some())
    } else {
        has_ckd_tag || first_is_version
    };

    if !valid {
        return None;
    }

    Some(BinaryHeader {
        vendor,
        version,
        header_line: sanitize_ascii(raw_line),
        body_offset,
    })
}

fn parse_vendor_nul_header(
    bytes: &[u8],
    vendor: &'static str,
    prefix_len: usize,
) -> Option<BinaryHeader> {
    let scan_end = bytes.len().min(MAX_HEADER_LINE_BYTES);
    let rest_start = prefix_len.checked_add(1)?;
    let rest = bytes.get(rest_start..scan_end)?;
    let first_end = rest.iter().position(|&b| b == 0)?;
    let first_str = std::str::from_utf8(rest.get(..first_end)?).ok()?;

    let is_tag = first_str.eq_ignore_ascii_case("ckd")
        || first_str.eq_ignore_ascii_case("part")
        || first_str.eq_ignore_ascii_case("prt")
        || first_str.eq_ignore_ascii_case("keycreator")
        || first_str.eq_ignore_ascii_case("cadkey");
    let first_ver = first_str.strip_prefix(['v', 'V']).unwrap_or(first_str);
    let is_ver = metadata::is_version_token(first_ver);
    if !is_tag && !is_ver {
        return None;
    }

    let mut cursor = prefix_len
        .checked_add(1)?
        .checked_add(first_end)?
        .checked_add(1)?;
    let mut version = is_ver.then(|| first_ver.to_owned());

    if version.is_none() {
        if let Some(after_first) = bytes.get(cursor..scan_end) {
            if let Some(ver_end) = after_first.iter().position(|&b| b == 0) {
                if let Some(ver_bytes) = after_first.get(..ver_end) {
                    if let Ok(ver_str) = std::str::from_utf8(ver_bytes) {
                        let trimmed = ver_str.strip_prefix(['v', 'V']).unwrap_or(ver_str);
                        if metadata::is_version_token(trimmed) {
                            version = Some(trimmed.to_owned());
                            cursor = cursor.checked_add(ver_end)?.checked_add(1)?;
                        }
                    }
                }
            }
        }
    }

    Some(BinaryHeader {
        vendor,
        version,
        header_line: format!("{vendor} {first_str}"),
        body_offset: cursor,
    })
}

fn parse_ckd_nul_binary_header(bytes: &[u8]) -> Option<BinaryHeader> {
    let probe_end = bytes.len().min(64);
    let probe = bytes.get(4..probe_end)?;
    let vendor = if find_subslice(probe, b"KeyCreator").is_some()
        || find_subslice(probe, b"KEYCREATOR").is_some()
        || find_subslice(probe, b"Kubotek").is_some()
    {
        "Kubotek KeyCreator"
    } else if find_subslice(probe, b"CADKEY").is_some() {
        "CADKEY"
    } else {
        return None;
    };

    let (raw_line, body_offset) = extract_header_line(bytes.get(4..)?);
    let full_offset = 4usize.checked_add(body_offset)?;
    let version = std::str::from_utf8(raw_line)
        .ok()
        .and_then(metadata::extract_version_from_app_name);

    Some(BinaryHeader {
        vendor,
        version,
        header_line: format!("CKD {}", sanitize_ascii(raw_line)),
        body_offset: full_offset.min(bytes.len()),
    })
}

fn classify_name_subsystems(path: &str, flags: &mut SubsystemFlags) {
    let lower = path.to_ascii_lowercase();
    if lower.contains("partdata")
        || lower.contains("modeldata")
        || lower.contains("entity")
        || lower.contains("cadkey")
        || lower.contains("keycreator")
        || lower.contains("ckd")
    {
        flags.set(SubsystemFlags::ENTITY_TABLES);
    }
    if lower.contains("acis") || lower.contains("brep") || lower.contains("solid") {
        flags.set(SubsystemFlags::ACIS_BREP);
    }
    if lower.contains("level") || lower.contains("layer") {
        flags.set(SubsystemFlags::LAYERS);
    }
    if lower.contains("layout") || lower.contains("drawing") || lower.contains("sheet") {
        flags.set(SubsystemFlags::LAYOUTS);
    }
    if lower.contains("note") || lower.contains("annot") || lower.contains("dim") {
        flags.set(SubsystemFlags::NOTES);
    }
}

fn scan_payload_subsystems(slice: &[u8], flags: &mut SubsystemFlags) {
    let capped = slice.get(..acis::MAX_ACIS_SCAN_BYTES).unwrap_or(slice);
    if contains_any(
        capped,
        &[
            b"EntityTable",
            b"PartData",
            b"ModelData",
            b"Wireframe",
            b"CKDEntity",
        ],
    ) {
        flags.set(SubsystemFlags::ENTITY_TABLES);
    }
    if contains_any(
        capped,
        &[
            b"ACIS BinaryFile",
            b"ASM BinaryFile",
            b"End-of-ACIS-data",
            b"AcisBody",
        ],
    ) {
        flags.set(SubsystemFlags::ACIS_BREP);
    }
    if contains_any(
        capped,
        &[
            b"LevelTable",
            b"LevelName",
            b"LayerTable",
            b"CKDLevel",
            b"Levels",
        ],
    ) {
        flags.set(SubsystemFlags::LAYERS);
    }
    if contains_any(
        capped,
        &[
            b"LayoutData",
            b"DrawingLayout",
            b"DetailView",
            b"PaperSpace",
            b"Layouts",
        ],
    ) {
        flags.set(SubsystemFlags::LAYOUTS);
    }
    if contains_any(
        capped,
        &[
            b"NotesData",
            b"NoteTable",
            b"DraftingNote",
            b"Dimensions",
            b"Annotations",
        ],
    ) {
        flags.set(SubsystemFlags::NOTES);
    }
}

fn infer_units_from_acis(segments: &[AcisSegment], meta: &mut CkdMetadata) {
    if meta.units.is_some() {
        return;
    }
    for seg in segments {
        let Some(raw) = seg.units_per_mm.as_deref() else {
            continue;
        };
        let Ok(scale) = raw.parse::<f64>() else {
            continue;
        };
        if let Some(unit) = UnitSymbol::from_canonical_scale(&HEADER_UNITS, scale, EPS_HEADER_SCALE)
        {
            meta.units = Some(unit.name().to_owned());
            return;
        }
    }
}

fn contains_any(haystack: &[u8], needles: &[&[u8]]) -> bool {
    needles
        .iter()
        .any(|needle| find_subslice(haystack, needle).is_some())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_header_line(bytes: &[u8]) -> (&[u8], usize) {
    let limit = bytes.len().min(MAX_HEADER_LINE_BYTES);
    let window = bytes.get(..limit).unwrap_or(bytes);
    for (idx, &b) in window.iter().enumerate() {
        if b == b'\n' {
            let line_end = match idx.checked_sub(1) {
                Some(prev) if window.get(prev) == Some(&b'\r') => prev,
                _ => idx,
            };
            let next = idx.checked_add(1).unwrap_or(window.len());
            return (window.get(..line_end).unwrap_or(window), next);
        }
        if b == 0 {
            let next = idx.checked_add(1).unwrap_or(window.len());
            return (window.get(..idx).unwrap_or(window), next);
        }
    }
    (window, limit)
}

fn sanitize_ascii(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &b in bytes.iter().take(256) {
        if (0x20..=0x7e).contains(&b) {
            out.push(char::from(b));
        } else if b == b'\t' {
            out.push(' ');
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::infer_units_from_acis;
    use crate::acis::{AcisSegment, AcisSegmentKind};
    use crate::metadata::CkdMetadata;

    fn unit(units_per_mm: &str) -> Option<String> {
        let segment = AcisSegment {
            stream: "synthetic".to_owned(),
            kind: AcisSegmentKind::AcisText,
            offset: 0,
            size: 0,
            save_format_version: None,
            units_per_mm: Some(units_per_mm.to_owned()),
            terminated: true,
        };
        let mut meta = CkdMetadata::default();
        infer_units_from_acis(&[segment], &mut meta);
        meta.units
    }

    /// The two limits of the inch: one part in ten thousand of 25.4 on each
    /// side.
    #[test]
    fn a_header_scale_names_its_unit_within_a_share_of_the_factor() {
        for scale in ["25.39747", "25.4", "25.40253"] {
            assert_eq!(unit(scale).as_deref(), Some("in"), "{scale}");
        }
        for scale in ["25.39745", "25.40255"] {
            assert_eq!(unit(scale), None, "{scale}");
        }
    }
}
