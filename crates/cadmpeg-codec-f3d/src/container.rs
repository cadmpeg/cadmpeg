// SPDX-License-Identifier: Apache-2.0
#![deny(clippy::disallowed_methods)]
//! Scan and classify Fusion `.f3d` and `.f3z` ZIP containers.
//!
//! [`scan`] retains the source archive, enumerates each entry, reads ASM headers
//! from `.smb` and `.smbh` B-rep streams, and locates their `delta_state`
//! history boundaries. Model geometry is selected from Design body-to-blob
//! bindings by [`crate::decode`]. [`select_history_brep`] independently locates
//! the stream whose header declares a history partition. Compatibility helpers
//! expose unique or legacy carrier sets for metadata reporting; model decode
//! uses the typed Design body-map catalog.

use cadmpeg_core::decode::u64_from_index;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};

use std::collections::BTreeMap;
#[cfg(test)]
use std::io::Read;

use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{
    ArenaClass, DecodeArena, DecodeCheckpoint, DecodeContext, LimitScope, ResourceLimit, View,
};
use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ContainerSummary;
use cadmpeg_ir::StreamName;
use std::sync::Arc;

use cadmpeg_asm::kernel_header::{BinaryHeader, KernelHeader};
use cadmpeg_asm::{acis_header, asm_header};

use crate::dialect::F3dDialect;
use crate::manifest;

// resource-cap: MAX_ARCHIVE_BYTES = N
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
use crate::zip_write::MAX_INFLATED_ENTRY_BYTES;

/// Top-level container entry holding the external-reference table.
pub(crate) const REDIRECTIONS_ENTRY: &str = "RedirectionsStream.dat";

/// The f3d marker substrings used for confident detection from a byte prefix
/// (ZIP local file headers store entry names in cleartext near the start).
pub(crate) const DETECT_MARKERS: &[&[u8]] = &[
    b"Breps.BlobParts",
    b"FusionAssetName",
    b"FusionDocType",
    b".smbh",
];
/// The kind of the part an archive entry gives up as.
pub(crate) const ENTRY_PART: &str = "archive-entry";

/// Marker names that distinguish a multi-document F3Z archive from a generic ZIP.
pub(crate) const F3Z_DETECT_MARKERS: &[&[u8]] =
    &[b"Manifest.json", b"DesignDescription.json", b".f3d"];

#[cfg(test)]
pub(crate) fn read_entry_bounded(
    entry: &mut impl Read,
    declared_size: u64,
    name: &str,
) -> Result<Vec<u8>, CodecError> {
    if declared_size > MAX_INFLATED_ENTRY_BYTES {
        return Err(CodecError::malformed(format_args!(
            "ZIP entry {name} exceeds the {MAX_INFLATED_ENTRY_BYTES}-byte inflated limit"
        )));
    }
    let mut bytes = Vec::new();
    let mut limited = Read::take(entry, MAX_INFLATED_ENTRY_BYTES + 1);
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        let read = limited.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    if u64_from_index(bytes.len()) > MAX_INFLATED_ENTRY_BYTES {
        return Err(CodecError::malformed(format_args!(
            "ZIP entry {name} exceeds the {MAX_INFLATED_ENTRY_BYTES}-byte inflated limit"
        )));
    }
    Ok(bytes)
}

/// Classify an entry by its name using the spec's naming families ([§1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#1-container-layer), [§6](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#6-geometry-carriers)).
pub(crate) fn classify(name: &str) -> ContainerRole {
    if name.ends_with('/') {
        return ContainerRole::Directory;
    }
    let base = name.rsplit('/').next().unwrap_or(name);
    if std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("smbh"))
    {
        ContainerRole::BrepSmbh
    } else if std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("smb"))
    {
        ContainerRole::BrepSmb
    } else if std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sat") || ext.eq_ignore_ascii_case("smt"))
    {
        ContainerRole::BrepText
    } else if name.ends_with(".protein") {
        ContainerRole::ProteinAssets
    } else if name.ends_with(".paramesh") {
        ContainerRole::Paramesh
    } else if name.ends_with(".dsgcfg") || name.ends_with(".dsgcfgrule") {
        ContainerRole::DesignConfig
    } else if base == "Manifest.dat" {
        ContainerRole::Manifest
    } else if base == "MetaStream.dat" {
        ContainerRole::Metastream
    } else if base == "BulkStream.dat" {
        ContainerRole::Bulkstream
    } else if base == "Properties.dat" {
        ContainerRole::Properties
    } else if name.contains("Previews/") {
        ContainerRole::Preview
    } else if name.contains("Images.BlobParts") {
        ContainerRole::Image
    } else if name.contains("OGS.BlobFolder/") {
        ContainerRole::OgsCache
    } else {
        ContainerRole::Other
    }
}

/// Payloads with no reader after the directory scan. A display scene and
/// its cached triangle buffers share the OGS folder.
fn scan_only(role: ContainerRole, name: &str) -> bool {
    if !matches!(
        role,
        ContainerRole::Preview | ContainerRole::OgsCache | ContainerRole::Other
    ) {
        return false;
    }
    !matches!(
        name,
        "Manifest.json"
            | "DesignDescription.json"
            | "ComponentReferenceData.json"
            | REDIRECTIONS_ENTRY
    ) && !name.ends_with("/OGS.BlobFolder/OGS/DefaultScene/world")
        && !name.ends_with(".irondoc")
        && !name.ends_with("MetaStream.dat")
        && !name.ends_with("BulkStream.dat")
        && !is_f3d_name(name)
        && !std::path::Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tsm") || ext.eq_ignore_ascii_case("f2d"))
}

/// The content classes an entry of `role` can hold.
fn held_classes(role: ContainerRole) -> &'static [ArenaClass] {
    match role {
        ContainerRole::Directory => &[],
        ContainerRole::DesignConfig => &[ArenaClass::Design],
        ContainerRole::Metastream | ContainerRole::Bulkstream => {
            &[ArenaClass::Model, ArenaClass::Design]
        }
        ContainerRole::Other => &ArenaClass::ALL,
        _ => &[ArenaClass::Model],
    }
}

/// Owned kernel framing for one BREP stream.
#[derive(Debug, Clone)]
pub(crate) enum KernelFraming {
    /// Autodesk Shape Manager binary framing.
    Asm {
        /// Parsed ASM header.
        header: BinaryHeader,
        /// Exact byte boundary between solved records and construction history.
        solved_record_limit: Option<usize>,
    },
    /// Spatial ACIS binary framing.
    Acis(BinaryHeader),
    /// Text kernel framing without a binary reference width.
    Text {
        /// Encoding-independent header metadata.
        header: KernelHeader,
        /// Family selected by the text terminator.
        terminator: cadmpeg_asm::sat::Terminator,
    },
}

impl KernelFraming {
    /// Borrow this owned framing as the shared dialect-classification input.
    pub(crate) fn as_header_ref(&self) -> cadmpeg_asm::dialect::KernelHeaderRef<'_> {
        match self {
            Self::Asm { header, .. } => cadmpeg_asm::dialect::KernelHeaderRef::Asm(header),
            Self::Acis(header) => cadmpeg_asm::dialect::KernelHeaderRef::Acis(header),
            Self::Text { header, terminator } => match terminator {
                cadmpeg_asm::sat::Terminator::Asm => {
                    cadmpeg_asm::dialect::KernelHeaderRef::TextAsm(header)
                }
                cadmpeg_asm::sat::Terminator::Acis => {
                    cadmpeg_asm::dialect::KernelHeaderRef::TextAcis(header)
                }
            },
        }
    }

    /// The ASM solved-record boundary, when present.
    pub(crate) fn solved_record_limit(&self) -> Option<usize> {
        match self {
            Self::Asm {
                solved_record_limit,
                ..
            } => *solved_record_limit,
            Self::Acis(_) | Self::Text { .. } => None,
        }
    }

    /// Metadata retained for ASM binary and text model reports.
    pub(crate) fn model_metadata(&self) -> Option<&KernelHeader> {
        match self {
            Self::Asm { header, .. } => Some(&header.metadata),
            Self::Text { header, .. } => Some(header),
            Self::Acis(_) => None,
        }
    }

    /// Return the header only when ASM framing owns it.
    pub(crate) fn asm_header(&self) -> Option<&BinaryHeader> {
        match self {
            Self::Asm { header, .. } => Some(header),
            Self::Acis(_) | Self::Text { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CachedHistoryHeaderIndex {
    pub(crate) preamble_offset: Option<usize>,
    pub(crate) preamble: Option<(i64, i64)>,
    pub(crate) states: Vec<cadmpeg_asm::history::DeltaStateHeader>,
}

#[derive(Debug, Clone)]
pub(crate) enum CachedHistoryHeader {
    Absent,
    Decoded(Arc<CachedHistoryHeaderIndex>),
}

const HISTORY_PREAMBLE: &[u8] = b"\x0d\x0ehistory_stream";
const DELTA_STATE_MARKER_LEN: usize = b"\x11\x0d\x0bdelta_state".len();

fn take_history_int(
    bytes: &[u8],
    position: &mut usize,
    tag: u8,
    width: cadmpeg_asm::kernel_header::RefWidth,
) -> Option<i64> {
    if bytes.get(*position) != Some(&tag) {
        return None;
    }
    let value = crate::bytes::int_at(bytes, *position + 1, width)?;
    *position += 1 + width.bytes();
    Some(value)
}

fn scan_history_header_index_from(
    bytes: &[u8],
    width: cadmpeg_asm::kernel_header::RefWidth,
    history_boundary: usize,
) -> Option<CachedHistoryHeaderIndex> {
    let start = if history_boundary > 0 {
        history_boundary - 1
    } else {
        0
    }
    .min(bytes.len());
    let tail = &bytes[start..];
    let preamble_offset =
        cadmpeg_core::bytes::find(tail, HISTORY_PREAMBLE).map(|offset| start + offset);
    let delta_offsets: Vec<usize> = cadmpeg_asm::history::delta_state_offsets(tail)
        .into_iter()
        .map(|offset| start + offset)
        .collect();
    let mut states = Vec::new();
    for offset in delta_offsets {
        let header = match cadmpeg_asm::history::read_delta_state_header(bytes, offset, width) {
            cadmpeg_asm::history::DeltaStateHeaderRead::Framed(header) => header,
            cadmpeg_asm::history::DeltaStateHeaderRead::Unframed => continue,
            cadmpeg_asm::history::DeltaStateHeaderRead::Invalid
                if bytes
                    .len()
                    .checked_sub(offset)
                    .is_none_or(|rest| rest <= DELTA_STATE_MARKER_LEN) =>
            {
                continue;
            }
            cadmpeg_asm::history::DeltaStateHeaderRead::Invalid => return None,
        };
        cadmpeg_asm::history::walk_bulletin_boards(bytes, header.body_start, width, |_| {})?;
        states.push(header);
    }
    if states.is_empty() {
        return None;
    }
    let preamble = preamble_offset.and_then(|offset| {
        let mut pos = offset + HISTORY_PREAMBLE.len();
        let size = take_history_int(bytes, &mut pos, 0x04, width)?;
        let duplicate = take_history_int(bytes, &mut pos, 0x04, width)?;
        let zero = take_history_int(bytes, &mut pos, 0x04, width)?;
        let entry_count = take_history_int(bytes, &mut pos, 0x04, width)?;
        (size == duplicate && zero == 0).then_some((size, entry_count))
    });
    Some(CachedHistoryHeaderIndex {
        preamble_offset,
        preamble,
        states,
    })
}

/// One decoded BREP stream's header facts, kept for the summary and decode
/// metadata.
#[derive(Debug, Clone)]
pub(crate) struct BrepFacts {
    /// Entry name.
    pub(crate) name: String,
    /// Uncompressed byte length.
    pub(crate) uncompressed_len: u64,
    /// Parsed ASM or ACIS framing, when either header matched.
    pub(crate) kernel: Option<KernelFraming>,
    pub(crate) empty_history: bool,
    /// SHA-256 (lowercase hex) of the decompressed stream.
    pub(crate) sha256: Sha256Digest,
    /// Byte offset where the ASM history partition begins, when known.
    pub(crate) history_boundary: Option<usize>,
    /// Pre-decoded header-only history index computed during container scan.
    pub(crate) cached_history_header: Option<CachedHistoryHeader>,
    /// True when the scan deferred inflating and inspecting this BREP entry
    /// until model selection chooses it.
    pub(crate) lazy: bool,
}

/// The manifest-level kind of a scanned Fusion archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum F3dContainerKind {
    /// One F3D document whose manifests select one Design asset folder.
    Document {
        /// Exact archive folder of the Design asset.
        design_asset_folder: String,
        /// Primary GUID of the Design asset's per-asset manifest.
        design_asset_guid: String,
        /// Sibling folder of the listed base that holds no `Manifest.dat` and
        /// lost the choice to the Design asset folder.
        shadowed_asset_folder: Option<String>,
        /// Dialect classified from the document manifest.
        matched: DialectMatch,
    },
    /// An outer F3Z archive whose `.f3d` members each carry their own
    /// manifests and Design asset.
    MultiDocument {
        /// Dialect classified from the outer archive manifests.
        matched: DialectMatch,
    },
}

impl F3dContainerKind {
    /// Primary dialect selected by this container kind's discriminants.
    pub(crate) fn dialect(&self) -> &DialectMatch {
        match self {
            Self::Document { matched, .. } | Self::MultiDocument { matched } => matched,
        }
    }
}

/// The full result of reading a Fusion ZIP: the entry list plus decoded BREP
/// facts. Shared by `inspect` and `decode`.
///
/// Stored entries borrow the root. A scan can only live as long as the
/// shortest-lived arena holding its decompressed entries.
pub(crate) struct ContainerScan<'a> {
    /// Complete source archive retained for byte-exact native replay.
    pub(crate) source_image: &'a [u8],
    /// Enumerated entries with classification.
    pub(crate) entries: Vec<ContainerEntry>,
    /// Directory lengths retained for archive-session member listing.
    pub(crate) archive_member_sizes: Vec<u64>,
    /// Decoded BREP stream facts, in archive order.
    pub(crate) breps: Vec<BrepFacts>,
    /// Each text B-rep's one admitted parse, shared by model and report paths.
    pub(crate) text_breps: std::collections::HashMap<String, TextBrepFraming>,
    /// Whether this ZIP is one F3D document or an outer F3Z archive.
    pub(crate) kind: F3dContainerKind,
    /// Optional manifest payloads rejected after their byte spans were admitted.
    pub(crate) manifest_diagnostics: Vec<manifest::MetadataDiagnostic>,
    pub(crate) manifest_reference_extension: Option<View<'a>>,
    pub(crate) manifest_lineage_urn: Option<String>,
    /// Archive members by document identity, set on an F3Z member scan.
    lineage_members: Option<Arc<dyn std::any::Any + Send + Sync>>,
    /// Optional archive entries the scan could not open.
    pub(crate) given_up: Vec<GivenUpPart>,
    /// The stream of the outer document that holds this archive, for a
    /// scanned F3Z member.
    stream: Option<StreamName>,
    /// The stored byte range of each entry in `source_image`, by archive path.
    stored_ranges: BTreeMap<String, cadmpeg_core::decode::ByteRange>,
    /// Design `BulkStream` record runs after the last indexed record, by
    /// entry name, with the stream's stored length. Their entry views end
    /// where the run starts; complete stored bytes remain in `source_image`.
    pub(crate) unindexed_record_runs: Vec<(String, crate::metastream::UnindexedRecordRun, usize)>,
    /// Entry payload views, keyed by archive path.
    inflated_entries: BTreeMap<String, View<'a>>,
    full_bulk_streams: BTreeMap<String, View<'a>>,
    protein_sources: Option<std::sync::Mutex<ProteinSources>>,
    archive: Option<Arc<ArchiveSnapshot<'a>>>,
    working_bytes: Option<u64>,
    deferred_members: BTreeMap<String, DecodeCheckpoint>,
    /// Deflated history BREP streams whose inflated bytes are re-read on
    /// demand into short-lived arenas rather than retained in `inflated_entries`.
    deferred_breps: BTreeMap<String, DecodeCheckpoint>,
    /// Entry indices per native scope key, in entry order.
    scope_entry_indices: std::collections::HashMap<String, Vec<usize>>,
    /// Parsed `MetaStream` entries, memoized for the scan's duration.
    metastream_cache: std::sync::Mutex<
        std::collections::HashMap<String, std::sync::Arc<crate::metastream::MetaStream>>,
    >,
    /// Indexed `BulkStream` record offsets, memoized per entry for the scan's duration.
    record_offsets_cache: std::sync::Mutex<
        std::collections::HashMap<String, std::sync::Arc<crate::metastream::IndexedRecordOffsets>>,
    >,
    /// Generic memoized optional values keyed by `(TypeId, key)` for the scan's duration.
    any_cache: std::sync::Mutex<AnyCacheMap>,
}

type AnyCacheEntry = Option<Arc<dyn std::any::Any + Send + Sync>>;
type AnyCacheMap = std::collections::HashMap<(std::any::TypeId, String), AnyCacheEntry>;

/// The framing outcome of one text B-rep member.
#[derive(Clone)]
pub(crate) enum TextBrepFraming {
    Parsed(Box<cadmpeg_asm::sat::TextStream>),
    Unframed(cadmpeg_asm::stream_error::StreamError),
    Malformed(cadmpeg_asm::stream_error::StreamError),
    UnsupportedLength(cadmpeg_asm::stream_error::StreamError),
}

type ProteinSources = BTreeMap<String, Arc<dyn std::any::Any + Send + Sync>>;

impl<'a> ContainerScan<'a> {
    pub(crate) fn fork(&self) -> Self {
        Self {
            source_image: self.source_image,
            entries: self.entries.clone(),
            archive_member_sizes: self.archive_member_sizes.clone(),
            breps: self.breps.clone(),
            text_breps: self.text_breps.clone(),
            kind: self.kind.clone(),
            manifest_diagnostics: self.manifest_diagnostics.clone(),
            manifest_reference_extension: self.manifest_reference_extension,
            manifest_lineage_urn: self.manifest_lineage_urn.clone(),
            lineage_members: self.lineage_members.clone(),
            given_up: self.given_up.clone(),
            stream: self.stream.clone(),
            stored_ranges: self.stored_ranges.clone(),
            unindexed_record_runs: self.unindexed_record_runs.clone(),
            inflated_entries: self.inflated_entries.clone(),
            full_bulk_streams: self.full_bulk_streams.clone(),
            protein_sources: self
                .protein_sources
                .as_ref()
                .map(|_| std::sync::Mutex::default()),
            archive: self.archive.clone(),
            working_bytes: self.working_bytes,
            deferred_members: self.deferred_members.clone(),
            deferred_breps: self.deferred_breps.clone(),
            scope_entry_indices: self.scope_entry_indices.clone(),
            metastream_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            record_offsets_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            any_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    pub(crate) fn set_lineage_members<T: Send + Sync + 'static>(&mut self, members: Arc<T>) {
        self.lineage_members = Some(members);
    }

    pub(crate) fn lineage_members<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.lineage_members
            .as_deref()
            .and_then(|any| any.downcast_ref::<T>())
    }

    /// Returns an entry payload retained during the single archive scan.
    pub(crate) fn entry_bytes(&self, name: &str) -> Result<&'a [u8], CodecError> {
        self.entry_view(name)
            .map(View::window)
            .ok_or_else(|| CodecError::malformed(format_args!("entry {name} not found")))
    }

    /// Returns an entry's payload view.
    pub(crate) fn entry_view(&self, name: &str) -> Option<View<'a>> {
        self.inflated_entries.get(name).copied()
    }

    pub(crate) fn cached_protein_slot<T: Default + Send + Sync + 'static>(
        &self,
        name: &str,
    ) -> Result<Option<Arc<T>>, CodecError> {
        self.protein_sources
            .as_ref()
            .map(|sources| {
                let mut sources = sources.lock().map_err(CodecError::malformed)?;
                let entry = sources
                    .entry(name.to_owned())
                    .or_insert_with(|| Arc::new(T::default()));
                Arc::clone(entry)
                    .downcast::<T>()
                    .map_err(|_| CodecError::malformed("protein cache type mismatch"))
            })
            .transpose()
    }

    pub(crate) fn rewrite_member<R: std::io::Read>(
        &self,
        name: &str,
        entry: &zip::read::ZipFile<'_, R>,
        allowance: u64,
    ) -> Result<&'a [u8], CodecError> {
        let size = entry.size();
        if size > MAX_INFLATED_ENTRY_BYTES {
            return Err(CodecError::malformed(format_args!(
                "ZIP entry {name} exceeds the {MAX_INFLATED_ENTRY_BYTES}-byte inflated limit"
            )));
        }
        if entry.compression() != zip::CompressionMethod::Stored && size > allowance {
            return Err(CodecError::NotImplemented(format!(
                "ZIP entry {name} declares {size} expanded bytes, past the                  {allowance}-byte per-expansion allowance of the session"
            )));
        }
        let expected = entry.data_start().and_then(|start| {
            start
                .checked_add(entry.compressed_size())
                .map(|end| cadmpeg_core::decode::ByteRange { start, end })
        });
        if expected.as_ref() != self.stored_ranges.get(name) || expected.is_none() {
            return Err(CodecError::malformed(format_args!(
                "ZIP entry {name}: its stored span differs from the admitted archive"
            )));
        }
        self.full_bulk_streams
            .get(name)
            .copied()
            .or_else(|| self.entry_view(name))
            .map(View::window)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "ZIP entry {name}: its payload could not be read"
                ))
            })
    }

    #[cfg(test)]
    pub(crate) fn retains_entry_payload(&self, name: &str) -> bool {
        self.inflated_entries.contains_key(name)
    }

    #[cfg(test)]
    pub(crate) fn archive_owner_count(&self) -> usize {
        self.archive.as_ref().map_or(0, Arc::strong_count)
    }

    pub(crate) fn declared_working_bytes(&self) -> Option<u64> {
        self.working_bytes
    }

    /// Whether the archive lists `name`, whether or not its payload is readable.
    pub(crate) fn lists_entry(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    pub(crate) fn has_entry(&self, name: &str) -> bool {
        self.inflated_entries.contains_key(name)
            || self.deferred_members.contains_key(name)
            || self.deferred_breps.contains_key(name)
            || self.breps.iter().any(|brep| brep.name == name)
    }

    /// Gives up the archive entry `name`, whose payload opened and then
    /// failed to decode with `error` for `cause`, as an `archive-entry` part
    /// holding content of the classes its role holds. The source image keeps the
    /// entry's stored bytes, so the part keeps their digest. `None` when the
    /// scan did not open the entry: the scan gave that entry up itself.
    ///
    /// # Errors
    ///
    /// `error` itself when it is fatal to the session, or a refusal of the
    /// part helper.
    pub(crate) fn give_up_entry(
        &self,
        ctx: &DecodeContext<'_>,
        name: &str,
        cause: Cause,
        error: CodecError,
    ) -> Result<Option<GivenUpPart>, CodecError> {
        let classes = self
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map_or(&ArenaClass::ALL[..], |entry| held_classes(entry.role));
        self.give_up_entry_holding(ctx, name, classes, cause, error)
    }

    /// [`Self::give_up_entry`] for a part holding content of the classes in
    /// `holds`.
    ///
    /// # Errors
    ///
    /// As [`Self::give_up_entry`].
    pub(crate) fn give_up_entry_holding(
        &self,
        ctx: &DecodeContext<'_>,
        name: &str,
        holds: &[ArenaClass],
        cause: Cause,
        error: CodecError,
    ) -> Result<Option<GivenUpPart>, CodecError> {
        if !self.has_entry(name) {
            return Ok(None);
        }
        let stored = self
            .stored_ranges
            .get(name)
            .and_then(|range| {
                let start = usize::try_from(range.start).ok()?;
                let end = usize::try_from(range.end).ok()?;
                View::over_retained(self.source_image).child(start, end)
            })
            .ok_or_else(|| {
                CodecError::malformed(format_args!("F3D entry {name} has no stored span"))
            })?;
        let mut part = Part::new("f3d", ENTRY_PART, stored, holds.iter().copied())
            .named(name)
            .digest_only();
        if let Some(stream) = &self.stream {
            part = part.in_stream(stream.clone());
        }
        ctx.give_up_part(part, cause, error).map(Some)
    }

    /// The stream name of the archive entry `name`: the entry path, inside
    /// the outer document's stream for a scanned F3Z member.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the path forms no stream name.
    pub(crate) fn entry_stream(&self, name: &str) -> Result<StreamName, CodecError> {
        let path = match &self.stream {
            Some(outer) => format!("{}/{name}", outer.as_str()),
            None => name.to_owned(),
        };
        StreamName::try_from(path).map_err(CodecError::malformed)
    }

    /// Gives up bytes `span` of the opened archive entry `entry` for the
    /// cause and error of `why` as a part of `kind` in the entry's stream, holding content of
    /// the classes in `holds`. The inflated entry bytes are retained in no other record, so
    /// the part keeps them.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the scan holds no such entry or
    /// `span` leaves it, `error` itself when it is fatal to the session, or
    /// a refusal of the part helper.
    pub(crate) fn give_up_entry_span(
        &self,
        ctx: &DecodeContext<'_>,
        entry: &str,
        kind: &'static str,
        span: std::ops::Range<usize>,
        holds: impl IntoIterator<Item = ArenaClass>,
        (cause, error): (Cause, CodecError),
    ) -> Result<GivenUpPart, CodecError> {
        self.with_entry_bytes(entry, |full| {
            self.give_up_entry_span_bytes(ctx, (entry, full), kind, span, holds, (cause, error))
        })
    }

    pub(crate) fn give_up_entry_span_bytes(
        &self,
        ctx: &DecodeContext<'_>,
        (entry, full): (&str, &[u8]),
        kind: &'static str,
        span: std::ops::Range<usize>,
        holds: impl IntoIterator<Item = ArenaClass>,
        (cause, error): (Cause, CodecError),
    ) -> Result<GivenUpPart, CodecError> {
        let bytes = full.get(span.clone()).ok_or_else(|| {
            CodecError::malformed(format_args!("F3D {kind} part leaves the entry {entry}"))
        })?;
        let part = Part::at("f3d", kind, u64_from_index(span.start), bytes, holds)
            .in_stream(self.entry_stream(entry)?);
        ctx.give_up_part(part, cause, error)
    }

    /// Calls `f` with the bytes of `name`. Deferred history streams are
    /// re-inflated into a short-lived arena that drops when `f` returns,
    /// discarding the replay trace because the scan already charged the entry.
    pub(crate) fn with_entry_bytes<R>(
        &self,
        name: &str,
        f: impl FnOnce(&[u8]) -> Result<R, CodecError>,
    ) -> Result<R, CodecError> {
        if let Some(view) = self.entry_view(name) {
            return f(view.window());
        }
        if let Some(checkpoint) = self.deferred_breps.get(name) {
            let arena = DecodeArena::new();
            let local = checkpoint.resume(&arena);
            local.take_trace();
            let archive = self
                .archive
                .as_ref()
                .ok_or_else(|| CodecError::malformed("F3D archive snapshot is absent"))?;
            let view = archive.open(&local, name)?;
            return f(view.window());
        }
        Err(CodecError::malformed(format_args!(
            "entry {name} not found"
        )))
    }

    /// Like [`Self::with_entry_bytes`], returning `Ok(None)` when `name` is not
    /// present as an open or deferred entry.
    pub(crate) fn try_with_entry_bytes<R>(
        &self,
        name: &str,
        f: impl FnOnce(&[u8]) -> Result<R, CodecError>,
    ) -> Result<Option<R>, CodecError> {
        if let Some(view) = self.entry_view(name) {
            return f(view.window()).map(Some);
        }
        if let Some(checkpoint) = self.deferred_breps.get(name) {
            let arena = DecodeArena::new();
            let local = checkpoint.resume(&arena);
            local.take_trace();
            let archive = self
                .archive
                .as_ref()
                .ok_or_else(|| CodecError::malformed("F3D archive snapshot is absent"))?;
            let view = archive.open(&local, name)?;
            return f(view.window()).map(Some);
        }
        Ok(None)
    }

    /// The view of member `name`, with its expansion charged to `ctx`.
    pub(crate) fn open_member<'b>(
        &'b self,
        ctx: &DecodeContext<'b>,
        name: &str,
    ) -> Result<View<'b>, CodecError> {
        if self.deferred_members.contains_key(name) {
            let archive: &ArchiveSnapshot<'b> = self
                .archive
                .as_ref()
                .ok_or_else(|| CodecError::malformed("F3Z member directory is absent"))?;
            archive.open(ctx, name)
        } else {
            self.entry_view(name)
                .ok_or_else(|| CodecError::malformed(format_args!("entry {name} not found")))
        }
    }

    pub(crate) fn member_view<'b>(
        &'b self,
        arena: &'b DecodeArena,
        name: &str,
    ) -> Result<View<'b>, CodecError> {
        if let Some(checkpoint) = self.deferred_members.get(name) {
            let local = checkpoint.resume(arena);
            local.take_trace();
            let archive: &ArchiveSnapshot<'b> = self
                .archive
                .as_ref()
                .ok_or_else(|| CodecError::malformed("F3Z member directory is absent"))?;
            archive.open(&local, name)
        } else {
            self.entry_view(name)
                .ok_or_else(|| CodecError::malformed(format_args!("entry {name} not found")))
        }
    }

    /// The first entry, in entry order, whose native scope key is `scope` and
    /// which is a Design stream of `expected_role`. Equivalent to a linear
    /// `find` over `entries` with both predicates.
    pub(crate) fn design_stream_entry_for_scope(
        &self,
        expected_role: ContainerRole,
        scope: &str,
    ) -> Option<&ContainerEntry> {
        self.scope_entry_indices
            .get(scope)?
            .iter()
            .filter_map(|index| self.entries.get(*index))
            .find(|entry| self.is_design_stream(entry, expected_role))
    }

    /// The parse of one `MetaStream` entry, computed at most once per scan.
    pub(crate) fn parsed_metastream(
        &self,
        name: &str,
    ) -> Result<std::sync::Arc<crate::metastream::MetaStream>, CodecError> {
        if let Some(cached) = self
            .metastream_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(name)
        {
            return Ok(std::sync::Arc::clone(cached));
        }
        let parsed = crate::metastream::parse(self.entry_bytes(name)?, name)?;
        let mut cache = self
            .metastream_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let key = name.to_owned();
        let parsed = std::sync::Arc::new(parsed);
        cache.insert(key, std::sync::Arc::clone(&parsed));
        Ok(parsed)
    }

    /// The indexed-record offsets of one `BulkStream` entry, computed at most once per scan.
    pub(crate) fn design_record_offsets(
        &self,
        name: &str,
    ) -> Result<std::sync::Arc<crate::metastream::IndexedRecordOffsets>, CodecError> {
        if let Some(cached) = self
            .record_offsets_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(name)
        {
            return Ok(std::sync::Arc::clone(cached));
        }
        let built = std::sync::Arc::new(crate::metastream::IndexedRecordOffsets::build(
            self.entry_bytes(name)?,
        ));
        let mut cache = self
            .record_offsets_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.insert(name.to_owned(), std::sync::Arc::clone(&built));
        Ok(built)
    }

    /// Memoizes one optional computed value per key and value type for the scan's duration.
    pub(crate) fn cached_optional<T: Send + Sync + 'static>(
        &self,
        key: &str,
        compute: impl FnOnce() -> Result<Option<T>, CodecError>,
    ) -> Result<Option<Arc<T>>, CodecError> {
        let cache_key = (std::any::TypeId::of::<T>(), key.to_owned());
        if let Some(cached) = self
            .any_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&cache_key)
        {
            return Ok(cached
                .as_ref()
                .and_then(|any| Arc::clone(any).downcast::<T>().ok()));
        }
        let computed = compute()?.map(Arc::new);
        let stored: AnyCacheEntry = computed.as_ref().map(|arc| {
            let cloned: Arc<T> = Arc::clone(arc);
            let boxed: Arc<dyn std::any::Any + Send + Sync> = cloned;
            boxed
        });
        self.any_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(cache_key, stored);
        Ok(computed)
    }

    /// Exact archive folder of the manifest-selected Design asset. An outer
    /// F3Z archive has no folder of its own; each member has one.
    pub(crate) fn design_asset_folder(&self) -> Option<&str> {
        match &self.kind {
            F3dContainerKind::Document {
                design_asset_folder,
                ..
            } => Some(design_asset_folder),
            F3dContainerKind::MultiDocument { .. } => None,
        }
    }

    /// Primary GUID of the manifest-selected Design asset. An outer F3Z
    /// archive has no Design asset of its own.
    pub(crate) fn design_asset_guid(&self) -> Option<&str> {
        match &self.kind {
            F3dContainerKind::Document {
                design_asset_guid, ..
            } => Some(design_asset_guid),
            F3dContainerKind::MultiDocument { .. } => None,
        }
    }

    /// Whether `name` is inside the manifest-selected Design asset folder.
    pub(crate) fn belongs_to_design_asset(&self, name: &str) -> bool {
        self.design_asset_folder().is_some_and(|folder| {
            name.strip_prefix(folder)
                .is_some_and(|suffix| suffix.starts_with('/'))
        })
    }

    /// Whether `entry` has `expected_role` inside the manifest-selected
    /// Design asset.
    pub(crate) fn is_design_asset_entry(
        &self,
        entry: &ContainerEntry,
        expected_role: ContainerRole,
    ) -> bool {
        entry.role == expected_role && self.belongs_to_design_asset(&entry.name)
    }

    /// Whether `entry` is a stream of `expected_role` in a Design segment of
    /// the manifest-selected Design asset.
    pub(crate) fn is_design_stream(
        &self,
        entry: &ContainerEntry,
        expected_role: ContainerRole,
    ) -> bool {
        if !self.is_design_asset_entry(entry, expected_role) {
            return false;
        }
        self.asset_segment(&entry.name)
            .is_some_and(is_design_segment)
    }

    /// Whether `entry` is a `BulkStream.dat` in an ACT segment of the
    /// manifest-selected Design asset.
    pub(crate) fn is_act_stream(&self, entry: &ContainerEntry) -> bool {
        self.is_design_asset_entry(entry, ContainerRole::Bulkstream)
            && self
                .asset_segment(&entry.name)
                .is_some_and(|segment| is_numbered_segment(segment, "FusionACTSegmentType"))
    }

    fn asset_segment<'n>(&self, name: &'n str) -> Option<&'n str> {
        let relative = self
            .design_asset_folder()
            .and_then(|folder| name.strip_prefix(folder))?
            .strip_prefix('/')?;
        relative.split_once('/').map(|(segment, _)| segment)
    }
}

fn is_numbered_segment(segment: &str, prefix: &str) -> bool {
    segment.strip_prefix(prefix).is_some_and(|ordinal| {
        !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Read and classify every entry, decoding ASM headers for BREP streams.
///
/// Readable entries are registered as stored slices or decompressed spaces.
/// An unreadable optional asset is given up as one part.
pub(crate) fn scan<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in(ctx, root, None, ScanScope::Full, None, 1)
}

/// [`scan`] of the F3Z member stored at `path`, whose given-up parts are
/// placed in the member's stream.
pub(crate) fn scan_member<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    path: &str,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in(ctx, root, Some(&stream), ScanScope::Full, None, 1)
}

/// Read only the manifests, design streams, reference tables, and BREP kernel
/// headers needed to classify an F3Z member.
pub(crate) fn scan_member_metadata<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    path: &str,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in(ctx, root, Some(&stream), ScanScope::Metadata, None, 1)
}

/// Read only the manifests, design streams, and history-bearing BREP streams
/// needed to project an F3Z member's stored states.
pub(crate) fn scan_member_history_breps<'a>(
    ctx: &DecodeContext<'a>,
    expand_arena: &'a DecodeArena,
    root: View<'a>,
    path: &str,
    workers: usize,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in_with_arena(
        ctx,
        root,
        Some(&stream),
        ScanScope::HistoryBreps,
        None,
        Some(expand_arena),
        workers,
    )
}

/// Read only the container members needed by the configuration decoder.
pub(crate) fn scan_configurations<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in(ctx, root, None, ScanScope::Configurations, None, 1)
}

fn is_design_segment(segment: &str) -> bool {
    segment == "Design1" || is_numbered_segment(segment, "FusionDesignSegmentType")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanScope {
    Full,
    Write,
    Configurations,
    Metadata,
    HistoryBreps,
}

fn metadata_needed(role: ContainerRole, name: &str) -> bool {
    matches!(
        role,
        ContainerRole::Manifest
            | ContainerRole::Bulkstream
            | ContainerRole::Metastream
            | ContainerRole::Properties
            | ContainerRole::BrepSmb
            | ContainerRole::BrepSmbh
            | ContainerRole::BrepText
    ) || matches!(
        name,
        "ComponentReferenceData.json"
            | REDIRECTIONS_ENTRY
            | "Manifest.json"
            | "DesignDescription.json"
    )
}

fn history_needed(role: ContainerRole) -> bool {
    matches!(
        role,
        ContainerRole::Manifest
            | ContainerRole::Bulkstream
            | ContainerRole::Metastream
            | ContainerRole::BrepSmb
            | ContainerRole::BrepSmbh
    )
}

pub(crate) fn scan_for_write<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in(ctx, root, None, ScanScope::Write, None, 1)
}

/// Source of a history-bearing BREP stream for state projection.
///
/// Stored entries borrow the source image directly. Deflated history streams
/// re-inflate on demand into short-lived arenas so their inflated bytes do not
/// stay pinned across design decoding and state projection.
#[derive(Clone)]
pub(crate) enum BrepSource<'h> {
    Borrowed(&'h [u8]),
    Deferred(Box<DeferredBrep<'h>>),
}

pub(crate) struct DeferredBrep<'h> {
    archive: Arc<ArchiveSnapshot<'h>>,
    name: String,
    checkpoint: DecodeCheckpoint,
    len: usize,
}

impl Clone for DeferredBrep<'_> {
    fn clone(&self) -> Self {
        Self {
            archive: Arc::clone(&self.archive),
            name: self.name.clone(),
            checkpoint: self.checkpoint.clone(),
            len: self.len,
        }
    }
}

impl<'h> BrepSource<'h> {
    pub(crate) fn deferred(
        archive: Arc<ArchiveSnapshot<'h>>,
        name: String,
        checkpoint: DecodeCheckpoint,
        len: usize,
    ) -> Self {
        Self::Deferred(Box::new(DeferredBrep {
            archive,
            name,
            checkpoint,
            len,
        }))
    }
}

impl BrepSource<'_> {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Borrowed(bytes) => bytes.len(),
            Self::Deferred(deferred) => deferred.len,
        }
    }

    pub(crate) fn with_bytes<R>(
        &self,
        f: impl FnOnce(&[u8]) -> Result<R, CodecError>,
    ) -> Result<R, CodecError> {
        match self {
            Self::Borrowed(bytes) => f(bytes),
            Self::Deferred(deferred) => {
                let arena = DecodeArena::new();
                let local = deferred.checkpoint.resume(&arena);
                local.take_trace();
                let view = deferred.archive.open(&local, &deferred.name)?;
                f(view.window())
            }
        }
    }
}

/// Stored entries borrow the source image. Deflated history streams defer
/// re-inflation until a reader needs them, while other expanded entries drop
/// with the design scan.
pub(crate) struct ProjectionBuffers<'design, 'history> {
    pub(crate) design: &'design DecodeArena,
    pub(crate) breps: BTreeMap<String, BrepSource<'history>>,
    pub(crate) solved: BTreeMap<String, Box<[u8]>>,
}

pub(crate) fn scan_for_projection<'a, 'h: 'a>(
    ctx: &DecodeContext<'h>,
    root: View<'h>,
    buffers: &mut ProjectionBuffers<'a, 'h>,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in(
        ctx,
        root,
        None,
        ScanScope::Full,
        Some(buffers),
        cadmpeg_core::parallelism(),
    )
}

/// The bare EOF delta-state identifier: an empty history partition.
const EMPTY_HISTORY_TAIL: &[u8; 13] = b"\x0d\x0bdelta_state";

pub(crate) fn has_non_empty_history(buf: &[u8]) -> bool {
    if !asm_header::has_asm_magic(buf) {
        return false;
    }
    let Some(header) = asm_header::parse(buf) else {
        return false;
    };
    if !header.metadata.has_history_partition() {
        return false;
    }
    let boundary = asm_header::solved_record_limit_with_header(buf, &header);
    boundary.and_then(|limit| buf.get(limit..)) != Some(EMPTY_HISTORY_TAIL.as_slice())
}

struct InspectedBrep {
    kernel: Option<KernelFraming>,
    sha: Sha256Digest,
    empty_history: bool,
    history_boundary: Option<usize>,
    cached_history_header: Option<CachedHistoryHeader>,
}

impl InspectedBrep {
    fn has_history(&self) -> bool {
        self.kernel
            .as_ref()
            .and_then(KernelFraming::asm_header)
            .is_some_and(|header| header.metadata.has_history_partition())
    }

    fn solved<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        self.kernel
            .as_ref()
            .and_then(KernelFraming::solved_record_limit)
            .and_then(|limit| bytes.get(..limit))
            .unwrap_or(bytes)
    }
}

fn inspect_brep(buf: &[u8]) -> InspectedBrep {
    inspect_brep_with_header(buf, false)
}

fn inspect_brep_metadata(buf: &[u8]) -> InspectedBrep {
    let kernel = if asm_header::has_asm_magic(buf) {
        asm_header::parse(buf).map(|header| KernelFraming::Asm {
            solved_record_limit: None,
            header,
        })
    } else {
        acis_header::parse(buf).map(KernelFraming::Acis)
    };
    InspectedBrep {
        kernel,
        sha: Sha256Digest::from_bytes([0; 32]),
        empty_history: false,
        history_boundary: None,
        cached_history_header: None,
    }
}

fn inspect_brep_history(buf: &[u8]) -> InspectedBrep {
    let kernel = if asm_header::has_asm_magic(buf) {
        asm_header::parse(buf).map(|header| KernelFraming::Asm {
            solved_record_limit: asm_header::solved_record_limit_with_header(buf, &header),
            header,
        })
    } else {
        acis_header::parse(buf).map(KernelFraming::Acis)
    };
    let history_boundary = kernel.as_ref().and_then(KernelFraming::solved_record_limit);
    let empty_history =
        history_boundary.and_then(|limit| buf.get(limit..)) == Some(EMPTY_HISTORY_TAIL.as_slice());
    InspectedBrep {
        kernel,
        sha: Sha256Digest::from_bytes([0; 32]),
        empty_history,
        history_boundary,
        cached_history_header: None,
    }
}

fn inspect_brep_with_header(buf: &[u8], cache_history_header: bool) -> InspectedBrep {
    let kernel = if asm_header::has_asm_magic(buf) {
        asm_header::parse(buf).map(|header| KernelFraming::Asm {
            solved_record_limit: asm_header::solved_record_limit_with_header(buf, &header),
            header,
        })
    } else {
        acis_header::parse(buf).map(KernelFraming::Acis)
    };
    let sha = cadmpeg_ir::hash::digest::Sha256Digest::digest(buf);
    let history_boundary = kernel.as_ref().and_then(KernelFraming::solved_record_limit);

    let empty_history =
        history_boundary.and_then(|limit| buf.get(limit..)) == Some(EMPTY_HISTORY_TAIL.as_slice());
    let cached_history_header = if cache_history_header
        && kernel
            .as_ref()
            .and_then(KernelFraming::asm_header)
            .is_some_and(|header| header.metadata.has_history_partition())
    {
        let width = kernel
            .as_ref()
            .and_then(KernelFraming::asm_header)
            .map_or(cadmpeg_asm::kernel_header::RefWidth::Eight, |header| {
                header.width
            });
        Some(
            match scan_history_header_index_from(buf, width, history_boundary.unwrap_or(0)) {
                Some(header) => CachedHistoryHeader::Decoded(Arc::new(header)),
                None => CachedHistoryHeader::Absent,
            },
        )
    } else {
        None
    };
    InspectedBrep {
        kernel,
        sha,
        empty_history,
        history_boundary,
        cached_history_header,
    }
}

fn stored_payload<'a>(
    source: &'a [u8],
    file: &cadmpeg_container::EntryRecord,
) -> Result<View<'a>, CodecError> {
    let range = file.stored_range()?;
    usize::try_from(range.start)
        .ok()
        .zip(usize::try_from(range.end).ok())
        .and_then(|(start, end)| View::over_retained(source).child(start, end))
        .ok_or_else(|| CodecError::malformed("F3D ZIP payload escapes the archive"))
}

enum Payload<'a> {
    Discard,
    LazyBrep,
    Stored(&'a [u8]),
    Expanded(Box<[u8]>),
    DeferredHistory { solved: Box<[u8]>, len: usize },
}

fn scan_in<'a, 'h: 'a>(
    ctx: &DecodeContext<'h>,
    root: View<'h>,
    stream: Option<&StreamName>,
    scope: ScanScope,
    buffers: Option<&mut ProjectionBuffers<'a, 'h>>,
    workers: usize,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in_with_arena(ctx, root, stream, scope, buffers, None, workers)
}

fn scan_in_with_arena<'a, 'h: 'a>(
    ctx: &DecodeContext<'h>,
    root: View<'h>,
    stream: Option<&StreamName>,
    scope: ScanScope,
    mut buffers: Option<&mut ProjectionBuffers<'a, 'h>>,
    expand_arena: Option<&'a DecodeArena>,
    workers: usize,
) -> Result<ContainerScan<'a>, CodecError> {
    const WAVE_BYTES: u64 = 128 * 1024 * 1024;
    const WAVE_ENTRIES: usize = 128;
    #[cfg(test)]
    crate::test_support::scan_counts::record(root);
    let source_image = root.window();
    let archive = Arc::new(ArchiveSnapshot::new(ctx, root)?);
    let defer_members = scope != ScanScope::Write
        && archive.entry("Manifest.dat").is_none()
        && archive.entry("Manifest.json").is_some()
        && archive.entry("DesignDescription.json").is_some();
    let mut deferred_members = BTreeMap::new();
    let mut deferred_breps = BTreeMap::new();

    let mut entries = Vec::new();
    let mut breps = Vec::new();
    let mut inflated_entries = BTreeMap::new();
    let mut scanned_names = Vec::new();
    let mut given_up = Vec::new();
    let mut stored_ranges = BTreeMap::new();

    let is_metadata = scope == ScanScope::Metadata;
    let is_history_breps = scope == ScanScope::HistoryBreps;
    let wants_history = ctx.wants(cadmpeg_core::decode::Product::ModelingHistory)
        || ctx.wants(cadmpeg_core::decode::Product::StoredStates)
        || ctx.wants_native("f3d");
    let lazy_breps = buffers.is_some() && !defer_members && !wants_history;
    let geometry = buffers.is_some()
        && !defer_members
        && ctx.depth() == cadmpeg_core::decode::DecodeDepth::Geometry
        && !ctx.wants_native("f3d");
    let skip = |role, name: &str| {
        (is_metadata && !metadata_needed(role, name))
            || (is_history_breps && !history_needed(role))
            || (lazy_breps
                && matches!(role, ContainerRole::Preview | ContainerRole::OgsCache)
                && scan_only(role, name))
    };
    let files = archive.entries();
    let defer_history = buffers.is_some() && !defer_members;
    let parallel_history = is_history_breps && expand_arena.is_some() && !defer_members;
    let workers = if (buffers.is_some() || parallel_history) && !defer_members {
        workers
    } else {
        1
    };
    let mut wave_start = 0;
    while wave_start < files.len() {
        let mut wave_end = wave_start + 1;
        let mut wave_weight = files[wave_start].uncompressed_size;
        while wave_end < files.len() && wave_end - wave_start < WAVE_ENTRIES {
            let next_weight = files[wave_end].uncompressed_size;
            let Some(sum) = wave_weight.checked_add(next_weight) else {
                break;
            };
            if sum > WAVE_BYTES {
                break;
            }
            wave_weight = sum;
            wave_end += 1;
        }
        let wave_files = &files[wave_start..wave_end];
        let mut pending = ctx
            .fork_each_with(
                cadmpeg_core::decode::ForkOptions {
                    workers,
                    max_inflight_weight: Some(WAVE_BYTES),
                },
                wave_files,
                |file| file.uncompressed_size,
                |local, file| {
                    let role = classify(&file.name);
                    if skip(role, &file.name) {
                        stored_payload(source_image, file).ok()?;
                        return Some((local.take_trace(), Payload::Discard, None));
                    }
                    let is_brep_role =
                        matches!(role, ContainerRole::BrepSmbh | ContainerRole::BrepSmb);
                    if lazy_breps && is_brep_role {
                        stored_payload(source_image, file).ok()?;
                        return Some((local.take_trace(), Payload::LazyBrep, None));
                    }
                    let view = archive.open(local, &file.name).ok()?;
                    let framing = is_brep_role.then(|| {
                        if is_history_breps {
                            inspect_brep_history(view.window())
                        } else {
                            let cache_history_header = scope == ScanScope::Full && wants_history;
                            inspect_brep_with_header(view.window(), cache_history_header)
                        }
                    });
                    let payload = if is_history_breps {
                        if is_brep_role && !framing.as_ref().is_some_and(InspectedBrep::has_history)
                        {
                            Payload::Discard
                        } else if file.compression == cadmpeg_container::ZipCompression::Stored {
                            Payload::Stored(stored_payload(source_image, file).ok()?.window())
                        } else {
                            Payload::Expanded(view.window().into())
                        }
                    } else if scan_only(role, &file.name) {
                        Payload::Discard
                    } else if file.compression == cadmpeg_container::ZipCompression::Stored {
                        Payload::Stored(stored_payload(source_image, file).ok()?.window())
                    } else {
                        let bytes = view.window();
                        match &framing {
                            Some(facts) if geometry => {
                                Payload::Expanded(facts.solved(bytes).into())
                            }
                            Some(facts) if defer_history && facts.has_history() => {
                                Payload::DeferredHistory {
                                    solved: facts.solved(bytes).into(),
                                    len: bytes.len(),
                                }
                            }
                            _ => Payload::Expanded(bytes.into()),
                        }
                    };
                    // The view stays in the fork's arena. Replay its space allocation at
                    // the directory position where the owned payload gets its new view.
                    Some((local.take_trace(), payload, framing))
                },
            )
            .into_iter();

        for file in wave_files {
            let role = classify(&file.name);
            if scope == ScanScope::Configurations
                && !matches!(role, ContainerRole::Manifest | ContainerRole::DesignConfig)
                && !(matches!(role, ContainerRole::Bulkstream | ContainerRole::Metastream)
                    && file.name.rsplit('/').nth(1).is_some_and(is_design_segment))
            {
                continue;
            }
            let name = file.name.clone();
            if let Ok(range) = file.stored_range() {
                stored_ranges.insert(name.clone(), range);
            }
            let compression = file.compression;
            let compressed_size = file.compressed_size;
            let uncompressed_size = file.uncompressed_size;
            let mut attributes = BTreeMap::new();
            if let cadmpeg_container::ZipCompression::Unsupported(method) = compression {
                attributes.insert("compression".to_owned(), format!("{method}"));
            }
            if file.encrypted {
                attributes.insert("encrypted".to_owned(), "true".to_owned());
            }

            let is_brep = role == ContainerRole::BrepSmbh || role == ContainerRole::BrepSmb;
            let deferred = defer_members
                && (is_f3d_name(&name)
                    || std::path::Path::new(&name)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("f2d")));
            let discard = (scope == ScanScope::Full && !defer_members && scan_only(role, &name))
                || (is_metadata && !metadata_needed(role, &name))
                || (is_history_breps && !history_needed(role));
            let checkpoint = ctx.checkpoint();
            let temporary = DecodeArena::new();
            let staged = pending.next().and_then(|fork| {
                let (trace, payload, framing) = fork.value;
                if ctx.accept_trace_rebinding(&trace, |_| true) {
                    Some((payload, framing))
                } else {
                    pending = Vec::new().into_iter();
                    None
                }
            });
            let mut framing = None;
            let mut solved = None;
            let mut lazy_brep = false;
            let mut dropped_brep = false;
            let opened = if parallel_history {
                if let (Some((payload, facts)), Some(target_arena)) = (staged, expand_arena) {
                    framing = facts;
                    let bytes = match payload {
                        Payload::Discard => {
                            if is_brep {
                                dropped_brep = true;
                            }
                            None
                        }
                        Payload::Stored(bytes) => Some(bytes),
                        Payload::Expanded(bytes) => Some(target_arena.alloc(bytes)),
                        Payload::LazyBrep | Payload::DeferredHistory { .. } => None,
                    };
                    let view = bytes
                        .map(|bytes| {
                            checkpoint.resume(&temporary).register_slice(
                                View::over_retained(bytes),
                                cadmpeg_core::decode::ByteRange {
                                    start: 0,
                                    end: u64_from_index(bytes.len()),
                                },
                            )
                        })
                        .transpose()?;
                    Ok(view)
                } else {
                    ctx.run_part(|| {
                        if skip(role, &name) {
                            stored_payload(source_image, file).map(|_| None)
                        } else if is_brep {
                            let target = expand_arena;
                            if compression == cadmpeg_container::ZipCompression::Stored {
                                let view = archive.open(ctx, &file.name)?;
                                let facts = inspect_brep_history(view.window());
                                let keep = facts.has_history();
                                framing = Some(facts);
                                if keep {
                                    Ok(Some(view))
                                } else {
                                    dropped_brep = true;
                                    Ok(None)
                                }
                            } else if let Some(target) = target {
                                ctx.with_arena(target, |local| {
                                    let view = archive.open(local, &file.name)?;
                                    let facts = inspect_brep_history(view.window());
                                    let keep = facts.has_history();
                                    framing = Some(facts);
                                    if keep {
                                        Ok(Some(view))
                                    } else {
                                        dropped_brep = true;
                                        Ok(None)
                                    }
                                })
                            } else {
                                let view = archive.open(ctx, &file.name)?;
                                let facts = inspect_brep_history(view.window());
                                let keep = facts.has_history();
                                framing = Some(facts);
                                if keep {
                                    Ok(Some(view))
                                } else {
                                    dropped_brep = true;
                                    Ok(None)
                                }
                            }
                        } else {
                            archive.open(ctx, &file.name).map(Some)
                        }
                    })?
                }
            } else if let (Some((payload, facts)), Some(buffers)) = (staged, buffers.as_deref_mut())
            {
                framing = facts;
                let bytes = match payload {
                    Payload::Discard => None,
                    Payload::LazyBrep => {
                        lazy_brep = true;
                        let len = usize::try_from(uncompressed_size).unwrap_or(0);
                        buffers.breps.insert(
                            name.clone(),
                            BrepSource::deferred(
                                Arc::clone(&archive),
                                name.clone(),
                                checkpoint.clone(),
                                len,
                            ),
                        );
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::Stored(bytes) => {
                        if is_brep {
                            buffers
                                .breps
                                .insert(name.clone(), BrepSource::Borrowed(bytes));
                        }
                        Some(bytes)
                    }
                    Payload::Expanded(bytes) if is_brep && geometry => {
                        solved = Some(bytes);
                        None
                    }
                    Payload::Expanded(bytes) if is_brep && defer_history => {
                        solved = Some(bytes);
                        None
                    }
                    Payload::DeferredHistory {
                        solved: solved_bytes,
                        len,
                    } => {
                        solved = Some(solved_bytes);
                        buffers.breps.insert(
                            name.clone(),
                            BrepSource::deferred(
                                Arc::clone(&archive),
                                name.clone(),
                                checkpoint.clone(),
                                len,
                            ),
                        );
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::Expanded(bytes) => Some(buffers.design.alloc(bytes)),
                };
                let view = bytes
                    .map(|bytes| {
                        checkpoint.resume(&temporary).register_slice(
                            View::over_retained(bytes),
                            cadmpeg_core::decode::ByteRange {
                                start: 0,
                                end: u64_from_index(bytes.len()),
                            },
                        )
                    })
                    .transpose()?;
                Ok(view)
            } else {
                ctx.run_part(|| {
                    if skip(role, &name) {
                        stored_payload(source_image, file).map(|_| None)
                    } else if lazy_breps && is_brep {
                        stored_payload(source_image, file).map(|_| {
                            lazy_brep = true;
                            None
                        })
                    } else if geometry
                        && is_brep
                        && compression != cadmpeg_container::ZipCompression::Stored
                    {
                        ctx.with_arena(&temporary, |local| {
                            let view = archive.open(local, &name)?;
                            let facts = inspect_brep(view.window());
                            solved = Some(facts.solved(view.window()).into());
                            framing = Some(facts);
                            Ok(None)
                        })
                    } else if is_metadata && is_brep {
                        if compression == cadmpeg_container::ZipCompression::Stored {
                            let stored = stored_payload(source_image, file)?;
                            framing = Some(inspect_brep_metadata(stored.window()));
                            dropped_brep = true;
                            Ok(None)
                        } else {
                            ctx.with_arena(&temporary, |local| {
                                let view = archive.open(local, &file.name)?;
                                framing = Some(inspect_brep_metadata(view.window()));
                                dropped_brep = true;
                                Ok(None)
                            })
                        }
                    } else if is_history_breps && is_brep {
                        if compression == cadmpeg_container::ZipCompression::Stored {
                            let view = archive.open(ctx, &file.name)?;
                            let facts = inspect_brep_history(view.window());
                            let keep = facts.has_history();
                            framing = Some(facts);
                            if keep {
                                Ok(Some(view))
                            } else {
                                dropped_brep = true;
                                Ok(None)
                            }
                        } else if let Some(target) = expand_arena {
                            ctx.with_arena(target, |local| {
                                let view = archive.open(local, &file.name)?;
                                let facts = inspect_brep_history(view.window());
                                let keep = facts.has_history();
                                framing = Some(facts);
                                if keep {
                                    Ok(Some(view))
                                } else {
                                    dropped_brep = true;
                                    Ok(None)
                                }
                            })
                        } else {
                            let view = archive.open(ctx, &file.name)?;
                            let facts = inspect_brep_history(view.window());
                            let keep = facts.has_history();
                            framing = Some(facts);
                            if keep {
                                Ok(Some(view))
                            } else {
                                dropped_brep = true;
                                Ok(None)
                            }
                        }
                    } else if deferred || discard {
                        ctx.with_arena(&temporary, |local| {
                            archive.open(local, &file.name).map(|_| None)
                        })
                    } else if let Some(buffers) = buffers.as_deref_mut() {
                        if is_brep {
                            if file.compression == cadmpeg_container::ZipCompression::Stored {
                                let view = archive.open(ctx, &file.name)?;
                                buffers
                                    .breps
                                    .insert(name.clone(), BrepSource::Borrowed(view.window()));
                                Ok(Some(view))
                            } else {
                                let view = ctx.with_arena(&temporary, |local| {
                                    archive.open(local, &file.name)
                                })?;
                                let cache_history_header =
                                    scope == ScanScope::Full && wants_history;
                                let facts =
                                    inspect_brep_with_header(view.window(), cache_history_header);
                                if facts.has_history() {
                                    let bytes = view.window();
                                    let len = bytes.len();
                                    solved = Some(facts.solved(bytes).into());
                                    buffers.breps.insert(
                                        name.clone(),
                                        BrepSource::deferred(
                                            Arc::clone(&archive),
                                            name.clone(),
                                            checkpoint.clone(),
                                            len,
                                        ),
                                    );
                                    deferred_breps.insert(name.clone(), checkpoint.clone());
                                    framing = Some(facts);
                                    Ok(None)
                                } else if defer_history {
                                    solved = Some(view.window().into());
                                    framing = Some(facts);
                                    Ok(None)
                                } else {
                                    let stored = buffers.design.alloc(view.window().into());
                                    let local = checkpoint.resume(&temporary);
                                    let view = local.register_slice(
                                        View::over_retained(stored),
                                        cadmpeg_core::decode::ByteRange {
                                            start: 0,
                                            end: u64_from_index(stored.len()),
                                        },
                                    )?;
                                    local.take_trace();
                                    framing = Some(facts);
                                    Ok(Some(view))
                                }
                            }
                        } else {
                            ctx.with_arena(buffers.design, |local| {
                                archive.open(local, &file.name).map(Some)
                            })
                        }
                    } else {
                        archive.open(ctx, &file.name).map(Some)
                    }
                })?
            };
            let view = match opened {
                Ok(view) => {
                    if deferred {
                        deferred_members.insert(name.clone(), checkpoint.clone());
                    } else if discard || dropped_brep {
                        scanned_names.push(name.clone());
                    }
                    view
                }
                Err(error)
                    if matches!(
                        role,
                        ContainerRole::Preview
                            | ContainerRole::Image
                            | ContainerRole::OgsCache
                            | ContainerRole::Other
                            | ContainerRole::BrepSmb
                            | ContainerRole::BrepSmbh
                    ) || matches!(
                        error,
                        CodecError::ResourceLimit(ResourceLimit {
                            scope: LimitScope::Part,
                            ..
                        })
                    ) =>
                {
                    let stored = stored_payload(source_image, file)?;
                    attributes.insert("payload_error".to_owned(), error.to_string());
                    // The source image record keeps every stored byte of the archive.
                    let mut part = Part::new(
                        "f3d",
                        ENTRY_PART,
                        stored,
                        held_classes(role).iter().copied(),
                    )
                    .named(name.as_str())
                    .digest_only();
                    if let Some(stream) = stream {
                        part = part.in_stream(stream.clone());
                    }
                    let cause = Cause::Unreadable.of(&error);
                    let part = ctx.give_up_part(part, cause, error)?;
                    // Two directory entries can name one stored span.
                    if given_up
                        .iter()
                        .all(|kept: &GivenUpPart| kept.id() != part.id())
                    {
                        given_up.push(part);
                    }
                    None
                }
                Err(error) => return Err(error),
            };
            if (is_metadata || is_history_breps) && is_brep {
                if let Some(InspectedBrep {
                    kernel,
                    sha,
                    empty_history,
                    history_boundary,
                    cached_history_header,
                }) = framing.take()
                {
                    breps.push(BrepFacts {
                        name: name.clone(),
                        uncompressed_len: uncompressed_size,
                        kernel,
                        sha256: sha,
                        empty_history,
                        history_boundary,
                        cached_history_header,
                        lazy: false,
                    });
                }
            } else if let Some(buf) = solved
                .as_deref()
                .or_else(|| view.filter(|_| is_brep).map(View::window))
            {
                let InspectedBrep {
                    kernel,
                    sha,
                    empty_history,
                    history_boundary,
                    cached_history_header,
                } = framing.unwrap_or_else(|| {
                    inspect_brep_with_header(buf, scope == ScanScope::Full && !geometry)
                });
                let solved_record_limit =
                    kernel.as_ref().and_then(KernelFraming::solved_record_limit);
                attributes.insert("asm_magic".to_owned(), asm_magic_label(buf));
                if let Some(h) = kernel.as_ref().and_then(KernelFraming::asm_header) {
                    attributes.insert("asm_width".to_owned(), h.width.to_string());
                    if let Some(v) = h.metadata.save_format_version {
                        attributes.insert("acis_save_format_version".to_owned(), v.to_string());
                    }
                    if let Some(v) = asm_header::record_count(buf) {
                        attributes.insert("asm_record_count".to_owned(), v.to_string());
                    }
                    if let Some(v) = h.metadata.entity_count {
                        attributes.insert("asm_entity_count".to_owned(), v.to_string());
                    }
                    if let Some(v) = h.metadata.flags {
                        attributes.insert("asm_flags".to_owned(), v.to_string());
                    }
                    if let Some(pf) = &h.metadata.product_family {
                        attributes.insert("product_family".to_owned(), pf.to_owned());
                    }
                    if let Some(pv) = &h.metadata.product_version {
                        attributes.insert("product_version".to_owned(), pv.to_owned());
                    }
                    if let Some(sd) = &h.metadata.save_date {
                        attributes.insert("save_date".to_owned(), sd.to_owned());
                    }
                    if let Some(s) = h.metadata.scale {
                        attributes.insert("scale".to_owned(), format!("{s}"));
                    }
                    if let Some(r) = h.metadata.linear {
                        attributes.insert("resabs".to_owned(), format!("{r}"));
                    }
                    if let Some(r) = h.metadata.angular {
                        attributes.insert("resnor".to_owned(), format!("{r}"));
                    }
                }
                match solved_record_limit {
                    Some(offset) => {
                        attributes
                            .insert("history_partition_offset".to_owned(), offset.to_string());
                        attributes.insert("solved_record_len".to_owned(), offset.to_string());
                    }
                    None => {
                        attributes
                            .insert("history_partition_offset".to_owned(), "none".to_string());
                    }
                }
                attributes.insert("sha256".to_owned(), sha.as_str().to_owned());

                breps.push(BrepFacts {
                    name: name.clone(),
                    uncompressed_len: uncompressed_size,
                    kernel,
                    sha256: sha,
                    empty_history,
                    history_boundary,
                    cached_history_header,
                    lazy: false,
                });
                if let (Some(bytes), Some(buffers)) = (solved, buffers.as_deref_mut()) {
                    scanned_names.push(name.clone());
                    buffers.solved.insert(name.clone(), bytes);
                }
            } else if lazy_brep {
                if !deferred_breps.contains_key(&name) {
                    let len = usize::try_from(uncompressed_size).unwrap_or(0);
                    if let Some(buffers) = buffers.as_deref_mut() {
                        buffers.breps.insert(
                            name.clone(),
                            BrepSource::deferred(
                                Arc::clone(&archive),
                                name.clone(),
                                checkpoint.clone(),
                                len,
                            ),
                        );
                    }
                    deferred_breps.insert(name.clone(), checkpoint.clone());
                }
                breps.push(BrepFacts {
                    name: name.clone(),
                    uncompressed_len: uncompressed_size,
                    kernel: None,
                    sha256: Sha256Digest::from_bytes([0; 32]),
                    empty_history: false,
                    history_boundary: None,
                    cached_history_header: None,
                    lazy: true,
                });
            }

            let declared_storage = if file.encrypted {
                Ok(EntryStorage::payload_only(
                    VerbatimLabel::None,
                    compressed_size,
                ))
            } else {
                compression.storage(compressed_size, uncompressed_size)
            };
            let storage = match declared_storage {
                Ok(storage) => storage,
                Err(message) => {
                    attributes.insert(
                        "storage_declaration".to_owned(),
                        format!("{message}: {compressed_size}/{uncompressed_size}"),
                    );
                    EntryStorage::payload_only(VerbatimLabel::Stored, uncompressed_size)
                }
            };
            entries.push(ContainerEntry {
                name: name.clone(),
                role,
                storage,
                attributes,
            });
            if let Some(view) = view {
                inflated_entries.insert(name, view);
            }
        }
        wave_start = wave_end;
    }

    // The parse strategy and the dialect row are chosen together, from the same
    // discriminants, before anything semantic is read. Classifying here is what
    // keeps the report from re-deriving an identity the parse already settled.
    let mut root_document_members = root_f3d_members(&inflated_entries);
    root_document_members.extend(
        deferred_members
            .keys()
            .map(String::as_str)
            .filter(|name| !name.contains('/') && is_f3d_name(name)),
    );
    root_document_members.sort_unstable();
    let mut manifest_diagnostics = Vec::new();
    let mut manifest_reference_extension = None;
    let mut manifest_lineage_urn = None;
    let kind = if let Some(top_level_view) = inflated_entries.get("Manifest.dat") {
        let top_level_manifest = manifest::parse_top_level(top_level_view.window())?;
        let mut extension = *top_level_view;
        extension
            .req_take(top_level_manifest.reference_extension.start)
            .map_err(CodecError::from)?;
        manifest_reference_extension = Some(
            extension
                .req_take_child(top_level_manifest.reference_extension.len())
                .map_err(CodecError::from)?,
        );
        let matched = F3dDialect::classify_document(top_level_manifest.declared_version());
        let design_asset = manifest::resolve_design_folder(
            &top_level_manifest,
            inflated_entries
                .keys()
                .chain(&scanned_names)
                .map(String::as_str),
            |name| inflated_entries.get(name).map(|view| view.window()),
        )?;
        manifest_lineage_urn = top_level_manifest.lineage_urn;
        manifest_diagnostics = top_level_manifest.diagnostics;
        F3dContainerKind::Document {
            design_asset_folder: design_asset.folder,
            design_asset_guid: design_asset.asset_guid,
            shadowed_asset_folder: design_asset.shadowed_folder,
            matched,
        }
    } else if inflated_entries.contains_key("Manifest.json")
        && inflated_entries.contains_key("DesignDescription.json")
        && !root_document_members.is_empty()
    {
        F3dContainerKind::MultiDocument {
            matched: F3dDialect::classify_f3z(&root_document_members),
        }
    } else {
        return Err(CodecError::Malformed(
            "Fusion ZIP has neither a top-level Manifest.dat nor the F3Z manifest set".into(),
        ));
    };

    let mut scope_entry_indices = std::collections::HashMap::<String, Vec<usize>>::new();
    for (index, entry) in entries.iter().enumerate() {
        let scope = crate::ids::native_scope(&entry.name);
        scope_entry_indices.entry(scope).or_default().push(index);
    }

    let archive_member_sizes = match &kind {
        F3dContainerKind::MultiDocument { .. } => archive
            .entries()
            .iter()
            .map(|entry| entry.uncompressed_size)
            .collect(),
        F3dContainerKind::Document { .. } => Vec::new(),
    };
    let working_bytes = archive
        .entries()
        .iter()
        .try_fold(u64_from_index(source_image.len()), |total, entry| {
            total.checked_add(entry.uncompressed_size)
        });
    let archive = (matches!(kind, F3dContainerKind::MultiDocument { .. })
        || !deferred_breps.is_empty())
    .then_some(archive);
    let mut scan = ContainerScan {
        source_image,
        entries,
        archive_member_sizes,
        breps,
        text_breps: std::collections::HashMap::new(),
        kind,
        manifest_diagnostics,
        manifest_reference_extension,
        manifest_lineage_urn,
        lineage_members: None,
        given_up,
        stream: stream.cloned(),
        stored_ranges,
        unindexed_record_runs: Vec::new(),
        inflated_entries,
        full_bulk_streams: BTreeMap::new(),
        protein_sources: (scope == ScanScope::Write).then(std::sync::Mutex::default),
        archive,
        working_bytes,
        deferred_members,
        deferred_breps,
        scope_entry_indices,
        metastream_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
        record_offsets_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
        any_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
    };
    bound_design_bulk_streams(&mut scan);
    for index in 0..scan.entries.len() {
        let entry = &scan.entries[index];
        if entry.role != ContainerRole::BrepText || !scan.belongs_to_design_asset(&entry.name) {
            continue;
        }
        let bytes = scan.entry_bytes(&entry.name)?;
        let framing = match cadmpeg_asm::sat::parse(ctx, bytes) {
            Ok(stream) => TextBrepFraming::Parsed(Box::new(stream)),
            Err(cadmpeg_asm::stream_error::StreamFailure::Parse(error)) => {
                TextBrepFraming::Unframed(error)
            }
            Err(cadmpeg_asm::stream_error::StreamFailure::Malformed(error)) => {
                TextBrepFraming::Malformed(error)
            }
            Err(cadmpeg_asm::stream_error::StreamFailure::NotImplemented(error)) => {
                TextBrepFraming::UnsupportedLength(error)
            }
            Err(cadmpeg_asm::stream_error::StreamFailure::Resource(error)) => {
                return Err(error.into())
            }
            Err(cadmpeg_asm::stream_error::StreamFailure::Operation(error)) => {
                return Err(error.into_codec_error())
            }
        };

        let name = entry.name.clone();
        scan.text_breps.insert(name, framing);
    }
    Ok(scan)
}

/// End each Design `BulkStream` view at the record run after its last indexed
/// record, so that decoders read only the records its `MetaStream` indexes.
fn bound_design_bulk_streams(scan: &mut ContainerScan<'_>) {
    let bulk_streams = scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    for name in bulk_streams {
        let Some(meta_name) = name
            .strip_suffix("BulkStream.dat")
            .map(|prefix| format!("{prefix}MetaStream.dat"))
        else {
            continue;
        };
        let (Some(view), Ok(meta)) = (scan.entry_view(&name), scan.parsed_metastream(&meta_name))
        else {
            continue;
        };
        let Some(run) = crate::metastream::unindexed_record_run(view.window(), &meta) else {
            continue;
        };
        let Some(bounded) = view.child(view.start(), view.start() + run.start) else {
            continue;
        };
        let stored = view.window().len();
        scan.full_bulk_streams.insert(name.clone(), view);
        scan.inflated_entries.insert(name.clone(), bounded);
        scan.unindexed_record_runs.push((name, run, stored));
    }
}

/// Build a [`ContainerSummary`] without assigning model authority from a ZIP
/// extension. Design body bindings perform the model selection during decode.
pub(crate) fn summarize(
    scan: &ContainerScan<'_>,
    dialects: cadmpeg_core::dialect::DialectLayers,
) -> ContainerSummary {
    ContainerSummary::classified(
        dialects,
        cadmpeg_ir::ContainerKind::Zip,
        scan.entries.clone(),
        Vec::new(),
        summary_notes(scan, SummaryScope::ContainerOnly),
    )
}

/// Whether the caller transferred beyond container metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SummaryScope {
    /// Inspection or a container-only decode.
    ContainerOnly,
    /// A decode that attempted the document model.
    FullDecode,
}

/// Container notes shared by inspection and decode report construction.
pub(crate) fn summary_notes(scan: &ContainerScan<'_>, scope: SummaryScope) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(folder) = scan.design_asset_folder() {
        notes.push(format!("Design asset folder (from manifests): {folder}"));
    } else {
        notes.push("outer F3Z archive; each F3D member selects its own Design asset".to_string());
    }
    let design_brep_count = design_breps(scan).count();
    notes.push(format!(
        "{design_brep_count} ASM BREP stream(s); Design body-to-blob bindings select model geometry"
    ));
    if design_brep_count != scan.breps.len() {
        notes.push(format!(
            "{} ASM BREP stream(s) belong to non-Design assets",
            scan.breps.len() - design_brep_count
        ));
    }
    let history_brep_count = history_breps(scan).count();
    match history_brep_count {
        0 => {
            if design_brep_count != 0 {
                notes.push("no BREP header declares a history partition".to_string());
            }
        }
        1 => {
            if let Some(history) = history_breps(scan).next() {
                notes.push(format!(
                    "history-bearing BREP: {} ({} bytes uncompressed)",
                    history.name, history.uncompressed_len
                ));
            }
        }
        count => notes.push(format!(
            "{count} history-bearing BREPs; each history graph is decoded independently"
        )),
    }
    if scope == SummaryScope::ContainerOnly {
        notes.push("container-level inspection only; run `cadmpeg dump` to resolve Design body bindings and build \
             each referenced BREP graph".to_string());
    }

    notes
}

/// Root-level `*.f3d` member names, sorted by archive path.
///
/// The third clause of the F3Z discriminant: a member whose name carries no `/`
/// and whose extension is `f3d`, case-insensitively. Each name is returned as
/// the archive spells it, and the order is the entry map's, which is sorted
/// rather than the archive's own sequence.
fn root_f3d_members<'a>(entries: &'a BTreeMap<String, View<'_>>) -> Vec<&'a str> {
    let mut members = Vec::new();
    for name in entries.keys().map(String::as_str) {
        if !name.contains('/') && is_f3d_name(name) {
            members.push(name);
        }
    }
    members
}

/// Whether an archive path names an F3D document by extension.
pub(crate) fn is_f3d_name(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("f3d"))
}

/// Iterate over every BREP whose parsed header sets the history-partition bit.
/// The extension is not used as a semantic substitute for the header flag.
pub(crate) fn history_breps<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s BrepFacts> + 's {
    design_breps(scan).filter(|brep| {
        brep.kernel
            .as_ref()
            .and_then(KernelFraming::asm_header)
            .is_some_and(|header| header.metadata.has_history_partition())
    })
}

/// Return the history-bearing BREP only when the header relation is unique.
pub(crate) fn select_history_brep<'s>(scan: &'s ContainerScan<'_>) -> Option<&'s BrepFacts> {
    let mut candidates = history_breps(scan);
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

/// Return one unambiguous BREP for compatibility metadata and reporting.
pub(crate) fn select_fallback_brep<'s>(scan: &'s ContainerScan<'_>) -> Option<&'s BrepFacts> {
    if let Some(history) = select_history_brep(scan) {
        return Some(history);
    }
    let mut candidates = design_breps(scan);
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

/// Iterate over binary ASM BREP entries inside the manifest-selected Design
/// asset.
pub(crate) fn design_breps<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s BrepFacts> + 's {
    scan.breps
        .iter()
        .filter(|brep| scan.belongs_to_design_asset(&brep.name))
}

/// Mesh geometry container entries inside the manifest-selected Design asset.
pub(crate) fn paramesh_entries<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s ContainerEntry> + 's {
    scan.entries
        .iter()
        .filter(|entry| scan.is_design_asset_entry(entry, ContainerRole::Paramesh))
}

/// Binary and text BREP entries inside the manifest-selected Design asset,
/// including entries whose payload did not open.
pub(crate) fn brep_entries<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s ContainerEntry> + 's {
    scan.entries.iter().filter(|entry| {
        matches!(
            entry.role,
            ContainerRole::BrepSmb | ContainerRole::BrepSmbh | ContainerRole::BrepText
        ) && scan.belongs_to_design_asset(&entry.name)
    })
}

/// Names of the text-encoded ASM BREP entries, in archive order.
///
/// [`ContainerScan::breps`] holds binary BREP candidate facts. Text streams are
/// admitted separately into [`ContainerScan::text_breps`]. Carrier presence is
/// independent of geometry transfer: a text-only document has a carrier even
/// when its transfer fails.
pub(crate) fn text_brep_names<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s str> + 's {
    scan.entries
        .iter()
        .filter(|entry| {
            entry.role == ContainerRole::BrepText && scan.belongs_to_design_asset(&entry.name)
        })
        .map(|entry| entry.name.as_str())
}

fn asm_magic_label(bytes: &[u8]) -> String {
    if asm_header::has_asm_magic(bytes) {
        // Both magics are the 15-byte prefix plus the width digit; byte 15 is
        // save-format-version data.
        String::from_utf8_lossy(&bytes[..15]).to_string()
    } else {
        "absent".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::is_f3d_name;

    #[test]
    fn scan_discards_preview_bytes_only_for_readers() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let bytes = crate::test_support::zip_fixture::synthetic_f3d(true);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let preview = "FusionAssetName[Active]/Previews/thumbnail.png";
        let scan = super::scan(&ctx, root).unwrap();
        assert!(scan.lists_entry(preview));
        assert!(!scan.retains_entry_payload(preview));
        let write = super::scan_for_write(&ctx, root).unwrap();
        assert_eq!(write.entry_bytes(preview).unwrap(), b"\x89PNG");
    }

    #[test]
    fn projection_scan_preserves_directory_order_and_expansion_refusals() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let bytes = crate::test_support::zip_fixture::synthetic_f3d(true);
        let scan = |workers, total, per_entry| {
            let mut policy = DecodePolicy::desktop();
            policy.limits.max_decompressed_bytes_total = total;
            policy.limits.max_decompressed_bytes_per_expand = per_entry;
            let history = DecodeArena::new();
            let design = DecodeArena::new();
            let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &history, &policy).unwrap();
            let mut buffers = super::ProjectionBuffers {
                design: &design,
                breps: std::collections::BTreeMap::default(),
                solved: std::collections::BTreeMap::new(),
            };
            match super::scan_in(
                &ctx,
                root,
                None,
                super::ScanScope::Full,
                Some(&mut buffers),
                workers,
            ) {
                Ok(scan) => Ok((
                    scan.entries,
                    scan.given_up
                        .iter()
                        .map(|part| part.id().clone())
                        .collect::<Vec<_>>(),
                    buffers
                        .breps
                        .into_iter()
                        .map(|(name, source)| {
                            let bytes = source.with_bytes(|bytes| Ok(bytes.to_vec())).unwrap();
                            (name, bytes)
                        })
                        .collect::<Vec<_>>(),
                )),
                Err(cadmpeg_core::CodecError::ResourceLimit(limit)) => Err(limit),
                Err(error) => panic!("{error}"),
            }
        };
        let full = scan(1, u64::MAX, u64::MAX).unwrap();
        assert_eq!(full.2.len(), 2);
        assert_eq!(scan(4, u64::MAX, u64::MAX), Ok(full));
        let skipped = scan(1, u64::MAX, 1).unwrap();
        assert_eq!(skipped.1.len(), 1);
        assert_eq!(scan(4, u64::MAX, 1), Ok(skipped));
        let refused = scan(1, 1, u64::MAX).unwrap_err();
        assert_eq!(scan(4, 1, u64::MAX), Err(refused));
    }

    #[test]
    fn deferred_history_breps_reinflate_identically_and_preserve_refusals() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use std::io::Write;
        let stream = crate::test_support::history_stream::DesignScale {
            states: 6,
            bodies: 6,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh();
        let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
        let deflated = crate::zip_write::file_options(zip::CompressionMethod::Deflated);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        zip.start_file(
            "FusionAssetName[Active]/Breps.BlobParts/BREP.h.smbh",
            deflated,
        )
        .unwrap();
        zip.write_all(&stream).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let run = |workers, total| {
            let mut policy = DecodePolicy::desktop();
            policy.limits.max_decompressed_bytes_total = total;
            let arena = DecodeArena::new();
            let design = DecodeArena::new();
            let (ctx, root) = DecodeContext::from_root_bytes(&archive, &arena, &policy).unwrap();
            let mut buffers = super::ProjectionBuffers {
                design: &design,
                breps: std::collections::BTreeMap::default(),
                solved: std::collections::BTreeMap::new(),
            };
            match super::scan_in(
                &ctx,
                root,
                None,
                super::ScanScope::Full,
                Some(&mut buffers),
                workers,
            ) {
                Ok(scan) => {
                    let brep = super::history_breps(&scan).next().unwrap();
                    let retained = scan.retains_entry_payload(&brep.name);
                    assert!(!retained, "deflated history stream must not stay retained");
                    let via_scan = scan
                        .with_entry_bytes(&brep.name, |b| Ok(b.to_vec()))
                        .unwrap();
                    let via_buf = buffers
                        .breps
                        .get(&brep.name)
                        .unwrap()
                        .with_bytes(|b| Ok(b.to_vec()))
                        .unwrap();
                    assert_eq!(via_scan, via_buf);
                    assert_eq!(via_scan, stream);
                    Ok((retained, via_scan, buffers.solved.get(&brep.name).cloned()))
                }
                Err(cadmpeg_core::CodecError::ResourceLimit(limit)) => Err(limit),
                Err(error) => panic!("{error}"),
            }
        };
        let serial = run(1, u64::MAX).unwrap();
        let parallel = run(4, u64::MAX).unwrap();
        assert_eq!(serial, parallel);
        assert!(serial.2.is_some());
        let refused_1t = run(1, 1).unwrap_err();
        let refused_4t = run(4, 1).unwrap_err();
        assert_eq!(refused_1t, refused_4t);
    }

    #[test]
    fn f3d_name_requires_a_nonempty_stem_and_case_insensitive_extension() {
        assert!(is_f3d_name("part.f3d"));
        assert!(is_f3d_name("folder/part.F3D"));
        assert!(!is_f3d_name(".f3d"));
        assert!(!is_f3d_name("part.f3d.tmp"));
    }
}
