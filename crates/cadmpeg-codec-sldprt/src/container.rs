// SPDX-License-Identifier: Apache-2.0
//! Outer `.sldprt` container scanning and inspection.
//!
//! Files start with an 8-byte `file_id` and big-endian version header. A shared
//! marker introduces raw-DEFLATE blocks, cache cells, and tail-directory
//! entries. [`scan`] classifies marker occurrences with structure-specific
//! invariants, validates block CRC-32 values, inflates payloads, decodes stored
//! section names, and extracts embedded Parasolid streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::ascii_case::contains_ascii_case_insensitive;
use crate::parasolid::WRAPPED_PAYLOAD_MAGIC;
use crate::sole::sole;
use cadmpeg_core::container::{CompressionMethod, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::error::readable;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_container::compound::{
    CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry,
    MAGIC as COMPOUND_FILE_MAGIC,
};
use cadmpeg_container::compression::{explode_dcl_owned, inflate_deflate_owned};
use cadmpeg_core::bytes::contains;
use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, utf16le, utf16le_lossy, ArenaClass, DecodeContext, ExpandSpec,
    ForkOptions, View,
};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ContainerSummary;
use cadmpeg_parasolid::stream::DescriptionKind;

mod configuration_bindings;
pub(crate) mod native_layout;

use crate::layout::block_frame_header as block_hdr;
use crate::layout::cache_cell_header as cache_hdr;
use crate::layout::outer_header as outer_hdr;
use crate::layout::tail_directory_entry as dir_ent;
use crate::parasolid::ZlibFrame;

pub(crate) const MARKER: [u8; 6] = block_hdr::MARKER_VALUE;
/// The stated `version` of the native outer header (spec §1.1).
const NATIVE_VERSION: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PayloadFamily {
    Parasolid,
    PngPreview,
    BmpThumbnail,
    Ole2,
    Tessellation,
    SwObjects,
    Unqlite,
    Xml,
    Unknown,
}

impl PayloadFamily {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Parasolid => "parasolid",
            Self::PngPreview => "png-preview",
            Self::BmpThumbnail => "bmp-thumbnail",
            Self::Ole2 => "ole2",
            Self::Tessellation => "tessellation",
            Self::SwObjects => "sw-objects",
            Self::Unqlite => "unqlite",
            Self::Xml => "xml",
            Self::Unknown => "unknown",
        }
    }
}

pub(crate) fn payload_family(payload: &[u8]) -> PayloadFamily {
    if payload.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        PayloadFamily::PngPreview
    } else if is_bmp_thumbnail(payload) {
        PayloadFamily::BmpThumbnail
    } else if payload.starts_with(&COMPOUND_FILE_MAGIC) {
        PayloadFamily::Ole2
    } else if contains(payload, b"uoTempBodyTessData_c")
        || contains(payload, b"uoTempFaceTessData_c")
    {
        PayloadFamily::Tessellation
    } else if payload.starts_with(&[0xff, 0xff, 0x01, 0x00]) {
        PayloadFamily::SwObjects
    } else if payload.starts_with(b"unqlite") {
        PayloadFamily::Unqlite
    } else if payload.starts_with(b"<?xml")
        || payload.starts_with(&[0xff, 0xfe])
        || (payload.first() == Some(&0x86)
            && payload
                .get(..payload.len().min(64))
                .is_some_and(|head| contains(head, b"<")))
        || payload.starts_with(b"\x85<?xml")
    {
        PayloadFamily::Xml
    } else {
        PayloadFamily::Unknown
    }
}

fn is_bmp_thumbnail(payload: &[u8]) -> bool {
    let Some(header_size) = View::u32_le_at(payload, 4) else {
        return false;
    };
    let Some(bits_per_pixel) = View::u16_le_at(payload, 18) else {
        return false;
    };
    header_size == 40 && matches!(bits_per_pixel, 1 | 4 | 8 | 16 | 24 | 32)
}

fn nibble_swap_name(raw: &[u8]) -> Option<String> {
    if !raw
        .iter()
        .all(|byte| (0x20..0x7f).contains(&byte.rotate_left(4)))
    {
        return None;
    }
    String::from_utf8(raw.iter().map(|byte| byte.rotate_left(4)).collect()).ok()
}

#[derive(Debug, Clone)]
pub(crate) enum BlockName {
    Named(cadmpeg_ir::StreamName),
    Anonymous(cadmpeg_ir::StreamName),
}

impl BlockName {
    pub(crate) fn name(&self) -> Option<&str> {
        match self {
            Self::Named(name) => Some(name.as_str()),
            Self::Anonymous(_) => None,
        }
    }

    pub(crate) fn source_stream(&self) -> &cadmpeg_ir::StreamName {
        match self {
            Self::Named(name) | Self::Anonymous(name) => name,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Block {
    pub(crate) offset: usize,
    pub(crate) type_id: u32,
    pub(crate) comp_sz: u32,
    pub(crate) section: BlockName,
    pub(crate) family: PayloadFamily,
    pub(crate) payload: Vec<u8>,
    pub(crate) ps_streams: Vec<crate::parasolid::ExtractedStream>,
    /// The legacy zlib probe stopped at its work limit in this block.
    pub(crate) ps_probe_capped: bool,
}

impl Block {
    pub(crate) fn uncomp_sz(&self) -> usize {
        self.payload.len()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DirectoryEntry {
    pub(crate) offset: usize,
    pub(crate) type_id: u32,
    pub(crate) size: u32,
    pub(crate) name: String,
    /// Per-entry descriptor bytes at frame offset +26.
    pub(crate) descriptor: [u8; 14],
}

#[derive(Debug, Clone)]
pub(crate) struct CacheCell {
    pub(crate) offset: usize,
    pub(crate) logical_len: u32,
    pub(crate) physical_range: Option<Range<usize>>,
    pub(crate) name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CompoundStream {
    pub(crate) path: cadmpeg_ir::StreamName,
    pub(crate) directory_id: u32,
    pub(crate) start_sector: u32,
    pub(crate) payload: Vec<u8>,
    pub(crate) decoded_payload: Option<Vec<u8>>,
    pub(crate) ps_streams: Vec<crate::parasolid::ExtractedStream>,
    /// The legacy zlib probe stopped at its work limit in this stream.
    pub(crate) ps_probe_capped: bool,
    /// The u32 count before the implode member of a configuration body
    /// stream, where the member explodes to another length (spec §1).
    pub(crate) count_mismatch: Option<u32>,
}

pub(crate) struct ContainerScan<'a> {
    pub(crate) source_image: &'a [u8],
    /// Big-endian outer version word of a native envelope; a compound file
    /// has none.
    pub(crate) version: Option<u32>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) directory: Vec<DirectoryEntry>,
    pub(crate) cache_cells: Vec<CacheCell>,
    pub(crate) compound_streams: Vec<CompoundStream>,
    pub(crate) solidworks: SolidWorksEnvelopeScan,
    /// Parts the scan could not read (spec §3.3), in file order.
    pub(crate) given_up: Vec<GivenUpPart>,
    pub(crate) noncanonical: Vec<String>,
    /// The part has no partition stream, so each `Config-<N>-Body` stream
    /// is the site of configuration `N` (spec §3.3).
    pub(crate) configuration_bodies: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Section<'a> {
    Block(&'a Block),
    Compound(&'a CompoundStream),
}

impl<'a> Section<'a> {
    pub(crate) fn name(self) -> Option<&'a str> {
        match self {
            Self::Block(block) => block.section.name(),
            Self::Compound(stream) => Some(stream.path.as_str()),
        }
    }

    fn display_name(self) -> String {
        self.source_stream().as_str().to_owned()
    }

    pub(crate) fn source_stream(self) -> &'a cadmpeg_ir::StreamName {
        match self {
            Self::Block(block) => block.section.source_stream(),
            Self::Compound(stream) => &stream.path,
        }
    }

    pub(crate) fn give_up_digest_part(
        self,
        ctx: &DecodeContext<'_>,
        kind: &'static str,
        arena: ArenaClass,
        cause: Cause,
        error: CodecError,
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<(), CodecError> {
        give_up_stream_digest_part(
            ctx,
            DigestPart {
                stream: self.source_stream(),
                stored: self.stored_payload(),
                kind,
                arena,
            },
            cause,
            error,
            given_up,
        )
    }

    pub(crate) fn ordinal(self) -> usize {
        match self {
            Self::Block(block) => block.offset,
            Self::Compound(stream) => index_from_u32(stream.directory_id),
        }
    }

    pub(crate) fn native_id(self) -> cadmpeg_ir::ids::UnknownId {
        match self {
            Self::Block(block) => cadmpeg_ir::ids::UnknownId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "file", "block"),
                block.offset,
            ),
            Self::Compound(stream) => cadmpeg_ir::ids::UnknownId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "file", "compound-stream"),
                stream.directory_id,
            ),
        }
    }

    pub(crate) fn site_key(self) -> String {
        match self {
            Self::Block(block) => format!("block@{}", block.offset),
            Self::Compound(stream) => format!("compound@{}", stream.directory_id),
        }
    }

    pub(crate) fn stored_payload(self) -> &'a [u8] {
        match self {
            Self::Block(block) => &block.payload,
            Self::Compound(stream) => &stream.payload,
        }
    }

    pub(crate) fn payload(self) -> &'a [u8] {
        match self {
            Self::Block(block) => &block.payload,
            Self::Compound(stream) => stream.decoded_payload.as_deref().unwrap_or(&stream.payload),
        }
    }

    pub(crate) fn xml_payload(self) -> Option<&'a [u8]> {
        if let Self::Compound(stream) = self {
            if stream
                .path
                .as_str()
                .rsplit_once("__")
                .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("ZLB"))
                && stream.decoded_payload.is_none()
            {
                return None;
            }
        }
        Some(self.payload())
    }

    pub(crate) fn holds_generated_summary(self) -> bool {
        self.source_stream()
            .as_str()
            .strip_prefix("Contents/Keywords")
            .is_some_and(|rest| {
                rest.is_empty()
                    || rest.strip_prefix('-').is_some_and(|index| {
                        !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                    })
            })
    }

    pub(crate) fn ps_streams(self) -> &'a [crate::parasolid::ExtractedStream] {
        match self {
            Self::Block(block) => &block.ps_streams,
            Self::Compound(stream) => &stream.ps_streams,
        }
    }

    pub(crate) fn ps_probe_capped(self) -> bool {
        match self {
            Self::Block(block) => block.ps_probe_capped,
            Self::Compound(stream) => stream.ps_probe_capped,
        }
    }
}

impl ContainerScan<'_> {
    pub(crate) fn sections(&self) -> impl Iterator<Item = Section<'_>> {
        self.blocks
            .iter()
            .map(Section::Block)
            .chain(self.compound_streams.iter().map(Section::Compound))
    }

    /// Whether `name` names a configuration body stream that is the site of
    /// its configuration (spec §3.3).
    pub(crate) fn is_configuration_body(&self, name: &str) -> bool {
        self.configuration_bodies && is_configuration_body_section(name)
    }
}

pub(crate) fn compound_paths_are_sldprt(
    visit: impl FnOnce(&mut dyn FnMut(&str) -> bool) -> bool,
) -> bool {
    let mut header = false;
    let mut resolved_features = false;
    let mut model_version = false;
    let mut drawing_marker = false;
    let information = visit(&mut |path| {
        let (parent, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", path));
        if name.eq_ignore_ascii_case("ISolidWorksInformation") {
            return true;
        }
        drawing_marker |= is_drawing_compound_path(path);
        header |= parent.is_empty() && name.eq_ignore_ascii_case("Header2");
        resolved_features |= parent.eq_ignore_ascii_case("Contents")
            && name.len() > RESOLVED_FEATURES_SUFFIX.len()
            && name
                .len()
                .checked_sub(RESOLVED_FEATURES_SUFFIX.len())
                .and_then(|start| name.get(start..))
                .is_some_and(|tail| tail.eq_ignore_ascii_case(RESOLVED_FEATURES_SUFFIX));
        model_version |= storage_version(path).is_some();
        false
    });
    information || drawing_marker || (header && (resolved_features || model_version))
}

const RESOLVED_FEATURES_SUFFIX: &str = "-ResolvedFeatures";

pub(crate) fn looks_like_sldprt(
    ctx: &DecodeContext<'_>,
    prefix: &[u8],
) -> Result<bool, CodecError> {
    const HEADER_PREFIX_LEN: usize = outer_hdr::LEN + MARKER.len();
    if prefix.starts_with(&COMPOUND_FILE_MAGIC) {
        let probe = CompoundPrefixProbe::inspect(ctx, View::over_retained(prefix))?;
        return Ok(probe
            .paths()
            .is_some_and(|paths| compound_paths_are_sldprt(|test| paths.any(test))));
    }
    if prefix.len() < HEADER_PREFIX_LEN {
        return Ok(false);
    }
    let mut header = View::over_retained(prefix);
    let version = header
        .req_take(outer_hdr::VERSION)
        .and_then(|_| header.req_u32_be())
        .ok();
    if version != Some(NATIVE_VERSION) {
        return Ok(false);
    }
    Ok(prefix
        .get(outer_hdr::LEN..)
        .is_some_and(|tail| tail.windows(MARKER.len()).any(|w| w == MARKER)))
}

fn completed_scan<'a>(
    ctx: &DecodeContext<'_>,
    source_image: &'a [u8],
    version: Option<u32>,
    native: NativeMarkers,
    compound: CompoundStreams,
) -> Result<ContainerScan<'a>, CodecError> {
    let NativeMarkers {
        blocks,
        directory,
        cache_cells,
        given_up,
        noncanonical,
    } = native;
    let CompoundStreams {
        streams: compound_streams,
        given_up: compound_given_up,
        noncanonical: compound_noncanonical,
        configuration_bodies,
    } = compound;
    let mut scan = ContainerScan {
        source_image,
        version,
        blocks,
        directory,
        cache_cells,
        compound_streams,
        solidworks: SolidWorksEnvelopeScan::default(),
        given_up: given_up.into_iter().chain(compound_given_up).collect(),
        noncanonical: noncanonical
            .into_iter()
            .chain(compound_noncanonical)
            .collect(),
        configuration_bodies,
    };
    let solidworks = scan_solidworks_envelopes(
        scan.sections()
            .filter(|section| !section.holds_generated_summary())
            .filter_map(|section| {
                section
                    .xml_payload()
                    .map(|payload| (section.name(), payload))
            }),
        ctx,
        "SLDPRT envelope XML tree",
    )?;
    scan.solidworks = solidworks;
    Ok(scan)
}

#[derive(Default)]
struct NativeMarkers {
    blocks: Vec<Block>,
    directory: Vec<DirectoryEntry>,
    cache_cells: Vec<CacheCell>,
    given_up: Vec<GivenUpPart>,
    noncanonical: Vec<String>,
}

pub(crate) const COMPOUND_STREAM_PART: &str = "compound-stream";
pub(crate) const NATIVE_BLOCK_PART: &str = "native-block";
pub(crate) const NATIVE_DIRECTORY_PART: &str = "native-directory";
pub(crate) const PARASOLID_STREAMS_PART: &str = "parasolid-streams";
/// The part one ZLB-wrapped zlib member of an owner is: inflated to its
/// declared size.
pub(crate) const WRAPPED_MEMBER_PART: &str = "wrapped-member";

const SECTION_HOLDS: [ArenaClass; 2] = [ArenaClass::Model, ArenaClass::Design];

enum ForkedBlock {
    Ready(RawBlock),
    Mismatched(Vec<u8>),
    Skip,
}

struct InflatedBlock {
    offset: usize,
    frame: BlockFrame,
    payload_end: usize,
    section: Option<String>,
    payload: Vec<u8>,
}

enum InflatedOutcome {
    Valid(InflatedBlock),
    Mismatched(Vec<u8>),
    Unread,
}

impl InflatedBlock {
    fn from_bytes(
        bytes: &[u8],
        offset: usize,
        frame: BlockFrame,
        payload_start: usize,
        payload_end: usize,
        payload: Vec<u8>,
    ) -> Self {
        let preamble = offset
            .checked_add(block_hdr::LEN)
            .and_then(|start| bytes.get(start..payload_start))
            .unwrap_or(&[]);
        Self {
            offset,
            frame,
            payload_end,
            section: nibble_swap_name(preamble),
            payload,
        }
    }

    fn admit(
        self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<RawBlock, CodecError> {
        let mut part = Part::at(
            "sldprt",
            PARASOLID_STREAMS_PART,
            u64_from_index(self.offset),
            bytes.get(self.offset..self.payload_end).unwrap_or_default(),
            SECTION_HOLDS,
        )
        .digest_only();
        if let Some(name) = &self.section {
            part = part.named(name.as_str());
        }
        let stream = self
            .section
            .as_ref()
            .and_then(|name| cadmpeg_ir::StreamName::try_from(name.clone()).ok())
            .unwrap_or_else(|| cadmpeg_ir::stream_name!("block@").with_suffix(self.offset));
        let extracted = extract_streams_for_owner(
            ctx,
            &self.payload,
            &stream,
            self.section.as_deref(),
            part,
            given_up,
        )?;
        Ok(self.into_raw_block(extracted))
    }

    fn into_raw_block(self, extracted: crate::parasolid::ExtractedStreams) -> RawBlock {
        let family = if extracted.streams.is_empty() {
            payload_family(&self.payload)
        } else {
            PayloadFamily::Parasolid
        };
        RawBlock {
            offset: self.offset,
            type_id: self.frame.type_id,
            comp_sz: self.frame.comp_sz,
            preamble_len: index_from_u32(self.frame.pre_sz),
            section: self.section,
            family,
            payload: self.payload,
            ps_streams: extracted.streams,
            ps_probe_capped: extracted.probe_capped,
        }
    }
}

/// The most bytes that the blocks inflating at one time expand to.
const INFLIGHT_BLOCK_BYTES: u64 = 128 * 1024 * 1024;

/// What a local frame holds.
enum LocalFrame {
    Valid(RawBlock),
    /// A payload of the declared size that does not have the declared CRC-32.
    Mismatched(Vec<u8>),
    Unread,
}

fn inflate_native_block_payload(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    off: usize,
) -> Result<InflatedOutcome, CodecError> {
    let bytes = root.window();
    let Some((frame, payload_start, payload_end)) = read_block_frame(bytes, off) else {
        return Ok(InflatedOutcome::Unread);
    };
    if u64::from(frame.uncomp_sz) > ctx.per_expand_allowance() {
        return Ok(InflatedOutcome::Unread);
    }
    let Some(abs_start) = root.start().checked_add(payload_start) else {
        return Ok(InflatedOutcome::Unread);
    };
    let Some(abs_end) = root.start().checked_add(payload_end) else {
        return Ok(InflatedOutcome::Unread);
    };
    let Some(payload_view) = root.child(abs_start, abs_end) else {
        return Ok(InflatedOutcome::Unread);
    };
    let Some(inflated) = readable(inflate_deflate_owned(
        ctx,
        payload_view,
        ExpandSpec::Exact(u64::from(frame.uncomp_sz)),
    ))?
    else {
        return Ok(InflatedOutcome::Unread);
    };
    if inflated.len() != index_from_u32(frame.uncomp_sz) {
        return Ok(InflatedOutcome::Unread);
    }
    if crc32fast::hash(&inflated) != frame.crc {
        return Ok(InflatedOutcome::Mismatched(inflated));
    }
    Ok(InflatedOutcome::Valid(InflatedBlock::from_bytes(
        bytes,
        off,
        frame,
        payload_start,
        payload_end,
        inflated,
    )))
}

fn try_block_fork(ctx: &DecodeContext<'_>, root: View<'_>, off: usize) -> Option<ForkedBlock> {
    let block = match inflate_native_block_payload(ctx, root, off) {
        Ok(InflatedOutcome::Valid(block)) => block,
        Ok(InflatedOutcome::Mismatched(payload)) => return Some(ForkedBlock::Mismatched(payload)),
        Ok(InflatedOutcome::Unread) => return Some(ForkedBlock::Skip),
        Err(CodecError::ResourceLimit(_)) => return None,
        Err(_) => return Some(ForkedBlock::Skip),
    };
    let extracted = ctx
        .run_part(|| {
            crate::parasolid::extract_streams_in_section(
                &block.payload,
                block.section.as_deref(),
                ctx,
            )
        })
        .ok()?
        .ok()?;
    if !extracted.unread.is_empty() {
        return None;
    }
    Some(ForkedBlock::Ready(block.into_raw_block(extracted)))
}

fn record_unadmitted_frame(
    bytes: &[u8],
    off: usize,
    per_expand: u64,
    unreadable: &mut Vec<native_layout::UnreadableFrame>,
    oversized: &mut Vec<native_layout::OversizedFrame>,
) {
    let Some((frame, _, end)) = read_block_frame(bytes, off).filter(|(_, start, _)| {
        off.checked_add(block_hdr::LEN)
            .and_then(|begin| bytes.get(begin..*start))
            .and_then(nibble_swap_name)
            .is_some()
    }) else {
        return;
    };
    let declared = u64::from(frame.uncomp_sz);
    if declared <= per_expand {
        unreadable.push((off, end));
    } else {
        oversized.push((off, end, declared));
    }
}

fn walk_native_markers_with_workers(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    max_workers: usize,
) -> Result<NativeMarkers, CodecError> {
    let bytes = root.window();
    let per_expand = ctx.per_expand_allowance();
    let mut blocks = Vec::new();
    let mut directory = Vec::new();
    let mut cache_cells = Vec::new();
    let mut given_up = Vec::new();
    let mut unreadable_frames = Vec::new();
    let mut oversized_frames = Vec::new();
    // The payloads that differ from their checksum, and the frame of each part in `given_up`.
    let mut mismatched = BTreeMap::new();
    let mut given_up_in = Vec::new();
    let offsets: Vec<usize> = match bytes.get(outer_hdr::LEN..) {
        Some(tail) => memchr::memmem::find_iter(tail, &MARKER)
            .filter_map(|rel| outer_hdr::LEN.checked_add(rel))
            .collect(),
        None => Vec::new(),
    };
    let mut cands = Vec::new();
    let mut cand_end = outer_hdr::LEN;
    for (off_idx, &off) in offsets.iter().enumerate() {
        if off < cand_end {
            continue;
        }
        if let Some((frame, _, payload_end)) = read_block_frame(bytes, off) {
            if u64::from(frame.uncomp_sz) <= per_expand {
                cands.push((off_idx, off));
                cand_end = payload_end;
            }
        }
    }
    let workers = max_workers.min(cands.len());
    let mut forks = (workers > 1 && cands.len() >= 4).then(|| {
        ctx.fork_each_with(
            ForkOptions {
                workers,
                max_inflight_weight: Some(INFLIGHT_BLOCK_BYTES),
            },
            &cands,
            |&(_, off)| {
                read_block_frame(bytes, off).map_or(0, |(frame, ..)| u64::from(frame.uncomp_sz))
            },
            |fork_ctx, &(_, off)| {
                fork_ctx
                    .run_part(|| Ok(try_block_fork(fork_ctx, root, off)))
                    .ok()?
                    .ok()?
            },
        )
        .into_iter()
    });
    let mut cands = cands.iter().peekable();
    let mut cursor = outer_hdr::LEN;
    for (off_idx, &off) in offsets.iter().enumerate() {
        let candidate = cands.next_if(|&&(ci, _)| ci == off_idx).is_some();
        let fork = forks
            .as_mut()
            .filter(|_| candidate)
            .and_then(Iterator::next);
        if off < cursor {
            continue;
        }
        let fork = fork.filter(|fork| ctx.commit_fork(fork));
        if candidate && fork.is_none() {
            forks = None;
        }
        let block = match fork {
            Some(fork) => match fork.value {
                ForkedBlock::Ready(block) => LocalFrame::Valid(block),
                ForkedBlock::Mismatched(payload) => LocalFrame::Mismatched(payload),
                ForkedBlock::Skip => LocalFrame::Unread,
            },
            None => match ctx.run_part(|| try_block(ctx, root, off, &mut given_up))? {
                Ok(block) => block,
                Err(error) => {
                    let Some((_, _, end)) = read_block_frame(bytes, off) else {
                        return Err(error);
                    };
                    let cause = Cause::Unreadable.of(&error);
                    let part = native_block_part(bytes, off, end);
                    given_up.push(ctx.give_up_part(part, cause, error)?);
                    while given_up_in.len() < given_up.len() {
                        given_up_in.push(off);
                    }
                    cursor = end;
                    continue;
                }
            },
        };
        while given_up_in.len() < given_up.len() {
            given_up_in.push(off);
        }
        match block {
            LocalFrame::Valid(block) => {
                cursor = block
                    .offset
                    .checked_add(block_hdr::LEN)
                    .and_then(|pos| pos.checked_add(block.preamble_len))
                    .and_then(|pos| pos.checked_add(index_from_u32(block.comp_sz)))
                    .ok_or_else(|| CodecError::malformed("native block cursor overflow"))?;
                blocks.push(block.into_block());
                continue;
            }
            LocalFrame::Mismatched(payload) => {
                mismatched.insert(off, payload);
            }
            LocalFrame::Unread => {}
        }
        if let Some(cell) = try_cache_cell(bytes, off) {
            cache_cells.push(cell);
        } else if let Some(entry) = try_directory_entry(bytes, off) {
            directory.push(entry);
        } else {
            record_unadmitted_frame(
                bytes,
                off,
                per_expand,
                &mut unreadable_frames,
                &mut oversized_frames,
            );
        }
        cursor = off
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("native marker cursor overflow"))?;
    }
    let tail = native_layout::envelope(bytes, &blocks, &unreadable_frames, &oversized_frames);
    let mut noncanonical = Vec::new();
    if let Ok(Some(envelope)) = &tail {
        let mut walk = Walk {
            blocks: &mut blocks,
            unreadable: &mut unreadable_frames,
            cells: &mut cache_cells,
            given_up: &mut given_up,
            given_up_in,
        };
        noncanonical.extend(walk.read_without_checksums(ctx, bytes, envelope, mismatched)?);
    }
    let tail_start = native_layout::validate(
        ctx,
        bytes,
        per_expand,
        tail,
        &mut native_layout::LayoutState {
            blocks: &mut blocks,
            unreadable: &mut unreadable_frames,
            cells: &mut cache_cells,
            directory: &mut directory,
            given_up: &mut given_up,
        },
    )?;
    let mut given_up_end = 0;
    for (offset, end) in unreadable_frames {
        if offset >= tail_start || offset < given_up_end {
            continue;
        }
        given_up_end = end;
        given_up.push(ctx.give_up_part(
            native_block_part(bytes, offset, end),
            Cause::Unreadable,
            CodecError::malformed(
                "declared native local member failed DEFLATE, size or CRC validation",
            ),
        )?);
    }
    ctx.charge_entities(u64_from_index(blocks.len()), "admit SLDPRT block")?;
    ctx.charge_entities(u64_from_index(cache_cells.len()), "admit SLDPRT cache cell")?;
    ctx.charge_entities(
        u64_from_index(directory.len()),
        "admit SLDPRT directory entry",
    )?;
    Ok(NativeMarkers {
        blocks,
        directory,
        cache_cells,
        given_up,
        noncanonical,
    })
}

/// What the walk over the markers of a native file found.
struct Walk<'a> {
    blocks: &'a mut Vec<Block>,
    unreadable: &'a mut Vec<native_layout::UnreadableFrame>,
    cells: &'a mut Vec<CacheCell>,
    given_up: &'a mut Vec<GivenUpPart>,
    /// The frame that each part in `given_up` belongs to.
    given_up_in: Vec<usize>,
}

impl Walk<'_> {
    /// Reads the members of a directory whose writer does not store payload checksums (spec
    /// §1.1): no member that holds bytes matches its `crc32` field, and at least two of them
    /// inflate to their declared size. `mismatched` has the payloads that differ from their
    /// checksum. Gives the message of the loss, or `None` where the rule does not hold.
    fn read_without_checksums(
        &mut self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        envelope: &native_layout::Envelope,
        mut mismatched: BTreeMap<usize, Vec<u8>>,
    ) -> Result<Option<String>, CodecError> {
        let members = &envelope.members;
        mismatched.retain(|offset, _| members.contains(offset));
        let holds_bytes = mismatched.values().filter(|payload| !payload.is_empty());
        let valid = |block: &Block| members.contains(&block.offset) && !block.payload.is_empty();
        if envelope.is_oversized() || holds_bytes.count() < 2 || self.blocks.iter().any(valid) {
            return Ok(None);
        }
        let mut ends = BTreeMap::new();
        let mut read = Vec::new();
        let mut unread = Vec::new();
        for (offset, payload) in mismatched {
            let Some((frame, payload_start, end)) = read_block_frame(bytes, offset) else {
                continue;
            };
            ends.insert(offset, end);
            let mut parts = Vec::new();
            let block = ctx.run_part(|| {
                InflatedBlock::from_bytes(bytes, offset, frame, payload_start, end, payload)
                    .admit(ctx, bytes, &mut parts)
            })?;
            match block {
                Ok(block) => {
                    read.push(block.into_block());
                    unread.append(&mut parts);
                }
                Err(error) => {
                    let part = native_block_part(bytes, offset, end);
                    let cause = Cause::Unreadable.of(&error);
                    unread.push(ctx.give_up_part(part, cause, error)?);
                }
            }
        }
        // Marker-shaped bytes in a payload are payload bytes.
        let in_payload = |at: usize| {
            let before = ends.range(..at).next_back();
            before.is_some_and(|(_, end)| at < *end)
        };
        self.blocks.retain(|block| !in_payload(block.offset));
        self.blocks.append(&mut read);
        self.blocks.sort_by_key(|block| block.offset);
        self.unreadable
            .retain(|(offset, _)| !ends.contains_key(offset) && !in_payload(*offset));
        self.cells.retain(|cell| !in_payload(cell.offset));
        let mut frames = self.given_up_in.iter();
        self.given_up
            .retain(|_| frames.next().is_none_or(|frame| !in_payload(*frame)));
        self.given_up.append(&mut unread);
        Ok(Some(format!(
            "native ZIP directory of {} members: no member that holds bytes matches its crc32 \
             field; each member that inflates to its declared size is read without the checksum",
            members.len()
        )))
    }
}

fn native_block_part(bytes: &[u8], offset: usize, end: usize) -> Part<'_> {
    let part = Part::at(
        "sldprt",
        NATIVE_BLOCK_PART,
        u64_from_index(offset),
        bytes.get(offset..end).unwrap_or_default(),
        SECTION_HOLDS,
    )
    .digest_only();
    match read_block_frame(bytes, offset).and_then(|(_, start, _)| {
        offset
            .checked_add(block_hdr::LEN)
            .and_then(|begin| bytes.get(begin..start))
            .and_then(nibble_swap_name)
    }) {
        Some(name) => part.named(name),
        None => part,
    }
}

/// The Parasolid streams `payload`, the content of the stream `stream`,
/// holds for its owner `section`. Where they cannot be extracted, `part`, the
/// source bytes that hold them, is given up and the owner holds none. Each
/// wrapped member that does not inflate is given up as its own part.
fn extract_streams_for_owner(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    stream: &cadmpeg_ir::StreamName,
    section: Option<&str>,
    part: Part<'_>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<crate::parasolid::ExtractedStreams, CodecError> {
    match ctx.run_part(|| crate::parasolid::extract_streams_in_section(payload, section, ctx))? {
        Ok(streams) => {
            for span in &streams.unread {
                given_up.push(give_up_wrapped_member(ctx, payload, span, stream, section)?);
            }
            Ok(streams)
        }
        Err(error) => {
            let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
            given_up.push(ctx.give_up_part(part, cause, error)?);
            Ok(crate::parasolid::ExtractedStreams::of(Vec::new(), false))
        }
    }
}

/// The part given up for the wrapped frames at `span` of `payload`, which do
/// not read.
fn give_up_wrapped_member(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    span: &Range<usize>,
    stream: &cadmpeg_ir::StreamName,
    section: Option<&str>,
) -> Result<GivenUpPart, CodecError> {
    let mut member = Part::at(
        "sldprt",
        WRAPPED_MEMBER_PART,
        u64_from_index(span.start),
        payload.get(span.clone()).unwrap_or_default(),
        SECTION_HOLDS,
    )
    .in_stream(stream.clone())
    .digest_only();
    if let Some(section) = section {
        member = member.named(section);
    }
    ctx.give_up_part(
        member,
        Cause::Unreadable,
        CodecError::malformed(
            "the ZLB-wrapped frames from this offset do not read: a zlib member \
             does not inflate to its declared size or passes the frame ceiling, a \
             frame runs past its section, or bytes after the frames are neither a \
             frame nor zero padding",
        ),
    )
}

fn open_compound_stream_payload(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    entry: &CompoundStreamEntry,
    configuration_bodies: bool,
) -> Result<Result<(Vec<u8>, StreamPayload), CodecError>, CodecError> {
    ctx.run_part(|| {
        let view = snapshot.open(ctx, entry)?;
        ctx.retain_bytes(
            u64_from_index(view.window().len()),
            "retain SolidWorks CFB stream",
        )?;
        Ok((
            view.window().to_vec(),
            decode_stream_payload(ctx, entry.path(), view, configuration_bodies)?,
        ))
    })
}

struct SplitStream {
    bytes: Option<Vec<u8>>,
    count_mismatch: Option<u32>,
}

fn split_stream_payload(content: StreamPayload) -> Result<SplitStream, Range<usize>> {
    match content {
        StreamPayload::Stored => Ok(SplitStream {
            bytes: None,
            count_mismatch: None,
        }),
        StreamPayload::Decoded {
            bytes,
            count_mismatch,
        } => Ok(SplitStream {
            bytes: Some(bytes),
            count_mismatch,
        }),
        StreamPayload::Unreadable(span) => Err(span),
    }
}

fn compound_stream_record(
    path: cadmpeg_ir::StreamName,
    directory_id: u32,
    start_sector: u32,
    payload: Vec<u8>,
    decoded_payload: Option<Vec<u8>>,
    count_mismatch: Option<u32>,
    extracted: crate::parasolid::ExtractedStreams,
) -> CompoundStream {
    CompoundStream {
        path,
        directory_id,
        start_sector,
        payload,
        decoded_payload,
        ps_streams: extracted.streams,
        ps_probe_capped: extracted.probe_capped,
        count_mismatch,
    }
}

fn compound_stream(
    ctx: &DecodeContext<'_>,
    path: &str,
    directory_id: u32,
    start_sector: u32,
    bytes: Vec<u8>,
    content: StreamPayload,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<CompoundStream, CodecError> {
    let stream = compound_stream_name(path, directory_id);
    let SplitStream {
        bytes: decoded_bytes,
        count_mismatch,
    } = match split_stream_payload(content) {
        Ok(parts) => parts,
        Err(span) => {
            given_up.push(give_up_wrapped_member(
                ctx,
                &bytes,
                &span,
                &stream,
                Some(path),
            )?);
            return Ok(compound_stream_record(
                stream,
                directory_id,
                start_sector,
                bytes,
                None,
                None,
                crate::parasolid::ExtractedStreams::of(Vec::new(), false),
            ));
        }
    };
    let semantic_payload = decoded_bytes.as_deref().unwrap_or(&bytes);
    let part = Part::at("sldprt", PARASOLID_STREAMS_PART, 0, &bytes, SECTION_HOLDS)
        .named(path)
        .in_stream(stream.clone())
        .digest_only();
    let extracted =
        extract_streams_for_owner(ctx, semantic_payload, &stream, Some(path), part, given_up)?;
    Ok(compound_stream_record(
        stream,
        directory_id,
        start_sector,
        bytes,
        decoded_bytes,
        count_mismatch,
        extracted,
    ))
}

fn compound_stream_name(path: &str, directory_id: u32) -> cadmpeg_ir::StreamName {
    cadmpeg_ir::StreamName::try_from(path.to_owned())
        .unwrap_or_else(|_| cadmpeg_ir::stream_name!("compound@").with_suffix(directory_id))
}

pub(crate) fn scan<'a>(
    ctx: &DecodeContext<'_>,
    root: View<'a>,
) -> Result<ContainerScan<'a>, CodecError> {
    scan_with_workers(ctx, root, cadmpeg_core::parallelism())
}

pub(crate) fn scan_with_workers<'a>(
    ctx: &DecodeContext<'_>,
    root: View<'a>,
    max_workers: usize,
) -> Result<ContainerScan<'a>, CodecError> {
    if root.window().starts_with(&COMPOUND_FILE_MAGIC) {
        let compound = compound_streams_with_workers(ctx, root, max_workers)?;
        return completed_scan(ctx, root.window(), None, NativeMarkers::default(), compound);
    }
    let bytes = root.window();
    let mut envelope = root;
    let mut header = envelope
        .req_take_child(outer_hdr::LEN)
        .map_err(|error| error.during("read SLDPRT native outer header"))?;
    // discarded-value: the file ID precedes the required version field
    let _ = header.req_take(outer_hdr::VERSION)?;
    let version = header.req_u32_be()?;
    let native = walk_native_markers_with_workers(ctx, root, max_workers)?;
    completed_scan(
        ctx,
        bytes,
        Some(version),
        native,
        CompoundStreams::default(),
    )
}

#[derive(Default)]
struct CompoundStreams {
    streams: Vec<CompoundStream>,
    given_up: Vec<GivenUpPart>,
    noncanonical: Vec<String>,
    configuration_bodies: bool,
}

fn compound_streams_with_workers(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    max_workers: usize,
) -> Result<CompoundStreams, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    let mut compound = CompoundStreams {
        noncanonical: snapshot.deviation_notes(|_| true).collect(),
        ..CompoundStreams::default()
    };
    let stream_entries: Vec<_> = snapshot
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            CompoundEntry::Stream(entry) => Some(entry),
            CompoundEntry::Storage(_) => None,
        })
        .collect();
    compound.configuration_bodies = !stream_entries
        .iter()
        .any(|entry| is_partition_section(entry.path()));
    let configuration_bodies = compound.configuration_bodies;
    let workers = max_workers.min(stream_entries.len());
    let start_serial = if workers > 1 && stream_entries.len() >= 4 {
        let forked = ctx.fork_prefix(workers, &stream_entries, |fork_ctx, &entry| {
            let (payload, content) =
                open_compound_stream_payload(fork_ctx, &snapshot, entry, configuration_bodies)
                    .ok()?
                    .ok()?;
            let SplitStream {
                bytes: decoded_bytes,
                count_mismatch,
            } = split_stream_payload(content).ok()?;
            let path = entry.path();
            let directory_id = entry.id().directory_id();
            let semantic_payload = decoded_bytes.as_deref().unwrap_or(&payload);
            let extracted = fork_ctx
                .run_part(|| {
                    crate::parasolid::extract_streams_in_section(
                        semantic_payload,
                        Some(path),
                        fork_ctx,
                    )
                })
                .ok()?
                .ok()?;
            if !extracted.unread.is_empty() {
                return None;
            }
            Some(compound_stream_record(
                compound_stream_name(path, directory_id),
                directory_id,
                entry.start_sector(),
                payload,
                decoded_bytes,
                count_mismatch,
                extracted,
            ))
        });
        let count = forked.len();
        compound.streams.extend(forked);
        count
    } else {
        0
    };
    for &entry in stream_entries.get(start_serial..).unwrap_or_default() {
        let opened = open_compound_stream_payload(ctx, &snapshot, entry, configuration_bodies)?;
        let path = entry.path();
        let directory_id = entry.id().directory_id();
        let (payload, content) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                let located = match snapshot.open_located(ctx, entry) {
                    Ok(Some(located)) => Some(located),
                    Ok(None) | Err(_) => snapshot.open(ctx, entry).ok(),
                };
                let bytes = located.as_ref().map_or(&[][..], |view| view.window());
                let declared = entry.logical_size();
                let mut part = Part::at("sldprt", COMPOUND_STREAM_PART, 0, bytes, SECTION_HOLDS)
                    .named(path)
                    .in_stream(compound_stream_name(path, directory_id))
                    .digest_only();
                if u64_from_index(bytes.len()) != declared {
                    part = part.costing(format!(
                        "the stream declares {declared} bytes; its length counts the {} bytes \
                         its sector chain located",
                        bytes.len()
                    ));
                }
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                compound
                    .given_up
                    .push(ctx.give_up_part(part, cause, error)?);
                continue;
            }
        };
        let stream = compound_stream(
            ctx,
            path,
            directory_id,
            entry.start_sector(),
            payload,
            content,
            &mut compound.given_up,
        )?;
        compound.streams.push(stream);
    }
    Ok(compound)
}

/// The offset of the implode member after the u32 LE count in a counted
/// configuration body stream (spec §1, CM-20).
const COUNTED_MEMBER_OFFSET: usize = 4;

/// What a compound stream holds (spec §1, §3.3).
enum StreamPayload {
    /// The stored bytes are the semantic bytes, or the wrapper is empty.
    Stored,
    /// The bytes of a `__ZLB` wrapper or of the implode member of a
    /// configuration body stream. `count_mismatch` is the count of a counted
    /// body stream whose member explodes to another length.
    Decoded {
        bytes: Vec<u8>,
        count_mismatch: Option<u32>,
    },
    /// A `__ZLB` wrapper with a frame that does not read, from its magic to
    /// the end of that frame. No frame of it is read.
    Unreadable(Range<usize>),
}

/// The semantic bytes of a compound stream that stores them compressed: a
/// `__ZLB` wrapper, or the implode member of a configuration body stream
/// (spec §1, §3.3).
fn decode_stream_payload(
    ctx: &DecodeContext<'_>,
    path: &str,
    source: View<'_>,
    configuration_bodies: bool,
) -> Result<StreamPayload, CodecError> {
    if configuration_bodies && is_configuration_body_section(path) {
        let (bytes, count_mismatch) = decode_imploded_payload(ctx, source)?;
        return Ok(StreamPayload::Decoded {
            bytes,
            count_mismatch,
        });
    }
    decode_wrapped_payload(ctx, source)
}

/// The exploded transmit of a configuration body stream (spec §1): the
/// member after the u32 LE count where it explodes, with the count when it
/// names another length, else the member at +0.
fn decode_imploded_payload(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
) -> Result<(Vec<u8>, Option<u32>), CodecError> {
    let mut counted_error = None;
    let counted = View::u32_le_at(source.window(), 0).zip(
        source
            .start()
            .checked_add(COUNTED_MEMBER_OFFSET)
            .and_then(|start| source.child(start, source.end())),
    );
    if let Some((count, member)) = counted {
        match explode_dcl_owned(ctx, member) {
            Ok(exploded) => {
                let mismatch =
                    (u64_from_index(exploded.len()) != u64::from(count)).then_some(count);
                return Ok((exploded, mismatch));
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => counted_error = Some(error),
        }
    }
    match explode_dcl_owned(ctx, source) {
        Ok(exploded) => Ok((exploded, None)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => match counted_error {
            Some(counted) => Err(CodecError::malformed(format_args!(
                "neither the member at +{COUNTED_MEMBER_OFFSET} ({counted}) nor the member at +0 \
                 ({error}) explodes"
            ))),
            None => Err(error),
        },
    }
}

/// The inflated bytes of a `__ZLB` wrapper (spec §1): its frames joined in
/// file order. A wrapper with a frame that does not read is unreadable as a
/// whole, so that a stream never counts as read with its end missing.
fn decode_wrapped_payload(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
) -> Result<StreamPayload, CodecError> {
    let payload = source.window();
    if !payload.starts_with(&WRAPPED_PAYLOAD_MAGIC) {
        return Ok(StreamPayload::Stored);
    }
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut frame_at = WRAPPED_PAYLOAD_MAGIC.len();
    while frame_at < payload.len() {
        let Some(frame) = ZlibFrame::at(payload, frame_at) else {
            if payload
                .get(frame_at..)
                .is_some_and(|rest| !rest.iter().all(|&byte| byte == 0))
                || (frames.is_empty() && frame_at < payload.len())
            {
                return Ok(StreamPayload::Unreadable(0..payload.len()));
            }
            break;
        };
        if frame.is_empty() {
            if payload
                .get(frame.end()..)
                .is_some_and(|rest| !rest.iter().all(|&byte| byte == 0))
            {
                return Ok(StreamPayload::Unreadable(0..payload.len()));
            }
            break;
        }
        let Some(decoded) = frame.expand(ctx, payload)? else {
            return Ok(StreamPayload::Unreadable(0..frame.end().min(payload.len())));
        };
        frames.push(decoded);
        frame_at = frame.end();
    }
    let bytes = if frames.len() > 1 {
        ctx.concat_retained(&frames, "retain joined ZLB frames")?
    } else {
        match frames.pop() {
            Some(only) => only,
            None => return Ok(StreamPayload::Stored),
        }
    };
    Ok(StreamPayload::Decoded {
        bytes,
        count_mismatch: None,
    })
}

struct RawBlock {
    offset: usize,
    type_id: u32,
    comp_sz: u32,
    preamble_len: usize,
    section: Option<String>,
    family: PayloadFamily,
    payload: Vec<u8>,
    ps_streams: Vec<crate::parasolid::ExtractedStream>,
    ps_probe_capped: bool,
}

impl RawBlock {
    fn into_block(self) -> Block {
        let section = match self.section {
            Some(name) => match cadmpeg_ir::StreamName::try_from(name) {
                Ok(name) => BlockName::Named(name),
                Err(_) => BlockName::Anonymous(
                    cadmpeg_ir::stream_name!("block@").with_suffix(self.offset),
                ),
            },
            None => {
                BlockName::Anonymous(cadmpeg_ir::stream_name!("block@").with_suffix(self.offset))
            }
        };
        Block {
            offset: self.offset,
            type_id: self.type_id,
            comp_sz: self.comp_sz,
            section,
            family: self.family,
            payload: self.payload,
            ps_streams: self.ps_streams,
            ps_probe_capped: self.ps_probe_capped,
        }
    }
}

#[derive(Clone, Copy)]
struct BlockFrame {
    type_id: u32,
    crc: u32,
    comp_sz: u32,
    uncomp_sz: u32,
    pre_sz: u32,
}

fn read_block_frame(bytes: &[u8], off: usize) -> Option<(BlockFrame, usize, usize)> {
    let type_id = View::u32_le_at(bytes, off.checked_add(block_hdr::TYPE_ID)?)?;
    let crc = View::u32_le_at(bytes, off.checked_add(block_hdr::CRC32)?)?;
    let comp_sz = View::u32_le_at(bytes, off.checked_add(block_hdr::COMP_SZ)?)?;
    let uncomp_sz = View::u32_le_at(bytes, off.checked_add(block_hdr::UNCOMP_SZ)?)?;
    let pre_sz = View::u32_le_at(bytes, off.checked_add(block_hdr::PRE_SZ)?)?;

    let comp = index_from_u32(comp_sz);
    let pre = index_from_u32(pre_sz);
    if comp == 0 {
        return None;
    }
    let payload_start = off.checked_add(block_hdr::LEN)?.checked_add(pre)?;
    let payload_end = payload_start.checked_add(comp)?;
    // discarded-value: the payload range is proven to lie in the block; ? states the refusal and the slice has no reader
    let _ = bytes.get(payload_start..payload_end)?;
    Some((
        BlockFrame {
            type_id,
            crc,
            comp_sz,
            uncomp_sz,
            pre_sz,
        },
        payload_start,
        payload_end,
    ))
}

fn try_block(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    off: usize,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<LocalFrame, CodecError> {
    let block = match inflate_native_block_payload(ctx, root, off)? {
        InflatedOutcome::Valid(block) => block,
        InflatedOutcome::Mismatched(payload) => return Ok(LocalFrame::Mismatched(payload)),
        InflatedOutcome::Unread => return Ok(LocalFrame::Unread),
    };
    block
        .admit(ctx, root.window(), given_up)
        .map(LocalFrame::Valid)
}

fn try_cache_cell(bytes: &[u8], off: usize) -> Option<CacheCell> {
    let (two_l, half_l, l, name_len) = (|| {
        Some((
            View::u32_le_at(bytes, off.checked_add(cache_hdr::TWO_L)?)?,
            View::u32_le_at(bytes, off.checked_add(cache_hdr::HALF_L)?)?,
            View::u32_le_at(bytes, off.checked_add(cache_hdr::L)?)?,
            View::u32_le_at(bytes, off.checked_add(cache_hdr::NAME_LEN)?)?,
        ))
    })()?;

    if l == 0 || l.checked_mul(2) != Some(two_l) || l.checked_div(2) != Some(half_l) {
        return None;
    }
    if name_len == 0 || name_len >= 500 {
        return None;
    }
    let name_start = off.checked_add(cache_hdr::LEN)?;
    let name_end = name_start.checked_add(index_from_u32(name_len))?;
    let raw = bytes.get(name_start..name_end)?;
    let name = nibble_swap_name(raw)?;
    Some(CacheCell {
        offset: off,
        logical_len: l,
        physical_range: None,
        name,
    })
}

fn try_directory_entry(bytes: &[u8], off: usize) -> Option<DirectoryEntry> {
    let (type_id, zero_a, size, zero_b, name_len) = (|| {
        Some((
            View::u32_le_at(bytes, off.checked_add(dir_ent::TYPE_ID)?)?,
            View::u32_le_at(bytes, off.checked_add(dir_ent::ZERO_AT_10)?)?,
            View::u32_le_at(bytes, off.checked_add(dir_ent::SIZE)?)?,
            View::u32_le_at(bytes, off.checked_add(dir_ent::ZERO_AT_18)?)?,
            View::u32_le_at(bytes, off.checked_add(dir_ent::NAME_LEN)?)?,
        ))
    })()?;
    if zero_a != 0 || zero_b != 0 {
        return None;
    }
    if name_len == 0 || name_len >= 500 {
        return None;
    }
    let name_start = off.checked_add(dir_ent::LEN)?;
    let name_end = name_start.checked_add(index_from_u32(name_len))?;
    let raw = bytes.get(name_start..name_end)?;
    let descriptor = bytes
        .get(off.checked_add(dir_ent::DESCRIPTOR)?..name_start)
        .and_then(|value| value.try_into().ok())?;
    bytes.get(name_end..name_end.checked_add(6)?)?;
    let name = nibble_swap_name(raw)?;
    Some(DirectoryEntry {
        offset: off,
        type_id,
        size,
        name,
        descriptor,
    })
}

pub(crate) fn summarize(scan: &ContainerScan, dialects: DialectLayers) -> ContainerSummary {
    let mut entries = Vec::new();

    for b in &scan.blocks {
        let mut attributes = BTreeMap::new();
        attributes.insert("offset".to_owned(), b.offset.to_string());
        attributes.insert("type_id".to_owned(), format!("0x{:08x}", b.type_id));
        attributes.insert("family".to_owned(), b.family.label().to_owned());
        attributes.insert("sha256".to_owned(), sha256_hex(&b.payload));
        if let Some(stream) = b.ps_streams.first() {
            attributes.insert(
                "parasolid_schema".to_owned(),
                stream.header.schema.value().to_string(),
            );
            attributes.insert(
                "parasolid_description".to_owned(),
                stream.header.description.clone(),
            );
        }
        entries.push(ContainerEntry {
            name: b.section.source_stream().as_str().to_owned(),
            role: ContainerRole::Block,
            storage: EntryStorage::Compressed {
                method: CompressionMethod::Deflate,
                stored: Some(u64::from(b.comp_sz)),
                expanded: Some(u64_from_index(b.uncomp_sz())),
            },
            attributes,
        });
    }

    for d in &scan.directory {
        let mut attributes = BTreeMap::new();
        attributes.insert("offset".to_owned(), d.offset.to_string());
        attributes.insert("type_id".to_owned(), format!("0x{:08x}", d.type_id));
        entries.push(ContainerEntry {
            name: d.name.as_str().to_owned(),
            role: ContainerRole::DirectoryEntry,
            storage: EntryStorage::payload_only(VerbatimLabel::None, u64::from(d.size)),
            attributes,
        });
    }

    for c in &scan.cache_cells {
        let mut attributes = BTreeMap::new();
        attributes.insert("offset".to_owned(), c.offset.to_string());
        attributes.insert("logical_len".to_owned(), c.logical_len.to_string());
        entries.push(ContainerEntry {
            name: c.name.as_str().to_owned(),
            role: ContainerRole::CacheCell,
            storage: EntryStorage::payload_only(VerbatimLabel::None, u64::from(c.logical_len)),
            attributes,
        });
    }

    for stream in &scan.compound_streams {
        let mut attributes = BTreeMap::new();
        attributes.insert("start_sector".to_owned(), stream.start_sector.to_string());
        attributes.insert("sha256".to_owned(), sha256_hex(&stream.payload));
        attributes.insert(
            "family".to_owned(),
            payload_family(&stream.payload).label().to_owned(),
        );
        entries.push(ContainerEntry {
            name: stream.path.as_str().to_owned(),
            role: ContainerRole::CompoundStream,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64_from_index(stream.payload.len()),
            ),
            attributes,
        });
    }

    ContainerSummary::new(
        dialects,
        if scan.compound_streams.is_empty() {
            cadmpeg_ir::ContainerKind::SldprtBlocks
        } else {
            cadmpeg_ir::ContainerKind::CompoundFileBinary
        },
        entries,
        Vec::new(),
        notes(scan),
    )
}

const NO_ACTIVE_PARASOLID_NOTE: &str =
    "no unique active Parasolid partition located; available B-rep sites remain decodable";

const DWG_HEADER_SECTION: &str = "dwg/dwg_header";
const SHEET_NAMES_SECTION: &str = "sheetpreviews/sheetnames";
const DEFINITION_SECTION: &str = "contents/definition";
const DRAWING_CLASS_MARKER: &[u8] = b"\xff\xff\x01\x00\x0b\x00moDrawing_c";

pub(crate) fn normalized_section_name(name: &str) -> String {
    unwrapped_name(name).replace('\\', "/").to_ascii_lowercase()
}

pub(crate) fn is_drawing_compound_path(path: &str) -> bool {
    let normalized = normalized_section_name(path);
    normalized == DWG_HEADER_SECTION || normalized == SHEET_NAMES_SECTION
}

/// Returns `true` when `scan` holds a `SolidWorks` `.slddrw` drawing document.
pub(crate) fn is_drawing(scan: &ContainerScan<'_>) -> bool {
    scan.sections().any(|section| {
        let Some(name) = section.name() else {
            return false;
        };
        let normalized = normalized_section_name(name);
        if normalized == DWG_HEADER_SECTION || normalized == SHEET_NAMES_SECTION {
            return true;
        }
        normalized == DEFINITION_SECTION
            && cadmpeg_core::bytes::contains(section.payload(), DRAWING_CLASS_MARKER)
    })
}

pub(crate) fn notes(scan: &ContainerScan<'_>) -> Vec<String> {
    if is_drawing(scan) {
        let version = scan
            .version
            .map_or_else(|| "none".to_owned(), |word| format!("0x{word:08x}"));
        let sheet_count = scan
            .sections()
            .find(|section| {
                section
                    .name()
                    .is_some_and(|name| normalized_section_name(name) == SHEET_NAMES_SECTION)
            })
            .and_then(|section| View::u16_le_at(section.payload(), 0))
            .unwrap_or(0);
        return vec![
            format!(
                "outer version word: {version}; {} CRC-validated block(s), {} tail-directory \
                 entry/entries, {} cache-cell(s), {} compound stream(s)",
                scan.blocks.len(),
                scan.directory.len(),
                scan.cache_cells.len(),
                scan.compound_streams.len()
            ),
            format!("SolidWorks drawing document (.slddrw): {sheet_count} named sheet(s)"),
            "drawing sheets, sheet previews, document metadata, and external model references are \
             decoded; 2D view geometry and annotations remain untransferred"
                .to_owned(),
        ];
    }
    let mut notes = Vec::new();
    let given_up_streams = scan
        .given_up
        .iter()
        .filter(|part| part.kind() == COMPOUND_STREAM_PART)
        .count();
    let given_up_streams = if given_up_streams == 0 {
        String::new()
    } else {
        format!(" read and {given_up_streams} given up")
    };
    let version = scan
        .version
        .map_or_else(|| "none".to_owned(), |word| format!("0x{word:08x}"));
    notes.push(format!(
        "outer version word: {version}; {} CRC-validated block(s), {} tail-directory \
             entry/entries, {} cache-cell(s), {} compound stream(s){given_up_streams}",
        scan.blocks.len(),
        scan.directory.len(),
        scan.cache_cells.len(),
        scan.compound_streams.len()
    ));
    notes.push(match active_parasolid_summary(scan) {
        Some((name, size, schema)) => format!(
            "active Parasolid B-rep candidate: {} ({} bytes, schema {})",
            name,
            size,
            schema.schema.value()
        ),
        None => NO_ACTIVE_PARASOLID_NOTE.to_owned(),
    });
    notes.push(
        "Parasolid body streams supply the typed topology and analytic carriers used by decode"
            .to_owned(),
    );
    notes
}

pub(crate) fn active_parasolid_summary<'a>(
    scan: &'a ContainerScan<'_>,
) -> Option<(&'a str, usize, &'a crate::parasolid::StreamHeader)> {
    let selected = select_active_parasolid_site(scan)?;
    Some((
        selected.section.source_stream().as_str(),
        selected.payload.len(),
        selected.header,
    ))
}

pub(crate) fn has_parasolid_body_stream(scan: &ContainerScan) -> bool {
    scan.sections().any(|section| {
        section
            .ps_streams()
            .iter()
            .any(|stream| is_site_body_stream(scan, section, &stream.header))
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ActiveParasolidSite<'a> {
    pub(crate) section: Section<'a>,
    pub(crate) offset: usize,
    pub(crate) payload: &'a [u8],
    pub(crate) header: &'a crate::parasolid::StreamHeader,
}

impl<'a> ActiveParasolidSite<'a> {
    pub(crate) fn name(&self) -> String {
        self.section.display_name()
    }

    pub(crate) fn source_stream(&self) -> &cadmpeg_ir::StreamName {
        self.section.source_stream()
    }

    pub(crate) fn site_key(&self) -> String {
        self.section.site_key()
    }

    pub(crate) fn part_stream(&self) -> cadmpeg_ir::StreamName {
        self.source_stream()
            .clone()
            .with_suffix(format_args!("@{}", self.offset))
    }

    pub(crate) fn mesh_file(&self) -> Option<&'a [u8]> {
        crate::parasolid::following_mesh_file(self.section.ps_streams(), self.offset)
    }

    pub(crate) fn body_stream(&self) -> crate::brep::xt_host::BodyStream<'a> {
        crate::brep::xt_host::BodyStream::new(self.payload, self.header, self.part_stream())
            .with_mesh_file(self.mesh_file())
    }
}

/// Whether `name` names the partition of the bodies of one component after the
/// features of the assembly cut them (spec §11.12).
pub(crate) fn is_cut_component_section(name: &str) -> bool {
    name.replace('\\', "/")
        .to_ascii_lowercase()
        .rsplit('/')
        .next()
        .and_then(|leaf| leaf.split_once(COMPONENT_BODY_INFIX))
        .is_some_and(|(configuration, _)| configuration.starts_with("config-"))
}

pub(crate) fn is_stock_bodies_section(name: &str) -> bool {
    is_configuration_stream(name, "-stockbodies")
}

/// Whether `name` names the `Config-<N>-Body` stream that holds the bodies
/// of configuration `N` in a part with no partition stream (spec §3.3).
pub(crate) fn is_configuration_body_section(name: &str) -> bool {
    is_configuration_stream(name, "-body")
}

fn is_configuration_stream(name: &str, suffix: &str) -> bool {
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    name.strip_prefix("config-")
        .and_then(|name| name.strip_suffix(suffix))
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether `header` is a body stream of `section`: a partition or deltas
/// stream, or the transmit of a configuration body stream (spec §3.3).
pub(crate) fn is_site_body_stream(
    scan: &ContainerScan<'_>,
    section: Section<'_>,
    header: &crate::parasolid::StreamHeader,
) -> bool {
    crate::parasolid::is_body_stream(header)
        || (section
            .name()
            .is_some_and(|name| scan.is_configuration_body(name))
            && crate::parasolid::stream_kind(header) != DescriptionKind::Mesh)
}

pub(crate) fn select_active_parasolid_site<'a>(
    scan: &'a ContainerScan<'_>,
) -> Option<ActiveParasolidSite<'a>> {
    let active_configuration = active_configuration_index(scan);
    if active_configuration.is_none()
        && (has_manifest_configuration_rows(scan)
            || !unread_active_partition_sections(scan).is_empty())
    {
        return None;
    }
    let mut selected = None;
    for section in scan.sections() {
        let name = section.name().unwrap_or("");
        let section_is_admissible = is_admissible_body_section(name);
        let section_is_partition = is_partition_section(name) || scan.is_configuration_body(name);
        let sole_body_stream = section
            .ps_streams()
            .iter()
            .filter(|stream| is_site_body_stream(scan, section, &stream.header))
            .count()
            == 1;
        for stream in section.ps_streams() {
            if !is_site_body_stream(scan, section, &stream.header) {
                continue;
            }
            let kind = crate::parasolid::stream_kind(&stream.header);
            if !section_is_admissible
                || contains_ascii_case_insensitive(&stream.header.description, "ghost")
                || kind == DescriptionKind::Deltas
                || !(kind == DescriptionKind::Partition || sole_body_stream && section_is_partition)
                || active_configuration.is_some_and(|active| {
                    section.name().and_then(configuration_index) != Some(active)
                })
            {
                continue;
            }
            if selected.is_some() {
                return None;
            }
            selected = Some(ActiveParasolidSite {
                section,
                payload: &stream.payload,
                offset: stream.offset,
                header: &stream.header,
            });
        }
    }
    selected
}

fn is_admissible_body_section(name: &str) -> bool {
    is_admissible_body_section_for(name, false)
}

pub(crate) fn is_admissible_body_section_for(name: &str, allow_deltas: bool) -> bool {
    !contains_ascii_case_insensitive(name, "ghost")
        && (allow_deltas || !contains_ascii_case_insensitive(name, "deltas"))
        && !contains_ascii_case_insensitive(name, "resolvedfeatures")
        && !is_stock_bodies_section(name)
        && !is_cut_component_section(name)
        && virtual_component_key(name).is_none()
}

#[derive(Clone, Copy)]
pub(crate) struct DigestPart<'a> {
    pub(crate) stream: &'a cadmpeg_ir::StreamName,
    pub(crate) stored: &'a [u8],
    pub(crate) kind: &'static str,
    pub(crate) arena: ArenaClass,
}

pub(crate) fn give_up_stream_digest_part(
    ctx: &DecodeContext<'_>,
    meta: DigestPart<'_>,
    cause: Cause,
    error: CodecError,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let part = Part::at("sldprt", meta.kind, 0, meta.stored, [meta.arena])
        .named(meta.stream.as_str())
        .in_stream(meta.stream.clone())
        .digest_only();
    given_up.push(ctx.give_up_part(part, cause, error)?);
    Ok(())
}

pub(crate) fn is_partition_section(name: &str) -> bool {
    contains_ascii_case_insensitive(name, "partition") && is_admissible_body_section(name)
}

pub(crate) fn unread_active_partition_sections<'s>(scan: &'s ContainerScan<'_>) -> Vec<&'s str> {
    let manifest_read = has_manifest_configuration_rows(scan);
    scan.given_up
        .iter()
        .filter(|part| {
            matches!(
                part.kind(),
                COMPOUND_STREAM_PART
                    | NATIVE_BLOCK_PART
                    | PARASOLID_STREAMS_PART
                    | WRAPPED_MEMBER_PART
            )
        })
        .filter_map(GivenUpPart::name)
        .filter(|name| {
            is_partition_section(name)
                || scan.is_configuration_body(name)
                || (!manifest_read && is_features_manifest_name(Some(name)))
        })
        .collect()
}

pub(crate) fn configuration_index(section: &str) -> Option<usize> {
    let start = section
        .as_bytes()
        .windows(b"config-".len())
        .position(|window| window.eq_ignore_ascii_case(b"config-"))?
        .checked_add(b"config-".len())?;
    let digit_count = section
        .as_bytes()
        .get(start..)?
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let end = start.checked_add(digit_count)?;
    (digit_count > 0)
        .then(|| {
            section
                .get(start..end)
                .and_then(|digits| digits.parse().ok())
        })
        .flatten()
}

pub(crate) fn active_configuration_index(scan: &ContainerScan) -> Option<usize> {
    if has_manifest_configuration_rows(scan) {
        return scan
            .solidworks
            .manifest_active_configuration
            .unique_ref()
            .map(|(index, _)| index);
    }
    explicit_active_configuration_index(scan)
}

pub(crate) fn has_manifest_configuration_rows(scan: &ContainerScan) -> bool {
    scan.solidworks.configuration_bindings.has_manifest_rows()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManifestConfigurationIndex {
    Absent,
    Unresolved,
    Resolved(usize),
}

pub(crate) fn manifest_configuration_index(
    scan: &ContainerScan,
    name: &str,
) -> ManifestConfigurationIndex {
    scan.solidworks.configuration_bindings.index_for(name)
}

pub(crate) fn manifest_configuration_name<'a>(
    scan: &'a ContainerScan<'_>,
    index: usize,
) -> Option<&'a str> {
    if !has_manifest_configuration_rows(scan) {
        return None;
    }
    scan.solidworks.configuration_bindings.name_for(index)
}

/// The names of the configurations that a document states beside one of them.
#[derive(Debug, Default)]
pub(crate) struct OtherConfigurations<'a> {
    pub(crate) beside: Vec<&'a str>,
    /// The names without a known index, one of which can be the name of that
    /// one configuration.
    pub(crate) unresolved: Vec<&'a str>,
}

/// The names of the configurations that the document states beside the one with
/// `index`.
pub(crate) fn other_configuration_names<'a>(
    scan: &'a ContainerScan<'_>,
    index: usize,
) -> OtherConfigurations<'a> {
    scan.solidworks.configuration_bindings.names_beside(index)
}

#[cfg(test)]
fn manifest_active_configuration(scan: &ContainerScan<'_>) -> Option<(usize, Option<String>)> {
    scan.solidworks.manifest_active_configuration.unique()
}

fn is_features_manifest_name(name: Option<&str>) -> bool {
    name.and_then(|name| name.rsplit(['/', '\\']).next())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("Features") || name.eq_ignore_ascii_case("Features__ZLB")
        })
}

fn explicit_active_configuration_index(scan: &ContainerScan<'_>) -> Option<usize> {
    let active = active_configuration_name_ref(scan)?;
    sole(scan.solidworks.configuration_source_indices.get(active)?).copied()
}

pub(crate) fn active_configuration_name_ref<'a>(scan: &'a ContainerScan<'_>) -> Option<&'a str> {
    scan.solidworks
        .manifest_active_configuration
        .unique_ref()
        .and_then(|(_, name)| name)
        .or_else(|| {
            matches!(
                scan.solidworks.manifest_active_configuration,
                ManifestActiveConfiguration::Absent
            )
            .then(|| sole(&scan.solidworks.configuration_names))?
            .map(String::as_str)
        })
}

const EMBEDDED_PREFIX: &str = "ImportedComp/";
const EMBEDDED_EXTENSIONS: [&str; 2] = [".sldprt", ".sldasm"];

/// The name suffix of a compound stream in the nested payload wrapper (spec §1).
const WRAPPED_NAME_SUFFIX: &str = "__ZLB";

pub(crate) fn unwrapped_name(name: &str) -> &str {
    name.len()
        .checked_sub(WRAPPED_NAME_SUFFIX.len())
        .filter(|&at| {
            name.get(at..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(WRAPPED_NAME_SUFFIX))
        })
        .and_then(|at| name.get(..at))
        .unwrap_or(name)
}

/// Whether a section is a complete embedded document (`sldprt.md` §11.4).
pub(crate) fn is_embedded_document(name: &str) -> bool {
    let name = unwrapped_name(name).replace('\\', "/");
    let has_prefix = name
        .get(..EMBEDDED_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(EMBEDDED_PREFIX));
    let ends_with = |suffix: &str| {
        name.len()
            .checked_sub(suffix.len())
            .and_then(|start| name.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
    };
    has_prefix
        || EMBEDDED_EXTENSIONS
            .iter()
            .any(|extension| ends_with(extension))
}

/// Folder of the sections that hold virtual component documents (`sldprt.md`
/// §11.5).
const VIRTUAL_PREFIX: &str = "VirtualComp/";
const VIRTUAL_SUFFIX: &str = "-sldprt";

/// The key of a virtual component section, its name after `VirtualComp/` in
/// ASCII lower case, or `None` for another section (`sldprt.md` §11.5).
pub(crate) fn virtual_component_key(name: &str) -> Option<String> {
    let name = unwrapped_name(name).replace('\\', "/");
    let prefix = name.get(..VIRTUAL_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(VIRTUAL_PREFIX) {
        return None;
    }
    let key = name.get(VIRTUAL_PREFIX.len()..)?.to_ascii_lowercase();
    (key.len() > VIRTUAL_SUFFIX.len() && key.ends_with(VIRTUAL_SUFFIX)).then_some(key)
}

const COMPONENT_BODY_PREFIX: &str = "attachments/";
const COMPONENT_BODY_INFIX: &str = "_cabodypartition_";
const COMPONENT_BODY_STAMP_DIGITS: usize = 16;

/// What the name of a changed component body section states (`sldprt.md`
/// §11.12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ComponentBodyKey {
    pub(crate) configuration: usize,
    stamp: u64,
}

/// The key that `name`, a section name without its folder, states.
pub(crate) fn component_body_key(name: &str) -> Option<ComponentBodyKey> {
    let name = name.to_ascii_lowercase();
    let (configuration, stamp) = name
        .strip_prefix("config-")?
        .split_once(COMPONENT_BODY_INFIX)?;
    let hexadecimal = stamp.len() == COMPONENT_BODY_STAMP_DIGITS
        && stamp.bytes().all(|byte| byte.is_ascii_hexdigit());
    let decimal =
        !configuration.is_empty() && configuration.bytes().all(|byte| byte.is_ascii_digit());
    Some(ComponentBodyKey {
        configuration: decimal.then(|| configuration.parse().ok()).flatten()?,
        stamp: hexadecimal
            .then(|| u64::from_str_radix(stamp, 16).ok())
            .flatten()?,
    })
}

/// The key of a section that holds a component body that the assembly
/// changed, or `None` for another section (`sldprt.md` §11.12).
pub(crate) fn component_body_section(name: &str) -> Option<ComponentBodyKey> {
    let name = unwrapped_name(name).replace('\\', "/");
    let (folder, name) = name.split_at_checked(COMPONENT_BODY_PREFIX.len())?;
    folder
        .eq_ignore_ascii_case(COMPONENT_BODY_PREFIX)
        .then(|| component_body_key(name))
        .flatten()
}

const XML_LEAD_MARKERS: [u8; 2] = [0x85, 0x86];

pub(crate) struct DecodedXml<'a> {
    pub(crate) text: std::borrow::Cow<'a, str>,
    pub(crate) utf16_damaged: bool,
}

pub(crate) fn utf16_damage_note(section: &str) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::SldprtLossCode::ContainerXmlUtf16Damaged.note(format!(
        "{section}: UTF-16LE XML text had an odd trailing byte or unpaired surrogate; \
         replaced damaged units with U+FFFD and ignored any trailing byte."
    ))
}

pub(crate) fn decode_xml_text(
    bytes: &[u8],
    strip_lead: bool,
    admit_utf16: impl FnOnce(usize) -> Result<(), CodecError>,
) -> Result<DecodedXml<'_>, CodecError> {
    let bytes = if strip_lead {
        match bytes.split_first() {
            Some((lead, rest)) if XML_LEAD_MARKERS.contains(lead) => rest,
            _ => bytes,
        }
    } else {
        bytes
    };
    if let Some(body) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units = body
            .len()
            .checked_div(2)
            .ok_or_else(|| CodecError::malformed("invalid UTF-16 byte length divisor"))?;
        admit_utf16(units)?;
        let (text, utf16_damaged) = match utf16le(body) {
            Some(text) => (text, false),
            None => (utf16le_lossy(body), true),
        };
        return Ok(DecodedXml {
            text: std::borrow::Cow::Owned(text),
            utf16_damaged,
        });
    }
    std::str::from_utf8(bytes)
        .map(|text| DecodedXml {
            text: std::borrow::Cow::Borrowed(text),
            utf16_damaged: false,
        })
        .map_err(|_| CodecError::malformed("SolidWorks XML has no supported text encoding"))
}

pub(crate) fn xml_text_checked(bytes: &[u8]) -> Option<DecodedXml<'_>> {
    decode_xml_text(bytes, true, |_| Ok(())).ok()
}

pub(crate) fn xml_text(bytes: &[u8]) -> Option<String> {
    xml_text_checked(bytes).map(|decoded| decoded.text.into_owned())
}

/// `text` stored in the encoding of `original`, a section that
/// [`xml_text`] reads: its lead byte, then UTF-16LE after a byte-order mark
/// or UTF-8.
pub(crate) fn xml_bytes(original: &[u8], text: &str) -> Vec<u8> {
    let (mut output, body) = match original.split_first() {
        Some((lead, rest)) if XML_LEAD_MARKERS.contains(lead) => (vec![*lead], rest),
        _ => (Vec::new(), original),
    };
    if body.starts_with(&[0xff, 0xfe]) {
        output.extend_from_slice(&[0xff, 0xfe]);
        output.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    } else {
        output.extend_from_slice(text.as_bytes());
    }
    output
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SolidWorksEnvelope {
    pub(crate) sw_version: Option<String>,
    pub(crate) creation_time: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) model_name: Option<String>,
    pub(crate) configuration_name: Option<String>,
    pub(crate) configuration_attributes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SolidWorksEnvelopeScan {
    first: Option<SolidWorksEnvelope>,
    configuration_names: BTreeSet<String>,
    manifest_active_configuration: ManifestActiveConfiguration,
    configuration_source_indices: BTreeMap<String, Vec<usize>>,
    configuration_bindings: configuration_bindings::ConfigurationBindings,
    pub(crate) utf16_damaged: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum ManifestActiveConfiguration {
    #[default]
    Absent,
    Unique(usize, Option<String>),
    Ambiguous,
}

impl ManifestActiveConfiguration {
    #[cfg(test)]
    fn unique(&self) -> Option<(usize, Option<String>)> {
        self.unique_ref()
            .map(|(index, name)| (index, name.map(str::to_owned)))
    }

    fn unique_ref(&self) -> Option<(usize, Option<&str>)> {
        match self {
            Self::Unique(index, name) => Some((*index, name.as_deref())),
            Self::Absent | Self::Ambiguous => None,
        }
    }
}

fn scan_solidworks_envelopes<'a>(
    sections: impl IntoIterator<Item = (Option<&'a str>, &'a [u8])>,
    ctx: &DecodeContext<'_>,
    operation: &'static str,
) -> Result<SolidWorksEnvelopeScan, CodecError> {
    let mut scan = SolidWorksEnvelopeScan::default();
    for (section, payload) in sections {
        let Some(decoded) = xml_text_checked(payload) else {
            continue;
        };
        if decoded.utf16_damaged {
            scan.utf16_damaged
                .push(section.unwrap_or("SolidWorks XML envelope").to_owned());
        }
        let Some(document) = readable(ctx.parse_xml(decoded.text.as_ref(), operation))? else {
            continue;
        };
        let root = document.root_element();
        if is_features_manifest_name(section) && root.tag_name().name() == "swSolidWorks" {
            scan.configuration_bindings.record_features(document.tree());
        }
        if root.tag_name().name().contains("Keywords") {
            scan.configuration_bindings.record_keywords(document.tree());
            for configuration in document
                .descendants()
                .filter(|node| node.is_element() && node.tag_name().name() == "Configuration")
            {
                let Some(name) = configuration.attribute("Name") else {
                    continue;
                };
                let Some(index) = configuration
                    .attribute("SourceIndex")
                    .filter(|value| {
                        !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
                    })
                    .and_then(|value| value.parse::<usize>().ok())
                else {
                    continue;
                };
                if let Some(indices) = scan.configuration_source_indices.get_mut(name) {
                    indices.push(index);
                } else {
                    scan.configuration_source_indices
                        .insert(name.to_owned(), vec![index]);
                }
            }
        }
        if root.tag_name().name() != "swSolidWorks" {
            continue;
        }
        for name in root
            .descendants()
            .filter(|node| node.has_tag_name("swModel"))
            .filter_map(|node| node.attribute("swConfigurationName"))
        {
            if !scan.configuration_names.contains(name) {
                scan.configuration_names.insert(name.to_owned());
            }
        }
        if scan.first.is_some() {
            continue;
        }
        let model = root.descendants().find(|node| node.has_tag_name("swModel"));
        let mut source_attributes = BTreeMap::new();
        for configuration in root
            .descendants()
            .filter(|node| node.has_tag_name("swConfiguration"))
        {
            let Some(slot) = configuration.attribute("swID") else {
                continue;
            };
            if !slot.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            for (source, target) in [
                ("swConfigurationNeedsUpdate", "needs_update"),
                ("swMostRecentConfiguration", "most_recent"),
                ("swConfigurationFlags", "flags"),
                ("swConfigurationAlternateName", "alternate_name"),
            ] {
                if let Some(value) = configuration.attribute(source) {
                    source_attributes.insert((slot, target), value);
                }
            }
        }
        let mut configuration_attributes = BTreeMap::new();
        for ((slot, target), value) in source_attributes {
            configuration_attributes.insert(
                format!("sw_configuration_{slot}_{target}"),
                value.to_owned(),
            );
        }
        scan.first = Some(SolidWorksEnvelope {
            sw_version: root.attribute("swVersion").map(str::to_owned),
            creation_time: root.attribute("swCreationTime").map(str::to_owned),
            path: root.attribute("swPath").map(str::to_owned),
            model_name: model
                .and_then(|node| node.attribute("swName"))
                .map(str::to_owned),
            configuration_name: model
                .and_then(|node| node.attribute("swConfigurationName"))
                .map(str::to_owned),
            configuration_attributes,
        });
    }
    scan.configuration_bindings.finish();
    scan.manifest_active_configuration = scan.configuration_bindings.active();
    Ok(scan)
}

pub(crate) fn first_solidworks_envelope<'a>(
    ctx: &DecodeContext<'_>,
    payloads: impl IntoIterator<Item = &'a [u8]>,
) -> Result<Option<SolidWorksEnvelope>, CodecError> {
    Ok(scan_solidworks_envelopes(
        payloads.into_iter().map(|payload| (None, payload)),
        ctx,
        "SLDPRT retained envelope XML tree",
    )?
    .first)
}

pub(crate) fn solidworks_envelope<'a>(
    scan: &'a ContainerScan<'_>,
) -> Option<&'a SolidWorksEnvelope> {
    scan.solidworks.first.as_ref()
}

/// Parses a `SolidWorks` version token. Zero states no version.
pub(crate) fn parse_sw_version(value: &str) -> Option<u32> {
    value
        .trim_ascii()
        .parse()
        .ok()
        .filter(|version| *version != 0)
}

/// Returns the first envelope's `swVersion` declaration verbatim.
pub(crate) fn declared_sw_version<'a>(scan: &'a ContainerScan<'_>) -> Option<&'a str> {
    solidworks_envelope(scan).and_then(|envelope| envelope.sw_version.as_deref())
}

/// The version the walk reads a configuration with: the declared `swVersion`
/// when it is a number, else the u32 at offset 22 of the `Config-N` stream
/// when it lies in 9000..=40000, else `storage`, the version that the
/// `_MO_VERSION_<n>` storage names give. `None` when the file states none of
/// them: the walk does not substitute a grammar for an undeclared dialect.
pub(crate) fn stated_walk_version(
    declared: Option<&str>,
    config: &[u8],
    storage: Option<&str>,
) -> Option<u32> {
    declared
        .and_then(parse_sw_version)
        .or_else(|| View::u32_le_at(config, 22).filter(|value| (9000..=40000).contains(value)))
        .or_else(|| storage.and_then(parse_sw_version))
}

/// Whether `name` names the `Contents/Config-<N>` stream of a configuration.
pub(crate) fn is_configuration(name: &str) -> bool {
    name.replace('\\', "/")
        .to_ascii_lowercase()
        .strip_prefix("contents/config-")
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The section name `name` with `/` separators and without `suffix`, which can
/// have another case.
pub(crate) fn section_stem(name: &str, suffix: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    let (stem, end) = name.split_at_checked(name.len().checked_sub(suffix.len())?)?;
    end.eq_ignore_ascii_case(suffix).then(|| stem.to_owned())
}

/// The first section named `wanted`, without regard to case, separator or
/// compression suffix.
pub(crate) fn section_named<'a>(scan: &'a ContainerScan<'_>, wanted: &str) -> Option<Section<'a>> {
    scan.sections().find(|section| {
        section.name().is_some_and(|name| {
            unwrapped_name(name)
                .replace('\\', "/")
                .eq_ignore_ascii_case(wanted)
        })
    })
}

/// The payload of the section that [`section_named`] finds.
pub(crate) fn section_payload<'a>(scan: &'a ContainerScan<'_>, wanted: &str) -> Option<&'a [u8]> {
    section_named(scan, wanted).map(Section::payload)
}

/// The version that the storage name `_MO_VERSION_<n>` of `path` states.
fn storage_version(path: &str) -> Option<&str> {
    path.split('/')
        .next()?
        .strip_prefix("_MO_VERSION_")
        .filter(|version| !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit()))
}

pub(crate) fn storage_sw_versions<'a>(scan: &'a ContainerScan<'_>) -> Vec<(&'a str, &'a str)> {
    scan.sections()
        .filter_map(Section::name)
        .chain(
            scan.given_up
                .iter()
                .filter(|part| matches!(part.kind(), COMPOUND_STREAM_PART | NATIVE_BLOCK_PART))
                .filter_map(|part| part.name()),
        )
        .filter_map(|name| Some((name, storage_version(name)?)))
        .collect()
}

pub(crate) fn active_configuration_position(
    source: Option<&cadmpeg_ir::SourceMeta>,
    configurations: &[(Option<&str>, Option<u32>)],
) -> Option<usize> {
    let attribute = |key: &str| source.and_then(|source| source.attributes.get(key));
    let active_name = attribute("sw_configuration_name").map(String::as_str);
    let active_index = attribute("active_parasolid_block")
        .and_then(|section| crate::container::configuration_index(section));
    if let Some(name) = active_name {
        return sole(
            configurations
                .iter()
                .enumerate()
                .filter(|(_, (candidate, _))| {
                    candidate.is_some_and(|candidate| {
                        cadmpeg_core::text::attribute_text_checked(candidate)
                            .0
                            .as_deref()
                            == Some(name)
                    })
                })
                .map(|(position, _)| position),
        );
    }
    if let Some(index) = active_index {
        let index = u32::try_from(index).ok()?;
        return sole(
            configurations
                .iter()
                .enumerate()
                .filter(|(_, (_, candidate))| *candidate == Some(index))
                .map(|(position, _)| position),
        )
        .or_else(|| matches!(configurations, [(_, None)]).then_some(0));
    }
    if attribute("sldprt_active_partition_unresolved").map(String::as_str) == Some("true") {
        return None;
    }
    sole(0..configurations.len())
}

pub(crate) fn order_partition_streams(streams: &mut [ActiveParasolidSite<'_>]) {
    streams.sort_by(|left, right| {
        let key = |stream: &ActiveParasolidSite<'_>| {
            (
                !contains_ascii_case_insensitive(stream.source_stream().as_str(), "partition"),
                !contains_ascii_case_insensitive(&stream.header.description, "partition"),
            )
        };
        key(left).cmp(&key(right))
    });
}

#[cfg(test)]
mod tests;
