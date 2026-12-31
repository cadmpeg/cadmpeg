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
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};

use std::collections::BTreeMap;
#[cfg(test)]
use std::io::Read;

use cadmpeg_container::{ArchiveSnapshot, PackageEvidence};
use cadmpeg_core::decode::{
    ArenaClass, DecodeArena, DecodeCheckpoint, DecodeContext, LimitScope, ResourceLimit, View,
};
use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ContainerSummary;
use cadmpeg_ir::StreamName;
use std::sync::Arc;

use cadmpeg_asm::asm_header;
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily, KernelHeader};

use crate::dialect::F3dDialect;
use crate::manifest;
use cadmpeg_f3d_native::history_records::framing::HistoryHeaderIndex;

// resource-cap: MAX_ARCHIVE_BYTES = N
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(test)]
use crate::zip_write::MAX_INFLATED_ENTRY_BYTES;

pub(crate) const REDIRECTIONS_ENTRY: &str = "RedirectionsStream.dat";

const MARKERS: [&str; 7] = [
    "Breps.BlobParts",
    "FusionAssetName",
    "FusionDocType",
    ".smbh",
    "Manifest.json",
    "DesignDescription.json",
    ".f3d",
];

pub(crate) fn is_marker_name(name: &str) -> bool {
    MARKERS.iter().any(|marker| name.contains(marker))
}

pub(crate) fn confidence(ctx: &DecodeContext<'_>, prefix: &[u8]) -> Result<Confidence, CodecError> {
    Ok(
        match PackageEvidence::read(ctx, prefix, is_marker_name, |_| false)? {
            PackageEvidence::Signed | PackageEvidence::Named => Confidence::High,
            PackageEvidence::Listed => Confidence::Medium,
            PackageEvidence::Zip => Confidence::Low,
            PackageEvidence::None => Confidence::No,
        },
    )
}

pub(crate) const ENTRY_PART: &str = "archive-entry";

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

#[derive(Debug, Clone)]
pub(crate) enum KernelFraming {
    Asm {
        header: BinaryHeader,
        solved_record_limit: Option<usize>,
    },
    Acis(BinaryHeader),
    Text {
        header: KernelHeader,
        terminator: KernelFamily,
    },
}

impl KernelFraming {
    fn of_header(bytes: &[u8]) -> Option<Self> {
        BinaryHeader::parse(bytes).map(|header| match header.family {
            KernelFamily::Asm => Self::Asm {
                header,
                solved_record_limit: None,
            },
            KernelFamily::Acis => Self::Acis(header),
        })
    }

    pub(crate) fn of_stream(bytes: &[u8]) -> Option<Self> {
        let mut framing = Self::of_header(bytes)?;
        if let Self::Asm {
            header,
            solved_record_limit,
        } = &mut framing
        {
            *solved_record_limit = header.solved_record_limit(bytes);
        }
        Some(framing)
    }

    pub(crate) fn as_header_ref(&self) -> cadmpeg_asm::dialect::KernelHeaderRef<'_> {
        match self {
            Self::Asm { header, .. } | Self::Acis(header) => {
                cadmpeg_asm::dialect::KernelHeaderRef::Binary(header)
            }
            Self::Text { header, terminator } => {
                cadmpeg_asm::dialect::KernelHeaderRef::Text(*terminator, header)
            }
        }
    }

    pub(crate) fn solved_record_limit(&self) -> Option<usize> {
        match self {
            Self::Asm {
                solved_record_limit,
                ..
            } => *solved_record_limit,
            Self::Acis(_) | Self::Text { .. } => None,
        }
    }

    pub(crate) fn model_metadata(&self) -> Option<&KernelHeader> {
        match self {
            Self::Asm { header, .. } => Some(&header.metadata),
            Self::Text { header, .. } => Some(header),
            Self::Acis(_) => None,
        }
    }

    pub(crate) fn asm_header(&self) -> Option<&BinaryHeader> {
        match self {
            Self::Asm { header, .. } => Some(header),
            Self::Acis(_) | Self::Text { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CachedHistoryHeader {
    Absent,
    Decoded(Arc<HistoryHeaderIndex>),
}

#[derive(Debug, Clone)]
pub(crate) struct BrepFacts {
    pub(crate) name: String,
    pub(crate) uncompressed_len: u64,
    pub(crate) kernel: Option<KernelFraming>,
    pub(crate) empty_history: bool,
    pub(crate) sha256: Option<Sha256Digest>,
    pub(crate) history_boundary: Option<usize>,
    pub(crate) cached_history_header: Option<CachedHistoryHeader>,
    pub(crate) lazy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum F3dContainerKind {
    Document {
        design_asset_folder: String,
        design_asset_guid: String,
        shadowed_asset_folder: Option<String>,
        matched: DialectMatch,
    },
    MultiDocument {
        matched: DialectMatch,
    },
}

impl F3dContainerKind {
    pub(crate) fn dialect(&self) -> &DialectMatch {
        match self {
            Self::Document { matched, .. } | Self::MultiDocument { matched } => matched,
        }
    }
}

fn cached_entry<T>(
    cache: &std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<T>>>,
    name: &str,
    build: impl FnOnce() -> Result<T, CodecError>,
) -> Result<std::sync::Arc<T>, CodecError> {
    if let Some(cached) = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(name)
    {
        return Ok(std::sync::Arc::clone(cached));
    }
    let built = std::sync::Arc::new(build()?);
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(name.to_owned(), std::sync::Arc::clone(&built));
    Ok(built)
}

struct ParsedMetaStream {
    meta: std::sync::Arc<crate::metastream::MetaStream>,
    /// Why its record index is not read.
    unread_index: Option<String>,
}

pub(crate) struct ContainerScan<'a> {
    pub(crate) source_image: &'a [u8],
    pub(crate) source_image_arc: Option<Arc<[u8]>>,
    pub(crate) history_pool: Arc<crate::archive_pool::HistoryArchivePool>,
    pub(crate) entries: Vec<ContainerEntry>,
    pub(crate) archive_member_sizes: Vec<u64>,
    pub(crate) breps: Vec<BrepFacts>,
    pub(crate) text_breps: std::collections::HashMap<String, TextBrepFraming>,
    pub(crate) kind: F3dContainerKind,
    pub(crate) manifest_diagnostics: Vec<manifest::MetadataDiagnostic>,
    pub(crate) manifest_reference_extension: Option<View<'a>>,
    pub(crate) manifest_lineage_urn: Option<String>,
    lineage_members: Option<Arc<dyn std::any::Any + Send + Sync>>,
    pub(crate) directory_recovery: Option<String>,
    pub(crate) given_up: Vec<GivenUpPart>,
    stream: Option<StreamName>,
    stored_ranges: BTreeMap<String, cadmpeg_core::decode::ByteRange>,
    pub(crate) unindexed_record_runs: Vec<(String, crate::metastream::UnindexedRecordRun, usize)>,
    inflated_entries: BTreeMap<String, View<'a>>,
    full_bulk_streams: BTreeMap<String, View<'a>>,
    protein_sources: Option<std::sync::Mutex<ProteinSources>>,
    archive: Option<Arc<ArchiveSnapshot<'a>>>,
    working_bytes: Option<u64>,
    deferred_members: BTreeMap<String, DecodeCheckpoint>,
    deferred_breps: BTreeMap<String, DecodeCheckpoint>,
    scope_entry_indices: std::collections::HashMap<String, Vec<usize>>,
    metastream_cache:
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<ParsedMetaStream>>>,
    record_offsets_cache: std::sync::Mutex<
        std::collections::HashMap<String, std::sync::Arc<crate::metastream::IndexedRecordOffsets>>,
    >,
    any_cache: std::sync::Mutex<AnyCacheMap>,
}

type AnyCacheEntry = Option<Arc<dyn std::any::Any + Send + Sync>>;
type AnyCacheMap = std::collections::HashMap<(std::any::TypeId, String), AnyCacheEntry>;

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
            source_image_arc: self.source_image_arc.clone(),
            history_pool: Arc::clone(&self.history_pool),
            entries: self.entries.clone(),
            archive_member_sizes: self.archive_member_sizes.clone(),
            breps: self.breps.clone(),
            text_breps: self.text_breps.clone(),
            kind: self.kind.clone(),
            manifest_diagnostics: self.manifest_diagnostics.clone(),
            manifest_reference_extension: self.manifest_reference_extension,
            manifest_lineage_urn: self.manifest_lineage_urn.clone(),
            lineage_members: self.lineage_members.clone(),
            directory_recovery: self.directory_recovery.clone(),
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

    pub(crate) fn set_source_image_arc(&mut self, image: Arc<[u8]>) {
        if std::ptr::eq(self.source_image.as_ptr(), image.as_ptr())
            && self.source_image.len() == image.len()
        {
            self.source_image_arc = Some(image);
        }
    }

    pub(crate) fn history_pool(&self) -> &Arc<crate::archive_pool::HistoryArchivePool> {
        &self.history_pool
    }

    pub(crate) fn pool_scope(&self) -> &str {
        self.stream.as_ref().map_or("", StreamName::as_str)
    }

    pub(crate) fn load_entry_arc(&self, name: &str) -> Result<Arc<[u8]>, CodecError> {
        if let Some(view) = self.entry_view(name) {
            return Ok(Arc::from(view.window()));
        }
        if let Some(checkpoint) = self.deferred_breps.get(name) {
            let key = crate::archive_pool::RawBufferKey::new(self.pool_scope(), name);
            let archive = self
                .archive
                .as_ref()
                .ok_or_else(|| CodecError::malformed("F3D archive snapshot is absent"))?;
            let lease = self.history_pool.lease_raw_bytes(
                key,
                cadmpeg_asm::history::ExecutionAuthority::GlobalCoordinator,
                || {
                    let arena = DecodeArena::new();
                    let local = checkpoint.resume(&arena);
                    local.take_trace();
                    let view = archive.open(&local, name)?;
                    Ok(Arc::from(view.window()))
                },
            )?;
            return Ok(Arc::clone(lease.as_arc()));
        }
        Err(CodecError::malformed(format_args!(
            "entry {name} not found"
        )))
    }

    pub(crate) fn history_brep_sources(&self) -> BTreeMap<String, BrepSource<'a>> {
        let mut sources = BTreeMap::new();
        for facts in history_breps(self) {
            if let Some(view) = self.entry_view(&facts.name) {
                sources.insert(facts.name.clone(), BrepSource::Borrowed(view.window()));
            } else if let (Some(checkpoint), Some(archive)) =
                (self.deferred_breps.get(&facts.name), self.archive.as_ref())
            {
                let len = usize::try_from(facts.uncompressed_len).unwrap_or(0);
                let raw_key =
                    crate::archive_pool::RawBufferKey::new(self.pool_scope(), &facts.name);
                sources.insert(
                    facts.name.clone(),
                    BrepSource::deferred_pooled(
                        Arc::clone(archive),
                        facts.name.clone(),
                        checkpoint.clone(),
                        len,
                        Arc::clone(&self.history_pool),
                        raw_key,
                    ),
                );
            }
        }
        sources
    }

    pub(crate) fn lineage_members<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.lineage_members
            .as_deref()
            .and_then(|any| any.downcast_ref::<T>())
    }

    pub(crate) fn entry_bytes(&self, name: &str) -> Result<&'a [u8], CodecError> {
        self.entry_view(name)
            .map(View::window)
            .ok_or_else(|| CodecError::malformed(format_args!("entry {name} not found")))
    }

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
    ) -> Result<&'a [u8], CodecError> {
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

    pub(crate) fn lists_entry(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    pub(crate) fn has_entry(&self, name: &str) -> bool {
        self.inflated_entries.contains_key(name)
            || self.deferred_members.contains_key(name)
            || self.deferred_breps.contains_key(name)
            || self.breps.iter().any(|brep| brep.name == name)
    }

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

    pub(crate) fn entry_stream(&self, name: &str) -> Result<StreamName, CodecError> {
        let path = match &self.stream {
            Some(outer) => format!("{}/{name}", outer.as_str()),
            None => name.to_owned(),
        };
        StreamName::try_from(path).map_err(CodecError::malformed)
    }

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

    pub(crate) fn with_entry_bytes<R>(
        &self,
        name: &str,
        f: impl FnOnce(&[u8]) -> Result<R, CodecError>,
    ) -> Result<R, CodecError> {
        self.try_with_entry_bytes(name, f)?
            .ok_or_else(|| CodecError::malformed(format_args!("entry {name} not found")))
    }

    pub(crate) fn try_with_entry_bytes<R>(
        &self,
        name: &str,
        f: impl FnOnce(&[u8]) -> Result<R, CodecError>,
    ) -> Result<Option<R>, CodecError> {
        if let Some(view) = self.entry_view(name) {
            return f(view.window()).map(Some);
        }
        if let Some(checkpoint) = self.deferred_breps.get(name) {
            let archive = self
                .archive
                .as_ref()
                .ok_or_else(|| CodecError::malformed("F3D archive snapshot is absent"))?;
            let key = crate::archive_pool::RawBufferKey::new(self.pool_scope(), name);
            let lease = self.history_pool.lease_raw_bytes(
                key,
                cadmpeg_asm::history::ExecutionAuthority::GlobalCoordinator,
                || {
                    let arena = DecodeArena::new();
                    let local = checkpoint.resume(&arena);
                    local.take_trace();
                    let view = archive.open(&local, name)?;
                    Ok(Arc::from(view.window()))
                },
            )?;
            return f(&lease).map(Some);
        }
        Ok(None)
    }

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

    /// The `MetaStream.dat` entry beside the `BulkStream.dat` entry `bulk`.
    pub(crate) fn paired_meta(&self, bulk: &str) -> Option<&ContainerEntry> {
        self.entries
            .iter()
            .find(|entry| cadmpeg_f3d_native::ids::are_paired_streams(&entry.name, bulk))
    }

    /// The `BulkStream.dat` entry beside the `MetaStream.dat` entry `meta`.
    pub(crate) fn paired_bulk(&self, meta: &str) -> Option<&ContainerEntry> {
        self.entries
            .iter()
            .find(|entry| cadmpeg_f3d_native::ids::are_paired_streams(meta, &entry.name))
    }

    /// The serializer magic of the `MetaStream.dat` beside `bulk`.
    pub(crate) fn serializer_magic(&self, bulk: &str) -> Result<u32, CodecError> {
        let name = cadmpeg_f3d_native::ids::meta_stream_name(bulk)
            .ok_or_else(|| CodecError::malformed(format_args!("{bulk} is not a BulkStream")))?;
        crate::metastream::serializer_magic(self.entry_bytes(&name)?, &name)
    }

    pub(crate) fn parsed_metastream(
        &self,
        name: &str,
    ) -> Result<std::sync::Arc<crate::metastream::MetaStream>, CodecError> {
        Ok(std::sync::Arc::clone(
            &self.metastream_and_index(name)?.meta,
        ))
    }

    /// Why the record index of the metadata stream `name` is not read.
    pub(crate) fn unread_record_index(&self, name: &str) -> Result<Option<CodecError>, CodecError> {
        let reason = self.metastream_and_index(name)?.unread_index.clone();
        Ok(reason.map(CodecError::Malformed))
    }

    /// The metadata stream `name`. An index that does not fit its `BulkStream`
    /// gives no records, so that the types and the other streams stay readable.
    fn metastream_and_index(
        &self,
        name: &str,
    ) -> Result<std::sync::Arc<ParsedMetaStream>, CodecError> {
        cached_entry(&self.metastream_cache, name, || {
            let mut meta = crate::metastream::parse(self.entry_bytes(name)?, name)?;
            let index = self
                .paired_bulk(name)
                .and_then(|bulk| self.entry_view(&bulk.name))
                .map(|bulk| crate::metastream::primary_record_frames(&meta, bulk.window().len()));
            let unread_index = match index {
                Some(Err(CodecError::Malformed(reason))) => Some(reason),
                Some(Err(error)) => return Err(error),
                Some(Ok(_)) | None => None,
            };
            if unread_index.is_some() {
                meta.records.clear();
                meta.secondary_records.clear();
            }
            Ok(ParsedMetaStream {
                meta: std::sync::Arc::new(meta),
                unread_index,
            })
        })
    }

    pub(crate) fn design_record_offsets(
        &self,
        name: &str,
    ) -> Result<std::sync::Arc<crate::metastream::IndexedRecordOffsets>, CodecError> {
        cached_entry(&self.record_offsets_cache, name, || {
            Ok(crate::metastream::IndexedRecordOffsets::build(
                self.entry_bytes(name)?,
            ))
        })
    }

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

    pub(crate) fn design_asset_folder(&self) -> Option<&str> {
        match &self.kind {
            F3dContainerKind::Document {
                design_asset_folder,
                ..
            } => Some(design_asset_folder),
            F3dContainerKind::MultiDocument { .. } => None,
        }
    }

    pub(crate) fn design_asset_guid(&self) -> Option<&str> {
        match &self.kind {
            F3dContainerKind::Document {
                design_asset_guid, ..
            } => Some(design_asset_guid),
            F3dContainerKind::MultiDocument { .. } => None,
        }
    }

    pub(crate) fn belongs_to_design_asset(&self, name: &str) -> bool {
        self.design_asset_folder().is_some_and(|folder| {
            name.strip_prefix(folder)
                .is_some_and(|suffix| suffix.starts_with('/'))
        })
    }

    pub(crate) fn is_design_asset_entry(
        &self,
        entry: &ContainerEntry,
        expected_role: ContainerRole,
    ) -> bool {
        entry.role == expected_role && self.belongs_to_design_asset(&entry.name)
    }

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

pub(crate) fn scan<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in(
        ctx,
        root,
        None,
        ScanScope::Full,
        None,
        cadmpeg_core::parallelism(),
    )
}

#[cfg(test)]
pub(crate) fn scan_member<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    path: &str,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in(ctx, root, Some(&stream), ScanScope::Full, None, 1)
}

pub(crate) fn scan_member_in_pool<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    path: &str,
    pool: Arc<crate::archive_pool::HistoryArchivePool>,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in_with_arena_and_pool(
        ctx,
        root,
        Some(&stream),
        ScanScope::Full,
        cadmpeg_core::parallelism(),
        ScanPools {
            buffers: None,
            expand_arena: None,
            pooled: Some(pool),
            reuse_pooled_raw: false,
        },
    )
}

pub(crate) fn scan_member_metadata<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    path: &str,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in(ctx, root, Some(&stream), ScanScope::Metadata, None, 1)
}

#[cfg(test)]
pub(crate) fn scan_member_history_breps<'a>(
    ctx: &DecodeContext<'a>,
    expand_arena: &'a DecodeArena,
    root: View<'a>,
    path: &str,
    workers: usize,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in_with_arena_and_pool(
        ctx,
        root,
        Some(&stream),
        ScanScope::HistoryBreps,
        workers,
        ScanPools {
            buffers: None,
            expand_arena: Some(expand_arena),
            pooled: None,
            reuse_pooled_raw: false,
        },
    )
}

pub(crate) fn scan_member_history_breps_in_pool<'a>(
    ctx: &DecodeContext<'a>,
    expand_arena: &'a DecodeArena,
    root: View<'a>,
    path: &str,
    workers: usize,
    pool: Arc<crate::archive_pool::HistoryArchivePool>,
    reuse_pooled_raw: bool,
) -> Result<ContainerScan<'a>, CodecError> {
    let stream = StreamName::try_from(path.to_owned())
        .map_err(|_| CodecError::malformed("F3Z member path is empty"))?;
    scan_in_with_arena_and_pool(
        ctx,
        root,
        Some(&stream),
        ScanScope::HistoryBreps,
        workers,
        ScanPools {
            buffers: None,
            expand_arena: Some(expand_arena),
            pooled: Some(pool),
            reuse_pooled_raw,
        },
    )
}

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
    pool: Option<(
        Arc<crate::archive_pool::HistoryArchivePool>,
        crate::archive_pool::RawBufferKey,
    )>,
}

impl Clone for DeferredBrep<'_> {
    fn clone(&self) -> Self {
        Self {
            archive: Arc::clone(&self.archive),
            name: self.name.clone(),
            checkpoint: self.checkpoint.clone(),
            len: self.len,
            pool: self
                .pool
                .as_ref()
                .map(|(pool, key)| (Arc::clone(pool), key.clone())),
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
            pool: None,
        }))
    }

    pub(crate) fn deferred_pooled(
        archive: Arc<ArchiveSnapshot<'h>>,
        name: String,
        checkpoint: DecodeCheckpoint,
        len: usize,
        pool: Arc<crate::archive_pool::HistoryArchivePool>,
        raw_key: crate::archive_pool::RawBufferKey,
    ) -> Self {
        Self::Deferred(Box::new(DeferredBrep {
            archive,
            name,
            checkpoint,
            len,
            pool: Some((pool, raw_key)),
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
                if let Some((pool, key)) = &deferred.pool {
                    let lease = pool.lease_raw_bytes(
                        key.clone(),
                        cadmpeg_asm::history::ExecutionAuthority::GlobalCoordinator,
                        || {
                            let arena = DecodeArena::new();
                            let local = deferred.checkpoint.resume(&arena);
                            local.take_trace();
                            let view = deferred.archive.open(&local, &deferred.name)?;
                            Ok(Arc::from(view.window()))
                        },
                    )?;
                    return f(&lease);
                }
                let arena = DecodeArena::new();
                let local = deferred.checkpoint.resume(&arena);
                local.take_trace();
                let view = deferred.archive.open(&local, &deferred.name)?;
                f(view.window())
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SolvedEnd {
    /// The bytes reach the real end of the stream (so save format >= 106
    /// requires an end record).
    StreamEnd,
    /// The bytes were cut at the construction history boundary; the real
    /// stream continues with history and ends with its end record.
    History,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SolvedBytes {
    Owned {
        bytes: Box<[u8]>,
        end: SolvedEnd,
    },
    Slice {
        bytes: Arc<[u8]>,
        len: usize,
        end: SolvedEnd,
    },
}

impl SolvedBytes {
    #[inline]
    pub(crate) const fn end(&self) -> SolvedEnd {
        match self {
            Self::Owned { end, .. } | Self::Slice { end, .. } => *end,
        }
    }
}

impl AsRef<[u8]> for SolvedBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Owned { bytes, .. } => bytes,
            Self::Slice { bytes, len, .. } => &bytes[..*len],
        }
    }
}

impl std::ops::Deref for SolvedBytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_ref()
    }
}

pub(crate) struct ProjectionBuffers<'design, 'history> {
    pub(crate) design: &'design DecodeArena,
    pub(crate) breps: BTreeMap<String, BrepSource<'history>>,
    pub(crate) solved: BTreeMap<String, SolvedBytes>,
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

const EMPTY_HISTORY_TAIL: &[u8; 13] = b"\x0d\x0bdelta_state";

pub(crate) fn has_non_empty_history(buf: &[u8]) -> bool {
    let Some(header) = asm_header::parse(buf) else {
        return false;
    };
    if !header.metadata.has_history_partition() {
        return false;
    }
    let boundary = header.solved_record_limit(buf);
    boundary.and_then(|limit| buf.get(limit..)) != Some(EMPTY_HISTORY_TAIL.as_slice())
}

struct InspectedBrep {
    kernel: Option<KernelFraming>,
    sha: Option<Sha256Digest>,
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

    fn solved<'a>(&self, bytes: &'a [u8]) -> (&'a [u8], SolvedEnd) {
        match self
            .kernel
            .as_ref()
            .and_then(KernelFraming::solved_record_limit)
            .and_then(|limit| (limit < bytes.len()).then(|| bytes.get(..limit)).flatten())
        {
            Some(slice) => (slice, SolvedEnd::History),
            None => (bytes, SolvedEnd::StreamEnd),
        }
    }
}

fn inspect_brep(buf: &[u8]) -> InspectedBrep {
    inspect_brep_with_header(buf, false, false)
}

fn inspect_brep_metadata(buf: &[u8]) -> InspectedBrep {
    InspectedBrep {
        kernel: KernelFraming::of_header(buf),
        sha: None,
        empty_history: false,
        history_boundary: None,
        cached_history_header: None,
    }
}

const METADATA_BREP_PREFIX_BYTES: usize = 8192;

fn try_open_metadata_brep_prefix(
    ctx: &DecodeContext<'_>,
    archive: &ArchiveSnapshot<'_>,
    source_image: View<'_>,
    file: &cadmpeg_container::EntryRecord,
) -> Result<Option<InspectedBrep>, CodecError> {
    if file.compression != cadmpeg_container::ZipCompression::Deflate
        || file.encrypted
        || file.uncompressed_size <= u64_from_index(METADATA_BREP_PREFIX_BYTES)
    {
        return Ok(None);
    }
    archive.validate_member(&file.name)?;
    let stored = file.stored(source_image)?;
    let probe_arena = DecodeArena::new();
    match ctx.try_transaction(
        &probe_arena,
        |tx| -> Result<InspectedBrep, Option<CodecError>> {
            let mut writer = tx
                .begin_expand(cadmpeg_core::decode::ExpandSpec::Exact(u64_from_index(
                    METADATA_BREP_PREFIX_BYTES,
                )))
                .map_err(|err| err.is_fatal().then_some(err))?;
            let Some(prefix) = tx
                .inflate_probe(stored, METADATA_BREP_PREFIX_BYTES, false)
                .map_err(|err| err.is_fatal().then_some(err))?
            else {
                return Err(None);
            };
            if prefix.len() < METADATA_BREP_PREFIX_BYTES {
                return Err(None);
            }
            writer
                .write(&prefix)
                .map_err(|err| err.is_fatal().then_some(err))?;
            let prefix = writer
                .finalize_owned()
                .map_err(|err| err.is_fatal().then_some(err))?;
            Ok(inspect_brep_metadata(&prefix))
        },
    ) {
        Ok(facts) => Ok(Some(facts)),
        Err(cadmpeg_core::decode::Rollback::Failed(Some(limit))) => Err(limit),
        Err(
            cadmpeg_core::decode::Rollback::Failed(None) | cadmpeg_core::decode::Rollback::Unfit,
        ) => Ok(None),
    }
}

fn inspect_brep_history(buf: &[u8]) -> InspectedBrep {
    let kernel = KernelFraming::of_stream(buf);
    let history_boundary = kernel.as_ref().and_then(KernelFraming::solved_record_limit);
    let empty_history =
        history_boundary.and_then(|limit| buf.get(limit..)) == Some(EMPTY_HISTORY_TAIL.as_slice());
    InspectedBrep {
        kernel,
        sha: None,
        empty_history,
        history_boundary,
        cached_history_header: None,
    }
}

fn inspect_brep_with_header(
    buf: &[u8],
    cache_history_header: bool,
    compute_sha256: bool,
) -> InspectedBrep {
    let kernel = KernelFraming::of_stream(buf);
    let sha = compute_sha256.then(|| cadmpeg_ir::hash::digest::Sha256Digest::digest(buf));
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
            match HistoryHeaderIndex::read(buf, width, history_boundary.unwrap_or(0)) {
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

fn open_history_brep<'a>(
    ctx: &DecodeContext<'a>,
    archive: &ArchiveSnapshot<'a>,
    name: &str,
) -> Result<(InspectedBrep, Option<View<'a>>), CodecError> {
    let view = archive.open(ctx, name)?;
    let facts = inspect_brep_history(view.window());
    let view = facts.has_history().then_some(view);
    Ok((facts, view))
}

fn fill_brep_attributes(
    buf: &[u8],
    kernel: Option<&KernelFraming>,
    sha: Option<&Sha256Digest>,
    attributes: &mut BTreeMap<String, String>,
) {
    let solved_record_limit = kernel.and_then(KernelFraming::solved_record_limit);
    attributes.insert("asm_magic".to_owned(), asm_magic_label(buf));
    if let Some(h) = kernel.and_then(KernelFraming::asm_header) {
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
            attributes.insert("history_partition_offset".to_owned(), offset.to_string());
            attributes.insert("solved_record_len".to_owned(), offset.to_string());
        }
        None => {
            attributes.insert("history_partition_offset".to_owned(), "none".to_string());
        }
    }
    if let Some(sha) = sha {
        attributes.insert("sha256".to_owned(), sha.as_str().to_owned());
    }
}

enum Payload<'a> {
    Discard,
    DeferToSerial,
    LazyBrep,
    Stored(&'a [u8]),
    Expanded(Box<[u8]>),
    ExpandedSolved {
        bytes: Box<[u8]>,
        end: SolvedEnd,
    },
    DeferredHistory {
        solved: Box<[u8]>,
        end: SolvedEnd,
        len: usize,
    },
    RetainedHistory {
        full: Arc<[u8]>,
        solved_len: usize,
        end: SolvedEnd,
    },
    PooledMemberHistory(Arc<[u8]>),
    PooledMemberHistoryResident,
}

struct ScanPools<'a, 'b, 'h> {
    buffers: Option<&'b mut ProjectionBuffers<'a, 'h>>,
    expand_arena: Option<&'a DecodeArena>,
    pooled: Option<Arc<crate::archive_pool::HistoryArchivePool>>,
    reuse_pooled_raw: bool,
}

fn scan_in<'a, 'h: 'a>(
    ctx: &DecodeContext<'h>,
    root: View<'h>,
    stream: Option<&StreamName>,
    scope: ScanScope,
    buffers: Option<&mut ProjectionBuffers<'a, 'h>>,
    workers: usize,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_in_with_arena_and_pool(
        ctx,
        root,
        stream,
        scope,
        workers,
        ScanPools {
            buffers,
            expand_arena: None,
            pooled: None,
            reuse_pooled_raw: false,
        },
    )
}

fn scan_in_with_arena_and_pool<'a, 'h: 'a>(
    ctx: &DecodeContext<'h>,
    root: View<'h>,
    stream: Option<&StreamName>,
    scope: ScanScope,
    workers: usize,
    pools: ScanPools<'a, '_, 'h>,
) -> Result<ContainerScan<'a>, CodecError> {
    const WAVE_BYTES: u64 = 128 * 1024 * 1024;
    const WAVE_ENTRIES: usize = 128;
    let ScanPools {
        mut buffers,
        expand_arena,
        pooled,
        reuse_pooled_raw,
    } = pools;
    let compute_brep_sha256 = buffers.is_none();
    #[cfg(test)]
    crate::test_support::scan_counts::record(root);
    let source_image = View::over_retained(root.window());
    let defer_member_history = pooled.is_some()
        && stream.is_some()
        && matches!(scope, ScanScope::HistoryBreps | ScanScope::Full);
    let history_pool =
        pooled.unwrap_or_else(|| Arc::new(crate::archive_pool::HistoryArchivePool::new()));
    let pool_scope = stream.map_or("", StreamName::as_str);
    let source_image_arc = ctx
        .source_image()
        .filter(|arc| {
            std::ptr::eq(source_image.window().as_ptr(), arc.as_ptr())
                && source_image.window().len() == arc.len()
        })
        .map(Arc::clone);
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
    let parallel_member_full = defer_member_history && scope == ScanScope::Full && !defer_members;
    let parallel_inspect_breps = buffers.is_none()
        && !parallel_history
        && !parallel_member_full
        && scope == ScanScope::Full
        && !defer_members;
    let avail_helpers = cadmpeg_core::parallelism::available_helpers();
    let fork_workers =
        if (buffers.is_some() || parallel_history || parallel_member_full) && !defer_members {
            workers.min(avail_helpers.checked_add(1).unwrap_or(avail_helpers))
        } else {
            1
        };
    let cache_history_header_full =
        scope == ScanScope::Full && (wants_history || buffers.is_none());
    let mut pending_inspect: Vec<(usize, usize, &'a [u8], bool)> = Vec::new();
    for wave in cadmpeg_core::decode::wave_ranges(files, WAVE_ENTRIES, WAVE_BYTES, |file| {
        file.uncompressed_size
    }) {
        let wave_files = &files[wave];
        let mut pending = ctx
            .fork_each_with(
                cadmpeg_core::decode::ForkOptions {
                    workers: fork_workers,
                    max_inflight_weight: Some(WAVE_BYTES),
                },
                wave_files,
                |file| file.uncompressed_size,
                |local, file| {
                    let role = classify(&file.name);
                    let is_brep_role =
                        matches!(role, ContainerRole::BrepSmbh | ContainerRole::BrepSmb);
                    if parallel_member_full {
                        if !is_brep_role
                            || file.compression == cadmpeg_container::ZipCompression::Stored
                        {
                            return Some((local.take_trace(), Payload::DeferToSerial, None));
                        }
                        let view = archive.open(local, &file.name).ok()?;
                        let framing =
                            inspect_brep_with_header(view.window(), !geometry, compute_brep_sha256);
                        return Some((
                            local.take_trace(),
                            Payload::PooledMemberHistory(Arc::from(view.window())),
                            Some(framing),
                        ));
                    }
                    if skip(role, &file.name) {
                        file.stored(source_image).ok()?;
                        return Some((local.take_trace(), Payload::Discard, None));
                    }
                    if lazy_breps && is_brep_role {
                        file.stored(source_image).ok()?;
                        return Some((local.take_trace(), Payload::LazyBrep, None));
                    }
                    if is_history_breps
                        && defer_member_history
                        && reuse_pooled_raw
                        && is_brep_role
                        && file.compression != cadmpeg_container::ZipCompression::Stored
                    {
                        let raw_key =
                            crate::archive_pool::RawBufferKey::new(pool_scope, &file.name);
                        if let Some(cached) = history_pool.get_raw_bytes(&raw_key) {
                            let facts = inspect_brep_history(&cached);
                            let payload = if facts.has_history() {
                                Payload::PooledMemberHistoryResident
                            } else {
                                Payload::Discard
                            };
                            return Some((local.take_trace(), payload, Some(facts)));
                        }
                    }
                    let view = archive.open(local, &file.name).ok()?;
                    let framing = is_brep_role.then(|| {
                        if is_history_breps {
                            inspect_brep_history(view.window())
                        } else {
                            inspect_brep_with_header(
                                view.window(),
                                cache_history_header_full,
                                compute_brep_sha256,
                            )
                        }
                    });
                    let payload = if is_history_breps {
                        if is_brep_role && framing.as_ref().is_none_or(|f| !f.has_history()) {
                            Payload::Discard
                        } else if file.compression == cadmpeg_container::ZipCompression::Stored {
                            Payload::Stored(file.stored(source_image).ok()?.window())
                        } else if defer_member_history && is_brep_role {
                            Payload::PooledMemberHistory(Arc::from(view.window()))
                        } else {
                            Payload::Expanded(view.window().into())
                        }
                    } else if scan_only(role, &file.name) {
                        Payload::Discard
                    } else if file.compression == cadmpeg_container::ZipCompression::Stored {
                        Payload::Stored(file.stored(source_image).ok()?.window())
                    } else {
                        let bytes = view.window();
                        match &framing {
                            Some(facts) if geometry => {
                                let (solved, end) = facts.solved(bytes);
                                Payload::ExpandedSolved {
                                    bytes: solved.into(),
                                    end,
                                }
                            }
                            Some(facts) if defer_history && facts.has_history() => {
                                let (solved, end) = facts.solved(bytes);
                                let solved_len = solved.len();
                                if wants_history {
                                    Payload::RetainedHistory {
                                        full: Arc::from(bytes),
                                        solved_len,
                                        end,
                                    }
                                } else {
                                    Payload::DeferredHistory {
                                        solved: solved.into(),
                                        end,
                                        len: bytes.len(),
                                    }
                                }
                            }
                            _ => Payload::Expanded(bytes.into()),
                        }
                    };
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
            let mut pooled_member_brep: Option<Arc<[u8]>> = None;
            let mut lazy_brep = false;
            let mut dropped_brep = false;
            let retained = |bytes: Option<&'a [u8]>| {
                bytes
                    .map(|bytes| {
                        checkpoint.resume(&temporary).register_slice(
                            View::over_retained(bytes),
                            cadmpeg_core::decode::ByteRange {
                                start: 0,
                                end: u64_from_index(bytes.len()),
                            },
                        )
                    })
                    .transpose()
            };
            let (staged_history, staged_member_full, staged) = if parallel_history {
                (staged, None, None)
            } else if parallel_member_full {
                (None, staged, None)
            } else {
                (None, None, staged)
            };
            let opened = if let Some((target_arena, (payload, facts))) =
                expand_arena.zip(staged_history)
            {
                framing = facts;
                Ok(retained(match payload {
                    Payload::Discard => {
                        dropped_brep = is_brep;
                        None
                    }
                    Payload::Stored(bytes) => Some(bytes),
                    Payload::Expanded(bytes) | Payload::ExpandedSolved { bytes, .. } => {
                        Some(target_arena.alloc(bytes))
                    }
                    Payload::PooledMemberHistory(full) => {
                        let raw_key = crate::archive_pool::RawBufferKey::new(pool_scope, &name);
                        history_pool.cache_raw_bytes(raw_key, full);
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::PooledMemberHistoryResident => {
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::DeferToSerial
                    | Payload::LazyBrep
                    | Payload::DeferredHistory { .. }
                    | Payload::RetainedHistory { .. } => None,
                })?)
            } else if let Some((Payload::PooledMemberHistory(full), facts)) = staged_member_full {
                let raw_key = crate::archive_pool::RawBufferKey::new(pool_scope, &name);
                history_pool.cache_raw_bytes(raw_key, Arc::clone(&full));
                deferred_breps.insert(name.clone(), checkpoint.clone());
                pooled_member_brep = Some(full);
                framing = facts;
                Ok(None)
            } else if let (Some((payload, facts)), Some(buffers)) = (staged, buffers.as_deref_mut())
            {
                framing = facts;
                let bytes = match payload {
                    Payload::Discard | Payload::DeferToSerial => None,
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
                    Payload::ExpandedSolved { bytes, end } if is_brep => {
                        solved = Some(SolvedBytes::Owned { bytes, end });
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::Expanded(bytes) if is_brep && geometry => {
                        solved = Some(SolvedBytes::Owned {
                            bytes,
                            end: SolvedEnd::StreamEnd,
                        });
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::Expanded(bytes) if is_brep && defer_history => {
                        solved = Some(SolvedBytes::Owned {
                            bytes,
                            end: SolvedEnd::StreamEnd,
                        });
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::DeferredHistory {
                        solved: solved_bytes,
                        end,
                        len,
                    } => {
                        solved = Some(SolvedBytes::Owned {
                            bytes: solved_bytes,
                            end,
                        });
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
                    Payload::RetainedHistory {
                        full,
                        solved_len,
                        end,
                    } => {
                        let len = full.len();
                        let raw_key = crate::archive_pool::RawBufferKey::new(pool_scope, &name);
                        let cached =
                            history_pool.cache_raw_bytes(raw_key.clone(), Arc::clone(&full));
                        solved = if cached {
                            Some(SolvedBytes::Slice {
                                bytes: full,
                                len: solved_len,
                                end,
                            })
                        } else {
                            Some(SolvedBytes::Owned {
                                bytes: full[..solved_len].into(),
                                end,
                            })
                        };
                        buffers.breps.insert(
                            name.clone(),
                            BrepSource::deferred_pooled(
                                Arc::clone(&archive),
                                name.clone(),
                                checkpoint.clone(),
                                len,
                                Arc::clone(&history_pool),
                                raw_key,
                            ),
                        );
                        deferred_breps.insert(name.clone(), checkpoint.clone());
                        None
                    }
                    Payload::Expanded(bytes) | Payload::ExpandedSolved { bytes, .. } => {
                        Some(buffers.design.alloc(bytes))
                    }
                    Payload::PooledMemberHistory(_) | Payload::PooledMemberHistoryResident => None,
                };
                Ok(retained(bytes)?)
            } else {
                ctx.run_part(|| {
                    if skip(role, &name) {
                        file.stored(source_image).map(|_| None)
                    } else if lazy_breps && is_brep {
                        file.stored(source_image).map(|_| {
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
                            let (solved_slice, end) = facts.solved(view.window());
                            solved = Some(SolvedBytes::Owned {
                                bytes: solved_slice.into(),
                                end,
                            });
                            deferred_breps.insert(name.clone(), checkpoint.clone());
                            framing = Some(facts);
                            Ok(None)
                        })
                    } else if is_metadata && is_brep {
                        if compression == cadmpeg_container::ZipCompression::Stored {
                            let stored = file.stored(source_image)?;
                            framing = Some(inspect_brep_metadata(stored.window()));
                            dropped_brep = true;
                            Ok(None)
                        } else {
                            ctx.with_arena(&temporary, |local| {
                                if let Some(prefix_facts) = try_open_metadata_brep_prefix(
                                    local,
                                    &archive,
                                    source_image,
                                    file,
                                )? {
                                    framing = Some(prefix_facts);
                                } else {
                                    let view = archive.open(local, &file.name)?;
                                    framing = Some(inspect_brep_metadata(view.window()));
                                }
                                dropped_brep = true;
                                Ok(None)
                            })
                        }
                    } else if is_history_breps && is_brep {
                        if defer_member_history
                            && compression != cadmpeg_container::ZipCompression::Stored
                        {
                            let raw_key = crate::archive_pool::RawBufferKey::new(pool_scope, &name);
                            if reuse_pooled_raw {
                                if let Some(cached) = history_pool.get_raw_bytes(&raw_key) {
                                    let facts = inspect_brep_history(&cached);
                                    if facts.has_history() {
                                        deferred_breps.insert(name.clone(), checkpoint.clone());
                                    } else {
                                        dropped_brep = true;
                                    }
                                    framing = Some(facts);
                                    return Ok(None);
                                }
                            }
                            ctx.with_arena(&temporary, |local| {
                                let view = archive.open(local, &name)?;
                                let facts = inspect_brep_history(view.window());
                                if facts.has_history() {
                                    history_pool.cache_raw_bytes(raw_key, Arc::from(view.window()));
                                    deferred_breps.insert(name.clone(), checkpoint.clone());
                                } else {
                                    dropped_brep = true;
                                }
                                framing = Some(facts);
                                Ok(None)
                            })
                        } else {
                            let inflated = expand_arena.filter(|_| {
                                compression != cadmpeg_container::ZipCompression::Stored
                            });
                            let (facts, view) = match inflated {
                                Some(target) => ctx.with_arena(target, |local| {
                                    open_history_brep(local, &archive, &name)
                                })?,
                                None => open_history_brep(ctx, &archive, &name)?,
                            };
                            framing = Some(facts);
                            dropped_brep = view.is_none();
                            Ok(view)
                        }
                    } else if defer_member_history
                        && scope == ScanScope::Full
                        && is_brep
                        && compression != cadmpeg_container::ZipCompression::Stored
                    {
                        ctx.with_arena(&temporary, |local| {
                            let view = archive.open(local, &file.name)?;
                            let cache_history_header = !geometry;
                            let facts = inspect_brep_with_header(
                                view.window(),
                                cache_history_header,
                                compute_brep_sha256,
                            );
                            let full: Arc<[u8]> = Arc::from(view.window());
                            let raw_key = crate::archive_pool::RawBufferKey::new(pool_scope, &name);
                            history_pool.cache_raw_bytes(raw_key, Arc::clone(&full));
                            deferred_breps.insert(name.clone(), checkpoint.clone());
                            pooled_member_brep = Some(full);
                            framing = Some(facts);
                            Ok(None)
                        })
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
                                let facts = inspect_brep_with_header(
                                    view.window(),
                                    cache_history_header,
                                    compute_brep_sha256,
                                );
                                if facts.has_history() {
                                    let bytes = view.window();
                                    let len = bytes.len();
                                    let (solved_slice, end) = facts.solved(bytes);
                                    let solved_len = solved_slice.len();
                                    if wants_history {
                                        let full: Arc<[u8]> = Arc::from(bytes);
                                        let raw_key = crate::archive_pool::RawBufferKey::new(
                                            pool_scope, &name,
                                        );
                                        let cached = history_pool
                                            .cache_raw_bytes(raw_key.clone(), Arc::clone(&full));
                                        solved = if cached {
                                            Some(SolvedBytes::Slice {
                                                bytes: full,
                                                len: solved_len,
                                                end,
                                            })
                                        } else {
                                            Some(SolvedBytes::Owned {
                                                bytes: solved_slice.into(),
                                                end,
                                            })
                                        };
                                        buffers.breps.insert(
                                            name.clone(),
                                            BrepSource::deferred_pooled(
                                                Arc::clone(&archive),
                                                name.clone(),
                                                checkpoint.clone(),
                                                len,
                                                Arc::clone(&history_pool),
                                                raw_key,
                                            ),
                                        );
                                    } else {
                                        solved = Some(SolvedBytes::Owned {
                                            bytes: solved_slice.into(),
                                            end,
                                        });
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
                                    framing = Some(facts);
                                    Ok(None)
                                } else if defer_history {
                                    solved = Some(SolvedBytes::Owned {
                                        bytes: view.window().into(),
                                        end: SolvedEnd::StreamEnd,
                                    });
                                    deferred_breps.insert(name.clone(), checkpoint.clone());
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
                            | ContainerRole::Properties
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
                    let stored = file.stored(source_image)?;
                    attributes.insert("payload_error".to_owned(), error.to_string());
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
            } else if parallel_inspect_breps
                && framing.is_none()
                && solved.is_none()
                && pooled_member_brep.is_none()
                && view.is_some()
                && is_brep
            {
                if let Some(buf) = view.map(View::window) {
                    pending_inspect.push((
                        entries.len(),
                        breps.len(),
                        buf,
                        scope == ScanScope::Full && !geometry,
                    ));
                    breps.push(BrepFacts {
                        name: name.clone(),
                        uncompressed_len: uncompressed_size,
                        kernel: None,
                        sha256: None,
                        empty_history: false,
                        history_boundary: None,
                        cached_history_header: None,
                        lazy: false,
                    });
                }
            } else if let Some(buf) = solved
                .as_deref()
                .or(pooled_member_brep.as_deref())
                .or_else(|| view.filter(|_| is_brep).map(View::window))
            {
                let InspectedBrep {
                    kernel,
                    sha,
                    empty_history,
                    history_boundary,
                    cached_history_header,
                } = framing.unwrap_or_else(|| {
                    inspect_brep_with_header(
                        buf,
                        scope == ScanScope::Full && !geometry,
                        compute_brep_sha256,
                    )
                });
                fill_brep_attributes(buf, kernel.as_ref(), sha.as_ref(), &mut attributes);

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
                    sha256: Some(Sha256Digest::from_bytes([0; 32])),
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
    }

    if !pending_inspect.is_empty() {
        const PARALLEL_INSPECT_MIN_BYTES: usize = 256 * 1024;
        let total_bytes: Option<usize> = pending_inspect
            .iter()
            .try_fold(0_usize, |acc, (_, _, buf, _)| acc.checked_add(buf.len()));
        let avail = cadmpeg_core::parallelism::available_helpers();
        let inspect_workers = workers
            .min(avail.checked_add(1).unwrap_or(avail))
            .min(pending_inspect.len());
        let schedule = cadmpeg_core::parallelism::Schedule::at_once(inspect_workers).when(
            pending_inspect.len() >= 2
                && total_bytes.is_none_or(|n| n >= PARALLEL_INSPECT_MIN_BYTES),
        );
        let inspected = schedule.map(pending_inspect.len(), |idx| {
            let (_, _, buf, cache_history_header) = pending_inspect[idx];
            inspect_brep_with_header(buf, cache_history_header, compute_brep_sha256)
        });
        for ((entry_idx, brep_idx, buf, _), facts) in pending_inspect.into_iter().zip(inspected) {
            let InspectedBrep {
                kernel,
                sha,
                empty_history,
                history_boundary,
                cached_history_header,
            } = facts;
            if let Some(entry) = entries.get_mut(entry_idx) {
                fill_brep_attributes(buf, kernel.as_ref(), sha.as_ref(), &mut entry.attributes);
            }
            if let Some(brep) = breps.get_mut(brep_idx) {
                brep.kernel = kernel;
                brep.sha256 = sha;
                brep.empty_history = empty_history;
                brep.history_boundary = history_boundary;
                brep.cached_history_header = cached_history_header;
            }
        }
    }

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
        let scope = cadmpeg_f3d_native::ids::native_scope(&entry.name);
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
    let working_bytes = archive.entries().iter().try_fold(
        u64_from_index(source_image.window().len()),
        |total, entry| total.checked_add(entry.uncompressed_size),
    );
    let directory_recovery = archive.recovery_note();
    let archive = (matches!(kind, F3dContainerKind::MultiDocument { .. })
        || !deferred_breps.is_empty())
    .then_some(archive);
    let mut scan = ContainerScan {
        source_image: source_image.window(),
        source_image_arc,
        history_pool,
        entries,
        archive_member_sizes,
        breps,
        text_breps: std::collections::HashMap::new(),
        kind,
        manifest_diagnostics,
        manifest_reference_extension,
        manifest_lineage_urn,
        lineage_members: None,
        directory_recovery,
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

fn bound_design_bulk_streams(scan: &mut ContainerScan<'_>) {
    let bulk_streams = scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    for name in bulk_streams {
        let Some(meta_name) = cadmpeg_f3d_native::ids::meta_stream_name(&name) else {
            continue;
        };
        let (Some(view), Ok(meta)) = (scan.entry_view(&name), scan.parsed_metastream(&meta_name))
        else {
            continue;
        };
        let Some(run) = crate::metastream::unindexed_record_run(view.window(), &meta) else {
            continue;
        };
        let Some(end) = view.start().checked_add(run.start) else {
            continue;
        };
        let Some(bounded) = view.child(view.start(), end) else {
            continue;
        };
        let stored = view.window().len();
        scan.full_bulk_streams.insert(name.clone(), view);
        scan.inflated_entries.insert(name.clone(), bounded);
        scan.unindexed_record_runs.push((name, run, stored));
    }
}

pub(crate) fn summarize(
    scan: &ContainerScan<'_>,
    dialects: cadmpeg_core::dialect::DialectLayers,
) -> ContainerSummary {
    ContainerSummary::new(
        dialects,
        cadmpeg_ir::ContainerKind::Zip,
        scan.entries.clone(),
        Vec::new(),
        summary_notes(scan, SummaryScope::ContainerOnly),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SummaryScope {
    ContainerOnly,
    FullDecode,
}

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
    if let Some(non_design) = scan.breps.len().checked_sub(design_brep_count) {
        if non_design != 0 {
            notes.push(format!(
                "{non_design} ASM BREP stream(s) belong to non-Design assets"
            ));
        }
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

fn root_f3d_members<'a>(entries: &'a BTreeMap<String, View<'_>>) -> Vec<&'a str> {
    let mut members = Vec::new();
    for name in entries.keys().map(String::as_str) {
        if !name.contains('/') && is_f3d_name(name) {
            members.push(name);
        }
    }
    members
}

pub(crate) fn is_f3d_name(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("f3d"))
}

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

/// The BREP entries of the Design asset that can hold a history: all but those
/// whose parsed header states no history partition, or whose partition is
/// empty.
pub(crate) fn possible_history_entries<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s str> + 's {
    let without = design_breps(scan)
        .filter(|brep| {
            let header = brep.kernel.as_ref().and_then(KernelFraming::asm_header);
            brep.empty_history
                || header.is_some_and(|header| !header.metadata.has_history_partition())
        })
        .map(|brep| brep.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    brep_entries(scan)
        .map(|entry| entry.name.as_str())
        .filter(move |name| !without.contains(name))
}

pub(crate) fn select_history_brep<'s>(scan: &'s ContainerScan<'_>) -> Option<&'s BrepFacts> {
    let mut candidates = history_breps(scan);
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

pub(crate) fn select_fallback_brep<'s>(scan: &'s ContainerScan<'_>) -> Option<&'s BrepFacts> {
    if let Some(history) = select_history_brep(scan) {
        return Some(history);
    }
    let mut candidates = design_breps(scan);
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

pub(crate) fn design_breps<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s BrepFacts> + 's {
    scan.breps
        .iter()
        .filter(|brep| scan.belongs_to_design_asset(&brep.name))
}

pub(crate) fn paramesh_entries<'s>(
    scan: &'s ContainerScan<'_>,
) -> impl Iterator<Item = &'s ContainerEntry> + 's {
    scan.entries
        .iter()
        .filter(|entry| scan.is_design_asset_entry(entry, ContainerRole::Paramesh))
}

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
        let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        let deflated = cadmpeg_container::member_options(zip::CompressionMethod::Deflated);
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
    fn projection_scan_skips_eager_brep_sha256_and_pools_standalone_history() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use std::io::Write;
        let stream = crate::test_support::history_stream::DesignScale {
            states: 8,
            bodies: 8,
            faces_per_body: 2,
            updates_per_state: 1,
        }
        .history_smbh();
        assert!(stream.len() > super::METADATA_BREP_PREFIX_BYTES);
        let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        let deflated = cadmpeg_container::member_options(zip::CompressionMethod::Deflated);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        zip.start_file(
            "FusionAssetName[Active]/Breps.BlobParts/BREP.h.smbh",
            deflated,
        )
        .unwrap();
        zip.write_all(&stream).unwrap();
        let archive = zip.finish().unwrap().into_inner();

        let arena = DecodeArena::new();
        let design = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&archive, &arena, &DecodePolicy::default()).unwrap();

        // Full container scan (inspect path) computes eager SHA-256.
        let inspect_scan = super::scan(&ctx, root).unwrap();
        let inspect_brep = super::history_breps(&inspect_scan).next().unwrap();
        let expected_sha = cadmpeg_ir::hash::digest::Sha256Digest::digest(&stream);
        assert_eq!(inspect_brep.sha256, Some(expected_sha));

        // Projection scan skips eager SHA-256 and caches raw bytes in history_pool
        // so multiple reads hit Tier 1 without re-inflating.
        let mut buffers = super::ProjectionBuffers {
            design: &design,
            breps: std::collections::BTreeMap::default(),
            solved: std::collections::BTreeMap::new(),
        };
        let proj_scan = super::scan_for_projection(&ctx, root, &mut buffers).unwrap();
        let proj_brep = super::history_breps(&proj_scan).next().unwrap();
        assert_eq!(proj_brep.sha256, None);
        let raw_key = crate::archive_pool::RawBufferKey::new("", &proj_brep.name);
        assert!(
            proj_scan.history_pool().is_raw_resident(&raw_key),
            "standalone history stream must be cached in Tier-1 pool during projection scan"
        );
        let source = buffers.breps.get(&proj_brep.name).unwrap();
        for _ in 0..3 {
            source
                .with_bytes(|b| {
                    assert_eq!(b, stream.as_slice());
                    Ok(())
                })
                .unwrap();
        }
        assert!(
            proj_scan.history_pool().stats().raw_hits >= 3,
            "repeated standalone history reads must hit Tier-1 pool"
        );

        // Metadata scan uses bounded 8 KiB prefix inflate and matches full kernel header.
        let meta_scan = super::scan_member_metadata(&ctx, root, "member.f3d").unwrap();
        let meta_brep = super::history_breps(&meta_scan).next().unwrap();
        assert_eq!(
            meta_brep.kernel.as_ref().and_then(|k| k.asm_header()),
            inspect_brep.kernel.as_ref().and_then(|k| k.asm_header())
        );
    }

    #[test]
    fn metadata_prefix_inflate_rolls_back_on_corrupt_deflate_under_tight_budget() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use std::io::Write;

        // Build a synthetic `.smbh` larger than 8 KiB with Huffman-compressible
        // data so corrupting compressed bytes near offset 256 causes `inflate_probe`
        // to decode a partial prefix (< 8 KiB) before hitting a DEFLATE error and
        // rolling back `try_transaction`.
        let mut payload = Vec::new();
        for i in 0..1_200_usize {
            let line = format!("asm-record-{i:04}-payload-data\n");
            payload.extend_from_slice(line.as_bytes());
        }
        assert!(payload.len() > super::METADATA_BREP_PREFIX_BYTES * 2);

        let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        let deflated = cadmpeg_container::member_options(zip::CompressionMethod::Deflated);
        let brep_name = "FusionAssetName[Active]/Breps.BlobParts/BREP.corrupt.smbh";
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        zip.start_file(brep_name, deflated).unwrap();
        zip.write_all(&payload).unwrap();
        let mut archive = zip.finish().unwrap().into_inner();

        // Locate the exact central-directory-validated stored span of the BREP
        // entry and set RFC 1951 reserved block type (`BTYPE=11`, byte `0x06`)
        // so `inflate_probe` fails and `try_transaction` must roll back cleanly
        // before falling back to `archive.open`.
        let data_start = {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&archive, &arena, &DecodePolicy::default()).unwrap();
            let snap = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).unwrap();
            let entry = snap.entry(brep_name).unwrap();
            let range = entry.stored_range().unwrap();
            usize::try_from(range.start).unwrap()
        };
        archive[data_start] = 0x06;

        // First measure how many bytes `scan_member_metadata` actually charges under
        // an unlimited budget (this should reflect only the single fallback open,
        // NOT 8192 + fallback!).
        let unlimited_arena = DecodeArena::new();
        let (unlimited_ctx, unlimited_root) =
            DecodeContext::from_root_bytes(&archive, &unlimited_arena, &DecodePolicy::default())
                .unwrap();
        let unlimited_scan =
            super::scan_member_metadata(&unlimited_ctx, unlimited_root, "corrupt.f3d").unwrap();
        assert_eq!(unlimited_scan.given_up.len(), 1);
        let entry = unlimited_scan
            .entries
            .iter()
            .find(|e| e.name == brep_name)
            .unwrap();
        assert!(entry.attributes.contains_key("payload_error"));
        let charged = unlimited_ctx.usage().decompressed;

        // Re-run with `max_decompressed_bytes_total` tight enough to fit the single
        // fallback `archive.open` charge (`payload.len()`) without room for an extra
        // leaked 8192-byte prefix charge: must still succeed as a part-level give-up
        // rather than fusing the session with `ResourceLimit(DecompressedBytes)`!
        let mut tight = DecodePolicy::desktop();
        let tight_total = charged.max(u64::try_from(payload.len()).unwrap());
        tight.limits.max_decompressed_bytes_total = tight_total;
        let tight_arena = DecodeArena::new();
        let (tight_ctx, tight_root) =
            DecodeContext::from_root_bytes(&archive, &tight_arena, &tight).unwrap();
        let tight_scan =
            super::scan_member_metadata(&tight_ctx, tight_root, "corrupt.f3d").unwrap();
        assert_eq!(tight_scan.given_up.len(), 1);
        assert!(tight_ctx.resource_refusal().is_none());
        assert_eq!(tight_ctx.usage().decompressed, charged);
    }
}
