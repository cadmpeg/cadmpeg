// SPDX-License-Identifier: Apache-2.0
//! `V5_CFV2` container parsing and logical-stream reconstruction.
//!
//! A `CATPart` begins with `V5_CFV2\0` and a big-endian outer directory
//! offset/length pair. The nested stream store is the content of one outer
//! stream. [`brep_stream`] reconstructs the B-rep buffer from the
//! largest `MainDataStream` and `SurfacicReps` descriptors in logical-offset order.
//!
//! [`scan`] reads the file, parses available directories, reconstructs the
//! stream, and records the structural census used to select a
//! [`crate::variant::Variant`]. [`summarize`] converts the scan into the
//! container view returned by codec inspection.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod body_selection;
pub(crate) mod scene_tree;

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{index_from_u32, u64_from_index};

use std::borrow::Cow;
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::ops::Range;

use cadmpeg_core::bytes::{find, find_from};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::image::JpegFrame;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FinitePoint3;

use crate::layout::extent_struct as extent;
use crate::layout::fbb_face_row as fbb_row;
use crate::layout::outer_header as outer_hdr;
use crate::layout::stream_descriptor_header as stream_desc;
use crate::wire::records::{
    LogicalExtents, SourceExtent, VERTEX_ROW, VERTEX_ROW_BYTES, VERTEX_TABLE,
};

mod declared_contents;
pub(crate) mod nested_store;
pub(crate) mod property_sets;

pub(crate) const OUTER_MAGIC: &[u8; 8] = &outer_hdr::MAGIC_VALUE;
pub(crate) const DIR_MAGIC: &[u8; 16] = b"CATIA_V5 CB0001\0";
const FINJPL_MARKER: &[u8; 8] = &crate::layout::token::NAMED_STREAM_BLOCK;

/// Semantic family of a FINJPL segment's big-endian type word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinjplKind {
    Storage,
    ProjectFlags,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinjplSegment {
    pub(crate) range: Range<usize>,
    /// Big-endian type word immediately following the marker.
    pub(crate) type_word: u32,
    pub(crate) name: Option<String>,
}

impl FinjplSegment {
    /// The identity of the native record of this segment.
    pub(crate) fn record_id(&self) -> String {
        format!("catia:outer:finjpl#{:010}", self.range.start)
    }

    pub(crate) fn kind(&self) -> FinjplKind {
        match self.type_word {
            0x0000_0080 | 0x0000_0082 | 0x0000_0084 | 0x0000_0086 | 0x0000_008e | 0x0000_0090
            | 0x0000_0092 => FinjplKind::Storage,
            0x0101_0001..=0x0101_0003 => FinjplKind::ProjectFlags,
            _ => FinjplKind::Other,
        }
    }
}

/// One complete JPEG preview extracted from the outer `CATPreview` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewImage {
    /// File offset of JPEG SOI when stored contiguously.
    pub(crate) file_offset: Option<u64>,
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) components: u8,
    /// Exact encoded JPEG bytes from SOI through EOI.
    pub(crate) data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalReference {
    pub(crate) offset: usize,
    pub(crate) target: String,
}

#[derive(Debug, Default)]
struct OuterContainerInventory {
    has_declarations: bool,
    declared_classes: Vec<String>,
    document_identities: Vec<[u8; 16]>,
    resolved: Vec<OuterContainerDeclaration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OuterContainerDeclaration {
    pub(crate) data_offset: usize,
    pub(crate) ordinal: u32,
    pub(crate) class_name: String,
    pub(crate) base_class: String,
    pub(crate) stream_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BodyExtent<'a> {
    image: &'a [u8],
    range: Range<usize>,
}

impl<'a> BodyExtent<'a> {
    #[must_use]
    pub(crate) fn whole(image: &'a [u8]) -> Self {
        Self {
            range: 0..image.len(),
            image,
        }
    }

    fn before_directory(image: &'a [u8], directory: &Range<usize>) -> Option<Self> {
        Self::bounded(image, directory.len(), directory.start)
    }

    fn bounded(image: &'a [u8], start: usize, end: usize) -> Option<Self> {
        (start <= end && end <= image.len()).then_some(Self {
            image,
            range: start..end,
        })
    }

    #[must_use]
    pub(crate) fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    #[must_use]
    fn bytes(&self) -> &'a [u8] {
        &self.image[self.range.start..self.range.end]
    }
}

pub(crate) fn finjpl_segments(body: &BodyExtent<'_>) -> Vec<FinjplSegment> {
    let data = body.image;
    let body_start = body.range.start;
    let end = body.range.end;
    if body_start >= end {
        return Vec::new();
    }

    let positions = memchr::memmem::find_iter(&data[body_start..end], FINJPL_MARKER)
        .filter_map(|relative| body_start.checked_add(relative))
        .collect::<Vec<_>>();
    let mut segments = Vec::new();
    for (index, &pos) in positions.iter().enumerate() {
        let Some(type_offset) = pos.checked_add(FINJPL_MARKER.len()) else {
            continue;
        };
        let Some(type_word) = View::u32_be_at(data, type_offset) else {
            continue;
        };
        let segment_end = index
            .checked_add(1)
            .and_then(|next| positions.get(next).copied())
            .unwrap_or(end);
        let name = finjpl_primary_name(data, pos, segment_end);
        segments.push(FinjplSegment {
            range: pos..segment_end,
            type_word,
            name,
        });
    }
    segments
}

fn finjpl_primary_name(data: &[u8], pos: usize, end: usize) -> Option<String> {
    let length = View::u32_be_at(data, pos.checked_add(12)?)
        .and_then(|value| usize::try_from(value).ok())?;
    let start = pos.checked_add(17)?;
    let name_end = start.checked_add(length)?;
    if data.get(pos.checked_add(16)?) != Some(&0) || name_end > end {
        return None;
    }
    let value = data.get(start..name_end)?;
    if value.is_empty() || !value.iter().all(|byte| matches!(byte, 0x20..=0x7e)) {
        return None;
    }
    let value = std::str::from_utf8(value).ok()?;
    Some(value.to_owned())
}

/// Extract the length-closed JPEG preview from the outer directory's
/// `CATPreview` stream, if present and valid. A four-byte zero prefix before
/// the JPEG stream is stripped; a stream without a valid JPEG yields no preview.
pub(crate) fn preview_image_in_outer(
    data: &[u8],
    outer: Option<&InnerDir>,
) -> Option<PreviewImage> {
    preview_image_status(data, outer).0
}

fn preview_image_status(data: &[u8], outer: Option<&InnerDir>) -> (Option<PreviewImage>, bool) {
    let Some(outer) = outer else {
        return (None, false);
    };
    let Some(descriptor) =
        unique_largest_descriptor(outer.descriptors.iter().filter(|d| d.name == "CATPreview"))
    else {
        return (None, false);
    };
    let Some((bytes, base_offset)) = descriptor_bytes(data, descriptor, outer.inner) else {
        return (None, false);
    };
    let prefix = crate::layout::preview_stream_prefix::RESERVED_VALUE;
    if bytes.as_ref() == prefix {
        return (None, false);
    }
    let (skip, body) = match bytes.strip_prefix(&prefix) {
        Some(rest) => (prefix.len(), rest),
        None => (0, bytes.as_ref()),
    };
    let Some((end, frame)) = jpeg_extent(body) else {
        return (None, true);
    };
    let file_offset = base_offset.and_then(|base| base.checked_add(u64_from_index(skip)));
    (
        Some(PreviewImage {
            file_offset,
            width: frame.width,
            height: frame.height,
            components: frame.components,
            data: body[..end].to_vec(),
        }),
        false,
    )
}

/// Decode the document-level summary information from the outer directory's
/// `CATPropertySets` streams, in directory order.
pub(crate) fn summary_information(
    data: &[u8],
    outer: Option<&InnerDir>,
) -> Option<property_sets::SummaryInformation> {
    let outer = outer?;
    let mut summary: Option<property_sets::SummaryInformation> = None;
    for descriptor in outer
        .descriptors
        .iter()
        .filter(|descriptor| descriptor.name == "CATPropertySets")
    {
        let Some((bytes, _)) = descriptor_bytes(data, descriptor, outer.inner) else {
            continue;
        };
        if let Some(later) = property_sets::parse_summary(&bytes) {
            match &mut summary {
                Some(summary) => summary.merge(later),
                None => summary = Some(later),
            }
        }
    }
    summary
}

struct StorageProperties {
    external_references: Vec<ExternalReference>,
    document_name: Option<String>,
    document_name_ambiguous: bool,
}

enum StorageProperty {
    External { offset: usize, target: String },
    Identity { name: String },
}

pub(crate) fn external_references(data: &[u8]) -> Vec<ExternalReference> {
    storage_properties(data).external_references
}

#[cfg(test)]
pub(crate) fn document_name(data: &[u8]) -> Option<String> {
    storage_properties(data).document_name
}

fn storage_properties(data: &[u8]) -> StorageProperties {
    let segments = finjpl_segments(&BodyExtent::whole(data));
    storage_properties_in_segments(data, &segments)
}

fn storage_properties_in_segments(data: &[u8], segments: &[FinjplSegment]) -> StorageProperties {
    const STORAGE: &[u8] = b"\x34\x12CATStorageProperty";
    let mut external_references = Vec::new();
    let mut identities = Vec::new();
    let finder = memchr::memmem::Finder::new(STORAGE);
    for segment in segments
        .iter()
        .filter(|segment| segment.kind() == FinjplKind::ProjectFlags)
    {
        let bytes = &data[segment.range.clone()];
        for relative in finder.find_iter(bytes) {
            match parse_storage_property(bytes, relative) {
                Some(StorageProperty::External { offset, target }) => {
                    if let Some(full_offset) = offset.checked_add(segment.range.start) {
                        external_references.push(ExternalReference {
                            offset: full_offset,
                            target,
                        });
                    }
                }
                Some(StorageProperty::Identity { name }) => identities.push(name),
                None => {}
            }
        }
    }
    // An empty name states no save-time name.
    let mut stated = identities.into_iter().filter(|name| !name.is_empty());
    let document_name = stated.next();
    let document_name_ambiguous = stated.any(|name| Some(&name) != document_name.as_ref());
    StorageProperties {
        external_references,
        document_name,
        document_name_ambiguous,
    }
}

fn parse_storage_property(data: &[u8], start: usize) -> Option<StorageProperty> {
    let mut at = start;
    (length_prefixed_ascii(data, &mut at)? == "CATStorageProperty").then_some(())?;
    (take_at(data, &mut at, 6)? == [0x80, 0x01, 0, 0, 0, 0]).then_some(())?;
    (take_at(data, &mut at, 9)? == [0x22, 0x0c, 0, 0, 0, 0x34, 0x01, 0x01, 0x00]).then_some(())?;
    (length_prefixed_ascii(data, &mut at)? == "CATUnicodeString").then_some(())?;
    (take_at(data, &mut at, 6)? == [0xa0, 0x02, 0, 0, 0, 0]).then_some(())?;
    (length_prefixed_ascii(data, &mut at)? == "CATIA").then_some(())?;
    (take_at(data, &mut at, 1)? == [0x9f]).then_some(())?;
    (take_at(data, &mut at, 6)? == [0xa0, 0x02, 0, 0, 0, 0]).then_some(())?;
    let target_offset = at;
    let target = length_prefixed_ascii(data, &mut at)?;
    (data.get(at) == Some(&0x9f)).then_some(())?;
    let tail = at.checked_add(1)?;
    if zero_identifier_tail(data, tail) {
        if target.is_empty() || is_catia_document_name(target) {
            return Some(StorageProperty::Identity {
                name: target.to_owned(),
            });
        }
        return None;
    }
    if null_pointer_atom(data, tail) || !is_catia_document_name(target) {
        return None;
    }
    Some(StorageProperty::External {
        offset: target_offset,
        target: target.to_owned(),
    })
}

/// `3b 10` and sixteen zero bytes.
fn zero_identifier_tail(data: &[u8], at: usize) -> bool {
    let Some((mid, end)) = at.checked_add(2).zip(at.checked_add(18)) else {
        return false;
    };
    data.get(at..mid) == Some(&[0x3b, 0x10])
        && data
            .get(mid..end)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
}

fn null_pointer_atom(data: &[u8], at: usize) -> bool {
    if data.get(at) != Some(&0x00) {
        return false;
    }
    let Some(mut cursor) = at.checked_add(1) else {
        return false;
    };
    length_prefixed_ascii(data, &mut cursor) == Some("__NULL_POINTER")
}

pub(crate) const LENGTH_PREFIXED_ASCII_HEADER: Option<NonZeroU32> = NonZeroU32::new(2);

fn length_prefixed_ascii<'a>(data: &'a [u8], at: &mut usize) -> Option<&'a str> {
    (data.get(*at) == Some(&0x34)).then_some(())?;
    let length = usize::from(*data.get(at.checked_add(1)?)?);
    let mut start = at.checked_add(2)?;
    let value = cadmpeg_core::bytes::take_at(data, &mut start, length)?;
    *at = start;
    value
        .is_ascii()
        .then(|| std::str::from_utf8(value).ok())
        .flatten()
}

fn is_catia_document_name(value: &str) -> bool {
    [
        ".catpart",
        ".catproduct",
        ".catdrawing",
        ".catshape",
        ".cgr",
    ]
    .iter()
    .any(|extension| {
        value
            .len()
            .checked_sub(extension.len())
            .and_then(|start| value.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case(extension))
    })
}

/// Validate a single JPEG stream starting at offset 0 and return its exact
/// length through `FF D9` EOI together with its start-of-frame header.
pub(crate) fn jpeg_extent(data: &[u8]) -> Option<(usize, JpegFrame)> {
    if data.get(..2) != Some(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2_usize;
    let mut frame = None;
    let mut in_entropy = false;
    while let Some(next_at) = at.checked_add(1) {
        if next_at >= data.len() {
            break;
        }
        if data[at] != 0xff {
            if in_entropy {
                at = next_at;
                continue;
            }
            return None;
        }
        at = next_at;
        while data.get(at) == Some(&0xff) {
            at = at.checked_add(1)?;
        }
        let marker = *data.get(at)?;
        at = at.checked_add(1)?;
        if in_entropy && marker == 0x00 {
            continue;
        }
        if marker == 0xd9 {
            return Some((at, frame?));
        }
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            continue;
        }
        let length = usize::from(View::u16_be_at(data, at)?);
        if length < 2 {
            return None;
        }
        // The length counts its own two bytes.
        let segment = take_at(data, &mut at, length)?.get(2..)?;
        if JpegFrame::is_marker(marker) {
            let read = JpegFrame::from_segment(segment)?;
            if frame.replace(read).is_some() {
                return None;
            }
        }
        in_entropy = marker == 0xda;
    }
    None
}

#[cfg(test)]
pub(crate) fn e5_record_stream(data: &[u8]) -> Option<Range<usize>> {
    let body = outer_body_range(data)?;

    let mut markers = memchr::memmem::find_iter(body.bytes(), FINJPL_MARKER)
        .map(|relative| body.range.start + relative);
    let mut current = markers.next();
    let candidates = std::iter::from_fn(|| {
        while let Some(pos) = current {
            current = markers.next();
            let segment_end = current.unwrap_or(body.range.end);
            if let Some(type_word) = View::u32_be_at(data, pos + FINJPL_MARKER.len()) {
                return Some((pos..segment_end, type_word));
            }
        }
        None
    });
    select_e5_record_stream(data, body.range(), candidates)
}

fn outer_directory_pair(data: &[u8]) -> Option<(usize, usize)> {
    data.starts_with(OUTER_MAGIC).then_some(())?;
    let offset = usize::try_from(View::u32_be_at(data, outer_hdr::DIRECTORY_OFFSET)?).ok()?;
    let length = usize::try_from(View::u32_be_at(data, outer_hdr::DIRECTORY_LENGTH)?).ok()?;
    Some((offset, length))
}

const HEADER_FILL_RUN: usize = 8;

fn header_fill_ff(data: &[u8]) -> Option<&[u8]> {
    let start = outer_hdr::FILL_FF;
    data.get(start..start.checked_add(HEADER_FILL_RUN)?)
}

fn header_fill_00(data: &[u8]) -> Option<&[u8]> {
    let start = outer_hdr::FILL_FF.checked_add(HEADER_FILL_RUN)?;
    let end = outer_hdr::LEN.checked_sub(HEADER_FILL_RUN)?;
    data.get(start..end)
}

/// The 64-byte header is present when its fill matches, when byte 16 points at
/// an earlier catalog, or when a zero-filled prefix already contains a named
/// segment. A zero prefix with no segment is only a declared header length.
fn outer_body_starts_at_byte_64(
    data: &[u8],
    directory_offset: usize,
    directory_length: usize,
) -> bool {
    if directory_offset < outer_hdr::LEN || data.len() < outer_hdr::LEN {
        return false;
    }
    let Some(fill_ff) = header_fill_ff(data) else {
        return false;
    };
    let Some(fill_00) = header_fill_00(data) else {
        return false;
    };
    if fill_ff == [0xff; HEADER_FILL_RUN] && fill_00.iter().all(|byte| *byte == 0) {
        return true;
    }
    let dual_region = fill_ff != [0xff; HEADER_FILL_RUN]
        && View::u32_be_at(data, outer_hdr::FILL_FF)
            .and_then(|word| usize::try_from(word).ok())
            .filter(|catalog| (outer_hdr::LEN..directory_offset).contains(catalog))
            .is_some_and(|catalog| {
                catalog
                    .checked_add(DIR_MAGIC.len())
                    .is_some_and(|magic_end| data.get(catalog..magic_end) == Some(DIR_MAGIC))
            });
    if dual_region {
        return true;
    }
    fill_ff.iter().all(|byte| *byte == 0)
        && fill_00.iter().all(|byte| *byte == 0)
        && directory_length > outer_hdr::LEN
        && directory_length < directory_offset
        && data
            .get(outer_hdr::LEN..directory_length)
            .is_some_and(|bytes| memchr::memmem::find(bytes, FINJPL_MARKER).is_some())
}

pub(crate) fn outer_body_range(data: &[u8]) -> Option<BodyExtent<'_>> {
    let directory = outer_directory_extent(data)?;
    let body = BodyExtent::before_directory(data, &directory)?;
    if outer_body_starts_at_byte_64(data, directory.start, directory.len()) {
        return BodyExtent::bounded(data, outer_hdr::LEN, directory.start);
    }
    Some(body)
}

/// Return the outer-preamble byte range.
///
/// The preamble starts at the declared directory length when that length lies
/// in the outer body, and at the body start otherwise. Its end is the first
/// `FINJPL  ` marker at or after that start. Bytes between a body that starts
/// at byte 64 and this preamble are named segments, not preamble records: the
/// zero-entity ordinal walk and the E5 preamble candidate start here. A zeroed
/// directory pair has no declared directory, so its bytes after the 16-byte
/// prefix form the fallback preamble.
pub(crate) fn outer_preamble_range(data: &[u8]) -> Option<Range<usize>> {
    let body = outer_body_range(data).or_else(|| {
        (data.starts_with(OUTER_MAGIC)
            && View::u32_be_at(data, outer_hdr::DIRECTORY_OFFSET) == Some(0)
            && View::u32_be_at(data, outer_hdr::DIRECTORY_LENGTH) == Some(0))
        .then(|| BodyExtent::bounded(data, outer_hdr::FILL_FF, data.len()))
        .flatten()
    })?;
    let range = body.range();
    let start = outer_directory_pair(data)
        .map(|(_, length)| length)
        .filter(|length| range.contains(length))
        .unwrap_or(range.start);
    let end = data
        .get(start..range.end)
        .and_then(|bytes| memchr::memmem::find(bytes, FINJPL_MARKER))
        .and_then(|relative| start.checked_add(relative))
        .unwrap_or(range.end);
    Some(start..end)
}

pub(crate) fn e5_record_stream_in_segments(
    data: &[u8],
    body: Range<usize>,
    segments: &[FinjplSegment],
) -> Option<Range<usize>> {
    select_e5_record_stream(
        data,
        body,
        segments
            .iter()
            .map(|segment| (segment.range.clone(), segment.type_word)),
    )
}

fn select_e5_record_stream(
    data: &[u8],
    body: Range<usize>,
    candidates: impl Iterator<Item = (Range<usize>, u32)>,
) -> Option<Range<usize>> {
    let preamble = outer_preamble_range(data)?;
    if coherent_e5_record_count(&data[preamble.clone()]) >= 10 {
        return Some(preamble);
    }
    let mut best: Option<(usize, bool, Range<usize>)> = None;
    let mut tied = false;
    for (range, type_word) in candidates {
        if range.start < preamble.start || range.end > body.end {
            continue;
        }
        let count = coherent_e5_record_count(&data[range.clone()]);
        if count < 10 {
            continue;
        }
        let preferred = type_word == 0x0000_008e;
        match &best {
            None => {
                best = Some((count, preferred, range));
                tied = false;
            }
            Some((best_count, best_preferred, _))
                if count > *best_count
                    || (count == *best_count && preferred && !best_preferred) =>
            {
                best = Some((count, preferred, range));
                tied = false;
            }
            Some((best_count, best_preferred, _))
                if count == *best_count && preferred == *best_preferred =>
            {
                tied = true;
            }
            _ => {}
        }
    }
    if tied {
        None
    } else {
        best.map(|(_, _, range)| range)
    }
}

/// Count the longest declared-stride E5 walk in a bounded byte region.
///
/// A stream may place the unframed `05 08 01` coordinate roster between E5
/// records. No other gap is part of the walk.
pub(crate) fn coherent_e5_record_count(data: &[u8]) -> usize {
    let mut best = 0_usize;
    let mut search = 0_usize;
    while search < data.len() {
        if let Some(end) = e5_frame_end(data, search).filter(|_| {
            search
                .checked_add(2)
                .and_then(|at| data.get(at))
                .is_some_and(|kind| *kind != 0x03)
        }) {
            search = end;
            continue;
        }
        let Some(relative) = memchr::memmem::find(&data[search..], E5_MARKER) else {
            break;
        };
        let Some(start) = search.checked_add(relative) else {
            break;
        };
        let (count, consumed) = e5_record_walk_count(data, start);
        best = best.max(count);
        let Some(next) = start.checked_add(1) else {
            break;
        };
        search = consumed.max(next);
    }
    best
}

const E5_RECORD_KINDS: [u8; 4] = [0x03, 0x13, 0x43, 0x53];
const E5_TEMPLATE_KINDS: [u8; 2] = [0x83, 0xc3];

/// The head of an `E5 0D` record frame.
pub(crate) struct E5Head<'a> {
    pub(crate) class_word: u16,
    pub(crate) record_id: u32,
    pub(crate) payload: &'a [u8],
}

/// Read the head of a complete record frame.
pub(crate) fn e5_head(frame: &[u8]) -> Option<E5Head<'_>> {
    use crate::layout::e5_record_frame as header;
    Some(E5Head {
        class_word: View::u16_le_at(frame, header::CLASS)?,
        record_id: View::u32_le_at(frame, header::RECORD_ID)?,
        payload: frame.get(header::LEN..)?,
    })
}

/// Return every record frame in a bounded stream region.
///
/// The inventory is every valid `E5 0D` frame of an [`E5_RECORD_KINDS`] kind.
/// Route selection uses [`coherent_e5_record_count`] because it needs a
/// contiguous declared-stride walk of kind-`0x03` frames.
pub(crate) fn all_e5_record_spans(data: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    all_e5_frame_spans(data).filter(|range| {
        range
            .start
            .checked_add(2)
            .and_then(|at| data.get(at))
            .is_some_and(|kind| E5_RECORD_KINDS.contains(kind))
    })
}

pub(crate) fn all_e5_frame_spans(data: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut search = 0_usize;
    std::iter::from_fn(move || loop {
        let relative = memchr::memmem::find(data.get(search..)?, &E5_MARKER[..2])?;
        let start = search.checked_add(relative)?;
        let Some(end) = e5_frame_end(data, start) else {
            search = start.checked_add(1)?;
            continue;
        };
        if relative == 0 || E5_RECORD_KINDS.contains(data.get(start.checked_add(2)?)?) {
            search = end;
            return Some(start..end);
        }
        search = start.checked_add(1)?;
    })
}

fn e5_record_walk_count(data: &[u8], start: usize) -> (usize, usize) {
    let mut count = 0_usize;
    let mut position = start;
    let mut consumed = start;
    loop {
        if !e5_marker_at(data, position) {
            break;
        }
        let Some(end) = e5_frame_end(data, position) else {
            break;
        };
        let Some(next_count) = count.checked_add(1) else {
            break;
        };
        count = next_count;
        position = end;
        consumed = end;

        if e5_marker_at(data, position) {
            continue;
        }
        let vertex_start = position;
        loop {
            if !vertex_row_at(data, position) {
                break;
            }
            let Some(next_position) = position.checked_add(15) else {
                return (count, consumed);
            };
            position = next_position;
        }
        if position == vertex_start {
            break;
        }
        consumed = position;
        if !e5_marker_at(data, position) {
            break;
        }
    }
    (count, consumed)
}

fn e5_frame_end(data: &[u8], position: usize) -> Option<usize> {
    use crate::layout::e5_record_frame as frame;
    let header = data.get(position..position.checked_add(frame::LEN)?)?;
    if header[..2] != E5_MARKER[..2]
        || !(E5_RECORD_KINDS.contains(&header[2]) || E5_TEMPLATE_KINDS.contains(&header[2]))
    {
        return None;
    }
    let size = usize::from(View::u16_le_at(header, frame::PAYLOAD_SIZE)?);
    let end = position.checked_add(size.checked_add(frame::LEN)?)?;
    (end <= data.len()).then_some(end)
}

fn e5_marker_at(data: &[u8], position: usize) -> bool {
    let Some(end) = position.checked_add(E5_MARKER.len()) else {
        return false;
    };
    data.get(position..end) == Some(E5_MARKER.as_slice())
}

fn vertex_row_at(data: &[u8], position: usize) -> bool {
    let Some(row_end) = position.checked_add(VERTEX_ROW_BYTES) else {
        return false;
    };
    data.get(position..row_end)
        .is_some_and(|row| row.starts_with(&VERTEX_ROW))
}

const EDGE_DELIMITER: &[u8; 8] = &[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00];
pub(crate) const E5_MARKER: &[u8; 3] = &[0xe5, 0x0d, 0x03];

#[derive(Debug, Clone)]
pub(crate) struct Extent {
    phys_off: u32,
    phys_len: u32,
    pub(crate) trailing_word: u32,
}

impl Extent {
    fn range(&self, base: usize) -> Option<Range<usize>> {
        let start = base.checked_add(index_from_u32(self.phys_off))?;
        Some(start..start.checked_add(index_from_u32(self.phys_len))?)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Descriptor {
    /// UTF-16LE ASCII name (`MainDataStream`, `SurfacicReps`, …).
    pub(crate) name: String,
    pub(crate) desc_offset: usize,
    pub(crate) extents: Vec<Extent>,
}

impl Descriptor {
    pub(crate) fn logical_length(&self) -> u64 {
        self.extents
            .iter()
            .map(|extent| u64::from(extent.phys_len))
            .sum()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct InnerDir {
    pub(crate) inner: usize,
    /// File offset of the `V5_CFV2` magic of this store.
    pub(crate) header_offset: usize,
    pub(crate) descriptors: Vec<Descriptor>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Census {
    pub(crate) fbb_runs: usize,
    pub(crate) fbb_face_rows: usize,
    /// `10 24 04 ff ff 00 00 00` standard edge-table delimiters in the BREP stream.
    pub(crate) edge_delimiters: usize,
    /// `05 08 01` vertex-record signatures in the BREP stream.
    pub(crate) vertex_markers: usize,
    /// Complete `a9 03` records in the outer preamble, which [`crate::families::scan::FamilyScan`]
    /// counts.
    pub(crate) a9_records: usize,
    /// `e5 0d 03` record-family markers in the outer body.
    pub(crate) e5_markers: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanNote {
    PreviewUnreadable,
    DocumentNameAmbiguous,
    NestedStoreBounded,
    OuterStreamAmbiguous(usize),
}

pub(crate) struct ContainerScan<'a> {
    pub(crate) data: Cow<'a, [u8]>,
    /// Outer directory offset (big-endian, from `+8`).
    pub(crate) outer_dir_offset: u32,
    /// Outer directory length (big-endian, from `+12`).
    pub(crate) outer_dir_length: u32,
    pub(crate) outer: Option<InnerDir>,
    pub(crate) inner: Option<InnerDir>,
    pub(crate) brep: Option<Vec<u8>>,
    main_data_stream: Option<MainDataStream>,
    /// Exact JPEG preview extracted from the outer `CATPreview` stream.
    pub(crate) preview: Option<PreviewImage>,
    /// Unique document summary information from outer `CATPropertySets`.
    pub(crate) summary: Option<property_sets::SummaryInformation>,
    pub(crate) scan_notes: Vec<ScanNote>,
    pub(crate) external_references: Vec<ExternalReference>,
    pub(crate) document_name: Option<String>,
    pub(crate) finjpl_segments: Vec<FinjplSegment>,
    pub(crate) outer_container_declarations: Vec<OuterContainerDeclaration>,
    pub(crate) has_outer_container_declarations: bool,
    pub(crate) census: Census,
    pub(crate) document_kind: V5DocumentKind,
    visualization_tables: std::sync::OnceLock<crate::visualization_table::VisualizationTables>,
}

#[derive(Debug)]
enum MainDataStream {
    BrepPrefix(usize),
    Standalone(Vec<u8>),
}

impl ContainerScan<'_> {
    pub(crate) fn main_data_stream(&self) -> Option<&[u8]> {
        match self.main_data_stream.as_ref()? {
            MainDataStream::BrepPrefix(length) => self.brep.as_deref()?.get(..*length),
            MainDataStream::Standalone(bytes) => Some(bytes),
        }
    }

    pub(crate) fn main_data_streams(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<Vec<u8>>, CodecError> {
        let Some(outer) = &self.outer else {
            return Ok(Vec::new());
        };
        let mut streams = Vec::new();
        for store in nested_store::stores(&self.data, outer) {
            streams.extend(main_data_stream(ctx, &self.data, &store)?);
        }
        Ok(streams)
    }

    pub(crate) fn visualization_tables(&self) -> &crate::visualization_table::VisualizationTables {
        self.visualization_tables.get_or_init(|| {
            crate::visualization_table::VisualizationTables::select(
                &self.data,
                self.main_data_stream(),
            )
        })
    }
}

fn record_descriptors<'scan>(
    scan: &'scan ContainerScan<'_>,
) -> impl Iterator<Item = (&'scan InnerDir, &'scan Descriptor)> {
    let nested = scan
        .inner
        .as_ref()
        .filter(|nested| !nested.descriptors.is_empty());
    let entries = |directory: &'scan InnerDir| {
        directory
            .descriptors
            .iter()
            .map(move |descriptor| (directory, descriptor))
    };
    let outer = scan.outer.iter().flat_map(entries);
    outer
        .filter(move |(outer, descriptor)| {
            nested.is_none_or(|nested| {
                !descriptor
                    .extents
                    .iter()
                    .filter_map(|extent| extent.range(outer.inner))
                    .any(|range| range.contains(&nested.header_offset))
            })
        })
        .chain(scan.inner.iter().flat_map(entries))
}

pub(crate) fn consolidated_record_sources(scan: &ContainerScan<'_>) -> Vec<Vec<SourceExtent>> {
    let mut sources = Vec::new();
    let mut distinct = HashSet::new();
    if scan.outer.is_none() {
        let outer_end = match scan.inner.as_ref() {
            Some(directory) => directory.header_offset,
            None => outer_stream_directory_range(&scan.data)
                .map_or(scan.data.len(), |range| range.start),
        };
        let preamble = (outer_hdr::FILL_FF < outer_end)
            .then(|| SourceExtent::within(&scan.data, outer_hdr::FILL_FF, outer_end))
            .flatten();
        if let Some(preamble) = preamble {
            let source = vec![preamble];
            distinct.insert(source.clone());
            sources.push(source);
        }
    }
    for (directory, descriptor) in record_descriptors(scan) {
        let source = descriptor
            .extents
            .iter()
            .filter_map(|extent| extent.range(directory.inner))
            .filter_map(|range| SourceExtent::within(&scan.data, range.start, range.end))
            .collect::<Vec<_>>();
        // An extent list that repeats stored bytes can state a stream far
        // longer than the file.
        let len = source
            .iter()
            .try_fold(0usize, |len, extent| len.checked_add(extent.range().len()));
        if len.is_none_or(|len| len > scan.data.len()) {
            continue;
        }
        if !source.is_empty() && distinct.insert(source.clone()) {
            sources.push(source);
        }
    }

    let whole = (sources.is_empty() && scan.data.len() > outer_hdr::FILL_FF)
        .then(|| SourceExtent::within(&scan.data, outer_hdr::FILL_FF, scan.data.len()))
        .flatten();
    if let Some(whole) = whole {
        let source = vec![whole];
        sources.push(source);
    }
    sources
}

#[cfg(test)]
pub(crate) fn consolidated_record_ranges(scan: &ContainerScan<'_>) -> Vec<Range<usize>> {
    consolidated_record_sources(scan)
        .into_iter()
        .flatten()
        .map(|extent| extent.range())
        .collect()
}

pub(crate) fn logical_record_streams<'scan>(
    ctx: &DecodeContext<'_>,
    scan: &'scan ContainerScan<'_>,
) -> Result<Vec<Cow<'scan, [u8]>>, CodecError> {
    let mut streams = Vec::new();
    let canonical = |name| {
        let nested = scan.inner.as_ref()?;
        unique_largest_descriptor(
            nested
                .descriptors
                .iter()
                .filter(|descriptor| descriptor.name == name),
        )
    };
    let main = canonical(STREAM_MAIN_DATA);
    let surface = canonical(STREAM_SURFACIC_REPS);
    let mut room = scan.data.len();
    for (directory, descriptor) in record_descriptors(scan) {
        let is = |canonical: Option<&Descriptor>| {
            canonical.is_some_and(|canonical| std::ptr::eq(canonical, descriptor))
        };
        let shared = if is(main) {
            scan.main_data_stream()
        } else if is(surface) {
            scan.brep
                .as_deref()
                .zip(scan.main_data_stream())
                .and_then(|(brep, main)| brep.get(main.len()..))
        } else {
            None
        };
        let stream = if let Some(bytes) = shared {
            Cow::Borrowed(bytes)
        } else if let Some(extents) = descriptor.logical_extents(directory.inner, scan.data.len()) {
            let operation = "catia_logical_stream_bytes";
            let stream = extents.read_retained(ctx, &scan.data, operation)?;
            if let Cow::Borrowed(bytes) = stream {
                // Descriptors can overlap, and each stream is parsed: charge what exceeds the file.
                let within = bytes.len().min(room);
                room = room
                    .checked_sub(within)
                    .ok_or_else(|| CodecError::malformed("stream byte allowance underflow"))?;
                let excess = bytes
                    .len()
                    .checked_sub(within)
                    .ok_or_else(|| CodecError::malformed("stream byte allowance underflow"))?;
                ctx.retain_bytes(u64_from_index(excess), operation)?;
            }
            stream
        } else {
            continue;
        };
        if !stream.is_empty() {
            streams.push(stream);
        }
    }
    if streams.is_empty() {
        if let Some(range) = outer_preamble_range(&scan.data) {
            let stream = Cow::Borrowed(&scan.data[range]);
            streams.push(stream);
        }
    }
    Ok(streams)
}

impl Descriptor {
    pub(crate) fn logical_extents(&self, inner: usize, file_len: usize) -> Option<LogicalExtents> {
        let ranges: Option<Vec<_>> = self.extents.iter().map(|e| e.range(inner)).collect();
        LogicalExtents::from_ranges(ranges?)
            .filter(|e| e.len() <= file_len && e.ranges.iter().all(|r| r.end <= file_len))
    }
}

pub(crate) struct FragmentedStream {
    name: String,
    bytes: Vec<u8>,
    pub(crate) extents: LogicalExtents,
}

impl FragmentedStream {
    pub(crate) fn holding(
        ctx: Option<&DecodeContext<'_>>,
        data: &[u8],
        directory: &InnerDir,
        offsets: &[usize],
    ) -> Result<Vec<Self>, CodecError> {
        let mut streams = Vec::<Self>::new();
        let mut room = data.len();
        for descriptor in &directory.descriptors {
            let Some(extents) = descriptor.logical_extents(directory.inner, data.len()) else {
                continue;
            };
            let holds = extents
                .ranges
                .iter()
                .any(|extent| offsets.iter().any(|offset| extent.contains(offset)));
            if holds && extents.contiguous_range().is_none() {
                let Some(left) = room.checked_sub(extents.len()) else {
                    continue;
                };
                let bytes = match ctx {
                    Some(ctx) => {
                        extents.read_retained(ctx, data, "catia_fragmented_legacy_stream")?
                    }
                    None => {
                        let Some(bytes) = extents.read_all(data) else {
                            continue;
                        };
                        bytes
                    }
                };
                room = left;
                streams.push(Self {
                    name: descriptor.name.clone(),
                    bytes: bytes.into_owned(),
                    extents,
                });
            }
        }
        Ok(streams)
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// High-level CATIA V5 `V5_CFV2` container document classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum V5DocumentKind {
    /// Mechanical part document (`.CATPart`).
    CatPart,
    /// Assembly product document (`.CATProduct`).
    CatProduct,
    /// Standalone graphical representation cache (`.cgr`).
    Cgr,
    /// Shape document (`.CATShape`).
    CatShape,
    /// 2D drawing document (`.CATDrawing`).
    CatDrawing,
    /// Recognized `V5_CFV2` container without enough framed declaration,
    /// directory, or part-stream evidence to distinguish its document kind.
    UnknownV5,
    /// Not a `V5_CFV2` container.
    NotV5,
}

impl V5DocumentKind {
    /// Canonical document-kind label for summaries and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CatPart => "CATPart",
            Self::CatProduct => "CATProduct",
            Self::Cgr => "CGR",
            Self::CatShape => "CATShape",
            Self::CatDrawing => "CATDrawing",
            Self::UnknownV5 => "unknown",
            Self::NotV5 => "not-V5",
        }
    }

    pub(crate) const fn is_non_part(self) -> bool {
        matches!(
            self,
            Self::CatProduct | Self::Cgr | Self::CatShape | Self::CatDrawing
        )
    }
}

/// Library-facing read-only view over outer `V5_CFV2` logical streams and
/// container declarations (no in-tree decode caller).
#[derive(Debug, Clone)]
pub struct V5OuterStreamView<'a> {
    data: &'a [u8],
    outer: Option<InnerDir>,
    declarations: Vec<OuterContainerDeclaration>,
    document_identities: Vec<[u8; 16]>,
    kind: V5DocumentKind,
}

impl<'a> V5OuterStreamView<'a> {
    /// Parse the outer `V5_CFV2` container directory and metadata of `data`.
    ///
    /// Returns `None` when `data` does not start with the `V5_CFV2\0` signature.
    #[must_use]
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        if !data.starts_with(OUTER_MAGIC) {
            return None;
        }
        let outer = parse_outer_stream_directory(data);
        let inventory = container_inventory(data, outer.as_ref());
        let kind = classify_v5_with_outer(
            None,
            data,
            outer.as_ref(),
            &inventory.declared_classes,
            None,
            || {
                nested_store::select(data, outer.as_ref())
                    .as_ref()
                    .is_some_and(catalogs_part_stream)
            },
        )
        .unwrap_or(V5DocumentKind::UnknownV5);
        Some(Self {
            data,
            outer,
            declarations: inventory.resolved,
            document_identities: inventory.document_identities,
            kind,
        })
    }

    /// Classified CATIA V5 document kind.
    #[must_use]
    pub fn document_kind(&self) -> V5DocumentKind {
        self.kind
    }

    /// Reconstruct the raw logical bytes of an outer stream by descriptor name.
    ///
    /// When multiple descriptors share the same name, selects the uniquely
    /// largest descriptor.
    #[must_use]
    pub fn stream_bytes(&self, name: &str) -> Option<Cow<'a, [u8]>> {
        let outer = self.outer.as_ref()?;
        stream_bytes_from_outer(self.data, outer, name)
    }

    /// Read-only access to the outer `Data` logical stream, when catalogued.
    #[must_use]
    pub fn data_stream(&self) -> Option<Cow<'a, [u8]>> {
        self.stream_bytes("Data")
    }

    /// Read-only access to the outer stream resolved for a uniquely declared
    /// container class (such as `CATPrtCont`, `CATProdCont`, `CATSeeBodyCont`, or `CGMGeom`).
    #[must_use]
    pub fn declared_class_stream(&self, class_name: &str) -> Option<Cow<'a, [u8]>> {
        let mut matching = self
            .declarations
            .iter()
            .filter(|declaration| declaration.class_name == class_name);
        let declaration = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        self.stream_bytes(&declaration.stream_name)
    }

    /// Decoded `LastSaveVersion` summary string (e.g. `V5R27 SP2 HF0`), when unique
    /// in the outer `CATPropertySets` stream.
    #[must_use]
    pub fn last_save_version(&self) -> Option<String> {
        let summary = summary_information(self.data, self.outer.as_ref())?;
        Some(summary.last_save_version?.summary())
    }

    /// The identities that a link to this document can state (`catia.md`
    /// §3.7.3): the identifier of each framed declaration whose base class is
    /// `CATFeatCont`, in declaration order. A copy of a document keeps them.
    #[must_use]
    pub fn document_identities(&self) -> &[[u8; 16]] {
        &self.document_identities
    }

    /// The time at which the document was saved, in seconds since 1970-01-01,
    /// when unique in the outer `CATPropertySets` streams.
    #[must_use]
    pub fn saved_unix_seconds(&self) -> Option<u32> {
        summary_information(self.data, self.outer.as_ref())?.saved_unix_seconds
    }
}

fn descriptor_bytes<'a>(
    data: &'a [u8],
    descriptor: &Descriptor,
    inner: usize,
) -> Option<(Cow<'a, [u8]>, Option<u64>)> {
    let extents = descriptor.logical_extents(inner, data.len())?;
    let contiguous = extents
        .contiguous_range()
        .map(|range| u64_from_index(range.start));
    let bytes = extents.read_all(data)?;
    (!bytes.is_empty()).then_some((bytes, contiguous))
}

fn stream_bytes_from_outer<'a>(
    data: &'a [u8],
    outer: &InnerDir,
    name: &str,
) -> Option<Cow<'a, [u8]>> {
    let descriptor =
        unique_largest_descriptor(outer.descriptors.iter().filter(|d| d.name == name))?;
    descriptor_bytes(data, descriptor, outer.inner).map(|(bytes, _)| bytes)
}

/// Library-facing classification of a byte slice or prefix into a [`V5DocumentKind`]
/// (no in-tree caller; detection admits every `V5_CFV2` container).
#[must_use]
pub fn classify_v5_document(data: &[u8]) -> V5DocumentKind {
    V5OuterStreamView::parse(data).map_or(V5DocumentKind::NotV5, |view| view.kind)
}

pub(super) const STREAM_MAIN_DATA: &str = "MainDataStream";
pub(super) const STREAM_SURFACIC_REPS: &str = "SurfacicReps";

const KIND_BY_CLASS: [(&str, V5DocumentKind); 8] = [
    ("CATPrtCont", V5DocumentKind::CatPart),
    ("CATProdCont", V5DocumentKind::CatProduct),
    ("CATMechProdCont", V5DocumentKind::CatProduct),
    ("CATDrwCont", V5DocumentKind::CatDrawing),
    ("CGMGeom", V5DocumentKind::CatPart),
    ("CATSeeBodyCont", V5DocumentKind::CatPart),
    ("CATShapeCont", V5DocumentKind::CatShape),
    ("CATSmaCont", V5DocumentKind::CatShape),
];

struct DataKindRule {
    indices: &'static [usize],
    kind: V5DocumentKind,
    marker: Option<&'static [u8]>,
}

const DATA_KIND_ORDER: [DataKindRule; 4] = [
    DataKindRule {
        indices: &[0, 4, 5],
        kind: V5DocumentKind::CatPart,
        marker: None,
    },
    DataKindRule {
        indices: &[1, 2],
        kind: V5DocumentKind::CatProduct,
        marker: Some(b"CATProduct\0"),
    },
    DataKindRule {
        indices: &[6, 7],
        kind: V5DocumentKind::CatShape,
        marker: Some(b"CATShape\0"),
    },
    DataKindRule {
        indices: &[3],
        kind: V5DocumentKind::CatDrawing,
        marker: Some(b"CATDrawing\0"),
    },
];

fn kind_of(present: impl Fn(&str) -> bool) -> Option<V5DocumentKind> {
    KIND_BY_CLASS
        .iter()
        .find_map(|(class, kind)| present(class).then_some(*kind))
}

fn catalogs_part_stream(directory: &InnerDir) -> bool {
    directory
        .descriptors
        .iter()
        .any(|stream| stream.name == STREAM_MAIN_DATA || stream.name == STREAM_SURFACIC_REPS)
}

fn contains_unprefixed_marker(data: &[u8], marker: &[u8], forbidden_prefix: u8) -> bool {
    let mut search = 0_usize;
    while let Some(pos) = find_from(data, marker, search) {
        let preceded = pos.checked_sub(1).and_then(|at| data.get(at)) == Some(&forbidden_prefix);
        if !preceded {
            return true;
        }
        let Some(next) = pos.checked_add(1) else {
            return false;
        };
        search = next;
    }
    false
}

fn classify_v5_with_outer<S: AsRef<str>>(
    ctx: Option<&DecodeContext<'_>>,
    data: &[u8],
    outer: Option<&InnerDir>,
    declared_classes: &[S],
    preloaded_data: Option<&[u8]>,
    nested_part: impl FnOnce() -> bool,
) -> Result<V5DocumentKind, CodecError> {
    const UTF16_SURFACIC_REPS: &[u8] = b"S\0u\0r\0f\0a\0c\0i\0c\0R\0e\0p\0s\0";

    if let Some(kind) = kind_of(|class| declared_classes.iter().any(|c| c.as_ref() == class)) {
        return Ok(kind);
    }

    if outer.is_some_and(catalogs_part_stream) || nested_part() {
        return Ok(V5DocumentKind::CatPart);
    }

    if let Some(dir) = outer {
        let has_stream = |name: &str| dir.descriptors.iter().any(|desc| desc.name == name);
        if has_stream("SceneGraph") && !has_stream("Data") && !has_stream(STREAM_MAIN_DATA) {
            return Ok(V5DocumentKind::Cgr);
        }
        let owned_data;
        let data_bytes: Option<&[u8]> = if let Some(bytes) = preloaded_data {
            (!bytes.is_empty()).then_some(bytes)
        } else {
            owned_data = match ctx {
                Some(ctx) => {
                    let descriptor = unique_largest_descriptor(
                        dir.descriptors.iter().filter(|d| d.name == "Data"),
                    );
                    match descriptor.and_then(|d| d.logical_extents(dir.inner, data.len())) {
                        Some(extents) => {
                            let bytes =
                                extents.read_retained(ctx, data, "catia_classify_data_stream")?;
                            (!bytes.is_empty()).then_some(bytes)
                        }
                        None => None,
                    }
                }
                None => stream_bytes_from_outer(data, dir, "Data"),
            };
            owned_data.as_deref()
        };
        if let Some(ds) = data_bytes {
            for rule in &DATA_KIND_ORDER {
                let class_hit = rule
                    .indices
                    .iter()
                    .any(|&index| find(ds, KIND_BY_CLASS[index].0.as_bytes()).is_some());
                let product_hit =
                    rule.kind == V5DocumentKind::CatProduct && find(ds, b"ASMPRODUCT").is_some();
                let marker_hit = rule
                    .marker
                    .is_some_and(|m| contains_unprefixed_marker(ds, m, b'.'));
                if class_hit || product_hit || marker_hit {
                    return Ok(rule.kind);
                }
            }
        }
        return Ok(V5DocumentKind::UnknownV5);
    }

    if find(data, STREAM_MAIN_DATA.as_bytes()).is_some()
        || find(data, STREAM_SURFACIC_REPS.as_bytes()).is_some()
        || find(data, UTF16_MAIN_DATA_STREAM).is_some()
        || find(data, UTF16_SURFACIC_REPS).is_some()
    {
        return Ok(V5DocumentKind::CatPart);
    }

    Ok(V5DocumentKind::UnknownV5)
}

/// Whether a byte prefix starts with the `V5_CFV2\0` container magic.
pub(crate) fn looks_like_catia(prefix: &[u8]) -> bool {
    prefix.starts_with(OUTER_MAGIC)
}

/// Whether a byte prefix holds a standalone `.cgr` outer directory (`SceneGraph`
/// without `Data` and `MainDataStream`).
pub(crate) fn is_standalone_cgr_prefix(prefix: &[u8]) -> bool {
    let Some(dir) = parse_outer_stream_directory(prefix) else {
        return false;
    };
    let has = |name: &str| dir.descriptors.iter().any(|desc| desc.name == name);
    has("SceneGraph") && !has("Data") && !has(STREAM_MAIN_DATA)
}

pub(crate) fn fbb_run_ranges(body: &[u8]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut position = 0_usize;
    while position
        .checked_add(fbb_row::LEN)
        .is_some_and(|end| end <= body.len())
    {
        if is_fbb_row(&body[position..]) {
            let start = position;
            while position
                .checked_add(fbb_row::LEN)
                .is_some_and(|end| end <= body.len())
                && is_fbb_row(&body[position..])
            {
                let Some(next) = position.checked_add(fbb_row::LEN) else {
                    break;
                };
                position = next;
            }
            ranges.push(start..position);
        } else {
            let Some(next) = position.checked_add(1) else {
                break;
            };
            position = next;
        }
    }
    ranges
}

/// A standard face-outer-bound row. Bit 7 of the leading `30` byte is a form
/// flag; the structural `04 04 ff` tail is stable.
pub(crate) fn is_fbb_row(bytes: &[u8]) -> bool {
    bytes.len() >= fbb_row::ALPHA
        && bytes[0] & 0x7f == 0x30
        && bytes[1..fbb_row::ALPHA] == [0x04, 0x04, 0xff]
}

const ANALYTIC_MARKER_KINDS: [u8; 8] = [0x30, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38];
const UTF16_MAIN_DATA_STREAM: &[u8] = b"M\0a\0i\0n\0D\0a\0t\0a\0S\0t\0r\0e\0a\0m\0";
const TWO_FBB_ROWS: usize = 2 * fbb_row::LEN;

pub(crate) fn has_fbb_face_run(data: &[u8]) -> bool {
    fbb_run_ranges(data)
        .iter()
        .any(|range| range.len() >= TWO_FBB_ROWS)
}

pub(crate) fn has_counted_vertex_table(data: &[u8]) -> bool {
    memchr::memmem::find_iter(data, &VERTEX_TABLE).any(|header| {
        crate::wire::records::vertex_table(data, header)
            .is_some_and(|(points, _)| !points.is_empty())
    })
}

pub(crate) fn has_framed_analytic_marker(data: &[u8]) -> bool {
    let mut search = 5_usize;
    while search.checked_add(3).is_some_and(|end| end <= data.len()) {
        if let (Some(mid), Some(hi), Some(prev)) = (
            search.checked_add(1),
            search.checked_add(2),
            search.checked_sub(1),
        ) {
            if data[search] == 0x00
                && data[mid] == 0x33
                && ANALYTIC_MARKER_KINDS.contains(&data[hi])
                && data[prev] >= 2
            {
                return true;
            }
        }
        let Some(next) = search.checked_add(1) else {
            break;
        };
        search = next;
    }
    false
}

pub(crate) fn has_main_data_stream_name(data: &[u8]) -> bool {
    find(data, STREAM_MAIN_DATA.as_bytes()).is_some()
        || find(data, UTF16_MAIN_DATA_STREAM).is_some()
}

/// Every complete counted `05 08 01` vertex table, in file order, and
/// whether the scan stopped at its local work budget.
///
/// Each table is the vertex list of one stored result population.
pub(crate) fn counted_vertex_tables(data: &[u8]) -> (Vec<Vec<FinitePoint3>>, bool) {
    let Some(limit) = data.len().checked_mul(4) else {
        return (Vec::new(), false);
    };
    let budget = cadmpeg_core::decode::WorkBudget::new(limit);
    let mut tables = Vec::new();
    let mut truncated = false;
    let mut search = 0_usize;
    while let Some(relative) = data
        .get(search..)
        .and_then(|rest| memchr::memmem::find(rest, &VERTEX_TABLE))
    {
        let Some(header) = search.checked_add(relative) else {
            truncated = true;
            break;
        };
        let Some(next) = header.checked_add(1) else {
            truncated = true;
            break;
        };
        search = next;
        match crate::wire::records::vertex_table_charged(data, header, &budget) {
            crate::wire::records::VertexTableRead::Points(points, end) => {
                if !points.is_empty() {
                    search = end;
                    tables.push(points);
                }
            }
            crate::wire::records::VertexTableRead::Rejected => {}
            crate::wire::records::VertexTableRead::Exhausted => {
                truncated = true;
                break;
            }
        }
    }
    (tables, truncated)
}

pub(crate) fn count_subslice(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }

    memchr::memmem::find_iter(haystack, needle).count()
}

pub(crate) fn parse_outer_stream_directory(data: &[u8]) -> Option<InnerDir> {
    parse_outer_stream_directory_with_range(data).map(|(_, directory)| directory)
}

/// The byte range that the outer header gives the stream directory. A
/// directory that does not end the file starts with the directory magic.
fn outer_directory_extent(data: &[u8]) -> Option<Range<usize>> {
    let (start, length) = outer_directory_pair(data)?;
    let end = start.checked_add(length)?;
    let directory = data.get(start..end)?;
    (end == data.len() || directory.starts_with(DIR_MAGIC)).then_some(start..end)
}

pub(crate) fn outer_stream_directory_range(data: &[u8]) -> Option<Range<usize>> {
    let range = outer_directory_extent(data)?;
    directory_descriptors(data.get(range.clone())?, 0, data.len())?
        .next()
        .map(|_| range)
}

pub(crate) fn parse_outer_stream_directory_with_range(
    data: &[u8],
) -> Option<(Range<usize>, InnerDir)> {
    let range = outer_directory_extent(data)?;
    let directory = parse_directory_region(data, 0, range.start, range.len())?;
    Some((range, directory))
}

fn parse_directory_region(
    data: &[u8],
    physical_base: usize,
    dir_offset: usize,
    dir_length: usize,
) -> Option<InnerDir> {
    let dir_end = dir_offset.checked_add(dir_length)?;
    parse_directory(data.get(dir_offset..dir_end)?, physical_base, data.len())
}

fn parse_directory(directory: &[u8], physical_base: usize, storage_len: usize) -> Option<InnerDir> {
    let descriptors: Vec<Descriptor> =
        directory_descriptors(directory, physical_base, storage_len)?.collect();
    (!descriptors.is_empty()).then_some(InnerDir {
        inner: physical_base,
        header_offset: physical_base,
        descriptors,
    })
}

/// The stream descriptors of one directory, or `None` when it does not start
/// with the directory magic. `storage_len` bounds the extents.
///
/// Every byte offset of the directory is a candidate extent-count field. A
/// candidate is a descriptor when its extents tile exactly the logical length
/// that its header states.
fn directory_descriptors(
    directory: &[u8],
    physical_base: usize,
    storage_len: usize,
) -> Option<impl Iterator<Item = Descriptor> + '_> {
    directory.starts_with(DIR_MAGIC).then(|| {
        (stream_desc::EXTENT_COUNT..directory.len()).filter_map(move |count_at| {
            let desc_offset = count_at.checked_sub(stream_desc::EXTENT_COUNT)?;
            let extents = parse_extents(directory, desc_offset, physical_base, storage_len)?;
            Some(Descriptor {
                name: descriptor_name(directory, desc_offset),
                desc_offset,
                extents,
            })
        })
    })
}

fn parse_extents(
    directory: &[u8],
    desc_offset: usize,
    physical_base: usize,
    file_len: usize,
) -> Option<Vec<Extent>> {
    let word = |at| View::u32_be_at(directory, at).map(index_from_u32);
    let count_at = desc_offset.checked_add(stream_desc::EXTENT_COUNT)?;
    let count = word(count_at)?;
    let logical_length = word(desc_offset.checked_add(stream_desc::LOGICAL_STREAM_LENGTH)?)?;
    let stored = directory.len().checked_sub(count_at.checked_add(4)?)?;
    if count == 0 || count > stored.checked_div(extent::LEN)? {
        return None;
    }
    let extents = (0..count).map_while(|index| read_extent_fields(directory, count_at, index));
    tile_extents(extents, logical_length, physical_base, file_len)
}

fn tile_extents(
    extents: impl Iterator<Item = (Extent, u32, u32)>,
    logical_length: usize,
    physical_base: usize,
    file_len: usize,
) -> Option<Vec<Extent>> {
    let mut placed = Vec::new();
    let mut length = 0usize;
    for (extent, log_len, log_off) in extents {
        let phys_len = index_from_u32(extent.phys_len);
        let log_off = index_from_u32(log_off);
        length = length.checked_add(phys_len)?;
        if phys_len == 0
            || log_len != extent.phys_len
            || extent
                .range(physical_base)
                .is_none_or(|held| held.end > file_len)
            || length > logical_length
            || log_off.checked_add(phys_len)? > logical_length
        {
            return None;
        }
        placed.push((log_off, extent));
    }
    placed.sort_by_key(|(log_off, _)| *log_off);
    let mut end = 0usize;
    for (log_off, extent) in &placed {
        if *log_off != end {
            return None;
        }
        end = end.checked_add(index_from_u32(extent.phys_len))?;
    }
    (end == logical_length).then(|| placed.into_iter().map(|(_, extent)| extent).collect())
}

fn read_extent_fields(dirbuf: &[u8], o: usize, index: usize) -> Option<(Extent, u32, u32)> {
    let base = o
        .checked_add(4)?
        .checked_add(extent::LEN.checked_mul(index)?)?;
    Some((
        Extent {
            phys_off: View::u32_be_at(dirbuf, base.checked_add(extent::PHYS_OFF)?)?,
            phys_len: View::u32_be_at(dirbuf, base.checked_add(extent::PHYS_LEN)?)?,
            trailing_word: View::u32_be_at(dirbuf, base.checked_add(extent::TRAILING_WORD)?)?,
        },
        View::u32_be_at(dirbuf, base.checked_add(extent::LOG_LEN)?)?,
        View::u32_be_at(dirbuf, base.checked_add(extent::LOG_OFF)?)?,
    ))
}

/// Read a descriptor's UTF-16LE ASCII stream name from one of its two framed
/// name locations.
///
/// The descriptor tail is a two-byte UTF-16LE terminator followed by one zero
/// padding byte. The name is the complete run of printable ASCII code units
/// immediately before that tail. This end anchor keeps unrelated UTF-16 text
/// elsewhere in the descriptor from becoming the stream name. A `u16le` length
/// cell counting the name and its terminator can precede the name; a cell
/// whose value is itself a printable code unit is not part of the name.
fn descriptor_name(dirbuf: &[u8], ds: usize) -> String {
    struct Utf16Ascii<'a>(&'a [u8]);
    impl std::fmt::Display for Utf16Ascii<'_> {
        fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            for pair in self.0.chunks_exact(2) {
                write!(out, "{}", char::from(pair[0]))?;
            }
            Ok(())
        }
    }
    if let Some(tail_start) = ds.checked_sub(3) {
        if dirbuf.get(tail_start..ds) == Some(&[0, 0, 0]) {
            let mut name_start = tail_start;
            while let Some(pair_start) = name_start.checked_sub(2) {
                if (0x20..0x7f).contains(&dirbuf[pair_start])
                    && pair_start.checked_add(1).and_then(|hi| dirbuf.get(hi)) == Some(&0)
                {
                    name_start = pair_start;
                } else {
                    break;
                }
            }
            if name_start < tail_start
                && View::u16_le_at(dirbuf, name_start).is_some_and(|cell| {
                    tail_start
                        .checked_sub(name_start)
                        .is_some_and(|len| usize::from(cell) == len)
                })
            {
                if let Some(next) = name_start.checked_add(2) {
                    name_start = next;
                }
            }
            let name_bytes = &dirbuf[name_start..tail_start];
            if name_bytes.len() >= 6 {
                return Utf16Ascii(name_bytes).to_string();
            }
        }
    }

    // Older directory headers place an unframed name at ds+0x10. Admit this
    // form only when the name closes with a UTF-16LE terminator and the rest
    // of the header before the extent count is zero.
    let Some(header_name_start) = ds.checked_add(0x10) else {
        return String::new();
    };
    let Some(header_end) = ds.checked_add(stream_desc::EXTENT_COUNT) else {
        return String::new();
    };
    let Some(header_name) = dirbuf.get(header_name_start..header_end) else {
        return String::new();
    };
    let mut name_len = 0_usize;
    while name_len
        .checked_add(1)
        .is_some_and(|hi| hi < header_name.len() && header_name[hi] == 0)
        && (0x20..0x7f).contains(&header_name[name_len])
    {
        let Some(next) = name_len.checked_add(2) else {
            return String::new();
        };
        name_len = next;
    }
    let Some(term_end) = name_len.checked_add(2) else {
        return String::new();
    };
    if name_len < 6
        || header_name.get(name_len..term_end) != Some(&[0, 0])
        || header_name
            .get(term_end..)
            .is_none_or(|rest| rest.iter().any(|byte| *byte != 0))
    {
        return String::new();
    }

    Utf16Ascii(&header_name[..name_len]).to_string()
}

pub(crate) fn outer_container_declarations(
    data: &[u8],
    outer: &InnerDir,
) -> Vec<OuterContainerDeclaration> {
    outer_container_inventory(data, outer).resolved
}

/// The containers that a file declares. A file without an outer directory has
/// no stream that a declaration could name, so it keeps the classes alone.
fn container_inventory(data: &[u8], outer: Option<&InnerDir>) -> OuterContainerInventory {
    match outer {
        Some(outer) => outer_container_inventory(data, outer),
        None => OuterContainerInventory {
            has_declarations: false,
            ..parse_outer_container_declarations(data, |_| None)
        },
    }
}

type OuterInventoryRead<'a> = (OuterContainerInventory, Option<Cow<'a, [u8]>>);

fn outer_container_inventory_charged<'a>(
    ctx: Option<&DecodeContext<'_>>,
    data: &'a [u8],
    outer: &InnerDir,
) -> Result<OuterInventoryRead<'a>, CodecError> {
    let mut data_descriptors = outer
        .descriptors
        .iter()
        .filter(|descriptor| descriptor.name == "Data");
    let Some(data_descriptor) = data_descriptors.next() else {
        return Ok((OuterContainerInventory::default(), None));
    };
    if data_descriptors.next().is_some() {
        return Ok((OuterContainerInventory::default(), None));
    }
    let names = declared_contents::DirectoryNames::new(data, outer);
    let logical = match (
        data_descriptor.logical_extents(outer.inner, data.len()),
        ctx,
    ) {
        (Some(extents), Some(ctx)) => {
            extents.read(ctx, data, "catia_outer_container_declarations")?
        }
        (Some(extents), None) => extents.read_all(data).unwrap_or(Cow::Borrowed(&[])),
        (None, _) => Cow::Borrowed(&[][..]),
    };
    let inventory = parse_outer_container_declarations(&logical, |name| {
        names
            .as_ref()
            .and_then(|names| declared_contents::resolve(data, outer, names, name))
    });
    Ok((inventory, Some(logical)))
}

fn outer_container_inventory(data: &[u8], outer: &InnerDir) -> OuterContainerInventory {
    outer_container_inventory_charged(None, data, outer)
        .map(|(inventory, _)| inventory)
        .unwrap_or_default()
}

#[must_use]
pub(crate) fn outer_container_for_extent<'a>(
    outer: &InnerDir,
    declarations: &'a [OuterContainerDeclaration],
    byte_offset: u64,
    byte_len: u64,
) -> Option<&'a OuterContainerDeclaration> {
    let byte_end = byte_offset.checked_add(byte_len)?;
    let mut containing = declarations.iter().filter(|declaration| {
        outer
            .descriptors
            .iter()
            .filter(|descriptor| descriptor.name == declaration.stream_name)
            .flat_map(|descriptor| &descriptor.extents)
            .any(|extent| {
                extent.range(outer.inner).is_some_and(|held| {
                    u64_from_index(held.start) <= byte_offset
                        && byte_end <= u64_from_index(held.end)
                })
            })
    });
    let declaration = containing.next()?;
    containing.next().is_none().then_some(declaration)
}

const DECLARATION_TABLES: [[u8; 4]; 3] = [
    [0x01, 0x00, 0x03, 0x00],
    [0x01, 0x00, 0x04, 0x00],
    [0x01, 0x00, 0x05, 0x00],
];
const PRIMARY_DECLARATION_TABLE: [u8; 4] = DECLARATION_TABLES[0];
const DECLARATION_PREFIX: &[u8] = b"\x01\x00\x6c\x00\x02\x00\x00\x00";
const CLASS_BLOCK: &[u8] = b"\x02\x00\x81\x20";
const DECLARATION_TERMINAL: &[u8] = b"\x03\x00\xf7\x00\x03\x00\x00\x00";

/// The base class of a declaration whose identifier names the document.
const DOCUMENT_BASE_CLASS: &str = "CATFeatCont";

const INLINE_CONTENT: [u8; 2] = [0xfc, 0x3f];
const FIRST_CONTENT_BLOCK: u16 = 4;

struct FramedDeclaration<'a> {
    class_name: &'a str,
    base_class: &'a str,
    ordinal: u32,
    identifier: [u8; 16],
    stream_key: String,
    primary_table: bool,
    inline_content: bool,
}

fn name_unit_word(name_bytes: usize) -> Option<u32> {
    u32::try_from(name_bytes.div_ceil(8)).ok()?.checked_add(1)
}

fn parse_outer_container_declarations(
    data: &[u8],
    resolve: impl Fn(&str) -> Option<String>,
) -> OuterContainerInventory {
    let mut inventory = OuterContainerInventory::default();
    if data.len() < 72 {
        return inventory;
    }

    for prefix_pos in memchr::memmem::find_iter(data, DECLARATION_PREFIX) {
        let Some(start) = prefix_pos.checked_sub(16) else {
            continue;
        };
        let Some(framed) = framed_declaration(data, start) else {
            continue;
        };
        if framed.base_class == DOCUMENT_BASE_CLASS {
            inventory.document_identities.push(framed.identifier);
        }
        let stream_name = resolve(&framed.stream_key);
        if framed.primary_table || stream_name.is_some() {
            inventory.has_declarations = true;
        }
        if framed.primary_table || framed.inline_content || stream_name.is_some() {
            inventory
                .declared_classes
                .push(framed.class_name.to_owned());
        }
        let Some(stream_name) = stream_name else {
            continue;
        };
        inventory.resolved.push(OuterContainerDeclaration {
            data_offset: start,
            ordinal: framed.ordinal,
            class_name: framed.class_name.to_owned(),
            base_class: framed.base_class.to_owned(),
            stream_name,
        });
    }
    let selected_streams = inventory
        .resolved
        .iter()
        .map(|declaration| declaration.stream_name.as_str())
        .collect::<HashSet<_>>();
    if selected_streams.len() != inventory.resolved.len() {
        inventory.resolved.clear();
    }
    inventory
}

fn framed_declaration(data: &[u8], start: usize) -> Option<FramedDeclaration<'_>> {
    let table = data.get(start.checked_add(8)?..start.checked_add(12)?)?;
    if !DECLARATION_TABLES
        .iter()
        .any(|admitted| admitted.as_slice() == table)
    {
        return None;
    }
    if data.get(start.checked_add(16)?..start.checked_add(24)?) != Some(DECLARATION_PREFIX)
        || data.get(start.checked_add(28)?..start.checked_add(32)?) != Some(&[0, 0, 0, 0])
        || data.get(start.checked_add(32)?..start.checked_add(36)?) != Some(CLASS_BLOCK)
    {
        return None;
    }
    let names_start = start.checked_add(40)?;
    let (class_name, base_class, consumed) = declaration_names(data.get(names_start..)?)?;
    let name_units = name_unit_word(consumed)?;
    if View::u32_le_at(data, start.checked_add(36)?)? != name_units {
        return None;
    }
    let padded = usize::try_from(name_units.checked_sub(1)?)
        .ok()?
        .checked_mul(8)?;
    let terminal = names_start.checked_add(padded)?;
    let names = data.get(names_start..terminal)?;
    if names[consumed..].iter().any(|byte| *byte != 0) {
        return None;
    }
    let uuid_at = terminal.checked_add(DECLARATION_TERMINAL.len())?;
    if data.get(terminal..uuid_at) != Some(DECLARATION_TERMINAL) {
        return None;
    }
    let uuid_end = uuid_at.checked_add(16)?;
    let uuid = data.get(uuid_at..uuid_end)?;
    let (word0, first, middle, last) = View::u32_be_at(uuid, 0)
        .zip(View::u32_be_at(uuid, 4))
        .zip(View::u32_be_at(uuid, 8))
        .zip(View::u32_be_at(uuid, 12))
        .map(|(((word0, first), middle), last)| (word0, first, middle, last))?;
    Some(FramedDeclaration {
        class_name,
        base_class,
        ordinal: View::u32_le_at(data, start.checked_add(12)?)?,
        identifier: *uuid.first_chunk()?,
        stream_key: format!("{word0:x}_{first:x}_{middle:08x}_{last:x}"),
        primary_table: table == PRIMARY_DECLARATION_TABLE.as_slice(),
        inline_content: stores_inline_content(data, start, uuid_end).unwrap_or(false),
    })
}

fn stores_inline_content(data: &[u8], start: usize, at: usize) -> Option<bool> {
    let units = |units: u32| usize::try_from(units).ok()?.checked_mul(8);
    let length = units(View::u32_le_at(data, start.checked_add(4)?)?)?;
    let blocks = View::u16_le_at(data, start.checked_add(10)?)?;
    let mut at = at.checked_sub(start)?;
    let mut inline = false;
    for block in FIRST_CONTENT_BLOCK..=blocks {
        let head = start.checked_add(at)?;
        if View::u16_le_at(data, head)? != block {
            return None;
        }
        inline |= data.get(head.checked_add(2)?..head.checked_add(4)?)? == INLINE_CONTENT;
        at = at.checked_add(units(View::u32_le_at(data, head.checked_add(4)?)?)?)?;
    }
    Some(inline && at == length)
}

fn declaration_names(data: &[u8]) -> Option<(&str, &str, usize)> {
    let first_end = data.iter().position(|byte| *byte == 0)?;
    let second_start = first_end.checked_add(1)?;
    let second_len = data
        .get(second_start..)?
        .iter()
        .position(|byte| *byte == 0)?;
    if first_end == 0 || second_len == 0 {
        return None;
    }
    let second_end = second_start.checked_add(second_len)?;
    let first = data.get(..first_end)?;
    let second = data.get(second_start..second_end)?;
    if !first.iter().chain(second).all(u8::is_ascii_graphic) {
        return None;
    }
    Some((
        std::str::from_utf8(first).ok()?,
        std::str::from_utf8(second).ok()?,
        second_end.checked_add(1)?,
    ))
}

/// Reconstruct the logical BREP buffer: the uniquely largest canonical
/// `MainDataStream` followed by the uniquely largest canonical `SurfacicReps`
/// ([spec §3.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#34-nested-container-stream-directory)). The BREP view requires both. A directory that
/// catalogues the BREP body carries both canonical streams; the contiguous-body
/// exception has neither. The main-only view retains its own buffer.
fn brep_stream(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    dir: &InnerDir,
) -> Result<(Option<Vec<u8>>, Option<MainDataStream>), CodecError> {
    let Some(mut out) = main_data_stream(ctx, data, dir)? else {
        return Ok((None, None));
    };
    let main_length = out.len();
    let Some(surf) = unique_largest_descriptor(
        dir.descriptors
            .iter()
            .filter(|descriptor| descriptor.name == STREAM_SURFACIC_REPS),
    ) else {
        return Ok((None, Some(MainDataStream::Standalone(out))));
    };
    if let Some(extents) = surf.logical_extents(dir.inner, data.len()) {
        ctx.retain_bytes(u64_from_index(extents.len()), "catia_brep_surface_bytes")?;
        extents
            .append_to(&mut out, data)
            .ok_or_else(|| CodecError::malformed("CATIA stream extent is outside the image"))?;
    }
    Ok((Some(out), Some(MainDataStream::BrepPrefix(main_length))))
}

fn main_data_stream(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    dir: &InnerDir,
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some(main) = unique_largest_descriptor(
        dir.descriptors
            .iter()
            .filter(|descriptor| descriptor.name == STREAM_MAIN_DATA),
    ) else {
        return Ok(None);
    };
    let extents = main.logical_extents(dir.inner, data.len());
    let length = extents.as_ref().map_or(0, LogicalExtents::len);
    ctx.retain_bytes(u64_from_index(length), "catia_logical_stream_bytes")?;
    let bytes = extents.and_then(|extents| extents.read_all(data));
    Ok(Some(bytes.map(Cow::into_owned).unwrap_or_default()))
}

const PER_CONTAINER_METADATA_STREAMS: [&str; 2] = ["CATPropertySets", "CATStorageProperty"];

fn outer_stream_ambiguities(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    outer: Option<&InnerDir>,
) -> Result<usize, CodecError> {
    let Some(outer) = outer else {
        return Ok(0);
    };
    let mut by_name = std::collections::BTreeMap::<&str, Vec<&Descriptor>>::new();
    for descriptor in &outer.descriptors {
        if !descriptor.name.is_empty()
            && !PER_CONTAINER_METADATA_STREAMS.contains(&descriptor.name.as_str())
        {
            by_name
                .entry(descriptor.name.as_str())
                .or_default()
                .push(descriptor);
        }
    }
    let mut count = 0_usize;
    for descriptors in by_name.into_values() {
        if descriptors.len() > 1 && descriptors_differ(ctx, data, outer.inner, &descriptors)? {
            count = count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("outer stream ambiguity count overflows"))?;
        }
    }
    Ok(count)
}

fn descriptors_differ(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    inner: usize,
    descriptors: &[&Descriptor],
) -> Result<bool, CodecError> {
    let Some((first, rest)) = descriptors.split_first() else {
        return Ok(false);
    };
    let first_len = first.logical_length();
    if rest.iter().any(|desc| desc.logical_length() != first_len) {
        return Ok(true);
    }
    let extent_key = |desc: &Descriptor| -> Vec<(u32, u32)> {
        desc.extents
            .iter()
            .map(|extent| (extent.phys_off, extent.phys_len))
            .collect()
    };
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(extent_key(first));
    let mut first_bytes: Option<Cow<'_, [u8]>> = None;
    for desc in rest {
        if !seen.insert(extent_key(desc)) {
            continue;
        }
        let base = match first_bytes.as_ref() {
            Some(bytes) => bytes,
            None => {
                let Some(extents) = first.logical_extents(inner, data.len()) else {
                    return Ok(true);
                };
                if extents.contiguous_range().is_none() {
                    ctx.retain_bytes(first_len, "catia_outer_stream_compare")?;
                }
                let Some(bytes) = extents.read_all(data).filter(|b| !b.is_empty()) else {
                    return Ok(true);
                };
                first_bytes.insert(bytes)
            }
        };
        let Some(extents) = desc.logical_extents(inner, data.len()) else {
            return Ok(true);
        };
        if extents.contiguous_range().is_none() {
            ctx.retain_bytes(desc.logical_length(), "catia_outer_stream_compare")?;
        }
        let Some(bytes) = extents.read_all(data).filter(|b| !b.is_empty()) else {
            return Ok(true);
        };
        if bytes.as_ref() != base.as_ref() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn unique_largest_descriptor<'a>(
    descriptors: impl IntoIterator<Item = &'a Descriptor>,
) -> Option<&'a Descriptor> {
    let mut selected = None;
    let mut selected_length = 0_u64;
    let mut equal_count = 0_usize;
    for descriptor in descriptors {
        let logical_length = descriptor.logical_length();
        if selected.is_none() || logical_length > selected_length {
            selected = Some(descriptor);
            selected_length = logical_length;
            equal_count = 1;
        } else if logical_length == selected_length {
            let next = equal_count.checked_add(1)?;
            equal_count = next;
        }
    }
    (equal_count == 1).then_some(selected).flatten()
}

pub(crate) fn scan_bytes<'a>(
    ctx: &DecodeContext<'_>,
    data: impl Into<Cow<'a, [u8]>>,
) -> Result<ContainerScan<'a>, CodecError> {
    let data = data.into();
    if data.get(..OUTER_MAGIC.len()) != Some(OUTER_MAGIC.as_slice()) {
        return Err(CodecError::WrongFormat(
            "missing V5_CFV2 container magic".to_owned(),
        ));
    }
    let outer_dir_offset = View::u32_be_at(&data, outer_hdr::DIRECTORY_OFFSET)
        .ok_or_else(|| CodecError::malformed("truncated outer directory offset"))?;
    let outer_dir_length = View::u32_be_at(&data, outer_hdr::DIRECTORY_LENGTH)
        .ok_or_else(|| CodecError::malformed("truncated outer directory length"))?;

    let outer = parse_outer_stream_directory(&data);
    let (inner, nested_store_bounded) = nested_store::select_status(&data, outer.as_ref());
    let (brep, main_data_stream) = match inner.as_ref() {
        Some(dir) => brep_stream(ctx, &data, dir)?,
        None => (None, None),
    };
    let main_bytes = match main_data_stream.as_ref() {
        Some(MainDataStream::BrepPrefix(length)) => {
            brep.as_deref().and_then(|bytes| bytes.get(..*length))
        }
        Some(MainDataStream::Standalone(bytes)) => Some(bytes.as_slice()),
        None => None,
    };
    let outer_body = outer_body_range(&data);
    let storage =
        storage_properties_in_segments(&data, &finjpl_segments(&BodyExtent::whole(data.as_ref())));
    let finjpl_segments = match outer_body.as_ref() {
        Some(body) => finjpl_segments(body),
        None => Vec::new(),
    };
    let (preview, preview_unreadable) = preview_image_status(&data, outer.as_ref());
    let summary = summary_information(&data, outer.as_ref());
    let outer_stream_ambiguities = outer_stream_ambiguities(ctx, &data, outer.as_ref())?;
    let (outer_container_inventory, preloaded_data) = match outer.as_ref() {
        Some(outer) => outer_container_inventory_charged(Some(ctx), &data, outer)?,
        None => (container_inventory(&data, None), None),
    };

    let mut census = Census {
        e5_markers: outer_body
            .as_ref()
            .map_or(0, |body| count_subslice(body.bytes(), E5_MARKER)),
        ..Default::default()
    };
    if let Some(b) = main_bytes {
        let fbb_ranges = fbb_run_ranges(b);
        census.fbb_runs = fbb_ranges.len();
        census.fbb_face_rows = fbb_ranges
            .iter()
            .filter_map(|range| {
                range
                    .end
                    .checked_sub(range.start)
                    .and_then(|len| len.checked_div(fbb_row::LEN))
            })
            .sum();
        census.edge_delimiters = count_subslice(b, EDGE_DELIMITER);
        census.vertex_markers = count_subslice(b, &VERTEX_ROW);
    }

    let document_kind = classify_v5_with_outer(
        Some(ctx),
        &data,
        outer.as_ref(),
        &outer_container_inventory.declared_classes,
        preloaded_data.as_deref(),
        || inner.as_ref().is_some_and(catalogs_part_stream),
    )?;
    let mut scan_notes = Vec::new();
    if preview_unreadable {
        scan_notes.push(ScanNote::PreviewUnreadable);
    }
    if storage.document_name_ambiguous {
        scan_notes.push(ScanNote::DocumentNameAmbiguous);
    }
    if nested_store_bounded {
        scan_notes.push(ScanNote::NestedStoreBounded);
    }
    if outer_stream_ambiguities > 0 {
        scan_notes.push(ScanNote::OuterStreamAmbiguous(outer_stream_ambiguities));
    }

    Ok(ContainerScan {
        data,
        outer_dir_offset,
        outer_dir_length,
        outer,
        inner,
        brep,
        main_data_stream,
        preview,
        summary,
        scan_notes,
        external_references: storage.external_references,
        document_name: storage.document_name,
        finjpl_segments,
        outer_container_declarations: outer_container_inventory.resolved,
        has_outer_container_declarations: outer_container_inventory.has_declarations,
        census,
        document_kind,
        visualization_tables: std::sync::OnceLock::new(),
    })
}

#[cfg(test)]
mod naming_tests;

#[cfg(test)]
mod store_tests;

#[cfg(test)]
mod stream_tests;

#[cfg(test)]
mod tests;
