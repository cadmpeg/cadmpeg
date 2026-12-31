// SPDX-License-Identifier: Apache-2.0
//! Single-pass ZIP metadata snapshots with budgeted entry opening.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{
    u64_from_index, ByteRange, DecodeContext, ExpandSpec, ExpandWriter, View,
};
use cadmpeg_core::{CodecError, ContainerEntry};

use crate::compression::{deflate_writer, zstd_writer, PROBE_BYTES};

use locate::Sole;
use records::{CentralHeader, EndRecord, LocalHeader, Zip64End};

mod admission;
mod entry;
pub(crate) mod evidence;
mod index;
pub(crate) mod local;
pub(crate) mod locate;
mod probe;
pub(crate) mod records;
pub(crate) mod write;

/// Compression methods supported by [`ArchiveSnapshot::open`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipCompression {
    /// The entry payload is stored directly in the archive.
    Stored,
    /// The entry payload is a raw-DEFLATE member.
    Deflate,
    /// The entry payload is a Zstandard frame.
    Zstd,
    /// A declared method whose payload cannot be decoded by this service.
    Unsupported(u16),
}

impl ZipCompression {
    pub(crate) const fn of(method: u16) -> Self {
        match method {
            0 => Self::Stored,
            8 => Self::Deflate,
            20 | 93 => Self::Zstd,
            method => Self::Unsupported(method),
        }
    }

    /// The first expanded bytes of a member whose stored bytes start with
    /// `stored`, at most `cap` of a DEFLATE stream. `None` for a stream that
    /// does not inflate, and for a method that this probe does not read.
    fn start<'bytes>(
        self,
        ctx: &DecodeContext<'_>,
        stored: &'bytes [u8],
        cap: usize,
    ) -> Result<Option<Cow<'bytes, [u8]>>, CodecError> {
        Ok(match self {
            Self::Stored => Some(Cow::Borrowed(stored)),
            Self::Deflate => ctx
                .inflate_probe(View::over_retained(stored), cap, false)?
                .map(Cow::Owned),
            Self::Zstd | Self::Unsupported(_) => None,
        })
    }

    /// Returns the stable container-summary label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Deflate => "deflate",
            Self::Zstd => "zstd",
            Self::Unsupported(_) => "unsupported",
        }
    }

    /// Storage of a member with these declared stored and expanded sizes.
    ///
    /// A stored member whose declared compressed size is smaller than its
    /// uncompressed size is a malformed declaration, reported here
    /// rather than normalized into a legal span.
    pub fn storage(
        self,
        compressed_size: u64,
        uncompressed_size: u64,
    ) -> Result<cadmpeg_core::container::EntryStorage, &'static str> {
        use cadmpeg_core::container::{CompressionMethod, EntryStorage, VerbatimLabel};
        let method = match self {
            Self::Stored => {
                return EntryStorage::framed(
                    VerbatimLabel::Stored,
                    uncompressed_size,
                    compressed_size,
                )
            }
            Self::Deflate => CompressionMethod::Deflate,
            Self::Zstd => CompressionMethod::Zstd,
            Self::Unsupported(_) => {
                return Ok(EntryStorage::payload_only(
                    VerbatimLabel::None,
                    compressed_size,
                ))
            }
        };
        Ok(EntryStorage::Compressed {
            method,
            stored: Some(compressed_size),
            expanded: Some(uncompressed_size),
        })
    }
}

/// ZIP declaration facts retained after the parser is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRecord {
    /// Entry name from the central directory or a recovered local header.
    pub name: String,
    /// Compression method admitted by the snapshot.
    pub compression: ZipCompression,
    /// Whether the declared payload is encrypted.
    pub encrypted: bool,
    /// General-purpose bit flags from the central or recovered local header.
    pub flags: u16,
    /// CRC-32 of the uncompressed payload.
    pub crc32: u32,
    /// Compressed payload size.
    pub compressed_size: u64,
    /// Uncompressed payload size.
    pub uncompressed_size: u64,
    /// Physical start of the local header.
    pub header_start: u64,
    /// Physical start of the payload, when the local member frame is readable.
    pub data_start: Option<u64>,
    /// Physical start of the central record, or local header during recovery.
    pub central_start: u64,
    declaration: Declaration,
    utf8_name: bool,
    local_header_error: Option<&'static str>,
    metadata_error: Option<&'static str>,
    unreadable_range: Option<ByteRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Declaration {
    Central(ByteRange),
    Local(ByteRange),
}

impl EntryRecord {
    /// Whether this entry is identified by a recovered local declaration.
    pub fn is_recovered(&self) -> bool {
        matches!(self.declaration, Declaration::Local(_))
    }

    /// Exact central record or recovered local-header declaration.
    pub fn declaration_range(&self) -> ByteRange {
        match self.declaration {
            Declaration::Central(range) | Declaration::Local(range) => range,
        }
    }

    /// Whether the declaration uses the Unicode filename flag.
    pub fn uses_utf8_name_encoding(&self) -> bool {
        self.utf8_name
    }

    /// Exact stored bytes retained when opening a member fails. An unreadable
    /// local frame is retained whole, without claiming a payload boundary.
    pub fn stored_range(&self) -> Result<ByteRange, CodecError> {
        match self.data_start {
            Some(start) => Ok(ByteRange {
                start,
                end: self.data_end()?,
            }),
            None => self.unreadable_range.ok_or_else(|| {
                CodecError::malformed("ZIP unreadable member has no bounded source span")
            }),
        }
    }

    /// The stored bytes of this member in `archive`, the bytes that the record
    /// was read from, at their offsets there.
    ///
    /// # Errors
    ///
    /// Returns an error when the stored range is unbounded or lies outside
    /// `archive`.
    pub fn stored<'a>(&self, archive: View<'a>) -> Result<View<'a>, CodecError> {
        slice(archive, self.stored_range()?).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "ZIP payload of {:?} escapes the archive",
                self.name
            ))
        })
    }

    /// The bytes that stand for a member that does not open: its stored bytes,
    /// or its declaration when the archive bounds no stored bytes for it.
    pub fn evidence<'a>(&self, archive: View<'a>) -> Option<View<'a>> {
        self.stored(archive)
            .ok()
            .or_else(|| slice(archive, self.declaration_range()))
    }

    /// Whether this entry is a folder: a folder name, and no content.
    pub fn is_folder(&self) -> bool {
        self.uncompressed_size == 0 && MemberPath::of(&self.name) == MemberPath::Folder
    }

    /// Whether `self` and `other` declare the same member: matching
    /// compression, general-purpose flags, CRC-32, sizes, and
    /// stored payload bytes in `archive`.
    pub fn same_member_as(&self, other: &Self, archive: View<'_>) -> bool {
        if self.compression != other.compression
            || self.flags != other.flags
            || self.crc32 != other.crc32
            || self.compressed_size != other.compressed_size
            || self.uncompressed_size != other.uncompressed_size
        {
            return false;
        }
        let (Ok(left_range), Ok(right_range)) = (self.stored_range(), other.stored_range()) else {
            return false;
        };
        if left_range == right_range {
            return true;
        }
        matches!(
            (slice(archive, left_range), slice(archive, right_range)),
            (Some(left), Some(right)) if left.window() == right.window()
        )
    }

    fn verify(&self, bytes: &[u8]) -> Result<(), CodecError> {
        if u64_from_index(bytes.len()) != self.uncompressed_size {
            return Err(CodecError::malformed(format_args!(
                "stored size mismatch for {}",
                self.name
            )));
        }
        if crc32fast::hash(bytes) != self.crc32 {
            return Err(CodecError::malformed(format_args!(
                "CRC mismatch for {}",
                self.name
            )));
        }
        Ok(())
    }

    /// Returns the exclusive compressed-payload boundary.
    pub fn data_end(&self) -> Result<u64, CodecError> {
        self.data_start
            .ok_or_else(|| CodecError::malformed("ZIP member has no readable payload frame"))?
            .checked_add(self.compressed_size)
            .ok_or_else(|| {
                CodecError::malformed(format_args!("ZIP data range overflows for {}", self.name))
            })
    }
}

fn slice(archive: View<'_>, range: ByteRange) -> Option<View<'_>> {
    let offset = |value: u64| usize::try_from(value).ok()?.checked_add(archive.start());
    archive.child(offset(range.start)?, offset(range.end)?)
}

/// The place in a package that the name of a member states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberPath {
    /// A relative path to a file.
    File,
    /// A relative path to a folder, with one trailing `/`.
    Folder,
    /// No path inside the package: an empty name, a NUL, a backslash, or a
    /// path with an empty, `.` or `..` component.
    Unsafe,
}

impl MemberPath {
    /// The place that `name` states.
    pub fn of(name: &str) -> Self {
        let (path, place) = match name.strip_suffix('/') {
            Some(path) => (path, Self::Folder),
            None => (name, Self::File),
        };
        if path.contains(['\\', '\0'])
            || path
                .split('/')
                .any(|component| matches!(component, "" | "." | ".."))
        {
            Self::Unsafe
        } else {
            place
        }
    }
}

/// A ZIP declaration snapshot over one decode-session root view.
#[derive(Debug)]
pub struct ArchiveSnapshot<'a> {
    root: View<'a>,
    central_start: u64,
    entries: Vec<EntryRecord>,
    by_name: BTreeMap<String, usize>,
    recovery: Option<Box<local::Recovery>>,
}

struct ZipIndex<'bytes> {
    archive: zip::ZipArchive<index::NamespaceReader<'bytes>>,
    admitted: DirectoryPreflight,
}

enum Admission<T> {
    Indexed(T),
    Unreadable(CodecError),
}

impl<'bytes> ZipIndex<'bytes> {
    fn admit(ctx: &DecodeContext<'_>, bytes: &'bytes [u8]) -> Result<Admission<Self>, CodecError> {
        let admitted = match directory_admission(ctx, bytes)? {
            Admission::Indexed(admitted) => admitted,
            Admission::Unreadable(error) => return Ok(Admission::Unreadable(error)),
        };
        let Some(reader) = index::NamespaceReader::new(bytes, admitted.end_record) else {
            return Ok(Admission::Unreadable(CodecError::malformed(
                "not a readable ZIP: end record escapes archive",
            )));
        };
        let archive = match zip::ZipArchive::new(reader) {
            Ok(archive) => archive,
            Err(
                error @ (zip::result::ZipError::InvalidArchive(_) | zip::result::ZipError::Io(_)),
            ) => {
                return Ok(Admission::Unreadable(CodecError::malformed(format_args!(
                    "not a readable ZIP: {error}"
                ))));
            }
            Err(error) => {
                return Err(CodecError::malformed(format_args!(
                    "not a readable ZIP: {error}"
                )))
            }
        };
        Ok(Admission::Indexed(Self { archive, admitted }))
    }
}

impl<'a> ArchiveSnapshot<'a> {
    /// Parses the directory, or recovers bounded local frames when it is unreadable.
    pub fn new(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        Self::read_directory(ctx, root, false)
    }

    /// Reads central names in declaration order and retains repeated names.
    /// Name lookup selects the first declaration.
    pub fn with_repeated_names(
        ctx: &DecodeContext<'a>,
        root: View<'a>,
    ) -> Result<Self, CodecError> {
        Self::read_directory(ctx, root, true)
    }

    fn read_directory(
        ctx: &DecodeContext<'a>,
        root: View<'a>,
        repeats: bool,
    ) -> Result<Self, CodecError> {
        let (index, admitted) = if repeats {
            let admitted = match directory_admission(ctx, root.window())? {
                Admission::Indexed(admitted) => admitted,
                Admission::Unreadable(error) => return local::recover(root, error),
            };
            (None, admitted)
        } else {
            let index = match ZipIndex::admit(ctx, root.window())? {
                Admission::Indexed(index) => index,
                Admission::Unreadable(error) => return local::recover(root, error),
            };
            let admitted = index.admitted;
            (Some(index), admitted)
        };
        let (archive_central_start, archive_offset, central_entry_count) =
            if let Some(index) = &index {
                let start = index.archive.central_directory_start();
                // The index keeps one member for each name.
                if index.archive.len() != admitted.entry_count {
                    return Err(CodecError::Malformed(
                        "ZIP central directory contains duplicate entry names".into(),
                    ));
                }
                (start, index.archive.offset(), admitted.entry_count)
            } else {
                (
                    admitted.central_start,
                    admitted.archive_offset.ok_or_else(|| {
                        CodecError::malformed("ZIP directory offset exceeds its position")
                    })?,
                    admitted.entry_count,
                )
            };
        let mut entries = Vec::new();
        let mut central = archive_central_start;
        for ordinal in 0..central_entry_count {
            let (name, metadata_error) = if let Some(index) = &index {
                let name = index
                    .archive
                    .name_for_index(ordinal)
                    .ok_or_else(|| CodecError::malformed("ZIP indexed name is absent"))?
                    .map_err(|error| {
                        CodecError::malformed(format_args!("invalid ZIP entry name: {error}"))
                    })?;
                (name, None)
            } else {
                let (name, error) =
                    index::declaration_name(root.window(), central, admitted.entries_end)?;
                (name.into(), error)
            };
            let admission = entry::read(
                root.window(),
                central,
                name.into_owned(),
                archive_offset,
                archive_central_start,
            )?;
            let (mut record, next) = match admission {
                Admission::Indexed(record) => record,
                Admission::Unreadable(error) => {
                    drop(index);
                    return local::recover(root, error);
                }
            };
            record.metadata_error = metadata_error;
            entries.push(record);
            central = next;
        }
        entry::frame_unreadable_members(&mut entries, archive_central_start);
        drop(index);
        let by_name = entries
            .iter()
            .enumerate()
            .rev()
            .map(|(index, entry)| (entry.name.clone(), index))
            .collect();
        Ok(Self {
            root,
            central_start: archive_central_start,
            entries,
            by_name,
            recovery: None,
        })
    }

    /// Tests an indexed name without opening payloads or applying compression
    /// and encryption admission. Temporary index storage remains scoped.
    pub fn contains_matching_name(
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        mut matches: impl FnMut(&str) -> bool,
    ) -> Result<bool, CodecError> {
        let index = match ZipIndex::admit(ctx, root.window())? {
            Admission::Indexed(index) => index,
            Admission::Unreadable(error) => return Err(error),
        };
        for candidate in index.archive.file_names() {
            let candidate = candidate.map_err(|error| {
                CodecError::malformed(format_args!("invalid ZIP entry name: {error}"))
            })?;
            if matches(&candidate) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The first four bytes of the local header of a ZIP member.
    pub const MEMBER_SIGNATURE: [u8; 4] = LocalHeader::SIGNATURE;

    /// The first four bytes of the end record of a ZIP archive.
    pub const END_SIGNATURE: [u8; 4] = EndRecord::SIGNATURE;

    /// Whether `bytes` start at the local header of a ZIP member.
    pub fn starts_with_member(bytes: &[u8]) -> bool {
        bytes.starts_with(&LocalHeader::SIGNATURE)
    }

    /// Whether `bytes` start as a ZIP archive does: at a member or, in an archive
    /// without members, at the end record.
    pub fn starts_archive(bytes: &[u8]) -> bool {
        Self::starts_with_member(bytes) || bytes.starts_with(&EndRecord::SIGNATURE)
    }

    /// Whether `bytes`, a file of a format with a packaged and a bare form, are
    /// the package: they start at a member, or they end in a directory and
    /// `is_bare` does not recognize their start as the bare form.
    pub fn is_archive(bytes: &[u8], is_bare: impl FnOnce(&[u8]) -> bool) -> bool {
        Self::starts_with_member(bytes) || !is_bare(bytes) && Self::has_footer(bytes)
    }

    /// Whether the bounded ZIP footer window contains an end-record signature.
    /// This is a probe hint; directory admission must still prove the archive.
    pub fn has_footer(bytes: &[u8]) -> bool {
        let tail = match bytes.len().checked_sub(locate::FOOTER_WINDOW) {
            Some(start) => &bytes[start..],
            None => bytes,
        };
        tail.windows(4)
            .any(|signature| signature == EndRecord::SIGNATURE)
    }

    /// Reads only directory and footer evidence for seekable source detection.
    /// The returned image has rebased directory offsets and excludes member
    /// payloads and opaque archive comments;
    /// it must only be used for detection, never inspection or decoding.
    pub fn detection_image(
        ctx: &DecodeContext<'_>,
        source: &mut dyn cadmpeg_core::ReadSeek,
    ) -> Result<Option<Vec<u8>>, CodecError> {
        Ok(probe::read(ctx, source)?.map(|directory| directory.image))
    }

    /// Whether a member of the ZIP in `source` answers `matches`, which gets
    /// the name of the member and its first expanded bytes, as
    /// [`Self::member_start`] gives them. The search stops at the first match.
    /// A source without a readable directory has no members.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal or the failure of a read.
    pub fn source_has_member(
        ctx: &DecodeContext<'_>,
        source: &mut dyn cadmpeg_core::ReadSeek,
        matches: impl FnMut(&str, Option<&[u8]>) -> bool,
    ) -> Result<bool, CodecError> {
        probe::has_member(ctx, source, matches)
    }

    /// The first expanded bytes of a member, for a test of its content.
    /// `None` for a member that is encrypted, that has no readable frame, or
    /// that is neither stored nor a DEFLATE stream.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of the expansion.
    pub fn member_start(
        &self,
        ctx: &DecodeContext<'_>,
        entry: &EntryRecord,
    ) -> Result<Option<Cow<'a, [u8]>>, CodecError> {
        let Some(stored) = self
            .member_range(entry)
            .ok()
            .filter(|_| !entry.encrypted)
            .and_then(|_| entry.stored(self.root).ok())
        else {
            return Ok(None);
        };
        let stored = stored.window();
        entry.compression.start(
            ctx,
            stored.get(..PROBE_BYTES).unwrap_or(stored),
            PROBE_BYTES,
        )
    }

    /// Returns declarations in directory order, or physical order during recovery.
    pub fn entries(&self) -> &[EntryRecord] {
        &self.entries
    }

    /// The member that stands first in the bytes.
    pub fn first_member(&self) -> Option<&EntryRecord> {
        self.entries.iter().min_by_key(|entry| entry.header_start)
    }

    /// Detection probe for bytes that do not start at a local header: whether
    /// they end in a ZIP directory that lists a member `matches`. A directory
    /// that does not parse answers `false`.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of reading the directory.
    pub fn footer_lists(
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        matches: impl FnMut(&str) -> bool,
    ) -> Result<bool, CodecError> {
        if !Self::has_footer(bytes) {
            return Ok(false);
        }
        match Self::contains_matching_name(ctx, View::over_retained(bytes), matches) {
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            found => Ok(found.unwrap_or(false)),
        }
    }

    /// The stored bytes of member `name`, at their offsets in the bytes this
    /// archive was read from.
    ///
    /// # Errors
    ///
    /// Returns an error when no member has the name, or its stored range is
    /// unbounded or lies outside those bytes.
    pub fn stored_member(&self, name: &str) -> Result<View<'a>, CodecError> {
        self.entry(name)
            .ok_or_else(|| CodecError::malformed(format_args!("no member named {name:?}")))?
            .stored(View::over_retained(self.root.window()))
    }

    /// Finds an entry record by its exact archive name.
    pub fn entry(&self, name: &str) -> Option<&EntryRecord> {
        self.by_name.get(name).map(|index| &self.entries[*index])
    }

    /// Directory failure that required local recovery. A codec must report this
    /// through its loss vocabulary even if all recovered members open.
    pub fn recovery_reason(&self) -> Option<&str> {
        self.recovery
            .as_ref()
            .map(|recovery| recovery.reason.as_str())
    }

    /// The text of the loss that reports a recovery from the local headers.
    pub fn recovery_note(&self) -> Option<String> {
        self.recovery_reason().map(|reason| {
            format!(
                "the ZIP central directory is unreadable ({reason}); members were recovered \
                 from their local headers"
            )
        })
    }

    /// Unframed remainder after the bounded local walk. Offsets are relative to
    /// this archive view. These bytes remain source-only, never expanded data.
    pub fn recovery_tail(&self) -> Option<ByteRange> {
        self.recovery.as_ref().and_then(|recovery| recovery.tail)
    }

    /// Checks the local frame and stored extent of an indexed member.
    pub fn validate_member(&self, name: &str) -> Result<(), CodecError> {
        let entry = self
            .entry(name)
            .ok_or_else(|| CodecError::malformed(format_args!("ZIP entry {name} is absent")))?;
        self.member_range(entry).map(|_| ())
    }

    fn member_range(&self, entry: &EntryRecord) -> Result<ByteRange, CodecError> {
        if let Some(error) = entry.metadata_error.or(entry.local_header_error) {
            return Err(CodecError::malformed(format_args!(
                "{}: {error}",
                entry.name
            )));
        }
        let end = entry.data_end()?;
        let archive_start = u64_from_index(self.root.start());
        let absolute_start = archive_start
            .checked_add(
                entry
                    .data_start
                    .ok_or_else(|| CodecError::malformed("ZIP member payload frame is absent"))?,
            )
            .ok_or_else(|| {
                CodecError::malformed(format_args!("ZIP data range overflows for {}", entry.name))
            })?;
        let absolute_end = archive_start.checked_add(end).ok_or_else(|| {
            CodecError::malformed(format_args!("ZIP data range overflows for {}", entry.name))
        })?;
        if absolute_end > u64_from_index(self.root.end()) {
            return Err(CodecError::malformed(format_args!(
                "ZIP data range escapes archive for {}",
                entry.name
            )));
        }
        Ok(ByteRange {
            start: absolute_start,
            end: absolute_end,
        })
    }

    /// Opens an exact entry name as a borrowed stored slice or budgeted expanded view.
    pub fn open(&self, ctx: &DecodeContext<'a>, name: &str) -> Result<View<'a>, CodecError> {
        let (entry, range) = self.readable(name)?;
        let view = if entry.compression == ZipCompression::Stored {
            ctx.register_slice(self.root, range)?
        } else {
            self.expand(ctx, entry, range)?.finalize()?
        };
        entry.verify(view.window())?;
        Ok(view)
    }

    /// Opens an exact entry name as bytes that do not stay in the arena of `ctx`.
    pub fn open_owned<'ctx>(
        &self,
        ctx: &DecodeContext<'ctx>,
        name: &str,
    ) -> Result<Vec<u8>, CodecError>
    where
        'a: 'ctx,
    {
        let (entry, range) = self.readable(name)?;
        let bytes = self.expand(ctx, entry, range)?.finalize_owned()?;
        entry.verify(&bytes)?;
        Ok(bytes)
    }

    fn readable(&self, name: &str) -> Result<(&EntryRecord, ByteRange), CodecError> {
        let entry = self
            .entry(name)
            .ok_or_else(|| CodecError::malformed(format_args!("ZIP entry {name} is absent")))?;
        let range = self.member_range(entry)?;
        if entry.encrypted {
            return Err(CodecError::NotImplemented(format!(
                "encrypted ZIP entry {}",
                entry.name
            )));
        }
        if let ZipCompression::Unsupported(method) = entry.compression {
            return Err(CodecError::NotImplemented(format!(
                "ZIP compression {method:?} for {}",
                entry.name
            )));
        }
        Ok((entry, range))
    }

    fn expand<'session, 'ctx>(
        &self,
        ctx: &'session DecodeContext<'ctx>,
        entry: &EntryRecord,
        range: ByteRange,
    ) -> Result<ExpandWriter<'session, 'ctx>, CodecError>
    where
        'a: 'ctx,
    {
        let source = usize::try_from(range.start)
            .ok()
            .zip(usize::try_from(range.end).ok())
            .and_then(|(start, end)| self.root.child(start, end))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "ZIP data range escapes archive for {}",
                    entry.name
                ))
            })?;
        let spec = ExpandSpec::Exact(entry.uncompressed_size);
        match entry.compression {
            ZipCompression::Zstd => zstd_writer(ctx, source, spec),
            ZipCompression::Deflate => {
                let (writer, consumed) = deflate_writer(ctx, source, spec, |error| {
                    CodecError::malformed(format_args!("cannot inflate {}: {error}", entry.name))
                })?;
                if consumed != source.window().len() {
                    return Err(CodecError::malformed(
                        "raw-DEFLATE member does not exhaust its declared ZIP payload",
                    ));
                }
                Ok(writer)
            }
            ZipCompression::Stored | ZipCompression::Unsupported(_) => {
                let mut writer = ctx.begin_expand(spec)?;
                writer.write(source.window())?;
                Ok(writer)
            }
        }
    }

    /// Builds generic entry summaries using a codec-owned role classifier.
    pub fn container_entries(
        &self,
        classify: impl Fn(&str) -> cadmpeg_core::container::ContainerRole,
    ) -> Vec<ContainerEntry> {
        let mut output = Vec::new();
        for entry in &self.entries {
            let mut attributes = BTreeMap::new();
            attributes.insert("crc32".to_owned(), format!("{:08x}", entry.crc32));
            for (key, value) in [
                ("header_offset", entry.header_start),
                (
                    if entry.is_recovered() {
                        "recovered_local_header_offset"
                    } else {
                        "central_header_offset"
                    },
                    entry.central_start,
                ),
            ] {
                attributes.insert(key.to_owned(), format!("{value}"));
            }
            if let Some(reason) = self.recovery_reason() {
                attributes.insert("archive_recovery".to_owned(), reason.to_owned());
            }
            if let Some(offset) = entry.data_start {
                attributes.insert("data_offset".to_owned(), format!("{offset}"));
            }
            if let Some(error) = entry.local_header_error {
                attributes.insert("local_header_error".to_owned(), error.to_owned());
            }
            if let Some(error) = entry.metadata_error {
                attributes.insert("metadata_error".to_owned(), error.to_owned());
            }
            if let ZipCompression::Unsupported(method) = entry.compression {
                attributes.insert("compression".to_owned(), format!("{method:?}"));
            }
            if entry.encrypted {
                attributes.insert("encrypted".to_owned(), "true".to_owned());
            }
            let storage = if entry.encrypted {
                cadmpeg_core::container::EntryStorage::payload_only(
                    cadmpeg_core::container::VerbatimLabel::None,
                    entry.compressed_size,
                )
            } else {
                declared_storage(
                    entry.compression,
                    entry.compressed_size,
                    entry.uncompressed_size,
                    &mut attributes,
                )
            };
            output.push(ContainerEntry {
                name: entry.name.clone(),
                role: classify(&entry.name),
                storage,
                attributes,
            });
        }
        output
    }

    /// Partitions every physical archive byte by ZIP structural role.
    pub fn physical_ledger(&self) -> Result<Vec<PhysicalSpan>, CodecError> {
        physical_ledger(self.root.window(), &self.entries, self.central_start)
    }
}

#[derive(Debug, Clone, Copy)]
struct DirectoryPreflight {
    end_record: usize,
    central_start: u64,
    archive_offset: Option<u64>,
    entry_count: usize,
    entries_end: u64,
}

fn preflight_central_directory(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<DirectoryPreflight, CodecError> {
    match directory_admission(ctx, bytes)? {
        Admission::Indexed(admitted) => Ok(admitted),
        Admission::Unreadable(error) => Err(error),
    }
}

fn directory_admission(
    _ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Admission<DirectoryPreflight>, CodecError> {
    let (start, tail) = locate::footer(bytes);
    let (candidates, mut zip64_records) = locate::candidates(tail, start);
    let directory = locate::sole(&candidates, |candidate| {
        Ok(central_directory_inventory(
            bytes,
            candidate,
            &mut zip64_records,
        ))
    })?;
    match directory {
        Sole::One(directory) => Ok(Admission::Indexed(directory)),
        Sole::Absent(error) => {
            Ok(Admission::Unreadable(error.unwrap_or_else(|| {
                CodecError::malformed("ZIP end record is absent")
            })))
        }
        Sole::Ambiguous => Err(CodecError::malformed(
            "ZIP has ambiguous terminal central-directory declarations",
        )),
    }
}

fn central_header_at(bytes: &[u8], offset: u64) -> Option<(CentralHeader, u64)> {
    let header = CentralHeader::read(locate::bytes_at(bytes, offset))?;
    let next = offset.checked_add(u64_from_index(header.len()))?;
    Some((header, next))
}

fn central_directory_inventory(
    bytes: &[u8],
    candidate: &locate::Candidate,
    zip64_records: &mut locate::Zip64Records,
) -> Result<DirectoryPreflight, CodecError> {
    let mut source = locate::Uncharged(bytes);
    let Ok(claim) = candidate.claim(&mut source, zip64_records);
    let claim = claim.ok_or_else(|| CodecError::malformed("ZIP64 end record is absent"))?;
    let Ok(extent) = locate::frame_directory(&mut source, &claim, |_, _, _, _| Ok(()));
    let extent = extent.ok_or_else(|| CodecError::malformed("ZIP central header is absent"))?;
    Ok(DirectoryPreflight {
        end_record: usize::try_from(candidate.end)
            .map_err(|_| CodecError::malformed("ZIP end record offset does not fit memory"))?,
        central_start: extent.start,
        archive_offset: extent.archive_offset,
        entry_count: usize::try_from(claim.entries)
            .map_err(|_| CodecError::malformed("ZIP entry count exceeds memory"))?,
        entries_end: extent.entries_end,
    })
}

/// Whether the file that `name` ends in has the extension `extension`, in any
/// case. `name` can separate its folders with `/` or `\\`. A file name that
/// starts with its only dot has no extension, and a folder name that ends in a
/// separator names no file.
pub fn has_extension(name: &str, extension: &str) -> bool {
    name.rsplit(['/', '\\'])
        .next()
        .and_then(|file| file.rsplit_once('.'))
        .is_some_and(|(stem, found)| !stem.is_empty() && found.eq_ignore_ascii_case(extension))
}

/// The structural role of a ZIP physical range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipSpanRole {
    /// ZIP local-header signature for the named entry.
    LocalSignature(String),
    /// ZIP local-header fields for the named entry.
    LocalFields(String),
    /// ZIP local-header name for the named entry.
    LocalName(String),
    /// ZIP local-header extra data for the named entry.
    LocalExtra(String),
    /// ZIP compressed payload for the named entry.
    CompressedPayload(String),
    /// ZIP data descriptor for the named entry.
    DataDescriptor(String),
    /// Uninterpreted ZIP bytes, including padding and unreadable local frames.
    Padding {
        /// Owning entry, when the padding belongs to one.
        entry: Option<String>,
    },
    /// ZIP central-header signature for the named entry.
    CentralSignature(String),
    /// ZIP central-header fields for the named entry.
    CentralFields(String),
    /// ZIP central-header name for the named entry.
    CentralName(String),
    /// ZIP central-header extra data for the named entry.
    CentralExtra(String),
    /// ZIP central-header comment for the named entry.
    CentralComment(String),
    /// ZIP64 end-of-central-directory record.
    Zip64EndRecord,
    /// ZIP64 end-of-central-directory locator.
    Zip64EndLocator,
    /// ZIP end-of-central-directory record.
    EndRecord,
}

impl ZipSpanRole {
    /// The name of the role, without the entry that owns the range.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::LocalSignature(_) => "local-signature",
            Self::LocalFields(_) => "local-fields",
            Self::LocalName(_) => "local-name",
            Self::LocalExtra(_) => "local-extra",
            Self::CompressedPayload(_) => "compressed-payload",
            Self::DataDescriptor(_) => "data-descriptor",
            Self::Padding { .. } => "archive-padding",
            Self::CentralSignature(_) => "central-signature",
            Self::CentralFields(_) => "central-fields",
            Self::CentralName(_) => "central-name",
            Self::CentralExtra(_) => "central-extra",
            Self::CentralComment(_) => "central-comment",
            Self::Zip64EndRecord => "zip64-end-record",
            Self::Zip64EndLocator => "zip64-end-locator",
            Self::EndRecord => "end-record",
        }
    }

    /// The entry that owns the range.
    pub fn entry(&self) -> Option<&str> {
        match self {
            Self::LocalSignature(entry)
            | Self::LocalFields(entry)
            | Self::LocalName(entry)
            | Self::LocalExtra(entry)
            | Self::CompressedPayload(entry)
            | Self::DataDescriptor(entry)
            | Self::CentralSignature(entry)
            | Self::CentralFields(entry)
            | Self::CentralName(entry)
            | Self::CentralExtra(entry)
            | Self::CentralComment(entry) => Some(entry),
            Self::Padding { entry } => entry.as_deref(),
            Self::Zip64EndRecord | Self::Zip64EndLocator | Self::EndRecord => None,
        }
    }

    /// The role that [`Self::label`] and [`Self::entry`] state.
    ///
    /// # Errors
    ///
    /// States why where no role has the label, or the role needs an entry or
    /// takes none.
    pub fn from_label(label: &str, entry: Option<String>) -> Result<Self, String> {
        let named = |entry: Option<String>, role: fn(String) -> Self| {
            entry
                .map(role)
                .ok_or_else(|| format!("archive span role {label} requires an owning entry"))
        };
        let unit = |entry: Option<String>, role: Self| match entry {
            Some(_) => Err(format!(
                "archive span role {label} cannot carry an owning entry"
            )),
            None => Ok(role),
        };
        match label {
            "local-signature" => named(entry, Self::LocalSignature),
            "local-fields" => named(entry, Self::LocalFields),
            "local-name" => named(entry, Self::LocalName),
            "local-extra" => named(entry, Self::LocalExtra),
            "compressed-payload" => named(entry, Self::CompressedPayload),
            "data-descriptor" => named(entry, Self::DataDescriptor),
            "archive-padding" => Ok(Self::Padding { entry }),
            "central-signature" => named(entry, Self::CentralSignature),
            "central-fields" => named(entry, Self::CentralFields),
            "central-name" => named(entry, Self::CentralName),
            "central-extra" => named(entry, Self::CentralExtra),
            "central-comment" => named(entry, Self::CentralComment),
            "zip64-end-record" => unit(entry, Self::Zip64EndRecord),
            "zip64-end-locator" => unit(entry, Self::Zip64EndLocator),
            "end-record" => unit(entry, Self::EndRecord),
            _ => Err(format!("unknown archive span role {label}")),
        }
    }
}

/// One exact physical range in a ZIP archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalSpan {
    /// Inclusive byte offset.
    pub start: u64,
    /// Exclusive byte offset.
    pub end: u64,
    /// Structural role, including an owning entry where applicable.
    pub role: ZipSpanRole,
}

fn push_region(regions: &mut Vec<PhysicalSpan>, start: u64, end: u64, role: ZipSpanRole) {
    if start < end {
        regions.push(PhysicalSpan { start, end, role });
    }
}

fn physical_ledger(
    bytes: &[u8],
    entries: &[EntryRecord],
    central_begin: u64,
) -> Result<Vec<PhysicalSpan>, CodecError> {
    let len = u64_from_index(bytes.len());
    let mut regions = Vec::new();
    let mut local_order: Vec<&EntryRecord> = entries.iter().collect();
    local_order.sort_by_key(|left| left.header_start);
    if central_begin > len {
        return Err(CodecError::Malformed(
            "ZIP central directory begins after the archive".into(),
        ));
    }
    let mut locals = local_order.as_slice();
    while let Some((&entry, tail)) = locals.split_first() {
        locals = tail;
        let Some(data_start) = entry.data_start else {
            let range = entry.stored_range()?;
            push_region(
                &mut regions,
                range.start,
                range.end,
                ZipSpanRole::Padding {
                    entry: Some(entry.name.clone()),
                },
            );
            continue;
        };
        let header =
            LocalHeader::read(locate::bytes_at(bytes, entry.header_start)).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "invalid local header signature for {}",
                    entry.name
                ))
            })?;
        let offset_overflow = || {
            CodecError::malformed(format_args!(
                "local header offset overflows for {}",
                entry.name
            ))
        };
        let sig_end = entry
            .header_start
            .checked_add(4)
            .ok_or_else(offset_overflow)?;
        let fixed_end = entry
            .header_start
            .checked_add(u64_from_index(header.name().start))
            .ok_or_else(offset_overflow)?;
        let name_end = entry
            .header_start
            .checked_add(u64_from_index(header.name().end))
            .ok_or_else(offset_overflow)?;
        let extra_end = entry
            .header_start
            .checked_add(u64_from_index(header.extra().end))
            .ok_or_else(offset_overflow)?;
        if extra_end != data_start {
            return Err(CodecError::malformed(format_args!(
                "local header lengths disagree for {}",
                entry.name
            )));
        }
        push_region(
            &mut regions,
            entry.header_start,
            sig_end,
            ZipSpanRole::LocalSignature(entry.name.clone()),
        );
        push_region(
            &mut regions,
            sig_end,
            fixed_end,
            ZipSpanRole::LocalFields(entry.name.clone()),
        );
        push_region(
            &mut regions,
            fixed_end,
            name_end,
            ZipSpanRole::LocalName(entry.name.clone()),
        );
        push_region(
            &mut regions,
            name_end,
            extra_end,
            ZipSpanRole::LocalExtra(entry.name.clone()),
        );
        push_region(
            &mut regions,
            data_start,
            entry.data_end()?,
            ZipSpanRole::CompressedPayload(entry.name.clone()),
        );

        let next = tail.first().map_or(central_begin, |next| next.header_start);
        if entry.data_end()? > next {
            return Err(CodecError::malformed(format_args!(
                "compressed payload overlaps following ZIP record for {}",
                entry.name
            )));
        }
        if entry.data_end()? < next {
            if header.has_descriptor() {
                let descriptor_end = parse_data_descriptor(bytes, entry, &header, next)?;
                push_region(
                    &mut regions,
                    entry.data_end()?,
                    descriptor_end,
                    ZipSpanRole::DataDescriptor(entry.name.clone()),
                );
                push_region(
                    &mut regions,
                    descriptor_end,
                    next,
                    ZipSpanRole::Padding {
                        entry: Some(entry.name.clone()),
                    },
                );
            } else {
                push_region(
                    &mut regions,
                    entry.data_end()?,
                    next,
                    ZipSpanRole::Padding {
                        entry: Some(entry.name.clone()),
                    },
                );
            }
        }
    }

    let mut central_order: Vec<&EntryRecord> = entries
        .iter()
        .filter(|entry| !entry.is_recovered())
        .collect();
    central_order.sort_by_key(|left| left.central_start);
    let mut central_end = central_begin;
    for entry in central_order {
        let (header, record_end) =
            central_header_at(bytes, entry.central_start).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "invalid central header signature for {}",
                    entry.name
                ))
            })?;
        let offset_overflow = || {
            CodecError::malformed(format_args!(
                "central header offset overflows for {}",
                entry.name
            ))
        };
        let sig_end = entry
            .central_start
            .checked_add(4)
            .ok_or_else(offset_overflow)?;
        let fixed_end = entry
            .central_start
            .checked_add(u64_from_index(header.name().start))
            .ok_or_else(offset_overflow)?;
        let name_end = entry
            .central_start
            .checked_add(u64_from_index(header.name().end))
            .ok_or_else(offset_overflow)?;
        let extra_end = entry
            .central_start
            .checked_add(u64_from_index(header.extra().end))
            .ok_or_else(offset_overflow)?;
        if record_end > len {
            return Err(CodecError::malformed(format_args!(
                "truncated central header for {}",
                entry.name
            )));
        }
        push_region(
            &mut regions,
            entry.central_start,
            sig_end,
            ZipSpanRole::CentralSignature(entry.name.clone()),
        );
        push_region(
            &mut regions,
            sig_end,
            fixed_end,
            ZipSpanRole::CentralFields(entry.name.clone()),
        );
        push_region(
            &mut regions,
            fixed_end,
            name_end,
            ZipSpanRole::CentralName(entry.name.clone()),
        );
        push_region(
            &mut regions,
            name_end,
            extra_end,
            ZipSpanRole::CentralExtra(entry.name.clone()),
        );
        push_region(
            &mut regions,
            extra_end,
            record_end,
            ZipSpanRole::CentralComment(entry.name.clone()),
        );
        central_end = central_end.max(record_end);
    }

    classify_end_records(bytes, central_end, len, &mut regions)?;
    partition(len, &regions)
}

fn parse_data_descriptor(
    bytes: &[u8],
    entry: &EntryRecord,
    header: &LocalHeader,
    record_end: u64,
) -> Result<u64, CodecError> {
    let start = entry.data_end()?;
    let descriptor = locate::bytes_at(bytes, start);
    let signature = descriptor.starts_with(b"PK\x07\x08").then_some(4_usize);
    let widths = if header.has_wide_sizes() {
        [8_usize, 4]
    } else {
        [4, 8]
    };
    for values in signature.into_iter().chain([0_usize]) {
        for width in widths {
            let Some(size_off) = values.checked_add(4) else {
                continue;
            };
            let Some(expanded_off) = size_off.checked_add(width) else {
                continue;
            };
            let Some(desc_len) = expanded_off.checked_add(width) else {
                continue;
            };
            let Some(end) = start.checked_add(u64_from_index(desc_len)) else {
                continue;
            };
            let size_at = |at| match width {
                4 => View::u32_le_at(descriptor, at).map(u64::from),
                _ => View::u64_le_at(descriptor, at),
            };
            if end <= record_end
                && View::u32_le_at(descriptor, values) == Some(entry.crc32)
                && size_at(size_off) == Some(entry.compressed_size)
                && size_at(expanded_off) == Some(entry.uncompressed_size)
            {
                return Ok(end);
            }
        }
    }
    Err(CodecError::malformed(format_args!(
        "invalid data descriptor for {}",
        entry.name
    )))
}

fn classify_end_records(
    bytes: &[u8],
    mut offset: u64,
    len: u64,
    regions: &mut Vec<PhysicalSpan>,
) -> Result<(), CodecError> {
    while offset < len {
        let record = locate::bytes_at(bytes, offset);
        let (role, size) = match record {
            [b'P', b'K', 6, 6, ..] => (ZipSpanRole::Zip64EndRecord, Zip64End::stated_len(record)),
            [b'P', b'K', 6, 7, ..] => (
                ZipSpanRole::Zip64EndLocator,
                Some(u64_from_index(crate::layout::zip64_locator::LEN)),
            ),
            [b'P', b'K', 5, 6, ..] => (
                ZipSpanRole::EndRecord,
                EndRecord::read(record).map(|record| u64_from_index(record.len())),
            ),
            _ => (
                ZipSpanRole::Padding { entry: None },
                len.checked_sub(offset),
            ),
        };
        let end = size
            .and_then(|size| offset.checked_add(size))
            .filter(|end| *end <= len)
            .ok_or_else(|| CodecError::malformed(format_args!("truncated {}", role.label())))?;
        push_region(regions, offset, end, role);
        offset = end;
    }
    Ok(())
}

fn partition(len: u64, regions: &[PhysicalSpan]) -> Result<Vec<PhysicalSpan>, CodecError> {
    let mut boundaries = BTreeSet::from([0_u64, len]);
    for region in regions {
        if region.end > len || region.start > region.end {
            return Err(CodecError::Malformed(
                "invalid physical ledger region".into(),
            ));
        }
        boundaries.insert(region.start);
        boundaries.insert(region.end);
    }
    let points: Vec<u64> = boundaries.into_iter().collect();
    let mut ordered_regions: Vec<&PhysicalSpan> = regions.iter().collect();
    ordered_regions.sort_by_key(|left| (left.start, left.end));
    let mut region_index = 0_usize;
    let mut spans = Vec::new();
    for pair in points.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        while ordered_regions
            .get(region_index)
            .is_some_and(|region| region.end <= start)
        {
            region_index = region_index.checked_add(1).ok_or_else(|| {
                CodecError::Malformed("physical ZIP ledger index overflow".into())
            })?;
        }
        let owner = ordered_regions
            .get(region_index)
            .copied()
            .filter(|region| region.start <= start && end <= region.end)
            .ok_or_else(|| {
                CodecError::Malformed(
                    "physical ZIP ledger contains an unclassified byte range".into(),
                )
            })?;
        spans.push(PhysicalSpan {
            start,
            end,
            role: owner.role.clone(),
        });
    }
    Ok(spans)
}

fn declared_storage(
    compression: ZipCompression,
    compressed_size: u64,
    uncompressed_size: u64,
    attributes: &mut BTreeMap<String, String>,
) -> cadmpeg_core::container::EntryStorage {
    match compression.storage(compressed_size, uncompressed_size) {
        Ok(storage) => storage,
        Err(message) => {
            attributes.insert(
                "storage_declaration".to_owned(),
                format!("{message}: {compressed_size}/{uncompressed_size}"),
            );
            cadmpeg_core::container::EntryStorage::payload_only(
                cadmpeg_core::container::VerbatimLabel::Stored,
                uncompressed_size,
            )
        }
    }
}

#[cfg(test)]
mod tests;
