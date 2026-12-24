// SPDX-License-Identifier: Apache-2.0
//! Lazy, budgeted Microsoft Compound File Binary (CFB) snapshots.

pub mod ledger;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::num::{NonZeroU64, NonZeroUsize};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use cadmpeg_core::decode::{ByteRange, DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};

const MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const FREE_SECTOR: u32 = 0xffff_ffff;
const END_OF_CHAIN: u32 = 0xffff_fffe;
const FAT_SECTOR: u32 = 0xffff_fffd;
const DIFAT_SECTOR: u32 = 0xffff_fffc;
// NO_STREAM and FREE_SECTOR are the CFB specification names for the same value.
const NO_STREAM: u32 = FREE_SECTOR;
const V3_MAX_FILE_SIZE: u64 = 0x8000_0000;
const RANGE_LOCK_START: u64 = 0x7fff_ff00;
const RANGE_LOCK_END: u64 = 0x8000_0000;
const MINI_SECTOR_SIZE: usize = 64;
const MINI_STREAM_CUTOFF: u64 = 4096;

static NEXT_COMPOUND_SNAPSHOT_ID: AtomicU64 = AtomicU64::new(1);

/// A noncanonical CFB encoding admitted under an exact structural rule, or
/// one stream whose sector chain cannot be followed.
///
/// A codec reading a snapshot must report each deviation through its loss
/// vocabulary even when every stream it reads opens.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompoundDeviation {
    /// The final DIFAT sector links to FREESECT instead of ENDOFCHAIN. Admitted
    /// only when the chain walked exactly the header DIFAT count, that count is
    /// the number of DIFAT sectors the declared FAT count requires, and the
    /// walk collected exactly the declared FAT sector ids.
    DifatChainEndsWithFreeSector,
    /// The stream's chain does not end with ENDOFCHAIN after the sectors its
    /// size requires. The stream is read from exactly those sectors.
    StreamChainUnterminated(CompoundStreamId),
    /// The stream's chain cannot be followed through the sectors its size
    /// requires. The stream does not open; every other stream does.
    StreamChainBroken(CompoundStreamId),
}

impl CompoundDeviation {
    /// Human-readable description of the deviation.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::DifatChainEndsWithFreeSector => {
                "CFB DIFAT chain ended with FREESECT instead of ENDOFCHAIN"
            }
            Self::StreamChainUnterminated(_) => {
                "CFB stream chain does not end with ENDOFCHAIN after the sectors its size \
                 requires; the stream is read from those sectors"
            }
            Self::StreamChainBroken(_) => {
                "CFB stream chain cannot be followed through the sectors its size requires"
            }
        }
    }

    /// The stream the deviation is about, where it is about one stream.
    #[must_use]
    pub const fn stream(self) -> Option<CompoundStreamId> {
        match self {
            Self::DifatChainEndsWithFreeSector => None,
            Self::StreamChainUnterminated(id) | Self::StreamChainBroken(id) => Some(id),
        }
    }
}

/// How a walked DIFAT chain ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DifatEnd {
    Canonical,
    FreeSector,
}

/// Classifies the final DIFAT link after exactly `difat_count` sectors were
/// walked and `fat_ids` FAT sector ids were collected. `None` rejects the chain.
fn difat_end(
    difat_start: u32,
    difat_count: usize,
    final_link: u32,
    fat_count: usize,
    fat_ids: usize,
    sector_size: usize,
) -> Option<DifatEnd> {
    if difat_count == 0 {
        return (difat_start == END_OF_CHAIN).then_some(DifatEnd::Canonical);
    }
    match final_link {
        END_OF_CHAIN => Some(DifatEnd::Canonical),
        FREE_SECTOR
            if fat_ids == fat_count
                && fat_count
                    .checked_sub(109)
                    .map(|rest| rest.div_ceil(sector_size / 4 - 1))
                    == Some(difat_count) =>
        {
            Some(DifatEnd::FreeSector)
        }
        _ => None,
    }
}

/// Stable identity for a CFB storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompoundStorageId(u32);

impl CompoundStorageId {
    /// Returns the CFB directory-entry index.
    pub const fn directory_id(self) -> u32 {
        self.0
    }
}

/// Stable identity for a CFB stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompoundStreamId(u32);

impl CompoundStreamId {
    /// Returns the CFB directory-entry index.
    pub const fn directory_id(self) -> u32 {
        self.0
    }
}

/// CFB allocation mechanism for a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompoundAllocation {
    /// Regular sectors addressed through the FAT.
    Regular,
    /// 64-byte mini sectors addressed through the mini FAT and root mini stream.
    Mini,
}

impl CompoundAllocation {
    /// Returns the stable summary label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::Mini => "mini",
        }
    }
}

/// One storage in the CFB directory hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundStorageEntry {
    id: CompoundStorageId,
    path: String,
}

impl CompoundStorageEntry {
    /// Returns the stable storage identity.
    pub const fn id(&self) -> CompoundStorageId {
        self.id
    }

    /// Returns the exact hierarchy path with source spelling preserved.
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// One stream in the CFB directory hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundStreamEntry {
    id: CompoundStreamId,
    snapshot_id: u64,
    path: String,
    data: StreamData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EmptyStreamStart {
    EndOfChain,
    FreeSector,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SectorChain {
    first: u32,
    rest: Vec<u32>,
}

impl SectorChain {
    fn len(&self) -> usize {
        1 + self.rest.len()
    }

    fn iter(&self) -> impl Iterator<Item = &u32> + Clone {
        std::iter::once(&self.first).chain(&self.rest)
    }

    fn get(&self, index: usize) -> Option<&u32> {
        match index.checked_sub(1) {
            None => Some(&self.first),
            Some(index) => self.rest.get(index),
        }
    }
}

/// Directory entries already reached from the root storage, and the holder
/// of each regular and mini sector a walked stream chain or the CFB
/// structure reached.
#[derive(Default)]
struct TreeOwnership {
    entries: BTreeSet<u32>,
    regular: BTreeMap<u32, SectorHolder>,
    mini: BTreeMap<u32, SectorHolder>,
}

/// What reached a sector first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectorHolder {
    /// A FAT, DIFAT, directory, mini FAT, root mini stream or range-lock
    /// sector.
    Structure,
    /// The stream at this index of the built entries.
    Stream(usize),
}

/// How the walk of one stream's chain ended.
enum ChainWalk {
    /// The walk reached the sectors the stream's size requires.
    /// `unterminated` states that the link after the last one is not
    /// ENDOFCHAIN.
    Complete {
        chain: SectorChain,
        unterminated: bool,
    },
    /// The walk stopped before those sectors. `located` holds the sectors it
    /// reached, in chain order.
    Stopped { located: Vec<u32>, stop: ChainStop },
}

/// Why a chain walk stopped.
enum ChainStop {
    /// The chain cannot be followed.
    Broken(String),
    /// The chain entered `sector`, which `holder` reached first. The walk
    /// does not follow the chain past it: from there on the links are the
    /// holder's.
    Shared { sector: u32, holder: SectorHolder },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamData {
    Empty(EmptyStreamStart),
    Allocated {
        logical_size: NonZeroU64,
        allocation: CompoundAllocation,
        chain: SectorChain,
        /// The chain continued past `chain` instead of ending there.
        unterminated: bool,
    },
    /// A stream that does not open: its chain cannot be followed through
    /// the sectors its size requires, or it shares a sector with another
    /// chain. `located` holds the sectors its chain reached before that
    /// point, in chain order.
    Broken {
        logical_size: u64,
        allocation: Option<CompoundAllocation>,
        start: u32,
        reason: String,
        located: Vec<u32>,
    },
}

impl CompoundStreamEntry {
    /// Returns the stable stream identity.
    pub const fn id(&self) -> CompoundStreamId {
        self.id
    }

    /// Returns the exact hierarchy path with source spelling preserved.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the logical stream size without allocation padding.
    pub const fn logical_size(&self) -> u64 {
        match &self.data {
            StreamData::Empty(_) => 0,
            StreamData::Allocated { logical_size, .. } => logical_size.get(),
            StreamData::Broken { logical_size, .. } => *logical_size,
        }
    }

    /// Returns the first sector or the source marker for an empty stream.
    pub const fn start_sector(&self) -> u32 {
        match &self.data {
            StreamData::Empty(EmptyStreamStart::EndOfChain) => END_OF_CHAIN,
            StreamData::Empty(EmptyStreamStart::FreeSector) => FREE_SECTOR,
            StreamData::Allocated { chain, .. } => chain.first,
            StreamData::Broken { start, .. } => *start,
        }
    }

    /// Returns the allocation mechanism for a nonempty stream.
    pub const fn allocation(&self) -> Option<CompoundAllocation> {
        match &self.data {
            StreamData::Empty(_) => None,
            StreamData::Allocated { allocation, .. } => Some(*allocation),
            StreamData::Broken { allocation, .. } => *allocation,
        }
    }

    /// Why the stream's sectors cannot be found, for a stream that does not
    /// open.
    pub fn chain_error(&self) -> Option<&str> {
        match &self.data {
            StreamData::Broken { reason, .. } => Some(reason),
            StreamData::Empty(_) | StreamData::Allocated { .. } => None,
        }
    }

    fn deviation(&self) -> Option<CompoundDeviation> {
        match &self.data {
            StreamData::Allocated {
                unterminated: true, ..
            } => Some(CompoundDeviation::StreamChainUnterminated(self.id)),
            StreamData::Broken { .. } => Some(CompoundDeviation::StreamChainBroken(self.id)),
            StreamData::Empty(_) | StreamData::Allocated { .. } => None,
        }
    }

    fn sectors(&self) -> impl Iterator<Item = &u32> {
        let (first, rest): (Option<&u32>, &[u32]) = match &self.data {
            StreamData::Empty(_) | StreamData::Broken { .. } => (None, &[]),
            StreamData::Allocated { chain, .. } => (Some(&chain.first), &chain.rest),
        };
        first.into_iter().chain(rest)
    }
}

/// A typed CFB directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompoundEntry {
    /// A storage, including no stream-opening operation.
    Storage(CompoundStorageEntry),
    /// A byte stream that can be passed to [`CompoundSnapshot::open`].
    Stream(CompoundStreamEntry),
}

impl CompoundEntry {
    /// Returns the exact hierarchy path.
    pub fn path(&self) -> &str {
        match self {
            Self::Storage(entry) => entry.path(),
            Self::Stream(entry) => entry.path(),
        }
    }

    /// Returns the CFB directory-entry index.
    pub const fn directory_id(&self) -> u32 {
        match self {
            Self::Storage(entry) => entry.id().directory_id(),
            Self::Stream(entry) => entry.id().directory_id(),
        }
    }
}

#[derive(Debug, Clone)]
enum DirectorySlot {
    Free,
    Live(LiveEntry),
}

impl DirectorySlot {
    fn live(&self) -> Option<&LiveEntry> {
        match self {
            Self::Free => None,
            Self::Live(entry) => Some(entry),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectoryKind {
    Storage,
    Stream,
    Root,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectoryColor {
    Red,
    Black,
}

#[derive(Debug, Clone)]
struct DirectoryName(String);

impl DirectoryName {
    fn new(name: String) -> Result<Self, CodecError> {
        if name.is_empty() {
            return Err(CodecError::NotImplemented(
                "CFB empty live directory names cannot be represented as paths".into(),
            ));
        }
        if name.encode_utf16().count() > 31
            || name
                .chars()
                .any(|character| matches!(character, '/' | '\\' | ':' | '!'))
        {
            return malformed(
                "CFB directory name contains a forbidden character or exceeds 31 UTF-16 units",
            );
        }
        Ok(Self(name))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

/// The 16-byte class identifier of a directory entry, in stored order.
///
/// The stored order is the canonical GUID form with its first three fields
/// little-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompoundClassId([u8; 16]);

impl CompoundClassId {
    /// Builds an identifier from the canonical GUID fields.
    pub const fn from_guid(first: u32, second: u16, third: u16, rest: [u8; 8]) -> Self {
        let a = first.to_le_bytes();
        let b = second.to_le_bytes();
        let c = third.to_le_bytes();
        Self([
            a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], rest[0], rest[1], rest[2], rest[3],
            rest[4], rest[5], rest[6], rest[7],
        ])
    }

    /// Returns the identifier bytes in stored order.
    pub const fn to_bytes(self) -> [u8; 16] {
        self.0
    }
}

#[derive(Debug, Clone)]
struct LiveEntry {
    name: DirectoryName,
    class: CompoundClassId,
    kind: DirectoryKind,
    color: DirectoryColor,
    left: u32,
    right: u32,
    child: u32,
    start_sector: u32,
    size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompoundVersion {
    V3,
    V4,
}

impl CompoundVersion {
    fn from_header(major: u16, sector_shift: u16) -> Option<Self> {
        match (major, sector_shift) {
            (3, 9) => Some(Self::V3),
            (4, 12) => Some(Self::V4),
            _ => None,
        }
    }

    const fn major(self) -> u16 {
        match self {
            Self::V3 => 3,
            Self::V4 => 4,
        }
    }

    const fn sector_size(self) -> usize {
        match self {
            Self::V3 => 512,
            Self::V4 => 4096,
        }
    }
}

#[derive(Debug)]
struct CompoundState {
    version: CompoundVersion,
    sector_count: usize,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    directory: Vec<DirectorySlot>,
    directory_chain: Option<SectorChain>,
    mini_fat_chain: Option<SectorChain>,
    root_mini_chain: Option<SectorChain>,
    fat_sectors: BTreeSet<u32>,
    difat_sectors: BTreeSet<u32>,
    range_lock_sector: Option<u32>,
    difat_deviation: Option<CompoundDeviation>,
}

struct StreamLayout<'a> {
    chain: &'a SectorChain,
    allocation: CompoundAllocation,
    logical_size: usize,
    contiguous: Option<std::ops::Range<usize>>,
}

/// Parsed CFB navigation state over one decode-session root view.
#[derive(Debug)]
pub struct CompoundSnapshot<'a> {
    root: View<'a>,
    snapshot_id: u64,
    parsed: CompoundState,
    entries: Vec<CompoundEntry>,
    by_path: BTreeMap<Vec<Vec<u16>>, usize>,
    streams_by_id: BTreeMap<CompoundStreamId, usize>,
}

impl<'a> CompoundSnapshot<'a> {
    /// Parses and validates the complete CFB structure without opening streams.
    /// Stream extents are checked against their available bytes when opened.
    pub fn new(ctx: &DecodeContext<'a>, root: View<'a>) -> Result<Self, CodecError> {
        let parsed = CompoundState::parse(ctx, root.window())?;
        let snapshot_id = NEXT_COMPOUND_SNAPSHOT_ID.fetch_add(1, AtomicOrdering::Relaxed);
        let entries = parsed.build_entries(ctx, snapshot_id)?;
        parsed.validate_sector_ownership(&entries)?;
        let mut by_path = BTreeMap::new();
        let mut streams_by_id = BTreeMap::new();
        for (index, entry) in entries.iter().enumerate() {
            // A key holds at most two bytes per path byte.
            let key_bytes = cadmpeg_core::decode::u64_from_index(entry.path().len())
                .checked_mul(2)
                .ok_or_else(|| CodecError::malformed("CFB path index size overflows"))?;
            ctx.retain_bytes(key_bytes, "CFB path index")?;
            let key = path_key(entry.path());
            if by_path.insert(key, index).is_some() {
                return malformed(format!("duplicate CFB path {}", entry.path()));
            }
            if let CompoundEntry::Stream(stream) = entry {
                streams_by_id.insert(stream.id(), index);
            }
        }
        Ok(Self {
            root,
            snapshot_id,
            parsed,
            entries,
            by_path,
            streams_by_id,
        })
    }

    /// Returns the class identifier of the root storage.
    pub fn root_class(&self) -> CompoundClassId {
        self.parsed
            .directory
            .first()
            .and_then(DirectorySlot::live)
            .map_or(CompoundClassId([0; 16]), |root| root.class)
    }

    /// Returns the CFB major version.
    pub const fn major_version(&self) -> u16 {
        self.parsed.version.major()
    }

    /// Noncanonical encodings this snapshot admitted and streams whose chains
    /// cannot be followed, in directory traversal order after the DIFAT. A
    /// codec must report each one through its loss vocabulary.
    pub fn deviations(&self) -> impl Iterator<Item = CompoundDeviation> + '_ {
        self.parsed
            .difat_deviation
            .into_iter()
            .chain(stream_deviations(&self.entries))
    }

    /// Refuses a snapshot that admitted any noncanonical encoding. Codecs
    /// without a loss path for [`Self::deviations`] call this instead.
    pub fn require_canonical(&self) -> Result<(), CodecError> {
        match self.deviations().next() {
            Some(deviation) => malformed(deviation.description()),
            None => Ok(()),
        }
    }

    /// Returns the regular-sector size.
    pub const fn sector_size(&self) -> usize {
        self.parsed.version.sector_size()
    }

    /// Returns entries in stable directory traversal order.
    pub fn entries(&self) -> &[CompoundEntry] {
        &self.entries
    }

    /// Finds an entry by a case-insensitive CFB path key.
    pub fn entry(&self, path: &str) -> Option<&CompoundEntry> {
        self.by_path
            .get(&path_key(path))
            .map(|index| &self.entries[*index])
    }

    /// Finds a stream by a case-insensitive CFB path key.
    pub fn stream(&self, path: &str) -> Option<&CompoundStreamEntry> {
        match self.entry(path) {
            Some(CompoundEntry::Stream(entry)) => Some(entry),
            Some(CompoundEntry::Storage(_)) | None => None,
        }
    }

    /// Finds a stream by stable directory identity.
    pub fn stream_by_id(&self, id: CompoundStreamId) -> Option<&CompoundStreamEntry> {
        self.streams_by_id
            .get(&id)
            .and_then(|index| match &self.entries[*index] {
                CompoundEntry::Stream(entry) => Some(entry),
                CompoundEntry::Storage(_) => None,
            })
    }

    /// Opens one stream as a borrowed contiguous run or a budgeted joined view.
    pub fn open(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<View<'a>, CodecError> {
        self.open_stream(ctx, entry, false)
    }

    /// Opens an independently framed stream if its joined copy fits the
    /// remaining retained budget. A copy beyond that allowance is unsupported
    /// for this part. The session budget remains available to other parts.
    pub fn open_part(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<View<'a>, CodecError> {
        self.open_stream(ctx, entry, true)
    }

    /// Checks the physical stream extent without joining or registering it.
    pub fn validate_stream(&self, entry: &CompoundStreamEntry) -> Result<(), CodecError> {
        self.stream_layout(entry).map(|_| ())
    }

    fn stream_layout<'s>(
        &self,
        entry: &'s CompoundStreamEntry,
    ) -> Result<Option<StreamLayout<'s>>, CodecError> {
        if entry.snapshot_id != self.snapshot_id {
            return malformed("CFB stream handle does not belong to this snapshot");
        }
        let (logical_size, allocation, chain) = match &entry.data {
            StreamData::Allocated {
                logical_size,
                allocation,
                chain,
                ..
            } => (logical_size.get(), *allocation, chain),
            StreamData::Broken { reason, .. } => {
                return malformed(format!("CFB stream {}: {reason}", entry.path));
            }
            StreamData::Empty(_) => return Ok(None),
        };
        let first = self.stream_sector(allocation, chain.first)?;
        let mut end = first.end();
        let mut length = first.window().len();
        let mut contiguous = true;
        for &sector in &chain.rest {
            let view = self.stream_sector(allocation, sector)?;
            contiguous &= view.start() == end;
            end = view.end();
            length = length
                .checked_add(view.window().len())
                .ok_or_else(|| CodecError::malformed("CFB stream length overflows"))?;
        }
        if cadmpeg_core::decode::u64_from_index(length) < logical_size {
            return Err(CodecError::malformed(format_args!(
                "CFB stream {} is shorter than declared",
                entry.path
            )));
        }
        let logical_size = usize::try_from(logical_size)
            .map_err(|_| CodecError::Malformed("CFB stream size does not fit memory".into()))?;
        Ok(Some(StreamLayout {
            chain,
            allocation,
            logical_size,
            contiguous: contiguous.then_some(first.start()..end),
        }))
    }

    fn open_stream(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
        optional: bool,
    ) -> Result<View<'a>, CodecError> {
        let Some(StreamLayout {
            chain,
            allocation,
            logical_size,
            contiguous,
        }) = self.stream_layout(entry)?
        else {
            let start = cadmpeg_core::decode::u64_from_index(self.root.start());
            return ctx.register_slice(self.root, ByteRange { start, end: start });
        };
        let opened =
            if let Some(range) = contiguous {
                self.root.child(range.start, range.end).ok_or_else(|| {
                    CodecError::Malformed("CFB contiguous stream range escapes input".into())
                })?
            } else {
                if optional && !can_copy_part(ctx, logical_size)? {
                    return Err(CodecError::NotImplemented(format!(
                        "joining CFB stream {} needs {logical_size} retained bytes",
                        entry.path()
                    )));
                }
                let mut remaining = logical_size;
                let mut views = Vec::new();
                for sector in std::iter::once(chain.first).chain(chain.rest.iter().copied()) {
                    let view = self.stream_sector(allocation, sector)?;
                    let length = view.window().len().min(remaining);
                    views.push(view.child(view.start(), view.start() + length).ok_or_else(
                        || CodecError::malformed("CFB stream sector escapes its view"),
                    )?);
                    remaining -= length;
                }
                ctx.concat_views(&views)?
            };
        let logical_end = opened
            .start()
            .checked_add(logical_size)
            .ok_or_else(|| CodecError::Malformed("CFB logical stream end overflow".into()))?;
        let opened = opened.child(opened.start(), logical_end).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "CFB stream {} is shorter than declared",
                entry.path
            ))
        })?;
        Ok(opened)
    }

    /// Opens the bytes of a stream that does not open that lie in the
    /// sectors its chain reached before it stopped, in chain order, up to
    /// its logical size and through the last of those sectors the input
    /// holds. `None` for a stream that opens or whose chain reached no such
    /// sector.
    pub fn open_located(
        &self,
        ctx: &DecodeContext<'a>,
        entry: &CompoundStreamEntry,
    ) -> Result<Option<View<'a>>, CodecError> {
        let views: Vec<_> = self.located_chunks(entry)?.collect();
        match views.as_slice() {
            [] => Ok(None),
            [view] => Ok(Some(*view)),
            views => ctx.concat_views(views).map(Some),
        }
    }

    /// Borrows the located bytes of a broken stream in chain order, up to
    /// its logical size and through the last physical extent the input holds.
    /// An allocated stream or a chain without a located prefix yields no bytes.
    pub fn located_chunks<'s>(
        &'s self,
        entry: &'s CompoundStreamEntry,
    ) -> Result<impl Iterator<Item = View<'a>> + 's, CodecError> {
        self.physical_chunks(entry, false)
    }

    /// Borrows the accessible logical stream bytes. Broken and short
    /// streams yield the physically located prefix in allocation order.
    pub fn stream_chunks<'s>(
        &'s self,
        entry: &'s CompoundStreamEntry,
    ) -> Result<impl Iterator<Item = View<'a>> + 's, CodecError> {
        self.physical_chunks(entry, true)
    }

    fn physical_chunks<'s>(
        &'s self,
        entry: &'s CompoundStreamEntry,
        include_allocated: bool,
    ) -> Result<impl Iterator<Item = View<'a>> + 's, CodecError> {
        if entry.snapshot_id != self.snapshot_id {
            return malformed("CFB stream handle does not belong to this snapshot");
        }
        let (allocation, first, rest, mut remaining) = match &entry.data {
            StreamData::Broken {
                logical_size,
                allocation: Some(allocation),
                located,
                ..
            } => (*allocation, None, located.as_slice(), *logical_size),
            StreamData::Allocated {
                logical_size,
                allocation,
                chain,
                ..
            } if include_allocated => (
                *allocation,
                Some(chain.first),
                chain.rest.as_slice(),
                logical_size.get(),
            ),
            _ => (CompoundAllocation::Regular, None, &[][..], 0),
        };
        let width = match allocation {
            CompoundAllocation::Regular => self.parsed.version.sector_size(),
            CompoundAllocation::Mini => MINI_SECTOR_SIZE,
        };
        Ok(first
            .into_iter()
            .chain(rest.iter().copied())
            .map_while(move |sector| {
                if remaining == 0 {
                    return None;
                }
                let view = self.stream_sector(allocation, sector).ok()?;
                let extent_len = cadmpeg_core::decode::u64_from_index(view.window().len());
                let length = extent_len.min(remaining);
                remaining -= length;
                if view.window().len() < width {
                    remaining = 0;
                }
                let length = usize::try_from(length).ok()?;
                view.child(view.start(), view.start() + length)
            })
            .fuse())
    }

    /// Builds generic hierarchy summaries using a codec-owned classifier.
    pub fn container_entries(
        &self,
        classify: impl Fn(&CompoundEntry) -> ContainerRole,
    ) -> Vec<ContainerEntry> {
        self.entries
            .iter()
            .map(|entry| {
                let mut attributes = BTreeMap::new();
                attributes.insert("directory_id".into(), entry.directory_id().to_string());
                match entry {
                    CompoundEntry::Storage(_) => ContainerEntry {
                        name: entry.path().into(),
                        role: classify(entry),
                        storage: EntryStorage::Directory,
                        attributes,
                    },
                    CompoundEntry::Stream(stream) => {
                        // An empty stream owns no sectors and has no allocation.
                        if let Some(allocation) = stream.allocation() {
                            attributes.insert("allocation".into(), allocation.label().into());
                        }
                        attributes.insert("start_sector".into(), stream.start_sector().to_string());
                        if let Some(reason) = stream.chain_error() {
                            attributes.insert("chain_error".into(), reason.into());
                        }
                        ContainerEntry {
                            name: stream.path.clone(),
                            role: classify(entry),
                            storage: EntryStorage::verbatim(
                                VerbatimLabel::Stored,
                                stream.logical_size(),
                            ),
                            attributes,
                        }
                    }
                }
            })
            .collect()
    }

    fn stream_sector(
        &self,
        allocation: CompoundAllocation,
        sector: u32,
    ) -> Result<View<'a>, CodecError> {
        match allocation {
            CompoundAllocation::Regular => self.regular_sector_view(sector),
            CompoundAllocation::Mini => self.mini_sector_view(sector),
        }
    }

    fn regular_sector_view(&self, sector: u32) -> Result<View<'a>, CodecError> {
        let (start, end) = sector_range(
            self.parsed.version.sector_size(),
            self.parsed.sector_count,
            self.root.window().len(),
            sector,
        )?;
        let start =
            self.root.start().checked_add(start).ok_or_else(|| {
                CodecError::Malformed("CFB absolute sector start overflows".into())
            })?;
        let end = self
            .root
            .start()
            .checked_add(end)
            .ok_or_else(|| CodecError::Malformed("CFB absolute sector end overflows".into()))?;
        self.root
            .child(start, end)
            .ok_or_else(|| CodecError::Malformed("CFB sector escapes input".into()))
    }

    fn mini_sector_view(&self, mini_sector: u32) -> Result<View<'a>, CodecError> {
        let offset = usize::try_from(mini_sector)
            .ok()
            .and_then(|id| id.checked_mul(MINI_SECTOR_SIZE))
            .ok_or_else(|| CodecError::Malformed("CFB mini-sector offset overflow".into()))?;
        let regular_ordinal = offset / self.parsed.version.sector_size();
        let within = offset % self.parsed.version.sector_size();
        let &regular_sector = self
            .parsed
            .root_mini_chain
            .as_ref()
            .and_then(|chain| chain.get(regular_ordinal))
            .ok_or_else(|| {
                CodecError::Malformed("CFB mini sector escapes the root mini stream".into())
            })?;
        let sector = self.regular_sector_view(regular_sector)?;
        sector
            .child(
                sector.start() + within,
                sector.start() + within + MINI_SECTOR_SIZE,
            )
            .ok_or_else(|| {
                CodecError::Malformed("CFB mini sector crosses a regular-sector boundary".into())
            })
    }
}

fn can_copy_part(ctx: &DecodeContext<'_>, length: usize) -> Result<bool, CodecError> {
    if let Some(limit) = ctx.resource_refusal() {
        return Err(limit.into());
    }
    Ok(cadmpeg_core::decode::u64_from_index(length) <= ctx.retained_bytes_available())
}

impl CompoundState {
    fn parse(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Self, CodecError> {
        if bytes.get(..8) != Some(&MAGIC) {
            return malformed("input is not a CFB file");
        }
        let field = |offset, what| {
            le_u32(bytes, offset)
                .ok_or_else(|| CodecError::malformed(format_args!("truncated CFB {what}")))
        };
        if bytes.get(8..24) != Some(&[0; 16])
            || le_u16(bytes, 24) != Some(0x003e)
            || le_u16(bytes, 28) != Some(0xfffe)
        {
            return malformed("invalid CFB header identity or byte order");
        }
        let major_version = le_u16(bytes, 26)
            .ok_or_else(|| CodecError::Malformed("truncated CFB version".into()))?;
        let sector_shift = le_u16(bytes, 30)
            .ok_or_else(|| CodecError::Malformed("truncated CFB sector shift".into()))?;
        let version =
            CompoundVersion::from_header(major_version, sector_shift).ok_or_else(|| {
                CodecError::Malformed("unsupported or invalid CFB sector layout".into())
            })?;
        if le_u16(bytes, 32) != Some(6) || bytes.get(34..40) != Some(&[0; 6]) {
            return malformed("unsupported or invalid CFB sector layout");
        }
        let sector_size = version.sector_size();
        if bytes.len() < sector_size {
            return malformed("CFB input does not contain a complete header sector");
        }
        let sector_count = (bytes.len() - sector_size).div_ceil(sector_size);
        if sector_count < 2 {
            return malformed("CFB file has fewer than the minimum three sectors");
        }
        if version == CompoundVersion::V3
            && cadmpeg_core::decode::u64_from_index(bytes.len()) > V3_MAX_FILE_SIZE
        {
            return malformed("CFB v3 file exceeds the 2 GiB size ceiling");
        }
        if version == CompoundVersion::V4 && bytes[512..sector_size].iter().any(|byte| *byte != 0) {
            return malformed("CFB v4 header padding is not zero");
        }
        let directory_sector_count = usize::try_from(field(40, "directory sector count")?)
            .map_err(|_| {
                CodecError::Malformed("CFB directory sector count does not fit memory".into())
            })?;
        let fat_count = usize::try_from(field(44, "FAT count")?)
            .map_err(|_| CodecError::Malformed("CFB FAT count does not fit memory".into()))?;
        let directory_start = field(48, "directory start")?;
        let _transaction_signature = field(52, "transaction signature")?;
        let mini_stream_cutoff = u64::from(field(56, "mini-stream cutoff")?);
        let mini_fat_start = field(60, "mini FAT start")?;
        let mini_fat_count = usize::try_from(field(64, "mini FAT count")?)
            .map_err(|_| CodecError::Malformed("CFB mini FAT count does not fit memory".into()))?;
        let difat_start = field(68, "DIFAT start")?;
        let difat_count = usize::try_from(field(72, "DIFAT count")?)
            .map_err(|_| CodecError::Malformed("CFB DIFAT count does not fit memory".into()))?;
        if (version == CompoundVersion::V3 && directory_sector_count != 0)
            || (version == CompoundVersion::V4 && directory_sector_count == 0)
            || mini_stream_cutoff != MINI_STREAM_CUTOFF
            || fat_count == 0
            || fat_count > sector_count
            || difat_count > sector_count
        {
            return malformed("invalid CFB header counts or reserved fields");
        }
        let sector = |id| sector_slice(bytes, sector_size, sector_count, id);
        let mut fat_sectors = Vec::new();
        let mut header_free_seen = false;
        for index in 0..109 {
            let id = field(76 + index * 4, "header DIFAT entry")?;
            if id == FREE_SECTOR {
                header_free_seen = true;
            } else {
                if header_free_seen {
                    return malformed("non-free CFB header DIFAT entry follows a free entry");
                }
                if fat_sectors.len() == fat_count {
                    return malformed("CFB FAT ids exceed the declared count");
                }
                fat_sectors.push(id);
            }
        }
        let mut next_difat = difat_start;
        let difat_entries = sector_size / 4 - 1;
        let mut seen_difat = BTreeSet::new();
        for _ in 0..difat_count {
            if cadmpeg_core::decode::index_from_u32(next_difat) >= sector_count {
                return malformed("CFB DIFAT chain is cyclic or out of range");
            }
            if !seen_difat.insert(next_difat) {
                return malformed("CFB DIFAT chain is cyclic or out of range");
            }
            let data = sector(next_difat)
                .ok_or_else(|| CodecError::Malformed("CFB DIFAT sector is absent".into()))?;
            let mut free_seen = false;
            for index in 0..difat_entries {
                let id = le_u32(data, index * 4)
                    .ok_or_else(|| CodecError::Malformed("truncated CFB DIFAT sector".into()))?;
                if id == FREE_SECTOR {
                    free_seen = true;
                } else {
                    if free_seen {
                        return malformed("non-free CFB DIFAT entry follows a free entry");
                    }
                    if fat_sectors.len() == fat_count {
                        return malformed("CFB FAT ids exceed the declared count");
                    }
                    fat_sectors.push(id);
                }
            }
            next_difat = le_u32(data, difat_entries * 4)
                .ok_or_else(|| CodecError::Malformed("truncated CFB DIFAT link".into()))?;
        }
        let difat_end = difat_end(
            difat_start,
            difat_count,
            next_difat,
            fat_count,
            fat_sectors.len(),
            sector_size,
        );
        if difat_end.is_none()
            || fat_sectors.len() != fat_count
            || fat_sectors
                .iter()
                .any(|id| cadmpeg_core::decode::index_from_u32(*id) >= sector_count)
        {
            return malformed("CFB DIFAT does not match its declared FAT count");
        }
        let fat_sector_set = fat_sectors
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        if fat_sector_set.len() != fat_sectors.len() {
            return malformed("duplicate CFB FAT sector");
        }
        if !fat_sector_set.is_disjoint(&seen_difat) {
            return malformed("CFB sector has both FAT and DIFAT roles");
        }
        let mut fat = Vec::new();
        for &id in &fat_sectors {
            let data = sector(id)
                .ok_or_else(|| CodecError::Malformed("CFB FAT sector is absent".into()))?;
            if data.len() != sector_size {
                return malformed("CFB FAT sector is truncated");
            }
            // `sector_size` is 512 or 4096, both exact multiples of four;
            // the length check above proves this sector has that width.
            fat.extend(data.as_chunks::<4>().0.iter().copied().map(le_u32_array));
        }
        if fat.len() < sector_count {
            return malformed("CFB FAT does not address every physical sector");
        }
        if fat
            .iter()
            .skip(sector_count)
            .any(|entry| *entry != FREE_SECTOR)
        {
            return malformed("CFB FAT entries past end-of-file are not free");
        }
        if fat_sectors
            .iter()
            .any(|id| fat.get(cadmpeg_core::decode::index_from_u32(*id)) != Some(&FAT_SECTOR))
            || seen_difat
                .iter()
                .any(|id| fat.get(cadmpeg_core::decode::index_from_u32(*id)) != Some(&DIFAT_SECTOR))
        {
            return malformed("CFB allocation table sector has the wrong role marker");
        }
        let range_lock_sector =
            range_lock_sector(version, cadmpeg_core::decode::u64_from_index(bytes.len()));
        if range_lock_sector.is_some_and(|id| {
            fat.get(cadmpeg_core::decode::index_from_u32(id)) != Some(&END_OF_CHAIN)
        }) {
            return malformed("CFB range lock sector is not allocated as an end-of-chain sector");
        }
        let directory_expected = match version {
            CompoundVersion::V3 => Some(ChainLength::Unbounded),
            CompoundVersion::V4 => {
                NonZeroUsize::new(directory_sector_count).map(ChainLength::Declared)
            }
        };
        let directory_chain = chain(
            &fat,
            sector_count,
            directory_start,
            directory_expected,
            ChainRole::Directory,
        )?;
        let directory_bytes = join_sectors(
            bytes,
            sector_size,
            sector_count,
            directory_chain.iter().flat_map(SectorChain::iter),
        )?;
        let directory = parse_directory(ctx, &directory_bytes, version)?;
        validate_root(&directory)?;
        let mini_fat_chain = chain(
            &fat,
            sector_count,
            mini_fat_start,
            NonZeroUsize::new(mini_fat_count).map(ChainLength::Declared),
            ChainRole::MiniFat,
        )?;
        let mini_fat_bytes = join_sectors(
            bytes,
            sector_size,
            sector_count,
            mini_fat_chain.iter().flat_map(SectorChain::iter),
        )?;
        // Every joined sector passed the same exact-width proof above, so the
        // joined mini FAT is an exact sequence of four-byte words.
        let mini_fat: Vec<u32> = mini_fat_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(le_u32_array)
            .collect();
        let root = directory_root(&directory)?;
        let root_sectors = usize::try_from(root.size)
            .map_err(|_| {
                CodecError::Malformed("CFB root mini-stream size does not fit memory".into())
            })?
            .div_ceil(sector_size);
        let root_mini_chain = chain(
            &fat,
            sector_count,
            root.start_sector,
            NonZeroUsize::new(root_sectors).map(ChainLength::Declared),
            ChainRole::RootMiniStream,
        )?;
        Ok(Self {
            version,
            sector_count,
            fat,
            mini_fat,
            directory,
            directory_chain,
            mini_fat_chain,
            root_mini_chain,
            fat_sectors: fat_sector_set,
            difat_sectors: seen_difat,
            range_lock_sector,
            difat_deviation: (difat_end == Some(DifatEnd::FreeSector))
                .then_some(CompoundDeviation::DifatChainEndsWithFreeSector),
        })
    }

    fn build_entries(
        &self,
        ctx: &DecodeContext<'_>,
        snapshot_id: u64,
    ) -> Result<Vec<CompoundEntry>, CodecError> {
        let mut output = Vec::new();
        let mut owned = TreeOwnership::default();
        for &sector in self.structural_sectors() {
            owned.regular.insert(sector, SectorHolder::Structure);
        }
        self.walk_tree(
            ctx,
            snapshot_id,
            directory_root(&self.directory)?.child,
            None,
            &mut owned,
            &mut output,
        )?;
        if self
            .directory
            .iter()
            .enumerate()
            .skip(1)
            .any(|(id, entry)| {
                matches!(entry, DirectorySlot::Live(_))
                    && u32::try_from(id)
                        .ok()
                        .is_none_or(|id| !owned.entries.contains(&id))
            })
        {
            return malformed("CFB directory contains an unreachable live entry");
        }
        Ok(output)
    }

    fn walk_tree(
        &self,
        ctx: &DecodeContext<'_>,
        snapshot_id: u64,
        root: u32,
        parent: Option<&str>,
        owned: &mut TreeOwnership,
        output: &mut Vec<CompoundEntry>,
    ) -> Result<(), CodecError> {
        if root == NO_STREAM {
            return Ok(());
        }
        let _depth = ctx.enter_nested("traverse CFB storage hierarchy")?;
        validate_sibling_tree(ctx, &self.directory, root)?;
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            let entry = self
                .directory
                .get(cadmpeg_core::decode::index_from_u32(id))
                .and_then(DirectorySlot::live)
                .ok_or_else(|| {
                    CodecError::Malformed("CFB directory link is out of range".into())
                })?;
            if !owned.entries.insert(id) {
                return malformed("CFB directory entry belongs to more than one storage");
            }
            if entry.right != NO_STREAM {
                pending.push(entry.right);
            }
            // Every entry repeats its storage path, so each copy is charged.
            let path_len = parent.map_or(0, |parent| parent.len() + 1) + entry.name.as_str().len();
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(path_len),
                "CFB storage path",
            )?;
            let path = match parent {
                None => entry.name.as_str().to_string(),
                Some(parent) => format!("{parent}/{}", entry.name.as_str()),
            };
            match entry.kind {
                DirectoryKind::Storage => {
                    let parent_path = path.clone();
                    output.push(CompoundEntry::Storage(CompoundStorageEntry {
                        id: CompoundStorageId(id),
                        path,
                    }));
                    self.walk_tree(
                        ctx,
                        snapshot_id,
                        entry.child,
                        Some(&parent_path),
                        owned,
                        output,
                    )?;
                }
                DirectoryKind::Stream => {
                    let allocation = if entry.size < MINI_STREAM_CUTOFF {
                        CompoundAllocation::Mini
                    } else {
                        CompoundAllocation::Regular
                    };
                    let (fat, count, width, role) = match allocation {
                        CompoundAllocation::Regular => (
                            &self.fat,
                            self.sector_count,
                            self.version.sector_size(),
                            ChainRole::Stream,
                        ),
                        CompoundAllocation::Mini => (
                            &self.mini_fat,
                            self.mini_fat.len(),
                            MINI_SECTOR_SIZE,
                            ChainRole::MiniStream,
                        ),
                    };
                    let data = match NonZeroU64::new(entry.size) {
                        None => StreamData::Empty(if entry.start_sector == FREE_SECTOR {
                            EmptyStreamStart::FreeSector
                        } else {
                            EmptyStreamStart::EndOfChain
                        }),
                        Some(logical_size) => {
                            let expected = usize::try_from(logical_size.get())
                                .ok()
                                .and_then(|size| NonZeroUsize::new(size.div_ceil(width)))
                                .ok_or_else(|| {
                                    CodecError::Malformed(
                                        "CFB stream size does not fit memory".into(),
                                    )
                                })?;
                            let held = match allocation {
                                CompoundAllocation::Regular => &mut owned.regular,
                                CompoundAllocation::Mini => &mut owned.mini,
                            };
                            let walk = stream_chain(
                                fat,
                                count,
                                entry.start_sector,
                                expected,
                                role,
                                held,
                                output.len(),
                            );
                            let walk = match walk {
                                ChainWalk::Complete { chain, .. }
                                    if allocation == CompoundAllocation::Mini
                                        && self
                                            .mini_chain_escapes(&chain, logical_size.get())? =>
                                {
                                    ChainWalk::Stopped {
                                        located: chain.iter().copied().collect(),
                                        stop: ChainStop::Broken(
                                            "CFB mini stream escapes the root mini stream"
                                                .to_owned(),
                                        ),
                                    }
                                }
                                walk => walk,
                            };
                            let role = role.name();
                            match walk {
                                ChainWalk::Complete {
                                    chain,
                                    unterminated,
                                } => StreamData::Allocated {
                                    allocation,
                                    logical_size,
                                    chain,
                                    unterminated,
                                },
                                ChainWalk::Stopped { located, stop } => {
                                    let reason = match stop {
                                        ChainStop::Broken(reason) => reason,
                                        ChainStop::Shared {
                                            sector,
                                            holder: SectorHolder::Structure,
                                        } => format!(
                                            "CFB {role} chain enters sector {sector}, which the \
                                             CFB structure holds"
                                        ),
                                        ChainStop::Shared {
                                            sector,
                                            holder: SectorHolder::Stream(other),
                                        } => {
                                            let other_path =
                                                give_up_shared(output, other, sector, role, &path)?;
                                            format!(
                                                "CFB {role} chain shares sector {sector} with \
                                                 stream {other_path}"
                                            )
                                        }
                                    };
                                    StreamData::Broken {
                                        logical_size: logical_size.get(),
                                        allocation: Some(allocation),
                                        start: entry.start_sector,
                                        reason,
                                        located,
                                    }
                                }
                            }
                        }
                    };
                    output.push(CompoundEntry::Stream(CompoundStreamEntry {
                        id: CompoundStreamId(id),
                        snapshot_id,
                        path,
                        data,
                    }));
                }
                DirectoryKind::Root => {
                    return malformed("root object appears in a storage child tree")
                }
            }
            if entry.left != NO_STREAM {
                pending.push(entry.left);
            }
        }
        Ok(())
    }

    /// Whether a mini `chain` holding `logical_size` bytes reaches past the
    /// root mini stream.
    fn mini_chain_escapes(
        &self,
        chain: &SectorChain,
        logical_size: u64,
    ) -> Result<bool, CodecError> {
        let root_size = directory_root(&self.directory)?.size;
        let mini_capacity = usize::try_from(root_size)
            .map_err(|_| {
                CodecError::Malformed("CFB root mini-stream size does not fit memory".into())
            })?
            .div_ceil(MINI_SECTOR_SIZE);
        let mut remaining = logical_size;
        Ok(chain.iter().any(|&sector| {
            let payload = remaining.min(cadmpeg_core::decode::u64_from_index(MINI_SECTOR_SIZE));
            remaining -= payload;
            cadmpeg_core::decode::index_from_u32(sector) >= mini_capacity
                || u64::from(sector)
                    .checked_mul(cadmpeg_core::decode::u64_from_index(MINI_SECTOR_SIZE))
                    .and_then(|offset| offset.checked_add(payload))
                    .is_none_or(|end| end > root_size)
        }))
    }

    /// The FAT, DIFAT, directory, mini FAT, root mini stream and range-lock
    /// sectors.
    fn structural_sectors(&self) -> impl Iterator<Item = &u32> {
        self.range_lock_sector
            .iter()
            .chain(&self.fat_sectors)
            .chain(&self.difat_sectors)
            .chain(self.directory_chain.iter().flat_map(SectorChain::iter))
            .chain(self.mini_fat_chain.iter().flat_map(SectorChain::iter))
            .chain(self.root_mini_chain.iter().flat_map(SectorChain::iter))
    }

    /// Refuses a structure that holds one sector twice and, where every
    /// stream opens, a sector no chain holds that is not marked free. The
    /// entries hold no sector twice: [`stream_chain`] gives up both
    /// streams of a shared sector.
    fn validate_sector_ownership(&self, entries: &[CompoundEntry]) -> Result<(), CodecError> {
        let mut used = BTreeSet::new();
        for &sector in self.structural_sectors() {
            if !used.insert(sector) {
                return malformed("CFB regular sector has duplicate structural ownership");
            }
        }
        // A cut or broken chain leaves the sectors after the cut unowned.
        if stream_deviations(entries).next().is_some() {
            return Ok(());
        }
        let mut mini_used = BTreeSet::<u32>::new();
        for entry in entries {
            if let CompoundEntry::Stream(stream) = entry {
                match stream.allocation() {
                    Some(CompoundAllocation::Regular) => used.extend(stream.sectors().copied()),
                    Some(CompoundAllocation::Mini) => mini_used.extend(stream.sectors().copied()),
                    None => {}
                }
            }
        }
        for (sector, marker) in self.mini_fat.iter().enumerate() {
            let sector = u32::try_from(sector)
                .map_err(|_| CodecError::Malformed("CFB mini-sector id exceeds u32".into()))?;
            if !mini_used.contains(&sector) && *marker != FREE_SECTOR {
                return malformed("unowned CFB mini sector is not marked free");
            }
        }
        for (sector, marker) in self.fat.iter().take(self.sector_count).enumerate() {
            let sector = u32::try_from(sector)
                .map_err(|_| CodecError::Malformed("CFB sector id exceeds u32".into()))?;
            if !used.contains(&sector) && *marker != FREE_SECTOR {
                return malformed("unowned CFB sector is not marked free");
            }
        }
        Ok(())
    }
}

/// Result of a bounded prefix-only CFB probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompoundPrefixProbe {
    /// The prefix does not start with the CFB signature.
    NotCompound,
    /// The prefix ends before a required reachable sector.
    Incomplete,
    /// The available CFB structure is invalid.
    Malformed(String),
    /// Directory paths were reached structurally from the root storage.
    DirectoryEvidence {
        /// Hierarchy paths with source spelling preserved.
        paths: CompoundPaths,
        /// Class identifier of the root storage.
        root_class: CompoundClassId,
    },
}

/// The paths of a directory hierarchy, held as one name per entry: the paths
/// of nested storages written out grow with the square of the nesting depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompoundPaths {
    /// Every entry after the storage that holds it and before the next entry
    /// beside that storage.
    entries: Vec<PathEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PathEntry {
    /// The number of storages that hold the entry.
    depth: usize,
    name: String,
}

impl CompoundPaths {
    /// Whether `test` accepts a path.
    pub fn any(&self, mut test: impl FnMut(&str) -> bool) -> bool {
        let mut path = String::new();
        // The path length of each storage that holds the current entry.
        let mut storages = Vec::new();
        for entry in &self.entries {
            storages.truncate(entry.depth);
            path.truncate(storages.last().copied().unwrap_or(0));
            if !storages.is_empty() {
                path.push('/');
            }
            path.push_str(&entry.name);
            if test(&path) {
                return true;
            }
            storages.push(path.len());
        }
        false
    }

    /// Whether a path is `path`, compared without ASCII case.
    pub fn has(&self, path: &str) -> bool {
        self.any(|found| found.eq_ignore_ascii_case(path))
    }
}

impl CompoundPrefixProbe {
    /// Parses complete prefix structures.
    pub fn inspect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Self, CodecError> {
        Self::inspect_input(ctx, &mut ProbeInput::Borrowed(prefix.window()))
    }

    fn inspect_input(
        ctx: &DecodeContext<'_>,
        input: &mut ProbeInput<'_>,
    ) -> Result<Self, CodecError> {
        let prefix = input.bytes();
        if prefix.get(..8) != Some(&MAGIC) {
            return Ok(Self::NotCompound);
        }
        // Acquire the complete fixed header before classifying a short input.
        // A borrowed prefix keeps its existing incomplete-header semantics.
        let header_prefix_len = match input {
            ProbeInput::Borrowed(_) => 32,
            ProbeInput::Reading { .. } => 512,
        };
        if !input.ensure(ctx, header_prefix_len)? {
            return Ok(Self::Incomplete);
        }
        let prefix = input.bytes();
        let Some(major) = le_u16(prefix, 26) else {
            return Ok(Self::Incomplete);
        };
        let Some(shift) = le_u16(prefix, 30) else {
            return Ok(Self::Incomplete);
        };
        let Some(version) = CompoundVersion::from_header(major, shift) else {
            return Ok(Self::Malformed("invalid CFB sector layout".into()));
        };
        let sector_size = version.sector_size();
        if !input.ensure(ctx, sector_size)? {
            return Ok(Self::Incomplete);
        }
        let prefix = input.bytes();
        if prefix.get(8..24) != Some(&[0; 16])
            || le_u16(prefix, 24) != Some(0x003e)
            || le_u16(prefix, 28) != Some(0xfffe)
            || le_u16(prefix, 32) != Some(6)
            || prefix.get(34..40) != Some(&[0; 6])
            || le_u32(prefix, 56) != Some(4096)
        {
            return Ok(Self::Malformed("invalid CFB header".into()));
        }
        if version == CompoundVersion::V4 && prefix[512..sector_size].iter().any(|byte| *byte != 0)
        {
            return Ok(Self::Malformed("CFB v4 header padding is not zero".into()));
        }
        let Some(fat_count) = le_u32(prefix, 44).and_then(|v| usize::try_from(v).ok()) else {
            return Ok(Self::Incomplete);
        };
        let Some(directory_start) = le_u32(prefix, 48) else {
            return Ok(Self::Incomplete);
        };
        let Some(directory_sector_count) = le_u32(prefix, 40) else {
            return Ok(Self::Incomplete);
        };
        let Some(difat_start) = le_u32(prefix, 68) else {
            return Ok(Self::Incomplete);
        };
        let Some(difat_count) = le_u32(prefix, 72).and_then(|v| usize::try_from(v).ok()) else {
            return Ok(Self::Incomplete);
        };
        if fat_count == 0
            || (version == CompoundVersion::V3 && directory_sector_count != 0)
            || (version == CompoundVersion::V4 && directory_sector_count == 0)
        {
            return Ok(Self::Malformed("invalid CFB header counts".into()));
        }
        let mut fat_sectors = Vec::new();
        let mut header_free_seen = false;
        for index in 0..109 {
            let Some(id) = le_u32(prefix, 76 + index * 4) else {
                return Ok(Self::Incomplete);
            };
            if id == FREE_SECTOR {
                header_free_seen = true;
            } else {
                if header_free_seen {
                    return Ok(Self::Malformed(
                        "non-free CFB header DIFAT entry follows a free entry".into(),
                    ));
                }
                if fat_sectors.len() == fat_count {
                    return Ok(Self::Malformed(
                        "CFB FAT ids exceed the declared count".into(),
                    ));
                }
                fat_sectors.push(id);
            }
        }
        let mut next_difat = difat_start;
        let difat_entries = sector_size / 4 - 1;
        let mut seen_difat = BTreeSet::new();
        for _ in 0..difat_count {
            let Some(raw) = input.sector(ctx, sector_size, next_difat)? else {
                return Ok(Self::Incomplete);
            };
            if !seen_difat.insert(next_difat) {
                return Ok(Self::Malformed("CFB DIFAT chain is cyclic".into()));
            }
            let mut free_seen = false;
            for index in 0..difat_entries {
                let Some(id) = le_u32(raw, index * 4) else {
                    return Ok(Self::Incomplete);
                };
                if id == FREE_SECTOR {
                    free_seen = true;
                } else {
                    if free_seen {
                        return Ok(Self::Malformed(
                            "non-free CFB DIFAT entry follows a free entry".into(),
                        ));
                    }
                    if fat_sectors.len() == fat_count {
                        return Ok(Self::Malformed(
                            "CFB FAT ids exceed the declared count".into(),
                        ));
                    }
                    fat_sectors.push(id);
                }
            }
            let Some(next) = le_u32(raw, difat_entries * 4) else {
                return Ok(Self::Incomplete);
            };
            next_difat = next;
        }
        if difat_end(
            difat_start,
            difat_count,
            next_difat,
            fat_count,
            fat_sectors.len(),
            sector_size,
        )
        .is_none()
        {
            return Ok(Self::Malformed(
                "CFB DIFAT chain length does not match the header".into(),
            ));
        }
        if fat_sectors.len() != fat_count {
            return Ok(Self::Malformed(
                "CFB DIFAT does not match its declared FAT count".into(),
            ));
        }
        let mut fat = Vec::new();
        let mut loaded_fat_count = 0;
        for &id in &fat_sectors {
            let Some(raw) = input.sector(ctx, sector_size, id)? else {
                break;
            };
            // Each acquired sector is complete and its width is a multiple of four.
            fat.extend(raw.as_chunks::<4>().0.iter().copied().map(le_u32_array));
            loaded_fat_count += 1;
        }
        if fat_sectors
            .iter()
            .take(loaded_fat_count)
            .any(|id| fat.get(cadmpeg_core::decode::index_from_u32(*id)) != Some(&FAT_SECTOR))
            || seen_difat.iter().any(|id| {
                fat.get(cadmpeg_core::decode::index_from_u32(*id))
                    .is_some_and(|role| role != &DIFAT_SECTOR)
            })
        {
            return Ok(Self::Malformed(
                "CFB allocation sector has the wrong role marker".into(),
            ));
        }
        let expected_directory_count = if version == CompoundVersion::V4 {
            Some(cadmpeg_core::decode::index_from_u32(directory_sector_count))
        } else if directory_sector_count == 0 {
            None
        } else {
            return Ok(Self::Malformed(
                "CFB v3 declares directory sector count".into(),
            ));
        };
        let mut directory_chain = Vec::new();
        let mut seen_directory = BTreeSet::new();
        let mut current = directory_start;
        loop {
            if input.sector(ctx, sector_size, current)?.is_none() {
                return Ok(Self::Incomplete);
            }
            let Some(&next) = fat.get(cadmpeg_core::decode::index_from_u32(current)) else {
                return Ok(if loaded_fat_count < fat_count {
                    Self::Incomplete
                } else {
                    Self::Malformed("CFB FAT does not address the directory sector".into())
                });
            };
            if !seen_directory.insert(current) {
                return Ok(Self::Malformed("CFB directory chain is cyclic".into()));
            }
            directory_chain.push(current);
            if next == END_OF_CHAIN {
                break;
            }
            if next >= DIFAT_SECTOR {
                return Ok(Self::Malformed(
                    "CFB directory chain has an invalid terminator".into(),
                ));
            }
            current = next;
        }
        if expected_directory_count.is_some_and(|count| count != directory_chain.len()) {
            return Ok(Self::Malformed(
                "CFB directory chain length does not match the header".into(),
            ));
        }
        let prefix = input.bytes();
        let available = (prefix.len() - sector_size) / sector_size;
        let directory_bytes = join_sectors(prefix, sector_size, available, directory_chain.iter())?;
        let directory = match parse_directory(ctx, &directory_bytes, version) {
            Ok(value) => value,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => return Ok(Self::Malformed(error.to_string())),
        };
        let root = match directory_root(&directory) {
            Ok(root) => root,
            Err(error) => return Ok(Self::Malformed(error.to_string())),
        };
        if let Err(error) = validate_root(&directory) {
            return Ok(Self::Malformed(error.to_string()));
        }
        if let Err(error) = validate_sibling_tree(ctx, &directory, root.child) {
            if matches!(error, CodecError::ResourceLimit(_)) {
                return Err(error);
            }
            return Ok(Self::Malformed(error.to_string()));
        }
        let mut entries = Vec::new();
        let mut pending = vec![(root.child, 0)];
        let mut seen = BTreeSet::new();
        while let Some((id, depth)) = pending.pop() {
            if id == NO_STREAM {
                continue;
            }
            let Some(entry) = directory
                .get(cadmpeg_core::decode::index_from_u32(id))
                .and_then(DirectorySlot::live)
            else {
                return Ok(Self::Malformed("CFB directory link is out of range".into()));
            };
            if !seen.insert(id) {
                return Ok(Self::Malformed("CFB directory link cycle".into()));
            }
            entries.push(PathEntry {
                depth,
                name: entry.name.as_str().to_owned(),
            });
            pending.push((entry.left, depth));
            pending.push((entry.right, depth));
            if entry.kind == DirectoryKind::Storage {
                if let Err(error) = validate_sibling_tree(ctx, &directory, entry.child) {
                    if matches!(error, CodecError::ResourceLimit(_)) {
                        return Err(error);
                    }
                    return Ok(Self::Malformed(error.to_string()));
                }
                pending.push((entry.child, depth + 1));
            }
        }
        for (id, entry) in directory.iter().enumerate().skip(1) {
            if matches!(entry, DirectorySlot::Live(_))
                && u32::try_from(id).ok().is_none_or(|id| !seen.contains(&id))
            {
                return Ok(Self::Malformed(
                    "CFB directory contains an unreachable live entry".into(),
                ));
            }
        }
        Ok(Self::DirectoryEvidence {
            paths: CompoundPaths { entries },
            root_class: root.class,
        })
    }

    /// Returns structurally reached paths when the prefix provides usable evidence.
    pub fn paths(&self) -> Option<&CompoundPaths> {
        match self {
            Self::DirectoryEvidence { paths, .. } => Some(paths),
            _ => None,
        }
    }
}

/// Reads the bounded detection prefix in the caller's session.
/// CFB prefixes grow until the directory evidence settles or the input limit refuses.
pub fn read_detection_prefix(
    ctx: &DecodeContext<'_>,
    source: &mut dyn Read,
    prefix_len: usize,
) -> Result<Vec<u8>, CodecError> {
    let max_bytes = ctx.policy().limits.max_input_bytes;
    let phase_one_len = match usize::try_from(max_bytes) {
        Ok(max_bytes) => prefix_len.min(max_bytes),
        Err(_) => prefix_len,
    };
    let mut bytes = ctx.read_input_prefix(source, phase_one_len)?;
    let mut input = ProbeInput::Reading {
        bytes: &mut bytes,
        source,
    };
    CompoundPrefixProbe::inspect_input(ctx, &mut input)?;
    Ok(bytes)
}

/// One probe pass either borrows a fixed prefix or acquires required sectors.
enum ProbeInput<'a> {
    Borrowed(&'a [u8]),
    Reading {
        bytes: &'a mut Vec<u8>,
        source: &'a mut dyn Read,
    },
}

impl ProbeInput<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Reading { bytes, .. } => bytes,
        }
    }

    fn ensure(&mut self, ctx: &DecodeContext<'_>, length: usize) -> Result<bool, CodecError> {
        if self.bytes().len() >= length {
            return Ok(true);
        }
        let Self::Reading { bytes, source } = self else {
            return Ok(false);
        };
        let max_bytes = ctx.policy().limits.max_input_bytes;
        let target = usize::try_from(max_bytes).map_or(length, |max| length.min(max));
        ctx.extend_input_prefix(*source, bytes, target)?;
        if bytes.len() < length
            && cadmpeg_core::decode::u64_from_index(bytes.len()) == max_bytes
            && source.read(&mut [0_u8; 1])? != 0
        {
            return Err(ctx.refuse_input_limit(1, "CFB detection input"));
        }
        Ok(bytes.len() >= length)
    }

    fn sector(
        &mut self,
        ctx: &DecodeContext<'_>,
        sector_size: usize,
        id: u32,
    ) -> Result<Option<&[u8]>, CodecError> {
        let start = cadmpeg_core::decode::index_from_u32(id)
            .checked_add(1)
            .and_then(|index| index.checked_mul(sector_size))
            .ok_or_else(|| CodecError::Malformed("CFB sector offset overflow".into()))?;
        let end = start
            .checked_add(sector_size)
            .ok_or_else(|| CodecError::Malformed("CFB sector offset overflow".into()))?;
        if !self.ensure(ctx, end)? {
            return Ok(None);
        }
        Ok(self.bytes().get(start..end))
    }
}

const DIRECTORY_NAME_LENGTH: usize = 64;
const DIRECTORY_LEFT: usize = 68;
const DIRECTORY_RIGHT: usize = 72;
const DIRECTORY_CHILD: usize = 76;
const DIRECTORY_CLASS: usize = 80;
const DIRECTORY_START_SECTOR: usize = 116;
const DIRECTORY_SIZE: usize = 120;
const _: () = assert!(DIRECTORY_NAME_LENGTH.is_multiple_of(2));
const _: () = assert!(DIRECTORY_LEFT.is_multiple_of(4));
const _: () = assert!(DIRECTORY_RIGHT.is_multiple_of(4));
const _: () = assert!(DIRECTORY_CHILD.is_multiple_of(4));
const _: () = assert!(DIRECTORY_START_SECTOR.is_multiple_of(4));
const _: () = assert!(DIRECTORY_SIZE.is_multiple_of(8));

fn parse_directory(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    version: CompoundVersion,
) -> Result<Vec<DirectorySlot>, CodecError> {
    let (records, remainder) = bytes.as_chunks::<128>();
    if !remainder.is_empty() {
        return malformed("CFB directory stream has a partial entry");
    }
    let mut entries = Vec::new();
    for raw in records {
        let object_type = raw[66];
        if object_type == 0 {
            entries.push(DirectorySlot::Free);
            continue;
        }
        let kind = match object_type {
            1 => DirectoryKind::Storage,
            2 => DirectoryKind::Stream,
            5 => DirectoryKind::Root,
            _ => return malformed("invalid CFB directory object type"),
        };
        let name_len = usize::from(le_u16_array(
            raw.as_chunks::<2>().0[DIRECTORY_NAME_LENGTH / 2],
        ));
        let name = {
            if !(2..=64).contains(&name_len)
                || !name_len.is_multiple_of(2)
                || raw[name_len - 2..name_len] != [0, 0]
            {
                return malformed("invalid CFB directory name length or terminator");
            }
            let name =
                ctx.utf16le_text(raw, (name_len - 2) / 2, false, "decode CFB directory name")?;
            DirectoryName::new(name)?
        };
        let color = match raw[67] {
            0 => DirectoryColor::Red,
            1 => DirectoryColor::Black,
            _ => return malformed("invalid CFB directory node color"),
        };
        let mut size = le_u64_array(raw.as_chunks::<8>().0[DIRECTORY_SIZE / 8]);
        if version == CompoundVersion::V3 {
            size &= 0xffff_ffff;
        }
        let class = CompoundClassId(raw.as_chunks::<16>().0[DIRECTORY_CLASS / 16].to_owned());
        entries.push(DirectorySlot::Live(LiveEntry {
            name,
            class,
            kind,
            color,
            left: le_u32_array(raw.as_chunks::<4>().0[DIRECTORY_LEFT / 4]),
            right: le_u32_array(raw.as_chunks::<4>().0[DIRECTORY_RIGHT / 4]),
            child: le_u32_array(raw.as_chunks::<4>().0[DIRECTORY_CHILD / 4]),
            start_sector: le_u32_array(raw.as_chunks::<4>().0[DIRECTORY_START_SECTOR / 4]),
            size,
        }));
    }
    Ok(entries)
}

fn directory_root(directory: &[DirectorySlot]) -> Result<&LiveEntry, CodecError> {
    directory
        .first()
        .ok_or_else(|| CodecError::Malformed("empty CFB directory".into()))?
        .live()
        .ok_or_else(|| CodecError::Malformed("invalid CFB root directory entry".into()))
}

fn validate_root(directory: &[DirectorySlot]) -> Result<(), CodecError> {
    let root = directory_root(directory)?;
    if root.kind != DirectoryKind::Root
        || root.name.as_str() != "Root Entry"
        || root.left != NO_STREAM
        || root.right != NO_STREAM
    {
        return malformed("invalid CFB root directory entry");
    }
    if directory.iter().skip(1).any(|entry| {
        entry
            .live()
            .is_some_and(|entry| entry.kind == DirectoryKind::Root)
    }) {
        return malformed("CFB directory has more than one root entry");
    }
    Ok(())
}

fn validate_sibling_tree(
    ctx: &DecodeContext<'_>,
    directory: &[DirectorySlot],
    root: u32,
) -> Result<(), CodecError> {
    if root == NO_STREAM {
        return Ok(());
    }
    let root_entry = directory
        .get(cadmpeg_core::decode::index_from_u32(root))
        .ok_or_else(|| CodecError::Malformed("CFB sibling root is out of range".into()))?;
    let root_entry = root_entry.live().ok_or_else(|| {
        CodecError::Malformed("CFB sibling-tree root points to a free directory slot".into())
    })?;
    if root_entry.color != DirectoryColor::Black {
        return malformed("CFB sibling-tree root is not black");
    }
    let mut seen = BTreeSet::new();
    visit_sibling_tree(ctx, directory, root, None, None, false, &mut seen)
}

fn visit_sibling_tree(
    ctx: &DecodeContext<'_>,
    directory: &[DirectorySlot],
    id: u32,
    lower: Option<&str>,
    upper: Option<&str>,
    parent_red: bool,
    seen: &mut BTreeSet<u32>,
) -> Result<(), CodecError> {
    if id == NO_STREAM {
        return Ok(());
    }
    let _depth = ctx.enter_nested("validate CFB sibling tree")?;
    let entry = directory
        .get(cadmpeg_core::decode::index_from_u32(id))
        .ok_or_else(|| CodecError::Malformed("CFB sibling link is out of range".into()))?;
    let Some(entry) = entry.live() else {
        return malformed("CFB sibling tree contains an invalid node or cycle");
    };
    if !matches!(entry.kind, DirectoryKind::Storage | DirectoryKind::Stream) || !seen.insert(id) {
        return malformed("CFB sibling tree contains an invalid node or cycle");
    }
    if lower.is_some_and(|name| cfb_name_cmp(name, entry.name.as_str()) != Ordering::Less)
        || upper.is_some_and(|name| cfb_name_cmp(entry.name.as_str(), name) != Ordering::Less)
    {
        return malformed("CFB sibling tree violates directory-name ordering");
    }
    let red = entry.color == DirectoryColor::Red;
    if red && parent_red {
        return malformed("CFB sibling tree contains adjacent red nodes");
    }
    visit_sibling_tree(
        ctx,
        directory,
        entry.left,
        lower,
        Some(entry.name.as_str()),
        red,
        seen,
    )?;
    visit_sibling_tree(
        ctx,
        directory,
        entry.right,
        Some(entry.name.as_str()),
        upper,
        red,
        seen,
    )
}

fn cfb_name_cmp(left: &str, right: &str) -> Ordering {
    let left_len = left.encode_utf16().count();
    let right_len = right.encode_utf16().count();
    left_len.cmp(&right_len).then_with(|| {
        left.encode_utf16()
            .map(cfb_upper_unit)
            .cmp(right.encode_utf16().map(cfb_upper_unit))
    })
}

fn path_key(path: &str) -> Vec<Vec<u16>> {
    path.split('/')
        .map(|component| component.encode_utf16().map(cfb_upper_unit).collect())
        .collect()
}

fn cfb_upper_unit(unit: u16) -> u16 {
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let mut uppercase = character.to_uppercase();
    match (uppercase.next(), uppercase.next()) {
        (Some(first), None) if first.len_utf16() == 1 => {
            let mut encoded = [0u16; 2];
            first.encode_utf16(&mut encoded)[0]
        }
        _ => unit,
    }
}

fn range_lock_sector(version: CompoundVersion, file_size: u64) -> Option<u32> {
    if version != CompoundVersion::V4 || file_size <= RANGE_LOCK_END {
        return None;
    }
    // V4 fixes the sector size at 4096 bytes; this address fits a u32 sector id.
    u32::try_from(
        RANGE_LOCK_START / cadmpeg_core::decode::u64_from_index(version.sector_size()) - 1,
    )
    .ok()
}

#[derive(Clone, Copy)]
enum ChainLength {
    Declared(NonZeroUsize),
    Unbounded,
}

#[derive(Clone, Copy)]
enum ChainRole {
    Directory,
    MiniFat,
    RootMiniStream,
    Stream,
    MiniStream,
}

impl ChainRole {
    fn name(self) -> &'static str {
        match self {
            Self::Directory => "directory",
            Self::MiniFat => "mini FAT",
            Self::RootMiniStream => "root mini stream",
            Self::Stream => "stream",
            Self::MiniStream => "mini stream",
        }
    }
}

fn chain(
    fat: &[u32],
    sector_count: usize,
    start: u32,
    length: Option<ChainLength>,
    role: ChainRole,
) -> Result<Option<SectorChain>, CodecError> {
    let accepts_free = matches!(role, ChainRole::RootMiniStream);
    let role = role.name();
    let expected = match length {
        None => {
            if start == END_OF_CHAIN || (accepts_free && start == FREE_SECTOR) {
                return Ok(None);
            }
            return malformed(format!("empty CFB {role} has an invalid start sector"));
        }
        Some(ChainLength::Declared(count)) => Some(count),
        Some(ChainLength::Unbounded) => None,
    };
    let limit = expected.map_or(sector_count, NonZeroUsize::get);
    if start == END_OF_CHAIN {
        return if expected.is_some() {
            malformed(format!(
                "CFB {role} chain length does not match its declaration"
            ))
        } else {
            malformed(format!("empty CFB {role}"))
        };
    }
    let mut output = SectorChain {
        first: start,
        rest: Vec::new(),
    };
    let mut seen = BTreeSet::new();
    let mut current = start;
    while current != END_OF_CHAIN {
        if cadmpeg_core::decode::index_from_u32(current) >= sector_count || seen.len() == limit {
            return malformed(format!(
                "CFB {role} chain is cyclic, overlong, or out of range"
            ));
        }
        if !seen.insert(current) {
            return malformed(format!(
                "CFB {role} chain is cyclic, overlong, or out of range"
            ));
        }
        if current != start {
            output.rest.push(current);
        }
        current = *fat
            .get(cadmpeg_core::decode::index_from_u32(current))
            .ok_or_else(|| CodecError::malformed(format_args!("CFB {role} FAT link is absent")))?;
        if matches!(current, FREE_SECTOR | FAT_SECTOR | DIFAT_SECTOR) {
            return malformed(format!("CFB {role} chain enters a reserved sector role"));
        }
    }
    if expected.is_some_and(|count| output.len() != count.get()) {
        return malformed(format!(
            "CFB {role} chain length does not match its declaration"
        ));
    }
    Ok(Some(output))
}

/// Walks one stream's chain through the `expected` sectors its size
/// requires, entering each sector it reaches in `held` as stream `walker`'s.
/// A sector already in `held` stops the walk, so every sector is walked
/// once over all the streams of a snapshot.
fn stream_chain(
    fat: &[u32],
    sector_count: usize,
    start: u32,
    expected: NonZeroUsize,
    role: ChainRole,
    held: &mut BTreeMap<u32, SectorHolder>,
    walker: usize,
) -> ChainWalk {
    let role = role.name();
    let mut located = Vec::new();
    let mut current = start;
    let stop = loop {
        if located.len() == expected.get() {
            let mut sectors = located.into_iter();
            let first = sectors.next().unwrap_or(start);
            return ChainWalk::Complete {
                chain: SectorChain {
                    first,
                    rest: sectors.collect(),
                },
                unterminated: current != END_OF_CHAIN,
            };
        }
        if current == END_OF_CHAIN {
            break ChainStop::Broken(format!(
                "CFB {role} chain ends before the sectors its stream size requires"
            ));
        }
        if matches!(current, FREE_SECTOR | FAT_SECTOR | DIFAT_SECTOR) {
            break ChainStop::Broken(format!("CFB {role} chain enters a reserved sector role"));
        }
        if cadmpeg_core::decode::index_from_u32(current) >= sector_count {
            break ChainStop::Broken(format!("CFB {role} chain leaves its allocation table"));
        }
        match held.entry(current) {
            std::collections::btree_map::Entry::Occupied(holder)
                if *holder.get() == SectorHolder::Stream(walker) =>
            {
                break ChainStop::Broken(format!("CFB {role} chain is cyclic"));
            }
            std::collections::btree_map::Entry::Occupied(holder) => {
                break ChainStop::Shared {
                    sector: current,
                    holder: *holder.get(),
                };
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(SectorHolder::Stream(walker));
            }
        }
        located.push(current);
        let Some(&next) = fat.get(cadmpeg_core::decode::index_from_u32(current)) else {
            break ChainStop::Broken(format!("CFB {role} FAT link is absent"));
        };
        current = next;
    };
    ChainWalk::Stopped { located, stop }
}

/// Gives up the stream at `index` of `entries`, whose chain holds `sector`
/// that the chain of the stream at `path` also entered, and returns its
/// path. A stream already given up keeps its first reason.
fn give_up_shared(
    entries: &mut [CompoundEntry],
    index: usize,
    sector: u32,
    role: &str,
    path: &str,
) -> Result<String, CodecError> {
    let Some(CompoundEntry::Stream(stream)) = entries.get_mut(index) else {
        return malformed("CFB sector holder is not a stream");
    };
    if let StreamData::Allocated {
        logical_size,
        allocation,
        chain,
        ..
    } = &stream.data
    {
        stream.data = StreamData::Broken {
            logical_size: logical_size.get(),
            allocation: Some(*allocation),
            start: chain.first,
            reason: format!("CFB {role} chain shares sector {sector} with stream {path}"),
            located: chain.iter().copied().collect(),
        };
    }
    Ok(stream.path.clone())
}

fn stream_deviations(entries: &[CompoundEntry]) -> impl Iterator<Item = CompoundDeviation> + '_ {
    entries.iter().filter_map(|entry| match entry {
        CompoundEntry::Stream(stream) => stream.deviation(),
        CompoundEntry::Storage(_) => None,
    })
}

fn join_sectors<'a>(
    bytes: &[u8],
    sector_size: usize,
    sector_count: usize,
    sectors: impl Iterator<Item = &'a u32>,
) -> Result<Vec<u8>, CodecError> {
    let mut output = Vec::new();
    for &sector in sectors {
        let data = sector_slice(bytes, sector_size, sector_count, sector)
            .ok_or_else(|| CodecError::Malformed("CFB sector is absent".into()))?;
        if data.len() != sector_size {
            return malformed("CFB structural sector is truncated");
        }
        output.extend_from_slice(data);
    }
    Ok(output)
}

fn sector_range(
    sector_size: usize,
    count: usize,
    bytes_len: usize,
    id: u32,
) -> Result<(usize, usize), CodecError> {
    let index = usize::try_from(id)
        .map_err(|_| CodecError::Malformed("CFB sector id does not fit memory".into()))?;
    if index >= count {
        return malformed("CFB sector id is out of range");
    }
    let start = sector_size
        .checked_add(
            index
                .checked_mul(sector_size)
                .ok_or_else(|| CodecError::Malformed("CFB sector offset overflow".into()))?,
        )
        .ok_or_else(|| CodecError::Malformed("CFB sector offset overflow".into()))?;
    if start >= bytes_len {
        return malformed("CFB sector is absent");
    }
    let end = start
        .checked_add(sector_size)
        .ok_or_else(|| CodecError::Malformed("CFB sector offset overflow".into()))?
        .min(bytes_len);
    Ok((start, end))
}

fn sector_slice(bytes: &[u8], sector_size: usize, count: usize, id: u32) -> Option<&[u8]> {
    let (start, end) = sector_range(sector_size, count, bytes.len(), id).ok()?;
    bytes.get(start..end)
}

fn le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    View::u16_le_at(bytes, offset)
}
fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    View::u32_le_at(bytes, offset)
}
fn le_u16_array(bytes: [u8; 2]) -> u16 {
    cadmpeg_core::bytes::assemble_u16_le(bytes)
}
fn le_u32_array(bytes: [u8; 4]) -> u32 {
    cadmpeg_core::bytes::assemble_u32_le(bytes)
}
fn le_u64_array(bytes: [u8; 8]) -> u64 {
    cadmpeg_core::bytes::assemble_u64_le(bytes)
}
fn malformed<T>(message: impl Into<String>) -> Result<T, CodecError> {
    Err(CodecError::Malformed(message.into()))
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;
    use std::io::{self, Read};

    use cadmpeg_core::container::ContainerRole;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_test_support::bytes::{put_u16, put_u32};

    use super::{
        cfb_name_cmp, cfb_upper_unit, parse_directory, path_key, range_lock_sector,
        read_detection_prefix, validate_sibling_tree, CompoundDeviation, CompoundEntry,
        CompoundPrefixProbe, CompoundSnapshot, CompoundState, CompoundVersion, DirectorySlot,
        DIFAT_SECTOR, END_OF_CHAIN, FAT_SECTOR, FREE_SECTOR, MAGIC, NO_STREAM, RANGE_LOCK_END,
    };

    const SECTOR_SIZE: usize = 512;

    fn with_context<T>(
        bytes: &[u8],
        policy: &DecodePolicy,
        use_context: impl FnOnce(&DecodeContext<'_>) -> T,
    ) -> T {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, policy)
            .expect("build the decode context");
        use_context(&ctx)
    }

    /// A root entry whose child is `child` in slot 1; `grandchild` fills slot 2.
    /// A storage `child` owns slot 2.
    fn nested_directory(child: (&str, u8), grandchild: (&str, u8)) -> [u8; 384] {
        let mut directory = [0_u8; 384];
        let owned = if child.1 == 1 { 2 } else { NO_STREAM };
        for (index, (name, kind), owned) in [
            (0, ("Root Entry", 5), 1),
            (1, child, owned),
            (2, grandchild, NO_STREAM),
        ] {
            directory_entry(
                &mut directory,
                index,
                name,
                kind,
                NO_STREAM,
                NO_STREAM,
                owned,
                END_OF_CHAIN,
                0,
            );
        }
        directory
    }

    /// The fixture's allocation tables with `directory` as its directory.
    fn fixture_state_with(directory: &[u8]) -> CompoundState {
        let file = fixture();
        let mut state = with_context(&file, &DecodePolicy::service(), |ctx| {
            CompoundState::parse(ctx, &file).expect("allocation tables")
        });
        state.directory = with_context(directory, &DecodePolicy::service(), |ctx| {
            parse_directory(ctx, directory, CompoundVersion::V3).expect("directory")
        });
        state
    }

    struct CountingReader {
        inner: &'static [u8],
        bytes_read: usize,
    }

    impl Read for CountingReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let read = self.inner.read(buffer)?;
            self.bytes_read += read;
            Ok(read)
        }
    }

    fn probe(bytes: &[u8]) -> CompoundPrefixProbe {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("probe root");
        CompoundPrefixProbe::inspect(&ctx, root).expect("probe")
    }

    fn written_paths(probe: &CompoundPrefixProbe) -> Vec<String> {
        let mut paths = Vec::new();
        probe.paths().expect("directory evidence").any(|path| {
            paths.push(path.to_owned());
            false
        });
        paths
    }

    #[test]
    fn a_path_names_only_the_storages_that_hold_the_entry() {
        let entry = |depth, name: &str| super::PathEntry {
            depth,
            name: name.to_owned(),
        };
        let paths = super::CompoundPaths {
            entries: vec![
                entry(0, "A"),
                entry(1, "B"),
                entry(2, "C"),
                entry(1, "D"),
                entry(0, "E"),
            ],
        };
        for path in ["A", "A/B", "a/b/c", "A/D", "E"] {
            assert!(paths.has(path), "{path}");
        }
        for path in ["B", "A/B/D", "A/E", "A/B/C/D"] {
            assert!(!paths.has(path), "{path}");
        }
    }

    /// A chain of `DEPTH` nested storages: the text of its paths is
    /// `DEPTH * DEPTH / 2` names.
    #[test]
    fn probe_paths_of_nested_storages_hold_one_name_per_entry() {
        const DEPTH: usize = 4095;
        const DIRECTORY_SECTORS: usize = (DEPTH + 1) / 4;
        const FAT_SECTORS: usize = DIRECTORY_SECTORS.div_ceil(SECTOR_SIZE / 4 - 1);
        let mut directory =
            std::iter::repeat_n(0_u8, DIRECTORY_SECTORS * SECTOR_SIZE).collect::<Vec<_>>();
        directory_entry(
            &mut directory,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            1,
            END_OF_CHAIN,
            0,
        );
        for level in 1..=DEPTH {
            directory_entry(
                &mut directory,
                level,
                "S",
                1,
                NO_STREAM,
                NO_STREAM,
                if level == DEPTH {
                    NO_STREAM
                } else {
                    u32::try_from(level + 1).expect("entry id")
                },
                END_OF_CHAIN,
                0,
            );
        }
        let mut file =
            std::iter::repeat_n(0_u8, SECTOR_SIZE * (1 + FAT_SECTORS)).collect::<Vec<_>>();
        file[..SECTOR_SIZE].copy_from_slice(&fixture()[..SECTOR_SIZE]);
        let first = u32::try_from(FAT_SECTORS).expect("sector id");
        let end = u32::try_from(FAT_SECTORS + DIRECTORY_SECTORS).expect("sector id");
        put_u32(&mut file, 44, first);
        put_u32(&mut file, 48, first);
        put_u32(&mut file, 60, END_OF_CHAIN);
        put_u32(&mut file, 64, 0);
        for sector in 0..first {
            put_u32(
                &mut file,
                76 + 4 * usize::try_from(sector).expect("index"),
                sector,
            );
        }
        let entries = u32::try_from(FAT_SECTORS * SECTOR_SIZE / 4).expect("FAT length");
        for sector in 0..entries {
            let next = if sector < first {
                FAT_SECTOR
            } else if sector + 1 < end {
                sector + 1
            } else if sector + 1 == end {
                END_OF_CHAIN
            } else {
                FREE_SECTOR
            };
            put_u32(
                &mut file,
                SECTOR_SIZE + 4 * usize::try_from(sector).expect("index"),
                next,
            );
        }
        file.extend(directory);
        let probed = probe(&file);
        let CompoundPrefixProbe::DirectoryEvidence { paths, .. } = &probed else {
            panic!("{probed:?}")
        };
        assert_eq!(paths.entries.len(), DEPTH);
        assert!(paths.entries.iter().all(|entry| entry.name == "S"));
        assert!(paths.has("s/s/s"));
        assert!(paths.any(|path| path.len() == 2 * DEPTH - 1));
    }

    #[test]
    fn sibling_tree_refuses_depth_before_descending_black_chain() {
        let mut directory = [0_u8; 384];
        directory_entry(
            &mut directory,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            1,
            END_OF_CHAIN,
            0,
        );
        directory_entry(
            &mut directory,
            1,
            "A",
            2,
            NO_STREAM,
            2,
            NO_STREAM,
            END_OF_CHAIN,
            0,
        );
        directory_entry(
            &mut directory,
            2,
            "B",
            2,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            END_OF_CHAIN,
            0,
        );
        let entries = with_context(&directory, &DecodePolicy::service(), |ctx| {
            parse_directory(ctx, &directory, CompoundVersion::V3).expect("directory parses")
        });
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 1;
        let error = with_context(&[], &policy, |ctx| validate_sibling_tree(ctx, &entries, 1))
            .expect_err("second black node exceeds active depth");
        assert!(matches!(error, CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth));
    }

    #[test]
    fn nested_storages_refuse_the_callers_depth_limit() {
        let state = fixture_state_with(&nested_directory(("A", 1), ("B", 1)));
        with_context(&[], &DecodePolicy::service(), |ctx| {
            assert_eq!(
                state
                    .build_entries(ctx, 1)
                    .expect("nested storages parse")
                    .len(),
                2
            );
        });
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 2;
        let error = with_context(&[], &policy, |ctx| state.build_entries(ctx, 1))
            .expect_err("nested storage traversal exceeds active depth");
        assert!(matches!(error, CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth));
    }

    #[test]
    fn stream_open_joins_contiguous_and_fragmented_sectors() {
        for fragmented in [false, true] {
            let mut file = fixture();
            if fragmented {
                let fat = sector_mut(&mut file, 11);
                put_u32(fat, 2 * 4, 4);
                put_u32(fat, 4 * 4, 3);
                put_u32(fat, 3 * 4, 5);
            }
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&file, &arena, &policy).expect("fixture root");
            let snapshot = CompoundSnapshot::new(&ctx, root).expect("valid allocation");
            let stream = snapshot.stream("Store/Large").expect("large stream");
            assert_eq!(
                snapshot.open(&ctx, stream).expect("stream opens").window(),
                &[0x5a; 4096]
            );
        }
    }

    #[test]
    fn a_fragmented_part_can_leave_the_retained_allowance_for_other_parts() {
        let mut file = fixture();
        let fat = sector_mut(&mut file, 11);
        for (index, next) in [(2, 4), (4, 3), (3, 5)] {
            put_u32(fat, index * 4, next);
        }
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 2048;
        let (ctx, root) =
            DecodeContext::from_root_bytes(&file, &arena, &policy).expect("fixture root");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("valid allocation");
        let stream = snapshot.stream("Store/Large").expect("large stream");
        let available = ctx.retained_bytes_available();
        assert!(matches!(
            snapshot.open_part(&ctx, stream),
            Err(CodecError::NotImplemented(_))
        ));
        assert_eq!(ctx.retained_bytes_available(), available);
        ctx.finish_session()
            .expect("an optional copy leaves the session usable");
    }

    #[test]
    fn fragmented_copy_charges_logical_bytes_without_sector_padding() {
        let mut file = fixture();
        let fat = sector_mut(&mut file, 11);
        for (sector, next) in [(2, 4), (4, 3), (3, 5), (9, 12), (12, 0xffff_fffe)] {
            put_u32(fat, sector * 4, next);
        }
        file.resize(14 * 512, 0x7e);
        let directory = sector_mut(&mut file, 0);
        let entry = directory
            .chunks_exact_mut(128)
            .find(|entry| entry.starts_with(b"L\0a\0r\0g\0e\0"))
            .expect("fixture Large stream");
        put_u32(entry, 120, 4097);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&file, &arena, &policy).expect("fixture root");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("valid allocation");
        let stream = snapshot.stream("Store/Large").expect("fragmented stream");
        let available = ctx.retained_bytes_available();
        let view = snapshot
            .open_part(&ctx, stream)
            .expect("logical stream copy fits");
        assert_eq!(view.window().len(), 4097);
        assert_eq!(view.window()[4096], 0x7e);
        assert_eq!(available - ctx.retained_bytes_available(), 4097);
    }

    #[test]
    fn storage_parent_path_prefixes_child_paths() {
        let name = "A".repeat(31);
        let state = fixture_state_with(&nested_directory((&name, 1), ("B", 2)));
        let entries = with_context(&[], &DecodePolicy::service(), |ctx| {
            state.build_entries(ctx, 1).expect("entries")
        });
        assert_eq!(entries[1].path(), format!("{name}/B"));
    }

    #[test]
    fn detection_acquires_a_distant_directory() {
        let file = large_regular_fixture();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let mut source = std::io::Cursor::new(&file);
        let prefix = read_detection_prefix(&ctx, &mut source, 128 * 1024)
            .expect("one acquisition pass reaches the distant directory");
        assert_eq!(prefix, file);
        assert_eq!(
            source.position(),
            u64::try_from(file.len()).expect("fixture size")
        );
        let evidence =
            CompoundPrefixProbe::inspect(&ctx, cadmpeg_core::decode::View::over_retained(&prefix))
                .expect("probe reaches the directory");
        assert_eq!(written_paths(&evidence), ["Payload"]);
        ctx.finish_session().expect("session");
    }

    #[test]
    fn detection_acquires_a_short_header_before_classification() {
        let mut file = MAGIC.to_vec();
        file.extend(std::iter::repeat_n(0x5a, 128));
        for prefix_len in [8, 16, 31, 32] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            let mut source = std::io::Cursor::new(&file);
            let prefix = read_detection_prefix(&ctx, &mut source, prefix_len)
                .expect("a short compound header is acquired through EOF");
            assert_eq!(prefix, file);
            assert_eq!(source.position(), 136);
            ctx.finish_session().expect("session");
        }
    }

    #[test]
    fn sector_ownership_admits_a_realistic_regular_stream() {
        let file = large_regular_fixture();
        let state = with_context(&file, &DecodePolicy::service(), |ctx| {
            CompoundState::parse(ctx, &file).expect("allocation tables")
        });
        let entries = with_context(&[], &DecodePolicy::service(), |ctx| {
            state.build_entries(ctx, 1).expect("stream directory")
        });
        state
            .validate_sector_ownership(&entries)
            .expect("each sector has one owner");
    }

    #[test]
    fn two_streams_on_one_chain_are_both_given_up_while_entries_are_built() {
        const WIDTH: usize = 4096;
        const DIRECTORY: usize = 4096 - 1;
        let mut file = large_regular_fixture();
        let directory = sector_mut_with_size(&mut file, WIDTH, DIRECTORY);
        put_u32(&mut directory[128..256], 68, 2);
        let size = u64::from_le_bytes(directory[128 + 120..256].try_into().expect("size field"));
        directory_entry(
            directory, 2, "Second", 2, NO_STREAM, NO_STREAM, NO_STREAM, 4, size,
        );
        directory[2 * 128 + 67] = 0;
        let state = with_context(&file, &DecodePolicy::service(), |ctx| {
            CompoundState::parse(ctx, &file).expect("allocation tables")
        });
        let entries = with_context(&[], &DecodePolicy::service(), |ctx| {
            state.build_entries(ctx, 1)
        })
        .expect("the entries build");
        let reasons = entries
            .iter()
            .filter_map(|entry| match entry {
                CompoundEntry::Stream(stream) => {
                    Some((stream.path(), stream.chain_error().map(str::to_owned)))
                }
                CompoundEntry::Storage(_) => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            reasons,
            [
                (
                    "Payload",
                    Some("CFB stream chain shares sector 4 with stream Second".to_owned())
                ),
                (
                    "Second",
                    Some("CFB stream chain shares sector 4 with stream Payload".to_owned())
                ),
            ]
        );
        state
            .validate_sector_ownership(&entries)
            .expect("the structure holds each sector once");
    }

    #[test]
    fn storage_paths_are_charged_to_the_retained_ceiling() {
        use cadmpeg_core::decode::ResourceDimension;
        let file = large_regular_fixture();
        let state = with_context(&file, &DecodePolicy::service(), |ctx| {
            CompoundState::parse(ctx, &file).expect("allocation tables")
        });
        let build = |retained: u64| {
            let mut policy = DecodePolicy::service();
            policy.limits.max_retained_bytes = retained;
            with_context(&[], &policy, |ctx| state.build_entries(ctx, 1))
        };
        let path = cadmpeg_core::decode::u64_from_index("Payload".len());
        assert_eq!(build(path).expect("the path fits").len(), 1);
        let Err(CodecError::ResourceLimit(limit)) = build(path - 1) else {
            panic!("expected a retained-bytes refusal");
        };
        assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
    }

    #[test]
    fn detection_sector_acquisition_keeps_the_input_limit_and_eof() {
        use cadmpeg_core::decode::ResourceDimension;
        let file = large_regular_fixture();
        for exact_eof in [false, true] {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_input_bytes = 128 * 1024;
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            let source_bytes = if exact_eof {
                &file[..128 * 1024]
            } else {
                &file[..]
            };
            let mut source = std::io::Cursor::new(source_bytes);
            let result = read_detection_prefix(&ctx, &mut source, 128 * 1024);
            if exact_eof {
                assert_eq!(
                    result.expect("EOF leaves incomplete evidence"),
                    source_bytes
                );
                assert_eq!(source.position(), 128 * 1024);
            } else {
                assert!(matches!(result, Err(CodecError::ResourceLimit(limit))
                    if limit.dimension == ResourceDimension::InputBytes
                        && limit.operation == "CFB detection input"));
                assert_eq!(source.position(), 128 * 1024 + 1);
            }
        }
    }

    #[test]
    fn detection_prefix_never_reads_past_its_byte_limit() {
        let mut source = CountingReader {
            inner: &[b'x'; 1024],
            bytes_read: 0,
        };

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_input_bytes = 16;
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let prefix = read_detection_prefix(&ctx, &mut source, 128 * 1024)
            .expect("a capped non-CFB prefix is not a size refusal");

        assert_eq!(prefix, vec![b'x'; 16]);
        assert_eq!(source.bytes_read, 16);
    }

    #[test]
    fn snapshot_opens_regular_and_mini_streams_lazily() {
        let file = fixture();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic CFB parses");
        assert_eq!(snapshot.major_version(), 3);
        assert_eq!(
            snapshot
                .open(&ctx, snapshot.stream("small").expect("small stream exists"),)
                .expect("small stream opens")
                .window(),
            b"small"
        );
        assert_eq!(
            snapshot
                .open(
                    &ctx,
                    snapshot
                        .stream("Store/Large")
                        .expect("regular stream exists"),
                )
                .expect("regular stream opens")
                .window(),
            vec![0x5a; 4096]
        );
        assert!(matches!(
            snapshot.entry("STORE"),
            Some(CompoundEntry::Storage(_))
        ));
    }

    #[test]
    fn stream_open_uses_absolute_coordinates_for_nonzero_root_views() {
        for prefix_len in [16, 1024] {
            for empty in [false, true] {
                let mut file = fixture();
                if empty {
                    directory_entry(
                        sector_mut(&mut file, 0),
                        1,
                        "Small",
                        2,
                        NO_STREAM,
                        2,
                        NO_STREAM,
                        END_OF_CHAIN,
                        0,
                    );
                    put_u32(sector_mut(&mut file, 10), 0, FREE_SECTOR);
                }
                let mut prefixed = vec![0_u8; prefix_len];
                prefixed.extend_from_slice(&file);
                let arena = DecodeArena::new();
                let (ctx, root) =
                    DecodeContext::from_root_bytes(&prefixed, &arena, &DecodePolicy::service())
                        .expect("prefixed fixture fits policy");
                let cfb = root
                    .child(prefix_len, prefixed.len())
                    .expect("CFB child view");
                let snapshot =
                    CompoundSnapshot::new(&ctx, cfb).expect("CFB parses within child view");
                let small = snapshot
                    .open(&ctx, snapshot.stream("Small").expect("small stream"))
                    .expect("mini or empty stream opens within child view");
                assert_eq!(small.window(), if empty { &b""[..] } else { &b"small"[..] });
                assert_eq!(
                    small.start(),
                    if empty {
                        0
                    } else {
                        prefix_len + 2 * SECTOR_SIZE
                    }
                );
                assert_eq!(
                    snapshot
                        .regular_sector_view(2)
                        .expect("regular sector view")
                        .start(),
                    prefix_len + 3 * SECTOR_SIZE
                );
                let large = snapshot
                    .open(
                        &ctx,
                        snapshot.stream("Store/Large").expect("regular stream"),
                    )
                    .expect("regular stream opens within child view");
                assert_eq!(large.window(), &[0x5a; 4096]);
            }
        }
    }

    #[test]
    fn empty_streams_preserve_both_admitted_start_markers() {
        for marker in [END_OF_CHAIN, FREE_SECTOR] {
            let mut file = fixture();
            directory_entry(
                sector_mut(&mut file, 0),
                1,
                "Small",
                2,
                NO_STREAM,
                2,
                NO_STREAM,
                marker,
                0,
            );
            put_u32(sector_mut(&mut file, 10), 0, FREE_SECTOR);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
                .expect("empty stream fixture fits policy");
            let snapshot = CompoundSnapshot::new(&ctx, root).expect("empty stream parses");
            let stream = snapshot.stream("Small").expect("empty stream exists");
            assert_eq!(stream.start_sector(), marker);
            assert_eq!(stream.logical_size(), 0);
            assert!(snapshot
                .open(&ctx, stream)
                .expect("empty stream opens")
                .window()
                .is_empty());
            let summary = snapshot.container_entries(|_| ContainerRole::Stream);
            let entry = summary
                .iter()
                .find(|entry| entry.name == "Small")
                .expect("stream summary");
            assert_eq!(entry.attributes["start_sector"], marker.to_string());
        }
    }

    #[test]
    fn snapshot_opens_a_stream_from_a_partial_final_sector() {
        let file = partial_regular_fixture();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic CFB parses");
        let stream = snapshot
            .open(
                &ctx,
                snapshot
                    .stream("Store/Large")
                    .expect("regular stream exists"),
            )
            .expect("regular stream opens through the partial sector");
        assert_eq!(stream.window().len(), 4110);
        assert!(stream.window().iter().all(|byte| *byte == 0x5a));

        let mut too_large = partial_regular_fixture();
        sector_mut(&mut too_large, 0)[3 * 128 + 120..4 * 128]
            .copy_from_slice(&4608_u64.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&too_large, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("metadata still parses");
        assert!(snapshot
            .open(
                &ctx,
                snapshot
                    .stream("Store/Large")
                    .expect("regular stream exists")
            )
            .is_err());
    }

    #[test]
    fn rejects_a_partial_structural_sector() {
        let mut file = fixture();
        file.truncate(SECTOR_SIZE * 12 + 37);
        assert!(!snapshot_parses(&file));
    }

    #[test]
    fn snapshot_rejects_stream_handles_from_another_snapshot() {
        let file = fixture();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let first = CompoundSnapshot::new(&ctx, root).expect("first CFB snapshot parses");
        let second = CompoundSnapshot::new(&ctx, root).expect("second CFB snapshot parses");
        let foreign = second.stream("Small").expect("foreign stream exists");
        assert!(first.open(&ctx, foreign).is_err());

        let owned = first.stream("Small").expect("owned stream exists").clone();
        assert_eq!(
            first
                .open(&ctx, &owned)
                .expect("owned clone opens")
                .window(),
            b"small"
        );
    }

    #[test]
    fn fat_id_population_is_refused_before_exceeding_its_declaration() {
        let mut file = fixture();
        for index in 0..109 {
            put_u32(&mut file, 76 + index * 4, 11);
        }
        let error = with_context(&file, &DecodePolicy::service(), |ctx| {
            CompoundState::parse(ctx, &file)
        })
        .expect_err("second FAT id exceeds the declared count");
        assert!(matches!(error, CodecError::Malformed(detail)
            if detail == "CFB FAT ids exceed the declared count"));
        assert!(
            matches!(probe(&file), CompoundPrefixProbe::Malformed(detail)
            if detail == "CFB FAT ids exceed the declared count")
        );
    }

    #[test]
    fn root_class_is_read_from_the_root_directory_entry() {
        let mut file = fixture();
        let class = crate::compound::CompoundClassId::from_guid(
            0x23c5_2e80,
            0x4698,
            0x11ce,
            [0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e, 0x02],
        );
        file[512 + 80..512 + 96].copy_from_slice(&class.to_bytes());
        assert_eq!(
            &class.to_bytes()[..8],
            &[0x80, 0x2e, 0xc5, 0x23, 0x98, 0x46, 0xce, 0x11]
        );
        let CompoundPrefixProbe::DirectoryEvidence { root_class, .. } = probe(&file) else {
            panic!("usable prefix")
        };
        assert_eq!(root_class, class);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&file, &arena, &DecodePolicy::default()).expect("root");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("snapshot");
        assert_eq!(snapshot.root_class(), class);
    }

    #[test]
    fn prefix_probe_reaches_directory_names_without_scanning_bytes() {
        let file = fixture();
        let mut paths = written_paths(&probe(&file));
        paths.sort_unstable();
        assert_eq!(paths, ["Small", "Store", "Store/Large"]);
        assert_eq!(probe(b"not cfb"), CompoundPrefixProbe::NotCompound);
        assert_eq!(probe(&file[..400]), CompoundPrefixProbe::Incomplete);
    }

    #[test]
    fn prefix_probe_follows_available_difat_sectors() {
        let mut file = fixture();
        file.resize(file.len() + SECTOR_SIZE, 0xff);
        put_u32(&mut file, 68, 12);
        put_u32(&mut file, 72, 1);
        put_u32(sector_mut(&mut file, 11), 12 * 4, DIFAT_SECTOR);
        put_u32(sector_mut(&mut file, 12), SECTOR_SIZE - 4, END_OF_CHAIN);
        assert!(matches!(
            probe(&file),
            CompoundPrefixProbe::DirectoryEvidence { .. }
        ));
        assert_eq!(
            probe(&file[..SECTOR_SIZE * 13]),
            CompoundPrefixProbe::Incomplete
        );
    }

    #[test]
    fn prefix_probe_uses_available_leading_fat_coverage() {
        let mut prefix = fixture();
        put_u32(&mut prefix, 44, 2);
        put_u32(&mut prefix, 80, 1_000);
        assert!(matches!(
            probe(&prefix),
            CompoundPrefixProbe::DirectoryEvidence { .. }
        ));
    }

    #[test]
    fn difat_free_terminator_is_admitted_only_at_the_exact_declared_count() {
        // 110 FAT sectors: 109 in the header DIFAT and one in DIFAT sector 121,
        // whose next link is FREESECT rather than ENDOFCHAIN.
        let mut file = fixture();
        file.resize(SECTOR_SIZE * 124, 0xff);
        put_u32(&mut file, 44, 110);
        put_u32(&mut file, 68, 121);
        put_u32(&mut file, 72, 1);
        for index in 1..109 {
            put_u32(
                &mut file,
                76 + index * 4,
                11 + u32::try_from(index).expect("FAT id"),
            );
        }
        for id in 12..=120 {
            put_u32(sector_mut(&mut file, 11), id * 4, FAT_SECTOR);
        }
        put_u32(sector_mut(&mut file, 11), 121 * 4, DIFAT_SECTOR);
        put_u32(sector_mut(&mut file, 121), 0, 120);
        let deviations = |file: &[u8]| {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(file, &arena, &policy)
                .expect("synthetic CFB fits the decode policy");
            CompoundSnapshot::new(&ctx, root)
                .map(|snapshot| snapshot.deviations().collect::<Vec<_>>())
                .is_ok_and(|found| found == [CompoundDeviation::DifatChainEndsWithFreeSector])
        };
        assert!(deviations(&file));
        assert!(matches!(
            probe(&file),
            CompoundPrefixProbe::DirectoryEvidence { .. }
        ));
        let mut canonical = file.clone();
        put_u32(
            sector_mut(&mut canonical, 121),
            SECTOR_SIZE - 4,
            END_OF_CHAIN,
        );
        assert!(snapshot_parses(&canonical) && !deviations(&canonical));
        // A second, empty DIFAT sector exceeds the count the FAT requires.
        put_u32(&mut file, 72, 2);
        put_u32(sector_mut(&mut file, 121), SECTOR_SIZE - 4, 122);
        put_u32(sector_mut(&mut file, 11), 122 * 4, DIFAT_SECTOR);
        assert!(!snapshot_parses(&file));
        assert!(matches!(probe(&file), CompoundPrefixProbe::Malformed(_)));
    }

    /// Each stream's path and, where it opens, its bytes.
    type OpenedStreams = Vec<(String, Option<Vec<u8>>)>;

    /// The streams `file` holds and the deviations its snapshot reports.
    fn opened_streams(file: &[u8]) -> (OpenedStreams, Vec<CompoundDeviation>) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("the snapshot builds");
        assert!(snapshot.require_canonical().is_err());
        let streams = snapshot
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                CompoundEntry::Stream(stream) => Some((
                    stream.path().to_owned(),
                    snapshot
                        .open(&ctx, stream)
                        .ok()
                        .map(|view| view.window().to_vec()),
                )),
                CompoundEntry::Storage(_) => None,
            })
            .collect();
        let deviations = snapshot.deviations().collect();
        (streams, deviations)
    }

    fn broken(deviations: &[CompoundDeviation]) -> usize {
        deviations
            .iter()
            .filter(|deviation| matches!(deviation, CompoundDeviation::StreamChainBroken(_)))
            .count()
    }

    #[test]
    fn a_cyclic_stream_chain_costs_that_stream_only() {
        let mut file = fixture();
        put_u32(sector_mut(&mut file, 11), 2 * 4, 2);
        let (streams, deviations) = opened_streams(&file);
        assert_eq!(
            streams,
            [
                ("Small".to_owned(), Some(b"small".to_vec())),
                ("Store/Large".to_owned(), None),
            ]
        );
        assert_eq!(broken(&deviations), 1);
        assert_eq!(
            deviations[0]
                .stream()
                .map(super::CompoundStreamId::directory_id),
            Some(3)
        );
    }

    /// `fixture()` with the storage `Store` turned into the regular stream
    /// `Store` of `size` bytes from sector `start`, and `Large` moved beside
    /// it under the root.
    fn fixture_with_second_regular_stream(start: u32, size: u64) -> Vec<u8> {
        let mut file = fixture();
        let directory = sector_mut(&mut file, 0);
        directory_entry(directory, 1, "Small", 2, 3, 2, NO_STREAM, 0, 5);
        directory_entry(
            directory, 2, "Store", 2, NO_STREAM, NO_STREAM, NO_STREAM, start, size,
        );
        directory_entry(
            directory, 3, "Large", 2, NO_STREAM, NO_STREAM, NO_STREAM, 2, 4096,
        );
        file
    }

    #[test]
    fn two_streams_that_share_sectors_are_given_up_and_a_disjoint_stream_opens() {
        let (streams, deviations) = opened_streams(&fixture_with_second_regular_stream(2, 4096));
        assert_eq!(
            streams,
            [
                ("Small".to_owned(), Some(b"small".to_vec())),
                ("Large".to_owned(), None),
                ("Store".to_owned(), None),
            ]
        );
        assert_eq!(broken(&deviations), 2);
    }

    #[test]
    fn a_stream_that_opens_does_not_hold_a_sector_a_broken_chain_reached() {
        // `Store` starts inside `Large`'s chain and needs eight sectors, but
        // the chain ends after five.
        let file = fixture_with_second_regular_stream(5, 4096);
        let (streams, deviations) = opened_streams(&file);
        assert_eq!(
            streams,
            [
                ("Small".to_owned(), Some(b"small".to_vec())),
                ("Large".to_owned(), None),
                ("Store".to_owned(), None),
            ]
        );
        assert_eq!(broken(&deviations), 2);
    }

    #[test]
    fn a_broken_stream_opens_the_sectors_its_chain_located() {
        let mut file = fixture();
        put_u32(sector_mut(&mut file, 11), 3 * 4, 2);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("the snapshot builds");
        let large = snapshot
            .stream("Store/Large")
            .expect("the stream is listed");
        assert!(snapshot.open(&ctx, large).is_err());
        let located = snapshot
            .open_located(&ctx, large)
            .expect("the located sectors open")
            .expect("the chain located two sectors");
        assert_eq!(located.window(), vec![0x5a; 2 * SECTOR_SIZE]);
        let small = snapshot.stream("Small").expect("the stream is listed");
        assert!(snapshot
            .open_located(&ctx, small)
            .expect("a stream that opens")
            .is_none());
    }

    #[test]
    fn an_unterminated_stream_chain_reads_the_sectors_its_size_requires() {
        let mut regular = fixture();
        put_u32(sector_mut(&mut regular, 11), 9 * 4, 0xdead_beef);
        let mut mini = fixture();
        put_u32(sector_mut(&mut mini, 10), 0, 0x0bad_f00d);
        for file in [regular, mini] {
            let (streams, deviations) = opened_streams(&file);
            assert_eq!(
                streams,
                [
                    ("Small".to_owned(), Some(b"small".to_vec())),
                    ("Store/Large".to_owned(), Some(vec![0x5a; 4096])),
                ]
            );
            assert_eq!(deviations.len(), 1);
            assert!(matches!(
                deviations[0],
                CompoundDeviation::StreamChainUnterminated(_)
            ));
        }
    }

    #[test]
    fn accepts_non_semantic_directory_color_variants() {
        let mut file = fixture();
        let directory = sector_mut(&mut file, 0);
        directory[67] = 0;
        directory[2 * 128 + 67] = 1;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root)
            .expect("root color and black-height metadata do not govern traversal");
        assert!(snapshot.stream("Store/Large").is_some());
    }

    #[test]
    fn parses_v4_header_directory_and_full_stream_size() {
        let file = fixture_v4();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic CFB v4 parses");
        assert_eq!(snapshot.major_version(), 4);
        assert_eq!(snapshot.sector_size(), 4096);
        assert_eq!(
            snapshot
                .open(&ctx, snapshot.stream("Wide").expect("stream exists"))
                .expect("stream opens")
                .window(),
            vec![0x6d; 4096]
        );

        let mut directory = vec![0_u8; 4096];
        initialize_empty_directory_entries(&mut directory);
        directory_entry(
            &mut directory,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            END_OF_CHAIN,
            0x1_0000_0001,
        );
        assert_eq!(
            with_context(&directory, &DecodePolicy::service(), |ctx| parse_directory(
                ctx,
                &directory,
                CompoundVersion::V4
            ))
            .expect("v4 directory parses")[0]
                .live()
                .expect("live root")
                .size,
            0x1_0000_0001
        );
        assert_eq!(
            with_context(&directory, &DecodePolicy::service(), |ctx| parse_directory(
                ctx,
                &directory,
                CompoundVersion::V3
            ))
            .expect("v3 directory parses")[0]
                .live()
                .expect("live root")
                .size,
            1
        );
    }

    #[test]
    fn v4_requires_zero_header_padding() {
        let mut file = fixture_v4();
        file[512] = 1;
        assert!(matches!(probe(&file), CompoundPrefixProbe::Malformed(_)));
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        assert!(CompoundSnapshot::new(&ctx, root).is_err());
    }

    #[test]
    fn prefix_probe_requires_the_same_header_invariants_as_full_parse() {
        for (offset, value) in [(32, 5_u16), (56, 512_u16)] {
            let mut file = fixture();
            if offset == 32 {
                put_u16(&mut file, offset, value);
            } else {
                put_u32(&mut file, offset, u32::from(value));
            }
            assert!(matches!(probe(&file), CompoundPrefixProbe::Malformed(_)));
        }

        let mut file = fixture();
        file[34] = 1;
        assert!(matches!(probe(&file), CompoundPrefixProbe::Malformed(_)));
    }

    #[test]
    fn transaction_signature_is_not_a_structural_rejection() {
        let mut file = fixture();
        put_u32(&mut file, 52, 17);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        CompoundSnapshot::new(&ctx, root).expect("transaction signature is admitted");
    }

    #[test]
    fn rejects_allocated_sectors_without_an_owner() {
        let mut file = fixture();
        file.resize(file.len() + SECTOR_SIZE, 0);
        put_u32(sector_mut(&mut file, 11), 12 * 4, END_OF_CHAIN);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        assert!(CompoundSnapshot::new(&ctx, root).is_err());
    }

    #[test]
    fn locates_the_v4_range_lock_sector_only_above_two_gibibytes() {
        assert_eq!(
            range_lock_sector(CompoundVersion::V4, RANGE_LOCK_END + 4096),
            Some(0x0007_fffe)
        );
        assert_eq!(range_lock_sector(CompoundVersion::V4, RANGE_LOCK_END), None);
        assert_eq!(
            range_lock_sector(CompoundVersion::V3, RANGE_LOCK_END + 512),
            None
        );
    }

    #[test]
    fn directory_keys_use_length_preserving_simple_uppercase_units() {
        assert_eq!(cfb_name_cmp("alpha", "ALPHA"), Ordering::Equal);
        assert_eq!(path_key("Store/alpha"), path_key("store/ALPHA"));
        assert_ne!(path_key("ß"), path_key("SS"));
        assert_eq!(cfb_upper_unit(0xd800), 0xd800);
    }

    #[test]
    fn directory_utf16_name_decodes_a_three_byte_utf8_character() {
        let mut directory = [0_u8; 128];
        directory_entry(
            &mut directory,
            0,
            "ࠀ",
            2,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            END_OF_CHAIN,
            0,
        );
        let result = with_context(&directory, &DecodePolicy::service(), |ctx| {
            parse_directory(ctx, &directory, CompoundVersion::V3)
        });
        assert_eq!(
            result.expect("directory parses")[0]
                .live()
                .expect("live root directory slot")
                .name
                .as_str(),
            "ࠀ"
        );
    }

    #[test]
    fn accepts_stale_unallocated_directory_fields() {
        let mut directory = vec![0_u8; 128];
        directory[68..80].fill(0xff);
        directory[8] = 1;
        let entries = with_context(&directory, &DecodePolicy::service(), |ctx| {
            parse_directory(ctx, &directory, CompoundVersion::V3)
        })
        .expect("unallocated slot is skipped");
        assert_eq!(entries.len(), 1);
        assert!(matches!(entries[0], DirectorySlot::Free));
    }

    #[test]
    fn empty_live_directory_names_are_refused_before_path_construction() {
        for kind in [1, 2] {
            let directory = nested_directory(("", kind), ("Child", 2));
            let error = with_context(&directory, &DecodePolicy::service(), |ctx| {
                parse_directory(ctx, &directory, CompoundVersion::V3)
            })
            .expect_err("empty live name has no path representation");
            assert!(matches!(error, CodecError::NotImplemented(message)
                if message == "CFB empty live directory names cannot be represented as paths"));
        }
        assert!(super::DirectoryName::new(String::new()).is_err());
        assert_eq!(
            super::DirectoryName::new(" ".into())
                .expect("a space is a valid live name")
                .as_str(),
            " "
        );
    }

    #[test]
    fn rejects_invalid_names_types_ordering_and_reachability() {
        let mut invalid_name = fixture();
        sector_mut(&mut invalid_name, 0)[128] = b'/';
        assert!(!snapshot_parses(&invalid_name));

        let mut invalid_utf16 = fixture();
        put_u16(sector_mut(&mut invalid_utf16, 0), 128, 0xd800);
        put_u16(sector_mut(&mut invalid_utf16, 0), 128 + 2, 0);
        put_u16(sector_mut(&mut invalid_utf16, 0), 128 + 64, 4);
        assert!(!snapshot_parses(&invalid_utf16));

        let mut invalid_type = fixture();
        sector_mut(&mut invalid_type, 0)[128 + 66] = 3;
        assert!(!snapshot_parses(&invalid_type));

        let mut duplicate_name = fixture();
        directory_entry(
            sector_mut(&mut duplicate_name, 0),
            2,
            "Small",
            1,
            NO_STREAM,
            NO_STREAM,
            3,
            0,
            0,
        );
        assert!(!snapshot_parses(&duplicate_name));

        let mut unreachable = fixture();
        put_u32(sector_mut(&mut unreachable, 0), 2 * 128 + 76, NO_STREAM);
        assert!(!snapshot_parses(&unreachable));
    }

    #[test]
    fn rejects_an_unowned_mini_allocation() {
        let mut unowned_mini = fixture();
        put_u32(sector_mut(&mut unowned_mini, 10), 4, END_OF_CHAIN);
        assert!(!snapshot_parses(&unowned_mini));
        let mut emptied = fixture();
        sector_mut(&mut emptied, 0)[128 + 120..128 + 128].fill(0);
        assert!(!snapshot_parses(&emptied));
    }

    #[test]
    fn an_empty_stream_reads_empty_whatever_its_start_sector() {
        let mut file = fixture();
        sector_mut(&mut file, 0)[128 + 120..128 + 128].fill(0);
        put_u32(sector_mut(&mut file, 10), 0, FREE_SECTOR);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("the snapshot builds");
        assert_eq!(snapshot.deviations().count(), 0);
        let stream = snapshot.stream("Small").expect("the empty stream exists");
        assert_eq!(stream.logical_size(), 0);
        assert!(snapshot
            .open(&ctx, stream)
            .expect("the empty stream opens")
            .window()
            .is_empty());
    }

    #[test]
    fn truncated_and_escaping_streams_cost_that_stream_only() {
        let mut truncated = fixture();
        sector_mut(&mut truncated, 0)[3 * 128 + 120..4 * 128]
            .copy_from_slice(&4608_u64.to_le_bytes());

        let mut beyond_root_size = fixture();
        sector_mut(&mut beyond_root_size, 0)[120..128].copy_from_slice(&5_u64.to_le_bytes());
        sector_mut(&mut beyond_root_size, 0)[128 + 120..128 + 128]
            .copy_from_slice(&64_u64.to_le_bytes());

        for (file, readable) in [(truncated, "Small"), (beyond_root_size, "Store/Large")] {
            let (streams, deviations) = opened_streams(&file);
            assert_eq!(broken(&deviations), 1);
            assert_eq!(
                streams
                    .iter()
                    .filter(|(_, bytes)| bytes.is_some())
                    .map(|(path, _)| path.as_str())
                    .collect::<Vec<_>>(),
                [readable]
            );
        }
    }

    #[test]
    fn v3_ignores_the_uninitialized_stream_size_high_word() {
        let mut file = fixture();
        put_u32(sector_mut(&mut file, 0), 128 + 124, 0xdead_beef);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&file, &arena, &policy)
            .expect("synthetic CFB fits the decode policy");
        let snapshot = CompoundSnapshot::new(&ctx, root).expect("v3 high word is ignored");
        assert_eq!(
            snapshot
                .stream("Small")
                .expect("stream exists")
                .logical_size(),
            5
        );
    }

    /// A 16 MiB v4 file with four FAT sectors and a directory at the end.
    fn large_regular_fixture() -> Vec<u8> {
        const WIDTH: usize = 4096;
        const SECTORS: usize = 4096;
        const FAT_COUNT: usize = 4;
        const DIRECTORY: usize = SECTORS - 1;
        let mut file = vec![0_u8; (SECTORS + 1) * WIDTH];
        file[..8].copy_from_slice(&MAGIC);
        put_u16(&mut file, 24, 0x003e);
        put_u16(&mut file, 26, 4);
        put_u16(&mut file, 28, 0xfffe);
        put_u16(&mut file, 30, 12);
        put_u16(&mut file, 32, 6);
        put_u32(&mut file, 40, 1);
        put_u32(&mut file, 44, u32::try_from(FAT_COUNT).expect("FAT count"));
        put_u32(
            &mut file,
            48,
            u32::try_from(DIRECTORY).expect("directory sector"),
        );
        put_u32(&mut file, 56, 4096);
        put_u32(&mut file, 60, END_OF_CHAIN);
        put_u32(&mut file, 68, END_OF_CHAIN);
        for index in 0..109 {
            put_u32(
                &mut file,
                76 + index * 4,
                if index < FAT_COUNT {
                    u32::try_from(index).expect("FAT id")
                } else {
                    FREE_SECTOR
                },
            );
        }
        for sector in 0..SECTORS {
            let marker = if sector < FAT_COUNT {
                FAT_SECTOR
            } else if sector >= DIRECTORY - 1 {
                END_OF_CHAIN
            } else {
                u32::try_from(sector + 1).expect("next sector")
            };
            put_u32(&mut file, WIDTH + sector * 4, marker);
        }
        let directory = sector_mut_with_size(&mut file, WIDTH, DIRECTORY);
        initialize_empty_directory_entries(directory);
        directory_entry(
            directory,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            1,
            END_OF_CHAIN,
            0,
        );
        directory_entry(
            directory,
            1,
            "Payload",
            2,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            u32::try_from(FAT_COUNT).expect("stream start"),
            u64::try_from((DIRECTORY - FAT_COUNT) * WIDTH).expect("stream size"),
        );
        file
    }

    fn fixture() -> Vec<u8> {
        let mut file = vec![0u8; SECTOR_SIZE * 13];
        file[..8].copy_from_slice(&MAGIC);
        put_u16(&mut file, 24, 0x003e);
        put_u16(&mut file, 26, 3);
        put_u16(&mut file, 28, 0xfffe);
        put_u16(&mut file, 30, 9);
        put_u16(&mut file, 32, 6);
        put_u32(&mut file, 44, 1);
        put_u32(&mut file, 48, 0);
        put_u32(&mut file, 56, 4096);
        put_u32(&mut file, 60, 10);
        put_u32(&mut file, 64, 1);
        put_u32(&mut file, 68, END_OF_CHAIN);
        for index in 0..109 {
            put_u32(&mut file, 76 + index * 4, FREE_SECTOR);
        }
        put_u32(&mut file, 76, 11);
        let directory = sector_mut(&mut file, 0);
        directory_entry(
            directory,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            1,
            1,
            512,
        );
        directory_entry(directory, 1, "Small", 2, NO_STREAM, 2, NO_STREAM, 0, 5);
        directory_entry(directory, 2, "Store", 1, NO_STREAM, NO_STREAM, 3, 0, 0);
        directory[2 * 128 + 67] = 0;
        directory_entry(
            directory, 3, "Large", 2, NO_STREAM, NO_STREAM, NO_STREAM, 2, 4096,
        );
        sector_mut(&mut file, 1)[..5].copy_from_slice(b"small");
        for id in 2..=9 {
            sector_mut(&mut file, id).fill(0x5a);
        }
        let mini_fat = sector_mut(&mut file, 10);
        mini_fat.fill(0xff);
        put_u32(mini_fat, 0, END_OF_CHAIN);
        let fat = sector_mut(&mut file, 11);
        fat.fill(0xff);
        put_u32(fat, 0, END_OF_CHAIN);
        put_u32(fat, 4, END_OF_CHAIN);
        for id in 2..9 {
            put_u32(
                fat,
                id * 4,
                u32::try_from(id + 1).expect("test FAT index fits u32"),
            );
        }
        put_u32(fat, 9 * 4, END_OF_CHAIN);
        put_u32(fat, 10 * 4, END_OF_CHAIN);
        put_u32(fat, 11 * 4, FAT_SECTOR);
        file
    }

    fn partial_regular_fixture() -> Vec<u8> {
        let mut file = fixture();
        file.resize(file.len() + SECTOR_SIZE, 0x5a);
        directory_entry(
            sector_mut(&mut file, 0),
            3,
            "Large",
            2,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            2,
            4110,
        );
        put_u32(sector_mut(&mut file, 11), 9 * 4, 12);
        put_u32(sector_mut(&mut file, 11), 12 * 4, END_OF_CHAIN);
        file.truncate(SECTOR_SIZE * 13 + 37);
        file
    }

    fn fixture_v4() -> Vec<u8> {
        const V4_SECTOR_SIZE: usize = 4096;
        let mut file = vec![0_u8; V4_SECTOR_SIZE * 4];
        file[..8].copy_from_slice(&MAGIC);
        put_u16(&mut file, 24, 0x003e);
        put_u16(&mut file, 26, 4);
        put_u16(&mut file, 28, 0xfffe);
        put_u16(&mut file, 30, 12);
        put_u16(&mut file, 32, 6);
        put_u32(&mut file, 40, 1);
        put_u32(&mut file, 44, 1);
        put_u32(&mut file, 48, 0);
        put_u32(&mut file, 56, 4096);
        put_u32(&mut file, 60, END_OF_CHAIN);
        put_u32(&mut file, 68, END_OF_CHAIN);
        for index in 0..109 {
            put_u32(&mut file, 76 + index * 4, FREE_SECTOR);
        }
        put_u32(&mut file, 76, 2);

        let directory = sector_mut_with_size(&mut file, V4_SECTOR_SIZE, 0);
        initialize_empty_directory_entries(directory);
        directory_entry(
            directory,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            1,
            END_OF_CHAIN,
            0,
        );
        directory_entry(
            directory, 1, "Wide", 2, NO_STREAM, NO_STREAM, NO_STREAM, 1, 4096,
        );
        sector_mut_with_size(&mut file, V4_SECTOR_SIZE, 1).fill(0x6d);
        let fat = sector_mut_with_size(&mut file, V4_SECTOR_SIZE, 2);
        fat.fill(0xff);
        put_u32(fat, 0, END_OF_CHAIN);
        put_u32(fat, 4, END_OF_CHAIN);
        put_u32(fat, 8, FAT_SECTOR);
        file
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "field-level synthetic CFB directory builder"
    )]
    fn directory_entry(
        directory: &mut [u8],
        index: usize,
        name: &str,
        object_type: u8,
        left: u32,
        right: u32,
        child: u32,
        start_sector: u32,
        size: u64,
    ) {
        let entry = &mut directory[index * 128..(index + 1) * 128];
        let encoded = name.encode_utf16().collect::<Vec<_>>();
        for (offset, unit) in encoded.iter().enumerate() {
            put_u16(entry, offset * 2, *unit);
        }
        put_u16(
            entry,
            64,
            u16::try_from((encoded.len() + 1) * 2).expect("test name length fits u16"),
        );
        entry[66] = object_type;
        entry[67] = 1;
        put_u32(entry, 68, left);
        put_u32(entry, 72, right);
        put_u32(entry, 76, child);
        put_u32(entry, 116, start_sector);
        entry[120..128].copy_from_slice(&size.to_le_bytes());
    }

    fn sector_mut(file: &mut [u8], id: usize) -> &mut [u8] {
        sector_mut_with_size(file, SECTOR_SIZE, id)
    }

    fn sector_mut_with_size(file: &mut [u8], sector_size: usize, id: usize) -> &mut [u8] {
        let start = sector_size * (id + 1);
        &mut file[start..start + sector_size]
    }

    fn initialize_empty_directory_entries(directory: &mut [u8]) {
        for entry in directory.chunks_exact_mut(128) {
            entry.fill(0);
            entry[68..80].fill(0xff);
        }
    }

    fn snapshot_parses(file: &[u8]) -> bool {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let Ok((ctx, root)) = DecodeContext::from_root_bytes(file, &arena, &policy) else {
            return false;
        };
        CompoundSnapshot::new(&ctx, root).is_ok()
    }
}
