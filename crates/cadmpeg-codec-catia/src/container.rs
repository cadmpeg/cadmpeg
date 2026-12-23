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

pub(crate) mod body_selection;
pub(crate) mod scene_tree;

use cadmpeg_core::decode::{index_from_u32, u64_from_index};

use cadmpeg_core::container::{CompressionMethod, ContainerRole, EntryStorage, VerbatimLabel};

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroU32;
use std::ops::Range;

use cadmpeg_core::bytes::{find, find_from};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::ContainerSummary;

use crate::families::e5::early_form::{self, EarlyRecords};
use crate::families::standard::point_run::PointRunSolid;
use crate::layout::extent_struct as extent;
use crate::layout::fbb_face_row as fbb_row;
use crate::layout::outer_header as outer_hdr;
use crate::layout::stream_descriptor_header as stream_desc;
use crate::variant::Variant;
use crate::wire::records::SourceExtent;

mod declared_contents;
pub(crate) mod nested_store;

/// The outer and inner container magic.
pub(crate) const OUTER_MAGIC: &[u8; 8] = &outer_hdr::MAGIC_VALUE;
/// The nested-container stream-directory magic.
pub(crate) const DIR_MAGIC: &[u8; 16] = b"CATIA_V5 CB0001\0";
/// Marker opening a FINJPL named outer-body segment.
const FINJPL_MARKER: &[u8; 8] = &crate::layout::token::NAMED_STREAM_BLOCK;

/// Semantic family of a FINJPL segment's big-endian type word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinjplKind {
    /// `CATStorageProperty` carrier.
    Storage,
    /// `CATProjectFlags` or `CATSummaryInformation` carrier.
    ProjectFlags,
    /// Manufacturer, OSMX, preview, or other named block.
    Other,
}

/// One FINJPL segment bounded by the next marker or the supplied body end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinjplSegment {
    /// Complete byte range beginning at the marker.
    pub(crate) range: Range<usize>,
    /// Big-endian type word immediately following the marker.
    pub(crate) type_word: u32,
    /// Primary length-prefixed ASCII block name, when present.
    pub(crate) name: Option<String>,
}

impl FinjplSegment {
    /// Classified type family.
    pub(crate) fn kind(&self) -> FinjplKind {
        match self.type_word {
            0x0000_0080 | 0x0000_0082 | 0x0000_0084 | 0x0000_0086 | 0x0000_008e | 0x0000_0090
            | 0x0000_0092 => FinjplKind::Storage,
            0x0101_0001..=0x0101_0003 => FinjplKind::ProjectFlags,
            _ => FinjplKind::Other,
        }
    }
}

/// One complete JPEG preview embedded in a summary-information segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewImage {
    /// Exact file range from JPEG SOI through EOI.
    pub(crate) range: Range<usize>,
    /// Pixel width from the JPEG start-of-frame segment.
    pub(crate) width: u16,
    /// Pixel height from the JPEG start-of-frame segment.
    pub(crate) height: u16,
    /// Component count from the JPEG start-of-frame segment.
    pub(crate) components: u8,
}

/// CATIA application version stored by the summary-information record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastSaveVersion {
    /// CATIA generation number.
    pub(crate) version: u16,
    /// CATIA release number.
    pub(crate) release: u16,
    /// Installed service-pack number.
    pub(crate) service_pack: u16,
    /// Installed hot-fix number.
    pub(crate) hot_fix: u16,
    /// Source build-date string.
    pub(crate) build_date: String,
}

/// One external CATIA document named by a storage-property record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalReference {
    /// File offset of the length-prefixed target string.
    pub(crate) offset: usize,
    /// Referenced CATIA document name or path.
    pub(crate) target: String,
}

#[derive(Debug, Default)]
struct OuterContainerInventory {
    has_declarations: bool,
    declared_classes: Vec<String>,
    resolved: Vec<OuterContainerDeclaration>,
}

/// One model-container declaration from the outer `Data` logical stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OuterContainerDeclaration {
    /// Byte offset within the reconstructed `Data` stream.
    pub(crate) data_offset: usize,
    /// Source ordinal stored by the declaration.
    pub(crate) ordinal: u32,
    /// Concrete container class.
    pub(crate) class_name: String,
    /// Declared base container class.
    pub(crate) base_class: String,
    /// UUID-derived outer stream name selected by the declaration.
    pub(crate) stream_name: String,
}

/// A body extent proved to lie inside the container image it indexes.
///
/// The outer directory declares where the body ends. A declared end past the
/// end of the image is an inconsistency in bytes that are present, and no
/// constructor of this type admits one: the type cannot state an overrun, so a
/// scan over it never reads a silently shortened region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BodyExtent<'a> {
    image: &'a [u8],
    range: Range<usize>,
}

impl<'a> BodyExtent<'a> {
    /// The complete image.
    #[must_use]
    pub(crate) fn whole(image: &'a [u8]) -> Self {
        Self {
            range: 0..image.len(),
            image,
        }
    }

    /// The body between a declared outer-directory length and offset.
    ///
    /// A length above the offset declares no outer body.
    fn before_directory(image: &'a [u8], directory: &Range<usize>) -> Option<Self> {
        Self::bounded(image, directory.len(), directory.start)
    }

    /// The image from `start` through its end.
    fn tail_from(image: &'a [u8], start: usize) -> Option<Self> {
        (start <= image.len()).then_some(Self {
            image,
            range: start..image.len(),
        })
    }

    /// `[start, end)` when that range lies inside the image.
    fn bounded(image: &'a [u8], start: usize, end: usize) -> Option<Self> {
        (start <= end && end <= image.len()).then_some(Self {
            image,
            range: start..end,
        })
    }

    /// The proved byte range within the image.
    #[must_use]
    fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The bytes of the extent.
    #[must_use]
    fn bytes(&self) -> &'a [u8] {
        &self.image[self.range.start..self.range.end]
    }
}

/// Split FINJPL segments within a bounded outer-body extent.
pub(crate) fn finjpl_segments(body: &BodyExtent<'_>) -> Vec<FinjplSegment> {
    let data = body.image;
    let body_start = body.range.start;
    let end = body.range.end;
    if body_start >= end {
        return Vec::new();
    }

    let positions = memchr::memmem::find_iter(&data[body_start..end], FINJPL_MARKER)
        .map(|relative| body_start + relative)
        .collect::<Vec<_>>();
    let mut segments = Vec::new();
    for (index, &pos) in positions.iter().enumerate() {
        let Some(type_word) = View::u32_be_at(data, pos + FINJPL_MARKER.len()) else {
            continue;
        };
        let segment_end = positions.get(index + 1).copied().unwrap_or(end);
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
    let length = View::u32_be_at(data, pos + 12).and_then(|value| usize::try_from(value).ok())?;
    let start = pos.checked_add(17)?;
    let name_end = start.checked_add(length)?;
    if data.get(pos + 16) != Some(&0) || name_end > end {
        return None;
    }
    let value = data.get(start..name_end)?;
    if value.is_empty() || !value.iter().all(|byte| matches!(byte, 0x20..=0x7e)) {
        return None;
    }
    let value = std::str::from_utf8(value).ok()?;
    Some(value.to_owned())
}

/// Extract length-closed JPEG previews from `CATSummaryInformation` FINJPL
/// segments. JPEG marker framing supplies both dimensions and the exact image
/// boundary; incidental JPEG signatures outside this segment family are ignored.
pub(crate) fn preview_images(data: &[u8]) -> Vec<PreviewImage> {
    let segments = finjpl_segments(&BodyExtent::whole(data));
    preview_images_in_segments(data, &segments)
}

fn preview_images_in_segments(data: &[u8], segments: &[FinjplSegment]) -> Vec<PreviewImage> {
    let mut previews = Vec::new();
    for segment in segments
        .iter()
        .filter(|segment| segment.type_word == 0x0101_0003)
    {
        let bytes = &data[segment.range.clone()];

        let mut walk = JpegCandidateWalk::new(bytes);
        let mut selected = None;
        let mut ambiguous = false;
        for (start, signature) in bytes.windows(3).enumerate() {
            if signature != [0xff, 0xd8, 0xff] {
                continue;
            }
            if let Some((end, width, height, components)) = walk.extent(start) {
                if selected.is_some() {
                    ambiguous = true;
                    break;
                }
                selected = Some(PreviewImage {
                    range: segment.range.start + start..segment.range.start + end,
                    width,
                    height,
                    components,
                });
            }
        }
        if !ambiguous {
            if let Some(preview) = selected {
                previews.push(preview);
            }
        }
    }
    previews
}

/// Decode the unique `LastSaveVersion` tuple from summary-information segments.
/// Repeated identical copies collapse to one value; conflicting copies reject
/// the version instead of selecting by position.
#[cfg(test)]
fn last_save_version(data: &[u8]) -> Option<LastSaveVersion> {
    let segments = finjpl_segments(&BodyExtent::whole(data));
    last_save_version_in_segments(data, &segments)
}

fn last_save_version_in_segments(
    data: &[u8],
    segments: &[FinjplSegment],
) -> Option<LastSaveVersion> {
    let mut versions = Vec::new();
    for segment in segments
        .iter()
        .filter(|segment| segment.type_word == 0x0101_0003)
    {
        if let Some(version) = parse_last_save_version(&data[segment.range.clone()]) {
            versions.push(version);
        }
    }
    versions.dedup();
    (versions.len() == 1).then(|| versions.remove(0))
}

struct StorageProperties {
    external_references: Vec<ExternalReference>,
    document_name: Option<String>,
}

enum StorageProperty {
    External { offset: usize, target: String },
    Identity { name: String },
}

/// Enumerate external-document references. The file's own zero-identifier name is omitted.
pub(crate) fn external_references(data: &[u8]) -> Vec<ExternalReference> {
    storage_properties(data).external_references
}

/// Save-time document name when the file stores exactly one zero-identifier block.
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
                    external_references.push(ExternalReference {
                        offset: offset + segment.range.start,
                        target,
                    });
                }
                Some(StorageProperty::Identity { name }) => identities.push(name),
                None => {}
            }
        }
    }
    let document_name = match identities.as_slice() {
        [name] if !name.is_empty() => Some(name.clone()),
        _ => None,
    };
    StorageProperties {
        external_references,
        document_name,
    }
}

fn parse_storage_property(data: &[u8], start: usize) -> Option<StorageProperty> {
    let mut at = start;
    (length_prefixed_ascii(data, &mut at)? == "CATStorageProperty").then_some(())?;
    (data.get(at..at + 6) == Some(&[0x80, 0x01, 0, 0, 0, 0])).then_some(())?;
    at += 6;
    (data.get(at..at + 9) == Some(&[0x22, 0x0c, 0, 0, 0, 0x34, 0x01, 0x01, 0x00])).then_some(())?;
    at += 9;
    (length_prefixed_ascii(data, &mut at)? == "CATUnicodeString").then_some(())?;
    (data.get(at..at + 6) == Some(&[0xa0, 0x02, 0, 0, 0, 0])).then_some(())?;
    at += 6;
    (length_prefixed_ascii(data, &mut at)? == "CATIA").then_some(())?;
    (data.get(at) == Some(&0x9f)).then_some(())?;
    at += 1;
    (data.get(at..at + 6) == Some(&[0xa0, 0x02, 0, 0, 0, 0])).then_some(())?;
    at += 6;
    let target_offset = at;
    let target = length_prefixed_ascii(data, &mut at)?;
    (data.get(at) == Some(&0x9f)).then_some(())?;
    let tail = at + 1;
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
    data.get(at..at + 2) == Some(&[0x3b, 0x10])
        && data
            .get(at + 2..at + 18)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
}

fn null_pointer_atom(data: &[u8], at: usize) -> bool {
    if data.get(at) != Some(&0x00) {
        return false;
    }
    let mut cursor = at + 1;
    length_prefixed_ascii(data, &mut cursor) == Some("__NULL_POINTER")
}

/// Tag byte plus one-byte length that precede a length-prefixed ASCII string.
const LENGTH_PREFIXED_ASCII_HEADER: Option<NonZeroU32> = NonZeroU32::new(2);

fn length_prefixed_ascii<'a>(data: &'a [u8], at: &mut usize) -> Option<&'a str> {
    (data.get(*at) == Some(&0x34)).then_some(())?;
    let length = usize::from(*data.get(*at + 1)?);
    let start = (*at).checked_add(2)?;
    let end = start.checked_add(length)?;
    let value = data.get(start..end)?;
    *at = end;
    value
        .is_ascii()
        .then(|| std::str::from_utf8(value).ok())
        .flatten()
}

fn is_catia_document_name(value: &str) -> bool {
    [".catpart", ".catproduct", ".catshape", ".cgr"]
        .iter()
        .any(|extension| {
            value.len() >= extension.len()
                && value[value.len() - extension.len()..].eq_ignore_ascii_case(extension)
        })
}

fn parse_last_save_version(data: &[u8]) -> Option<LastSaveVersion> {
    let parsed = (|| {
        Some((
            tagged_ascii(data, b"<Version>", b"/<Version>")?
                .parse()
                .ok()?,
            tagged_ascii(data, b"<Release>", b"/<Release>")?
                .parse()
                .ok()?,
            tagged_ascii(data, b"<ServicePack>", b"/<ServicePack>")?
                .parse()
                .ok()?,
            tagged_ascii(data, b"<HotFix>", b"/<HotFix>")?
                .parse()
                .ok()?,
            tagged_ascii(data, b"<BuildDate>", b"/<BuildDate>")?,
        ))
    })();
    let (version, release, service_pack, hot_fix, build_date) = parsed?;
    let build_date = build_date.to_owned();
    Some(LastSaveVersion {
        version,
        release,
        service_pack,
        hot_fix,
        build_date,
    })
}

fn tagged_ascii<'a>(data: &'a [u8], open: &[u8], close: &[u8]) -> Option<&'a str> {
    let start = find(data, open)? + open.len();
    let relative_end = find(&data[start..], close)?;
    let value = data.get(start..start + relative_end)?;
    value
        .is_ascii()
        .then(|| std::str::from_utf8(value).ok())
        .flatten()
}

/// Marker walks over every JPEG candidate of one segment in linear total work.
///
/// A walk's outcome depends only on its position, its phase (at a marker
/// prefix or inside a fill-byte run), whether it is in entropy-coded data and
/// whether it has seen a frame header. Positions strictly increase, so every
/// state a failed walk passed through is recorded and later walks stop on
/// reaching one. Successful walks record nothing; the caller stops at the
/// second.
struct JpegCandidateWalk<'a> {
    data: &'a [u8],
    failed: Vec<u8>,
    trail: Vec<(usize, u8)>,
    #[cfg(test)]
    steps: usize,
}

impl<'a> JpegCandidateWalk<'a> {
    const MARKER_PREFIX: u8 = 0;
    const FILL_RUN: u8 = 4;

    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            failed: Vec::new(),
            trail: Vec::new(),
            #[cfg(test)]
            steps: 0,
        }
    }

    fn extent(&mut self, start: usize) -> Option<(usize, u16, u16, u8)> {
        self.trail.clear();
        let extent = self.walk(start);
        if extent.is_none() && !self.trail.is_empty() {
            if self.failed.is_empty() {
                self.failed = vec![0; self.data.len()];
            }
            for &(at, state) in &self.trail {
                self.failed[at] |= state;
            }
        }
        extent
    }

    fn visit(&mut self, at: usize, phase: u8, in_entropy: bool, has_frame: bool) -> Option<()> {
        #[cfg(test)]
        {
            self.steps += 1;
        }
        let state = 1u8 << (phase + u8::from(in_entropy) + 2 * u8::from(has_frame));
        if self
            .failed
            .get(at)
            .is_some_and(|failed| failed & state != 0)
        {
            return None;
        }
        self.trail.push((at, state));
        Some(())
    }

    fn walk(&mut self, start: usize) -> Option<(usize, u16, u16, u8)> {
        let data = self.data;
        if data.get(start..start + 2) != Some(&[0xff, 0xd8]) {
            return None;
        }
        let mut at = start + 2;
        let mut frame = None;
        let mut in_entropy = false;
        while at + 1 < data.len() {
            self.visit(at, Self::MARKER_PREFIX, in_entropy, frame.is_some())?;
            if data[at] != 0xff {
                if in_entropy {
                    at += 1;
                    continue;
                }
                return None;
            }
            at += 1;
            while data.get(at) == Some(&0xff) {
                self.visit(at, Self::FILL_RUN, in_entropy, frame.is_some())?;
                at += 1;
            }
            let marker = *data.get(at)?;
            at += 1;
            if in_entropy && marker == 0x00 {
                continue;
            }
            if marker == 0xd9 {
                let (width, height, components) = frame?;
                return Some((at, width, height, components));
            }
            if matches!(marker, 0x01 | 0xd0..=0xd8) {
                continue;
            }
            let length = usize::from(View::u16_be_at(data, at)?);
            if length < 2 {
                return None;
            }
            let payload = at + 2;
            let end = at.checked_add(length)?;
            if end > data.len() {
                return None;
            }
            if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                if length < 8 {
                    return None;
                }
                let width = View::u16_be_at(data, payload + 3)?;
                let height = View::u16_be_at(data, payload + 1)?;
                let components = data[payload + 5];
                let expected_length = 8usize.checked_add(3usize.checked_mul(components.into())?)?;
                if width == 0
                    || height == 0
                    || components == 0
                    || length != expected_length
                    || frame.is_some()
                {
                    return None;
                }
                frame = Some((width, height, components));
            }
            in_entropy = marker == 0xda;
            at = end;
        }
        None
    }
}

/// Locate the coherent E5 record stream in the outer-body preamble or a FINJPL segment.
///
/// The candidate range is the complete preamble or complete FINJPL segment. A
/// candidate must contain at least ten stride-valid records. The preamble wins
/// when coherent; otherwise the segment with the largest valid walk wins, with
/// storage type `0x0000_008e` breaking ties. An unresolved tie rejects E5
/// selection.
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

/// Eight-byte fill run stated for `fill_ff` and for `hdr_flags`.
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

fn outer_body_range(data: &[u8]) -> Option<BodyExtent<'_>> {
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
        .then(|| BodyExtent::tail_from(data, outer_hdr::FILL_FF))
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
        .map_or(range.end, |relative| start + relative);
    Some(start..end)
}

fn e5_record_stream_in_segments(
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
        // A segment that starts before the preamble belongs to the outer body
        // but is not an E5 candidate. Letting it compete would replace, or
        // tie away, the walk the declared preamble already selected.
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
fn coherent_e5_record_count(data: &[u8]) -> usize {
    let mut best = 0;
    let mut search = 0;
    while search < data.len() {
        if let Some(end) = e5_frame_end(data, search).filter(|_| data[search + 2] != 0x03) {
            search = end;
            continue;
        }
        let Some(relative) = memchr::memmem::find(&data[search..], E5_MARKER) else {
            break;
        };
        let start = search + relative;
        let (count, consumed) = e5_record_walk_count(data, start);
        best = best.max(count);
        search = consumed.max(start + 1);
    }
    best
}

/// Frame kinds whose payload layout the record class alone selects.
const E5_RECORD_KINDS: [u8; 4] = [0x03, 0x13, 0x43, 0x53];
/// Frame kinds of a template record, which is not a record of the model.
const E5_TEMPLATE_KINDS: [u8; 2] = [0x83, 0xc3];

/// Return every record frame in a bounded stream region.
///
/// The inventory is every valid `E5 0D` frame of an [`E5_RECORD_KINDS`] kind.
/// Route selection uses [`coherent_e5_record_count`] because it needs a
/// contiguous declared-stride walk of kind-`0x03` frames.
pub(crate) fn all_e5_record_spans(data: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    all_e5_frame_spans(data).filter(|range| E5_RECORD_KINDS.contains(&data[range.start + 2]))
}

/// Return every record frame and every template frame in a bounded stream
/// region. A template frame starts at the end of the previous frame; a template
/// marker elsewhere is payload.
pub(crate) fn all_e5_frame_spans(data: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut search = 0;
    std::iter::from_fn(move || loop {
        let relative = memchr::memmem::find(data.get(search..)?, &E5_MARKER[..2])?;
        let start = search + relative;
        let Some(end) = e5_frame_end(data, start) else {
            search = start + 1;
            continue;
        };
        if relative == 0 || E5_RECORD_KINDS.contains(&data[start + 2]) {
            search = end;
            return Some(start..end);
        }
        search = start + 1;
    })
}

fn e5_record_walk_count(data: &[u8], start: usize) -> (usize, usize) {
    let mut count = 0;
    let mut position = start;
    let mut consumed = start;
    loop {
        if !e5_marker_at(data, position) {
            break;
        }
        let Some(end) = e5_frame_end(data, position) else {
            break;
        };
        count += 1;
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
            // A complete row ends within the byte slice.
            position += 15;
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
    let header = data.get(position..position.checked_add(13)?)?;
    if header[..2] != E5_MARKER[..2]
        || !(E5_RECORD_KINDS.contains(&header[2]) || E5_TEMPLATE_KINDS.contains(&header[2]))
    {
        return None;
    }
    let size = usize::from(View::u16_le_at(header, 5)?);
    let end = position.checked_add(size.checked_add(13)?)?;
    (end <= data.len()).then_some(end)
}

fn e5_marker_at(data: &[u8], position: usize) -> bool {
    let Some(end) = position.checked_add(E5_MARKER.len()) else {
        return false;
    };
    data.get(position..end) == Some(E5_MARKER.as_slice())
}

fn vertex_row_at(data: &[u8], position: usize) -> bool {
    let Some(row_end) = position.checked_add(15) else {
        return false;
    };
    data.get(position..row_end)
        .is_some_and(|row| row[..3] == [0x05, 0x08, 0x01])
}

/// Standard-nested BREP-spine markers used for variant identification.
const EDGE_DELIMITER: &[u8; 8] = &[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00];
const VERTEX_MARKER: &[u8; 3] = &[0x05, 0x08, 0x01];
pub(crate) const E5_MARKER: &[u8; 3] = &[0xe5, 0x0d, 0x03];

/// One physical extent of a logical stream. `phys_off` is measured from the
/// directory's physical storage base.
#[derive(Debug, Clone)]
struct Extent {
    /// Physical byte offset from the storage base.
    phys_off: u32,
    /// Physical byte length of this extent.
    phys_len: u32,
    /// Raw ordinal/reserved word; stream reconstruction does not use it.
    trailing_word: u32,
}

/// One catalogued logical stream.
#[derive(Debug, Clone)]
pub(crate) struct Descriptor {
    /// UTF-16LE ASCII name (`MainDataStream`, `SurfacicReps`, …).
    name: String,
    /// Offset of the descriptor header within the directory region.
    desc_offset: usize,
    /// Physical extents, in `log_off` order.
    extents: Vec<Extent>,
}

impl Descriptor {
    /// Logical stream length from the physical extents.
    fn logical_length(&self) -> u64 {
        self.extents
            .iter()
            .map(|extent| u64::from(extent.phys_len))
            .sum()
    }
}

/// A parsed stream directory. The storage base is zero for the outer directory
/// and for a nested store that the outer stream holds in several extents. It is
/// the nested `V5_CFV2` offset for a store in one extent.
#[derive(Debug, Clone)]
pub(crate) struct InnerDir {
    /// Physical storage base of the extents.
    pub(crate) inner: usize,
    /// File offset of the `V5_CFV2` magic of this store.
    pub(crate) header_offset: usize,
    /// Catalogued streams.
    pub(crate) descriptors: Vec<Descriptor>,
}

/// Census counts used for variant identification and reporting.
#[derive(Debug, Clone, Default)]
pub(crate) struct Census {
    /// Contiguous stride-8 FBB runs in the BREP stream.
    pub(crate) fbb_runs: usize,
    /// Stride-8 FBB face rows in the BREP stream.
    pub(crate) fbb_face_rows: usize,
    /// `10 24 04 ff ff 00 00 00` standard edge-table delimiters in the BREP stream.
    pub(crate) edge_delimiters: usize,
    /// `05 08 01` vertex-record signatures in the BREP stream.
    pub(crate) vertex_markers: usize,
    /// Complete `a9 03` records in the outer preamble.
    pub(crate) a9_records: usize,
    /// `e5 0d 03` record-family markers in the outer body.
    e5_markers: usize,
}

/// Everything read from a `.CATPart`, shared by `inspect` and `decode`.
pub(crate) struct ContainerScan<'a> {
    /// The whole file image.
    pub(crate) data: Cow<'a, [u8]>,
    /// Outer directory offset (big-endian, from `+8`).
    pub(crate) outer_dir_offset: u32,
    /// Outer directory length (big-endian, from `+12`).
    outer_dir_length: u32,
    /// Parsed outer stream directory. Its descriptor physical offsets are
    /// absolute because `inner == 0`.
    pub(crate) outer: Option<InnerDir>,
    /// Parsed inner directory, when the file is nested and cataloguable.
    pub(crate) inner: Option<InnerDir>,
    /// Reconstructed BREP stream (largest `MainDataStream` + `SurfacicReps`).
    pub(crate) brep: Option<Vec<u8>>,
    /// Reconstructed canonical `MainDataStream`, which owns the standard FBB spine.
    main_data_stream: Option<MainDataStream>,
    /// Exact JPEG previews extracted from summary-information framing.
    pub(crate) previews: Vec<PreviewImage>,
    /// Unique saved-by application version from summary information.
    pub(crate) last_save_version: Option<LastSaveVersion>,
    /// External CATIA documents named by storage properties.
    pub(crate) external_references: Vec<ExternalReference>,
    /// Save-time name from the single zero-identifier document block.
    pub(crate) document_name: Option<String>,
    /// Every bounded outer FINJPL block in source order.
    pub(crate) finjpl_segments: Vec<FinjplSegment>,
    /// Declarations whose identifiers select a unique outer stream.
    pub(crate) outer_container_declarations: Vec<OuterContainerDeclaration>,
    /// A framed primary-table declaration, or a framed declaration of another
    /// admitted table whose identifier selects one logical stream.
    pub(crate) has_outer_container_declarations: bool,
    /// Record-family census.
    pub(crate) census: Census,
    /// Identified storage variant.
    pub(crate) variant: Variant,
    /// Classified V5 container document kind.
    pub(crate) document_kind: V5DocumentKind,
    /// Selected coherent E5 stream.
    pub(crate) e5_records: Option<E5RecordStream>,
    /// Edge-block resolution shared by the decode route and the native records.
    pub(crate) edge_blocks: crate::families::consolidated::records::EdgeBlockCache,
    visualization_tables: std::sync::OnceLock<crate::visualization_table::VisualizationTables>,
    /// The point-run solid, shared by the identification and the route.
    pub(crate) point_run: PointRunSolid,
}

/// The E5 record stream in logical order.
#[derive(Debug)]
pub(crate) struct E5RecordStream {
    /// File ranges of the stream, in logical order.
    extents: Vec<Range<usize>>,
    content: E5Content,
}

#[derive(Debug)]
enum E5Content {
    /// The file stores the stream in one range.
    InFile,
    /// The concatenated extents.
    Assembled(Vec<u8>),
    /// The records of an early stream form, in the `e5 0d` form.
    Early(EarlyRecords),
}

impl E5RecordStream {
    /// The stream bytes. `file` is the image the stream was selected from.
    pub(crate) fn bytes<'s>(&'s self, file: &'s [u8]) -> &'s [u8] {
        match (&self.content, self.extents.as_slice()) {
            (E5Content::Assembled(bytes), _) => bytes,
            (E5Content::Early(records), _) => &records.bytes,
            (E5Content::InFile, [range]) => file.get(range.clone()).unwrap_or_default(),
            (E5Content::InFile, _) => &[],
        }
    }

    /// File offset of a stream position. In an early stream form, it is the
    /// offset of the record that holds the position.
    pub(crate) fn file_offset(&self, position: usize) -> Option<usize> {
        let mut rest = match &self.content {
            E5Content::Early(records) => records.source_offset(position)?,
            E5Content::InFile | E5Content::Assembled(_) => position,
        };
        for extent in &self.extents {
            if rest < extent.len() {
                return extent.start.checked_add(rest);
            }
            rest -= extent.len();
        }
        None
    }

    /// Records of an early stream form that have no known field layout.
    pub(crate) fn unread_early_records(&self) -> usize {
        match &self.content {
            E5Content::Early(records) => records.unread,
            E5Content::InFile | E5Content::Assembled(_) => 0,
        }
    }

    /// Bytes of an early stream form after its last readable record that are
    /// not the stream trailer.
    pub(crate) fn unread_early_tail(&self) -> usize {
        match &self.content {
            E5Content::Early(records) => records.unread_tail,
            E5Content::InFile | E5Content::Assembled(_) => 0,
        }
    }

    /// Whether no record is a body or a face of a boundary representation. A
    /// datum plane also stores a face record.
    fn stores_no_face_record(&self, file: &[u8]) -> bool {
        self.unread_early_records() == 0
            && self.unread_early_tail() == 0
            && !crate::families::e5::graph::stores_boundary_records(self.bytes(file))
    }
}

/// Select the E5 stream of a file.
///
/// The physical selection fixes the stream. The outer directory can store that
/// stream in extents that are not contiguous; the records then follow the
/// logical order, and the assembled stream replaces the physical range when its
/// coherent walk is not shorter. A file without a coherent walk can store the
/// records in an early form in one outer stream.
fn select_e5_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    outer: Option<&InnerDir>,
    body: Option<&BodyExtent<'_>>,
    segments: &[FinjplSegment],
) -> Result<Option<E5RecordStream>, CodecError> {
    let Some(range) =
        body.and_then(|body| e5_record_stream_in_segments(data, body.range(), segments))
    else {
        return early_e5_records(ctx, data, outer);
    };
    let physical = coherent_e5_record_count(&data[range.clone()]);
    let mut best: Option<(usize, E5RecordStream)> = None;
    let mut tied = false;
    let descriptors = outer.into_iter().flat_map(|directory| {
        directory
            .descriptors
            .iter()
            .map(move |one| (directory, one))
    });
    for (directory, descriptor) in descriptors {
        if descriptor.extents.len() < 2
            || contiguous_descriptor_range(descriptor, directory.inner, data.len()).is_some()
        {
            continue;
        }
        let extents: Vec<Range<usize>> = descriptor
            .extents
            .iter()
            .filter_map(|extent| {
                let start = directory
                    .inner
                    .checked_add(index_from_u32(extent.phys_off))?;
                Some(start..start.checked_add(index_from_u32(extent.phys_len))?)
            })
            .collect();
        if !extents
            .iter()
            .any(|extent| extent.start < range.end && range.start < extent.end)
        {
            continue;
        }
        let bytes = reconstruct_logical_stream(data, descriptor, directory.inner);
        let count = coherent_e5_record_count(&bytes);
        let best_count = best.as_ref().map_or(0, |(count, _)| *count);
        if count < physical || count < best_count {
            continue;
        }
        tied = count == best_count;
        best = Some((
            count,
            E5RecordStream {
                extents,
                content: E5Content::Assembled(bytes),
            },
        ));
    }
    if let Some((_, stream)) = best.filter(|_| !tied) {
        let length = stream.bytes(data).len();
        ctx.retain_bytes(u64_from_index(length), "catia_e5_stream_bytes")?;
        return Ok(Some(stream));
    }
    Ok(Some(E5RecordStream {
        extents: vec![range],
        content: E5Content::InFile,
    }))
}

/// The file ranges of each outer stream that starts with the header of an
/// early geometry stream. Descriptors with equal extents give one stream.
fn early_geometry_streams<'a>(
    data: &'a [u8],
    outer: Option<&'a InnerDir>,
) -> impl Iterator<Item = Vec<Range<usize>>> + 'a {
    let mut seen = HashSet::new();
    outer
        .into_iter()
        .flat_map(|outer| {
            outer
                .descriptors
                .iter()
                .filter_map(|descriptor| logical_extents(descriptor, outer.inner))
        })
        .filter_map(move |extents| {
            let mut length = 0usize;
            let mut head = Vec::with_capacity(early_form::HEAD);
            for (_, extent) in &extents {
                let bytes = data.get(extent.clone())?;
                length = length.checked_add(bytes.len())?;
                let missing = early_form::HEAD - head.len();
                head.extend_from_slice(bytes.get(..missing).unwrap_or(bytes));
            }
            let extents: Vec<_> = extents.into_iter().map(|(_, extent)| extent).collect();
            (early_form::has_header(&head, length) && seen.insert(extents.clone()))
                .then_some(extents)
        })
}

/// The longest early geometry stream, with its records in the `e5 0d` form.
fn early_e5_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    outer: Option<&InnerDir>,
) -> Result<Option<E5RecordStream>, CodecError> {
    let mut best: Option<(Vec<Range<usize>>, EarlyRecords)> = None;
    for extents in early_geometry_streams(data, outer) {
        let length = extents.iter().map(Range::len).sum();
        ctx.retain_bytes(u64_from_index(length), "catia_e5_stream_bytes")?;
        let mut bytes = Vec::with_capacity(length);
        for extent in &extents {
            bytes.extend_from_slice(&data[extent.clone()]);
        }
        let Some(records) = early_form::read(&bytes) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(_, longest)| records.bytes.len() > longest.bytes.len())
        {
            best = Some((extents, records));
        }
    }
    let Some((extents, records)) = best else {
        return Ok(None);
    };
    ctx.retain_bytes(u64_from_index(records.bytes.len()), "catia_e5_stream_bytes")?;
    Ok(Some(E5RecordStream {
        extents,
        content: E5Content::Early(records),
    }))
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

    /// The E5 records in logical order, and the file offset of a position in
    /// them. A file without a selected stream answers its own bytes.
    pub(crate) fn e5_stream(&self) -> (&[u8], impl Fn(usize) -> usize + '_) {
        let records = self.e5_records.as_ref();
        let bytes = records.map_or(self.data.as_ref(), |records| records.bytes(&self.data));
        let file_offset = move |at| {
            records
                .and_then(|records| records.file_offset(at))
                .unwrap_or(at)
        };
        (bytes, file_offset)
    }

    /// The `MainDataStream` of every nested store of the file.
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

    /// The visualization-point tables of the part, decoded once.
    pub(crate) fn visualization_tables(&self) -> &crate::visualization_table::VisualizationTables {
        self.visualization_tables.get_or_init(|| {
            crate::visualization_table::VisualizationTables::select(
                &self.data,
                self.main_data_stream(),
            )
        })
    }
}

/// Return the logical record sources that can carry consolidated A/B records.
///
/// Each catalogued descriptor is one source. Its physical extents remain in
/// logical-offset order. When a
/// file has no outer directory, the bytes after the outer header and before a
/// nested container (or the outer directory) are the unnamed outer-preamble
/// source. The nested directory itself and all directory headers stay outside
/// the inventory. Records can establish ordered relationships across extents
/// of one descriptor, but never across descriptors.
pub(crate) fn consolidated_record_sources(scan: &ContainerScan<'_>) -> Vec<Vec<SourceExtent>> {
    let mut sources = Vec::new();
    // Each distinct source is kept once, at its first position.
    let mut distinct = HashSet::new();
    let add_directory = |sources: &mut Vec<Vec<SourceExtent>>,
                         distinct: &mut HashSet<Vec<SourceExtent>>,
                         directory: &InnerDir| {
        for descriptor in &directory.descriptors {
            let mut source = Vec::new();
            for extent in &descriptor.extents {
                let Some(start) = directory.inner.checked_add(index_from_u32(extent.phys_off))
                else {
                    continue;
                };
                let Some(end) = start.checked_add(index_from_u32(extent.phys_len)) else {
                    continue;
                };
                // A descriptor extent the image does not hold states no record
                // source. The scanner reads every byte of an extent it accepts,
                // so it never receives a shortened one.
                if let Some(extent) = SourceExtent::within(&scan.data, start, end) {
                    source.push(extent);
                }
            }
            if !source.is_empty() && distinct.insert(source.clone()) {
                sources.push(source);
            }
        }
    };

    if let Some(outer) = scan.outer.as_ref() {
        add_directory(&mut sources, &mut distinct, outer);
    } else {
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
    if let Some(inner) = scan.inner.as_ref() {
        add_directory(&mut sources, &mut distinct, inner);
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

/// Flatten the descriptor-scoped source inventory without changing logical
/// source or extent order.
#[cfg(test)]
pub(crate) fn consolidated_record_ranges(scan: &ContainerScan<'_>) -> Vec<Range<usize>> {
    consolidated_record_sources(scan)
        .into_iter()
        .flatten()
        .map(|extent| extent.range())
        .collect()
}

/// Reconstruct each catalogued logical stream as an independent record source.
///
/// Records cannot establish adjacency or one object-id namespace across two
/// descriptors. A container without a parsed directory has one unnamed source:
/// its bounded outer preamble.
pub(crate) fn logical_record_streams<'scan>(
    ctx: &DecodeContext<'_>,
    scan: &'scan ContainerScan<'_>,
) -> Result<Vec<Cow<'scan, [u8]>>, CodecError> {
    let mut streams = Vec::new();
    let unpacked_inner_start = scan
        .inner
        .as_ref()
        .filter(|inner| !inner.descriptors.is_empty())
        .map(|inner| inner.header_offset);
    for directory in [scan.outer.as_ref(), scan.inner.as_ref()]
        .into_iter()
        .flatten()
    {
        let shared_directory = scan
            .inner
            .as_ref()
            .is_some_and(|inner| std::ptr::eq(inner, directory));
        let main = unique_largest_descriptor(
            directory
                .descriptors
                .iter()
                .filter(|descriptor| descriptor.name == "MainDataStream"),
        );
        let surface = unique_largest_descriptor(
            directory
                .descriptors
                .iter()
                .filter(|descriptor| descriptor.name == "SurfacicReps"),
        );
        for descriptor in &directory.descriptors {
            if !shared_directory {
                if let Some(inner_start) = unpacked_inner_start {
                    let encloses_inner = descriptor.extents.iter().any(|extent| {
                        directory
                            .inner
                            .checked_add(index_from_u32(extent.phys_off))
                            .and_then(|start| {
                                start
                                    .checked_add(index_from_u32(extent.phys_len))
                                    .map(|end| start <= inner_start && inner_start < end)
                            })
                            .unwrap_or(false)
                    });
                    if encloses_inner {
                        continue;
                    }
                }
            }
            let shared =
                if shared_directory && main.is_some_and(|main| std::ptr::eq(main, descriptor)) {
                    scan.main_data_stream()
                } else if shared_directory
                    && surface.is_some_and(|surface| std::ptr::eq(surface, descriptor))
                {
                    scan.brep
                        .as_deref()
                        .zip(scan.main_data_stream())
                        .and_then(|(brep, main)| brep.get(main.len()..))
                } else {
                    None
                };
            let stream = if let Some(bytes) = shared {
                Cow::Borrowed(bytes)
            } else if let [extent] = descriptor.extents.as_slice() {
                let bytes = directory
                    .inner
                    .checked_add(index_from_u32(extent.phys_off))
                    .and_then(|start| {
                        start
                            .checked_add(index_from_u32(extent.phys_len))
                            .and_then(|end| scan.data.get(start..end))
                    })
                    .unwrap_or_default();
                Cow::Borrowed(bytes)
            } else if let Some(range) =
                contiguous_descriptor_range(descriptor, directory.inner, scan.data.len())
            {
                Cow::Borrowed(&scan.data[range])
            } else {
                let bytes = reconstruct_logical_stream(&scan.data, descriptor, directory.inner);
                ctx.retain_bytes(u64_from_index(bytes.len()), "catia_logical_stream_bytes")?;
                Cow::Owned(bytes)
            };
            if !stream.is_empty() {
                streams.push(stream);
            }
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

fn contiguous_descriptor_range(
    descriptor: &Descriptor,
    inner: usize,
    file_len: usize,
) -> Option<Range<usize>> {
    let first = descriptor.extents.first()?;
    let start = inner.checked_add(index_from_u32(first.phys_off))?;
    let mut end = start;
    for extent in &descriptor.extents {
        let physical = inner.checked_add(index_from_u32(extent.phys_off))?;
        if physical != end {
            return None;
        }
        let next = end.checked_add(index_from_u32(extent.phys_len))?;
        end = next;
        if end > file_len {
            return None;
        }
    }
    Some(start..end)
}

/// The stream offset and the file range of each extent of `descriptor`.
fn logical_extents(descriptor: &Descriptor, inner: usize) -> Option<Vec<(usize, Range<usize>)>> {
    let mut logical = 0usize;
    descriptor
        .extents
        .iter()
        .map(|extent| {
            let length = index_from_u32(extent.phys_len);
            let start = inner.checked_add(index_from_u32(extent.phys_off))?;
            let before = logical;
            logical = logical.checked_add(length)?;
            Some((before, start..start.checked_add(length)?))
        })
        .collect()
}

/// A catalogued stream whose extents do not abut in the file.
pub(crate) struct FragmentedStream {
    name: String,
    bytes: Vec<u8>,
    /// The stream offset and the file range of each extent, in logical order.
    extents: Vec<(usize, Range<usize>)>,
}

impl FragmentedStream {
    /// The fragmented streams of `directory` that hold a file byte at one of
    /// `offsets`. The streams of one store are disjoint, so a stream with which
    /// they are longer than the file is not one of them.
    pub(crate) fn holding(data: &[u8], directory: &InnerDir, offsets: &[usize]) -> Vec<Self> {
        let mut streams = Vec::<Self>::new();
        let mut room = data.len();
        for descriptor in &directory.descriptors {
            let Some(extents) = logical_extents(descriptor, directory.inner) else {
                continue;
            };
            let holds = extents
                .iter()
                .any(|(_, extent)| offsets.iter().any(|offset| extent.contains(offset)));
            if holds
                && contiguous_descriptor_range(descriptor, directory.inner, data.len()).is_none()
            {
                let Some(left) = usize::try_from(descriptor.logical_length())
                    .ok()
                    .and_then(|length| room.checked_sub(length))
                else {
                    continue;
                };
                room = left;
                streams.push(Self {
                    name: descriptor.name.clone(),
                    bytes: reconstruct_logical_stream(data, descriptor, directory.inner),
                    extents,
                });
            }
        }
        streams
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The file offset of the stream byte at `logical`.
    pub(crate) fn physical(&self, logical: usize) -> Option<usize> {
        let index = self
            .extents
            .partition_point(|(before, _)| *before <= logical)
            .checked_sub(1)?;
        let (before, extent) = self.extents.get(index)?;
        let offset = extent.start.checked_add(logical - before)?;
        extent.contains(&offset).then_some(offset)
    }

    /// The stream offset of the file byte at `physical`.
    pub(crate) fn logical(&self, physical: usize) -> Option<usize> {
        let (before, extent) = self
            .extents
            .iter()
            .find(|(_, extent)| extent.contains(&physical))?;
        before.checked_add(physical - extent.start)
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
        let inventory = outer
            .as_ref()
            .map(|dir| outer_container_inventory(data, dir))
            .unwrap_or_default();
        let kind = if outer.is_some() {
            classify_v5_with_outer(data, outer.as_ref(), &inventory.declared_classes, || {
                nested_store_holds_part(data, outer.as_ref())
            })
        } else {
            let classes = parse_framed_declaration_classes(data);
            classify_v5_with_outer(data, None, &classes, || nested_store_holds_part(data, None))
        };
        Some(Self {
            data,
            outer,
            declarations: inventory.resolved,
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
    /// inside the outer body.
    #[must_use]
    pub fn last_save_version(&self) -> Option<String> {
        let body = outer_body_range(self.data)?;
        let segments = finjpl_segments(&body);
        let version = last_save_version_in_segments(self.data, &segments)?;
        Some(format!(
            "V{}R{} SP{} HF{}",
            version.version, version.release, version.service_pack, version.hot_fix
        ))
    }
}

fn stream_bytes_from_outer<'a>(
    data: &'a [u8],
    outer: &InnerDir,
    name: &str,
) -> Option<Cow<'a, [u8]>> {
    let descriptor =
        unique_largest_descriptor(outer.descriptors.iter().filter(|d| d.name == name))?;
    if let Some(range) = contiguous_descriptor_range(descriptor, outer.inner, data.len()) {
        return Some(Cow::Borrowed(&data[range]));
    }
    let bytes = reconstruct_logical_stream(data, descriptor, outer.inner);
    (!bytes.is_empty()).then_some(Cow::Owned(bytes))
}

/// Library-facing classification of a byte slice or prefix into a [`V5DocumentKind`]
/// (no in-tree caller; detection admits every `V5_CFV2` container).
#[must_use]
pub fn classify_v5_document(data: &[u8]) -> V5DocumentKind {
    if !data.starts_with(OUTER_MAGIC) {
        return V5DocumentKind::NotV5;
    }
    let outer = parse_outer_stream_directory(data);
    if let Some(dir) = outer.as_ref() {
        let inventory = outer_container_inventory(data, dir);
        classify_v5_with_outer(data, Some(dir), &inventory.declared_classes, || {
            nested_store_holds_part(data, Some(dir))
        })
    } else {
        let classes = parse_framed_declaration_classes(data);
        classify_v5_with_outer(data, None, &classes, || nested_store_holds_part(data, None))
    }
}

/// Whether a directory catalogs a stream of the boundary representation.
fn catalogs_part_stream(directory: &InnerDir) -> bool {
    directory
        .descriptors
        .iter()
        .any(|stream| matches!(stream.name.as_str(), "MainDataStream" | "SurfacicReps"))
}

fn nested_store_holds_part(data: &[u8], outer: Option<&InnerDir>) -> bool {
    nested_store::select(data, outer)
        .as_ref()
        .is_some_and(catalogs_part_stream)
}

fn contains_unprefixed_marker(data: &[u8], marker: &[u8], forbidden_prefix: u8) -> bool {
    let mut search = 0;
    while let Some(pos) = find_from(data, marker, search) {
        let preceded = pos > 0 && data[pos - 1] == forbidden_prefix;
        if !preceded {
            return true;
        }
        search = pos + 1;
    }
    false
}

/// `nested_part` tells whether the nested store catalogs a part stream.
fn classify_v5_with_outer<S: AsRef<str>>(
    data: &[u8],
    outer: Option<&InnerDir>,
    declared_classes: &[S],
    nested_part: impl FnOnce() -> bool,
) -> V5DocumentKind {
    const UTF16_MAIN_DATA: &[u8] = b"M\0a\0i\0n\0D\0a\0t\0a\0S\0t\0r\0e\0a\0m\0";
    const UTF16_SURFACIC_REPS: &[u8] = b"S\0u\0r\0f\0a\0c\0i\0c\0R\0e\0p\0s\0";

    // 1. Concrete container class. `CATPrtCont` is a part. A product container
    //    wins over geometry or drawing classes declared beside it.
    let has_decl = |class: &str| declared_classes.iter().any(|c| c.as_ref() == class);
    if has_decl("CATPrtCont") {
        return V5DocumentKind::CatPart;
    }
    if has_decl("CATProdCont") || has_decl("CATMechProdCont") {
        return V5DocumentKind::CatProduct;
    }
    if has_decl("CGMGeom") || has_decl("CATSeeBodyCont") {
        return V5DocumentKind::CatPart;
    }
    if has_decl("CATShapeCont") || has_decl("CATSmaCont") {
        return V5DocumentKind::CatShape;
    }
    if has_decl("CATDrwCont") {
        return V5DocumentKind::CatDrawing;
    }

    // 2. Authoritative parsed directory evidence before raw prefix scans.
    if outer.is_some_and(catalogs_part_stream) || nested_part() {
        return V5DocumentKind::CatPart;
    }

    // 3. Outer directory structural signatures (standalone `.cgr` has
    //    `SceneGraph` without `Data` or `MainDataStream`).
    if let Some(dir) = outer {
        let has_stream = |name: &str| dir.descriptors.iter().any(|desc| desc.name == name);
        if has_stream("SceneGraph") && !has_stream("Data") && !has_stream("MainDataStream") {
            return V5DocumentKind::Cgr;
        }
        // 4. Unframed class markers scoped strictly to the outer `Data` stream
        //    so external storage-property references never drive classification.
        if let Some(data_stream) = stream_bytes_from_outer(data, dir, "Data") {
            let ds = data_stream.as_ref();
            if find(ds, b"CATPrtCont").is_some()
                || find(ds, b"CGMGeom").is_some()
                || find(ds, b"CATSeeBodyCont").is_some()
            {
                return V5DocumentKind::CatPart;
            }
            if find(ds, b"CATProdCont").is_some()
                || find(ds, b"CATMechProdCont").is_some()
                || find(ds, b"ASMPRODUCT").is_some()
                || contains_unprefixed_marker(ds, b"CATProduct\0", b'.')
            {
                return V5DocumentKind::CatProduct;
            }
            if find(ds, b"CATShapeCont").is_some()
                || find(ds, b"CATSmaCont").is_some()
                || contains_unprefixed_marker(ds, b"CATShape\0", b'.')
            {
                return V5DocumentKind::CatShape;
            }
            if find(ds, b"CATDrwCont").is_some()
                || contains_unprefixed_marker(ds, b"CATDrawing\0", b'.')
            {
                return V5DocumentKind::CatDrawing;
            }
        }
        return V5DocumentKind::UnknownV5;
    }

    // 5. Prefix-only fallback when no outer directory is present in the slice.
    if find(data, b"MainDataStream").is_some()
        || find(data, b"SurfacicReps").is_some()
        || find(data, UTF16_MAIN_DATA).is_some()
        || find(data, UTF16_SURFACIC_REPS).is_some()
    {
        return V5DocumentKind::CatPart;
    }

    V5DocumentKind::UnknownV5
}

/// Whether a byte prefix starts with the `V5_CFV2\0` container magic.
pub(crate) fn looks_like_catia(prefix: &[u8]) -> bool {
    prefix.starts_with(OUTER_MAGIC)
}

/// Return maximal contiguous stride-8 FBB groups in source order.
pub(crate) fn fbb_run_ranges(body: &[u8]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut position = 0;
    while position + fbb_row::LEN <= body.len() {
        if is_fbb_row(&body[position..]) {
            let start = position;
            while position + fbb_row::LEN <= body.len() && is_fbb_row(&body[position..]) {
                position += fbb_row::LEN;
            }
            ranges.push(start..position);
        } else {
            position += 1;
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
const VERTEX_TABLE_HEADER: [u8; 2] = [0x01, 0x06];
const VERTEX_RECORD_BYTES: usize = 15;
const UTF16_MAIN_DATA_STREAM: &[u8] = b"M\0a\0i\0n\0D\0a\0t\0a\0S\0t\0r\0e\0a\0m\0";

fn compact_count_at(data: &[u8], position: &mut usize) -> Option<usize> {
    let first = *data.get(*position)?;
    *position += 1;
    if first != 0xff {
        return Some(usize::from(first));
    }
    let value = View::u32_le_at(data, *position)?;
    *position += 4;
    usize::try_from(value).ok()
}

fn has_fbb_face_run(data: &[u8]) -> bool {
    fbb_run_ranges(data)
        .iter()
        .any(|range| range.len() >= 2 * fbb_row::LEN)
}

fn has_counted_vertex_table(data: &[u8]) -> bool {
    let mut search = 0;
    while search + VERTEX_TABLE_HEADER.len() <= data.len() {
        let Some(relative) = find(&data[search..], &VERTEX_TABLE_HEADER) else {
            return false;
        };
        let header = search + relative;
        let mut position = header + VERTEX_TABLE_HEADER.len();
        if compact_count_at(data, &mut position).is_some_and(|count| {
            count >= 1
                && data
                    .get(position..position + 3)
                    .is_some_and(|marker| marker == VERTEX_MARKER)
                && position + VERTEX_RECORD_BYTES <= data.len()
        }) {
            return true;
        }
        search = header + 1;
    }
    false
}

fn has_framed_analytic_marker(data: &[u8]) -> bool {
    let mut search = 5;
    while search + 3 <= data.len() {
        if data[search] == 0x00
            && data[search + 1] == 0x33
            && ANALYTIC_MARKER_KINDS.contains(&data[search + 2])
            && data[search - 1] >= 2
        {
            return true;
        }
        search += 1;
    }
    false
}

fn has_main_data_stream_name(data: &[u8]) -> bool {
    find(data, b"MainDataStream").is_some() || find(data, UTF16_MAIN_DATA_STREAM).is_some()
}

/// Every complete counted `05 08 01` vertex table, in file order.
///
/// Each table is the vertex list of one stored result population.
pub(crate) fn counted_vertex_tables(data: &[u8]) -> Vec<Vec<FinitePoint3>> {
    let mut tables = Vec::new();
    let mut search = 0;
    while let Some(relative) = data
        .get(search..)
        .and_then(|rest| memchr::memmem::find(rest, &VERTEX_TABLE_HEADER))
    {
        let header = search + relative;
        search = header + 1;
        let mut position = header + VERTEX_TABLE_HEADER.len();
        let Some(rows) = compact_count_at(data, &mut position)
            .filter(|count| *count > 0)
            .and_then(|count| {
                let end = count
                    .checked_mul(VERTEX_RECORD_BYTES)?
                    .checked_add(position)?;
                Some((count, data.get(position..end)?))
            })
        else {
            continue;
        };
        let (count, rows) = rows;
        if !rows
            .chunks_exact(VERTEX_RECORD_BYTES)
            .all(|row| row.starts_with(VERTEX_MARKER))
        {
            continue;
        }
        let points: Vec<FinitePoint3> = crate::wire::records::scan_vertex_records(rows).collect();
        if points.len() == count {
            search = position + rows.len();
            tables.push(points);
        }
    }
    tables
}

/// Whether a file stores no boundary-representation records.
///
/// A [`Variant::NoGeometryStore`] file stores none. An `Unknown` file is
/// described by [`unknown_stores_no_boundary_representation`], and a product by
/// [`product_stores_no_boundary_representation`].
/// An E5 file stores none when its stream holds no body record and no face
/// record other than the faces of datum planes, and the file has no FBB face
/// row, no counted vertex table, and no two adjacent `05 08 01` rows.
pub(crate) fn stores_no_boundary_representation(scan: &ContainerScan<'_>) -> bool {
    match (scan.variant, scan.e5_records.as_ref()) {
        (Variant::NoGeometryStore, _) => true,
        (Variant::Unknown, _) => unknown_stores_no_boundary_representation(scan),
        (Variant::E5Stream, Some(stream)) => {
            let mut previous_end = None;
            stream.stores_no_face_record(&scan.data)
                && scan.census.fbb_face_rows == 0
                && !has_fbb_face_run(&scan.data)
                && !has_counted_vertex_table(&scan.data)
                && !crate::wire::records::scan_vertex_record_ranges(&scan.data)
                    .any(|row| previous_end.replace(row.end) == Some(row.start))
        }
        _ => false,
    }
}

/// The file has no nested stream store, no reconstructed `MainDataStream`, no
/// recognized `a9 03` family, and none of the stored B-rep markers: an FBB
/// face run, a counted `05 08 01` vertex table, an `e5 0d 03` marker, a
/// framed `00 33` analytic marker, or a visualization-table token. No outer
/// stream starts with the header of an early geometry stream.
fn unknown_stores_no_boundary_representation(scan: &ContainerScan<'_>) -> bool {
    scan.census.a9_records == 0
        && count_subslice(&scan.data, E5_MARKER) == 0
        && !has_framed_analytic_marker(&scan.data)
        && has_no_body_store(scan)
}

/// A product stores the carriers of its connectors and no body. The marker of
/// a record family in a product without a body store is such a carrier or an
/// accidental byte sequence.
fn product_stores_no_boundary_representation(scan: &ContainerScan<'_>) -> bool {
    scan.document_kind == V5DocumentKind::CatProduct && has_no_body_store(scan)
}

/// The file has no nested stream store, no reconstructed `MainDataStream`, no
/// face run, no vertex table, no visualization table, and no early geometry
/// stream.
fn has_no_body_store(scan: &ContainerScan<'_>) -> bool {
    scan.inner.is_none()
        && scan.brep.is_none()
        && !has_main_data_stream_name(&scan.data)
        && !has_fbb_face_run(&scan.data)
        && !has_counted_vertex_table(&scan.data)
        && find(&scan.data, &crate::visualization_table::TOKEN).is_none()
        && early_geometry_streams(&scan.data, scan.outer.as_ref())
            .next()
            .is_none()
}

fn count_subslice(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }

    memchr::memmem::find_iter(haystack, needle).count()
}

/// Parse the outer `CATIA_V5 CB0001` stream directory. Physical extent offsets
/// in its descriptors are absolute file offsets.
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

/// Parse and return the exact outer stream-directory byte range.
pub(crate) fn outer_stream_directory_range(data: &[u8]) -> Option<Range<usize>> {
    let range = outer_directory_extent(data)?;
    directory_descriptors(data.get(range.clone())?, 0, data.len())?
        .next()
        .map(|_| range)
}

/// Parse the outer stream directory and return its byte range with it.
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

/// Parse the descriptors of a directory. `storage_len` bounds the extents.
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
            let desc_offset = count_at - stream_desc::EXTENT_COUNT;
            let extents = parse_extents(directory, desc_offset, physical_base, storage_len)?;
            Some(Descriptor {
                name: descriptor_name(directory, desc_offset),
                desc_offset,
                extents,
            })
        })
    })
}

/// Read the extents of the descriptor at `desc_offset` in `log_off` order.
///
/// The extents tile the stored logical length from offset zero.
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
    if count == 0 || count > stored / extent::LEN {
        return None;
    }
    let extents = (0..count).map_while(|index| read_extent_fields(directory, count_at, index));
    tile_extents(extents, logical_length, physical_base, file_len)
}

/// Order `extents`, each with its logical length and offset, where they tile
/// `logical_length`.
///
/// Every extent stores one nonzero length twice and lies inside the file.
/// Reading stops at the first extent that passes the logical length.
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
        let phys_end = physical_base
            .checked_add(index_from_u32(extent.phys_off))
            .and_then(|start| start.checked_add(phys_len));
        length = length.checked_add(phys_len)?;
        if phys_len == 0
            || log_len != extent.phys_len
            || phys_end.is_none_or(|end| end > file_len)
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
            phys_off: View::u32_be_at(dirbuf, base + extent::PHYS_OFF)?,
            phys_len: View::u32_be_at(dirbuf, base + extent::PHYS_LEN)?,
            trailing_word: View::u32_be_at(dirbuf, base + extent::TRAILING_WORD)?,
        },
        View::u32_be_at(dirbuf, base + extent::LOG_LEN)?,
        View::u32_be_at(dirbuf, base + extent::LOG_OFF)?,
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
            while name_start >= 2 {
                let pair_start = name_start - 2;
                if (0x20..0x7f).contains(&dirbuf[pair_start]) && dirbuf[pair_start + 1] == 0 {
                    name_start = pair_start;
                } else {
                    break;
                }
            }
            if name_start < tail_start
                && View::u16_le_at(dirbuf, name_start)
                    .is_some_and(|cell| usize::from(cell) == tail_start - name_start)
            {
                name_start += 2;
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
    let mut name_len = 0;
    while name_len + 1 < header_name.len()
        && (0x20..0x7f).contains(&header_name[name_len])
        && header_name[name_len + 1] == 0
    {
        name_len += 2;
    }
    if name_len < 6
        || header_name.get(name_len..name_len + 2) != Some(&[0, 0])
        || header_name
            .get(name_len + 2..)
            .is_none_or(|rest| rest.iter().any(|byte| *byte != 0))
    {
        return String::new();
    }

    Utf16Ascii(&header_name[..name_len]).to_string()
}

/// Concatenate a logical stream's physical extents in `log_off` order.
fn reconstruct_logical_stream(data: &[u8], descriptor: &Descriptor, inner: usize) -> Vec<u8> {
    let mut out = Vec::new();
    if logical_stream_length(data.len(), descriptor, inner).is_none() {
        return out;
    }
    for extent in &descriptor.extents {
        let start = inner + index_from_u32(extent.phys_off);
        let end = start + index_from_u32(extent.phys_len);
        out.extend_from_slice(&data[start..end]);
    }
    out
}

fn logical_stream_length(file_len: usize, descriptor: &Descriptor, inner: usize) -> Option<usize> {
    let mut length = 0usize;
    for extent in &descriptor.extents {
        let range = inner
            .checked_add(index_from_u32(extent.phys_off))
            .and_then(|start| {
                start
                    .checked_add(index_from_u32(extent.phys_len))
                    .map(|end| start..end)
            });
        let range = range.filter(|range| range.end <= file_len)?;
        let next = length.checked_add(range.len())?;
        length = next;
    }
    // Disjoint extents of one stream span at most the file. A longer stream
    // repeats physical bytes, which the container does not do.
    (length <= file_len).then_some(length)
}

/// Decode model-container declarations whose UUIDs select named outer streams.
pub(crate) fn outer_container_declarations(
    data: &[u8],
    outer: &InnerDir,
) -> Vec<OuterContainerDeclaration> {
    outer_container_inventory(data, outer).resolved
}

fn outer_container_inventory(data: &[u8], outer: &InnerDir) -> OuterContainerInventory {
    let mut data_descriptors = outer
        .descriptors
        .iter()
        .filter(|descriptor| descriptor.name == "Data");
    let Some(data_descriptor) = data_descriptors.next() else {
        return OuterContainerInventory::default();
    };
    if data_descriptors.next().is_some() {
        return OuterContainerInventory::default();
    }
    let names = declared_contents::DirectoryNames::new(data, outer);
    if let Some(range) = contiguous_descriptor_range(data_descriptor, outer.inner, data.len()) {
        return parse_outer_container_declarations(&data[range], |name| {
            names
                .as_ref()
                .and_then(|names| declared_contents::resolve(data, outer, names, name))
        });
    }
    let logical = reconstruct_logical_stream(data, data_descriptor, outer.inner);
    parse_outer_container_declarations(&logical, |name| {
        names
            .as_ref()
            .and_then(|names| declared_contents::resolve(data, outer, names, name))
    })
}

/// Select the unique declared outer container whose physical extent contains
/// the complete file range.
#[must_use]
pub(crate) fn outer_container_for_extent<'a>(
    outer: &InnerDir,
    declarations: &'a [OuterContainerDeclaration],
    byte_offset: u64,
    byte_len: u64,
) -> Option<&'a OuterContainerDeclaration> {
    let byte_end = byte_offset.checked_add(byte_len)?;
    let physical_base = u64_from_index(outer.inner);
    let mut containing = declarations.iter().filter(|declaration| {
        outer
            .descriptors
            .iter()
            .filter(|descriptor| descriptor.name == declaration.stream_name)
            .flat_map(|descriptor| &descriptor.extents)
            .any(|extent| {
                let extent_start = u64::from(extent.phys_off).checked_add(physical_base);
                extent_start.is_some_and(|extent_start| {
                    extent_start <= byte_offset
                        && extent_start
                            .checked_add(u64::from(extent.phys_len))
                            .is_some_and(|extent_end| byte_end <= extent_end)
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

/// The code of a declaration block that holds the container's content.
const INLINE_CONTENT: [u8; 2] = [0xfc, 0x3f];
/// The first declaration block after the three that every declaration stores.
const FIRST_CONTENT_BLOCK: u16 = 4;

struct FramedDeclaration<'a> {
    class_name: &'a str,
    base_class: &'a str,
    ordinal: u32,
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
    let table = data.get(start + 8..start + 12)?;
    if !DECLARATION_TABLES
        .iter()
        .any(|admitted| admitted.as_slice() == table)
    {
        return None;
    }
    if data.get(start + 16..start + 24) != Some(DECLARATION_PREFIX)
        || data.get(start + 28..start + 32) != Some(&[0, 0, 0, 0])
        || data.get(start + 32..start + 36) != Some(CLASS_BLOCK)
    {
        return None;
    }
    let (class_name, base_class, consumed) = declaration_names(data.get(start + 40..)?)?;
    let name_units = name_unit_word(consumed)?;
    if View::u32_le_at(data, start + 36)? != name_units {
        return None;
    }
    let padded = usize::try_from(name_units.checked_sub(1)?)
        .ok()?
        .checked_mul(8)?;
    let names = data.get(start + 40..start + 40 + padded)?;
    if names[consumed..].iter().any(|byte| *byte != 0) {
        return None;
    }
    let terminal = start + 40 + padded;
    if data.get(terminal..terminal + DECLARATION_TERMINAL.len()) != Some(DECLARATION_TERMINAL) {
        return None;
    }
    let uuid_at = terminal + DECLARATION_TERMINAL.len();
    let uuid = data.get(uuid_at..uuid_at + 16)?;
    let (word0, first, middle, last) = View::u32_be_at(uuid, 0)
        .zip(View::u32_be_at(uuid, 4))
        .zip(View::u32_be_at(uuid, 8))
        .zip(View::u32_be_at(uuid, 12))
        .map(|(((word0, first), middle), last)| (word0, first, middle, last))?;
    Some(FramedDeclaration {
        class_name,
        base_class,
        ordinal: View::u32_le_at(data, start + 12)?,
        stream_key: format!("{word0:x}_{first:x}_{middle:08x}_{last:x}"),
        primary_table: table == PRIMARY_DECLARATION_TABLE.as_slice(),
        inline_content: stores_inline_content(data, start, uuid_at + 16).unwrap_or(false),
    })
}

/// Whether a block from `at` on holds the content of the container that the
/// declaration at `start` declares. The block lengths close at the length of
/// the declaration.
fn stores_inline_content(data: &[u8], start: usize, at: usize) -> Option<bool> {
    let units = |units: u32| usize::try_from(units).ok()?.checked_mul(8);
    let length = units(View::u32_le_at(data, start + 4)?)?;
    let blocks = View::u16_le_at(data, start + 10)?;
    let mut at = at - start;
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
    let second_end = second_start + second_len;
    let first = data.get(..first_end)?;
    let second = data.get(second_start..second_end)?;
    if !first.iter().chain(second).all(u8::is_ascii_graphic) {
        return None;
    }
    Some((
        std::str::from_utf8(first).ok()?,
        std::str::from_utf8(second).ok()?,
        second_end + 1,
    ))
}

fn parse_framed_declaration_classes(data: &[u8]) -> Vec<String> {
    parse_outer_container_declarations(data, |_| None).declared_classes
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
            .filter(|descriptor| descriptor.name == "SurfacicReps"),
    ) else {
        return Ok((None, Some(MainDataStream::Standalone(out))));
    };
    if let Some(length) = logical_stream_length(data.len(), surf, dir.inner) {
        ctx.retain_bytes(u64_from_index(length), "catia_brep_surface_bytes")?;
        for extent in &surf.extents {
            let start = dir.inner + index_from_u32(extent.phys_off);
            let end = start + index_from_u32(extent.phys_len);
            out.extend_from_slice(&data[start..end]);
        }
    }
    Ok((Some(out), Some(MainDataStream::BrepPrefix(main_length))))
}

/// Reconstruct the unique canonical `MainDataStream`, which owns the FBB
/// topology spine. The surface stream is deliberately excluded: its numeric
/// payload may contain byte sequences that resemble FBB rows but cannot assign
/// topology faces.
fn main_data_stream(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    dir: &InnerDir,
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some(stream) = reconstruct_main_data_stream(data, dir) else {
        return Ok(None);
    };
    ctx.retain_bytes(u64_from_index(stream.len()), "catia_logical_stream_bytes")?;
    Ok(Some(stream))
}

/// The logical stream of the unique largest `MainDataStream` descriptor.
fn reconstruct_main_data_stream(data: &[u8], dir: &InnerDir) -> Option<Vec<u8>> {
    let main = unique_largest_descriptor(
        dir.descriptors
            .iter()
            .filter(|descriptor| descriptor.name == "MainDataStream"),
    )?;
    Some(reconstruct_logical_stream(data, main, dir.inner))
}

fn unique_largest_descriptor<'a>(
    descriptors: impl IntoIterator<Item = &'a Descriptor>,
) -> Option<&'a Descriptor> {
    let mut selected = None;
    let mut selected_length = 0;
    let mut equal_count = 0;
    for descriptor in descriptors {
        let logical_length = descriptor.logical_length();
        if selected.is_none() || logical_length > selected_length {
            selected = Some(descriptor);
            selected_length = logical_length;
            equal_count = 1;
        } else if logical_length == selected_length {
            equal_count += 1;
        }
    }
    (equal_count == 1).then_some(selected).flatten()
}

/// Identify the storage variant from container-level evidence ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#1-variant-families)).
///
/// The identification is intentionally structural: standard-nested requires an
/// FBB spine plus an admitted standard edge-table grammar; FBB-only requires
/// an admitted two-table FBB edge grammar. The delimiter byte sequence is not
/// sufficient to distinguish them because FBB-only widths one and three reuse
/// the standard delimiter. Zero-entity requires no nested container and an
/// `a9 03` family; the object-stream / E5 families are named from their record
/// census. An admitted standard edge-table grammar is a complete nested FBB
/// spine and owns route selection over a coherent E5 walk. An FBB-only grammar
/// is a partial spine; when it, or a face run without an admitted grammar,
/// coexists with a coherent E5 walk, E5 owns the route. Without that walk, a
/// closed point-run solid is standard nested, and another face run without an
/// admitted grammar leaves the object stream as the topology.
/// Anything that matches no invariant is [`Variant::Unknown`]; [`scan_bytes`]
/// then separates the files that store no geometry.
fn identify_variant(
    ctx: &DecodeContext<'_>,
    inner: Option<&InnerDir>,
    brep: Option<&[u8]>,
    main_data_stream: Option<&[u8]>,
    census: &Census,
    coherent_e5: bool,
    point_run: &PointRunSolid,
) -> Result<Variant, CodecError> {
    Ok(match (inner, brep) {
        // A standard edge table establishes a complete nested FBB body. It
        // takes precedence over an unrelated E5 stream in the same container,
        // unless it is one compact table of the second kind.
        (Some(_), Some(brep)) if census.fbb_runs > 0 => {
            let main = main_data_stream.unwrap_or(brep);
            match identify_fbb_variant(ctx, main, census)? {
                Some(Variant::StandardNested)
                    if !coherent_e5
                        || !crate::families::standard::fbb::has_compact_second_kind_table(main) =>
                {
                    Variant::StandardNested
                }
                _ if coherent_e5 => Variant::E5Stream,
                Some(variant) => variant,
                None if main_data_stream.is_some_and(|main| point_run.closes(brep, main)) => {
                    Variant::StandardNested
                }
                None => Variant::FloatPackedInnerNoFbb,
            }
        }
        // E5 is the geometry route when no complete nested FBB body is present.
        _ if coherent_e5 => Variant::E5Stream,
        // No nested container at all.
        (None, _) => {
            if census.a9_records > 0 {
                Variant::ZeroEntity
            } else {
                Variant::Unknown
            }
        }
        // Nested container, but its directory catalogues no BREP body.
        (Some(_), None) => Variant::InnerNoDirectory,
        (Some(_), Some(_)) => Variant::FloatPackedInnerNoFbb,
    })
}

/// The variant of the FBB grammar that `stream` admits.
///
/// Among several face runs, the complete populations decide first.
fn admitted_fbb_variant(
    ctx: &DecodeContext<'_>,
    stream: &[u8],
    fbb_runs: usize,
) -> Result<Option<Variant>, CodecError> {
    use crate::families::standard::fbb::{
        fbb_only_edge_count, fbb_population_layouts, standard_edge_count, EdgeTableForm,
    };

    let of_populations = || {
        let layouts = fbb_population_layouts(stream);
        let standard = layouts
            .iter()
            .any(|layout| layout.edge_table_form == EdgeTableForm::Standard);
        match (layouts.is_empty(), standard) {
            (true, _) => None,
            (false, true) => Some(Variant::StandardNested),
            (false, false) => Some(Variant::FbbOnly),
        }
    };
    if fbb_runs > 1 {
        if let Some(variant) = of_populations() {
            return Ok(Some(variant));
        }
    }
    if standard_edge_count(ctx, stream)?.is_some() {
        return Ok(Some(Variant::StandardNested));
    }
    if fbb_only_edge_count(stream).is_some() {
        return Ok(Some(Variant::FbbOnly));
    }
    Ok(if fbb_runs > 1 { None } else { of_populations() })
}

fn identify_fbb_variant(
    ctx: &DecodeContext<'_>,
    brep: &[u8],
    census: &Census,
) -> Result<Option<Variant>, CodecError> {
    if let Some(variant) = admitted_fbb_variant(ctx, brep, census.fbb_runs)? {
        return Ok(Some(variant));
    }
    Ok((census.edge_delimiters == 0 && census.vertex_markers > 0).then_some(Variant::FbbOnly))
}

/// Nested standard or FBB-only variant admitted by a complete walk of the
/// governing `MainDataStream`.
pub(crate) fn admitted_nested_spine_variant(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Option<Variant>, CodecError> {
    let Some(main) = scan.main_data_stream() else {
        return Ok(None);
    };
    let runs = fbb_run_ranges(main).len();
    if runs == 0 {
        return Ok(None);
    }
    let admitted = admitted_fbb_variant(ctx, main, runs)?;
    let point_run = admitted.is_none()
        && scan
            .brep
            .as_deref()
            .is_some_and(|brep| scan.point_run.closes(brep, main));
    Ok(admitted.or_else(|| point_run.then_some(Variant::StandardNested)))
}

/// Identify a whole `.CATPart` byte image.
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
    let inner = nested_store::select(&data, outer.as_ref());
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
    let previews = preview_images_in_segments(&data, &finjpl_segments);
    let last_save_version = last_save_version_in_segments(&data, &finjpl_segments);
    let outer_container_inventory = match outer.as_ref() {
        Some(directory) => outer_container_inventory(&data, directory),
        None => OuterContainerInventory::default(),
    };

    let a9_records = match outer_preamble_range(&data) {
        Some(range) => {
            crate::families::zero_entity::records::zero_entity_records_in_range(&data, range).len()
        }
        None => 0,
    };
    let mut census = Census {
        a9_records,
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
            .map(|range| (range.end - range.start) / fbb_row::LEN)
            .sum();
        census.edge_delimiters = count_subslice(b, EDGE_DELIMITER);
        census.vertex_markers = count_subslice(b, VERTEX_MARKER);
    }

    let e5_records = select_e5_records(
        ctx,
        &data,
        outer.as_ref(),
        outer_body.as_ref(),
        &finjpl_segments,
    )?;
    let document_kind = classify_v5_with_outer(
        &data,
        outer.as_ref(),
        &outer_container_inventory.declared_classes,
        || inner.as_ref().is_some_and(catalogs_part_stream),
    );
    let point_run = PointRunSolid::default();
    let variant = identify_variant(
        ctx,
        inner.as_ref(),
        brep.as_deref(),
        main_bytes,
        &census,
        e5_records.is_some(),
        &point_run,
    )?;

    let mut scan = ContainerScan {
        data,
        outer_dir_offset,
        outer_dir_length,
        outer,
        inner,
        brep,
        main_data_stream,
        previews,
        last_save_version,
        external_references: storage.external_references,
        document_name: storage.document_name,
        finjpl_segments,
        outer_container_declarations: outer_container_inventory.resolved,
        has_outer_container_declarations: outer_container_inventory.has_declarations,
        census,
        variant,
        document_kind,
        e5_records,
        edge_blocks: crate::families::consolidated::records::EdgeBlockCache::default(),
        visualization_tables: std::sync::OnceLock::new(),
        point_run,
    };
    let stores_none = match scan.variant {
        Variant::Unknown => {
            unknown_stores_no_boundary_representation(&scan)
                || product_stores_no_boundary_representation(&scan)
        }
        Variant::ZeroEntity => product_stores_no_boundary_representation(&scan),
        _ => false,
    };
    if stores_none && scan.has_outer_container_declarations {
        scan.variant = Variant::NoGeometryStore;
    }
    Ok(scan)
}

/// Build a [`ContainerSummary`] enumerating the outer and inner directories'
/// streams and the identified variant.
pub(crate) fn summarize(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<ContainerSummary, CodecError> {
    struct ExtentWords<'a>(&'a [Extent]);
    impl std::fmt::Display for ExtentWords<'_> {
        fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            for (index, extent) in self.0.iter().enumerate() {
                if index != 0 {
                    out.write_str(",")?;
                }
                write!(out, "0x{:08x}", extent.trailing_word)?;
            }
            Ok(())
        }
    }
    let mut entries = Vec::new();

    for (directory, dir) in [
        ("outer", scan.outer.as_ref()),
        ("inner", scan.inner.as_ref()),
    ] {
        let Some(dir) = dir else { continue };
        for d in &dir.descriptors {
            let mut attributes = BTreeMap::new();
            attributes.insert("directory".to_owned(), directory.to_string());
            attributes.insert("desc_offset".to_owned(), format!("{}", d.desc_offset));
            attributes.insert("extent_count".to_owned(), format!("{}", d.extents.len()));
            attributes.insert(
                "extent_words".to_owned(),
                format!("{}", ExtentWords(&d.extents)),
            );
            if directory == "outer" {
                if let Some(declaration) = scan
                    .outer_container_declarations
                    .iter()
                    .find(|declaration| declaration.stream_name == d.name)
                {
                    attributes.insert("container_class".to_owned(), declaration.class_name.clone());
                    attributes.insert(
                        "container_base_class".to_owned(),
                        declaration.base_class.clone(),
                    );
                    attributes.insert(
                        "container_ordinal".to_owned(),
                        format!("{}", declaration.ordinal),
                    );
                    attributes.insert(
                        "container_data_offset".to_owned(),
                        format!("{}", declaration.data_offset),
                    );
                }
            }
            let phys = d.logical_length();
            let name = if d.name.is_empty() {
                format!("{directory}-stream@{}", d.desc_offset)
            } else {
                d.name.clone()
            };
            entries.push(ContainerEntry {
                name,
                role: ContainerRole::Stream,
                storage: EntryStorage::verbatim(VerbatimLabel::None, phys),
                attributes,
            });
        }
    }
    for (index, preview) in scan.previews.iter().enumerate() {
        let mut attributes = BTreeMap::new();
        attributes.insert("file_offset".to_owned(), format!("{}", preview.range.start));
        attributes.insert("width".to_owned(), format!("{}", preview.width));
        attributes.insert("height".to_owned(), format!("{}", preview.height));
        attributes.insert("components".to_owned(), format!("{}", preview.components));
        let name = format!("CATPreview#{index}");
        entries.push(ContainerEntry {
            name,
            role: ContainerRole::Preview,
            storage: EntryStorage::Compressed {
                method: CompressionMethod::Jpeg,
                stored: Some(u64_from_index(preview.range.end - preview.range.start)),
                expanded: None,
            },
            attributes,
        });
    }
    for reference in &scan.external_references {
        let mut attributes = BTreeMap::new();
        attributes.insert("file_offset".to_owned(), format!("{}", reference.offset));
        let storage = EntryStorage::framed_by(
            VerbatimLabel::None,
            reference.target.as_str().into(),
            LENGTH_PREFIXED_ASCII_HEADER.ok_or_else(|| {
                CodecError::InvalidInput("CATIA ASCII framing must be nonzero".into())
            })?,
        );
        let name = reference.target.clone();
        entries.push(ContainerEntry {
            name,
            role: ContainerRole::ExternalReference,
            storage,
            attributes,
        });
    }
    for (index, segment) in scan.finjpl_segments.iter().enumerate() {
        let mut attributes = BTreeMap::new();
        attributes.insert("file_offset".to_owned(), format!("{}", segment.range.start));
        attributes.insert(
            "type_word".to_owned(),
            format!("0x{:08x}", segment.type_word),
        );
        let family = match segment.kind() {
            FinjplKind::Storage => "storage",
            FinjplKind::ProjectFlags => "project-flags",
            FinjplKind::Other => "other",
        };
        attributes.insert("family".to_owned(), family.to_string());
        let name = match &segment.name {
            Some(name) => name.to_owned(),
            None => {
                format!("FINJPL#{index}")
            }
        };
        entries.push(ContainerEntry {
            name,
            role: ContainerRole::FinjplSegment,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                u64_from_index(segment.range.end - segment.range.start),
            ),
            attributes,
        });
    }

    let notes = notes(scan);

    let matched = crate::dialect::classify(scan)?;
    let mut losses = Vec::new();
    let admission = crate::product::admission(
        ctx,
        scan.document_kind,
        &scan.data,
        scan.outer
            .as_ref()
            .map(|outer| (outer, scan.outer_container_declarations.as_slice())),
    )?;
    crate::product::record_losses(&mut losses, admission, scan.document_kind);
    if let Some(loss) = crate::dialect::dialect_loss(&matched) {
        losses.push(loss);
    }
    Ok(ContainerSummary::classified(
        cadmpeg_core::dialect::DialectLayers::of(matched),
        cadmpeg_ir::ContainerKind::V5Cfv2,
        entries,
        losses,
        notes,
    ))
}

/// Build the diagnostic notes shared by inspection and decode reports.
pub(crate) fn notes(scan: &ContainerScan) -> Vec<String> {
    let mut notes = Vec::new();
    let outer = format!(
        "outer V5_CFV2 container: directory offset {} + length {} = {} (file size {}); document kind: {}; variant: {}",
        scan.outer_dir_offset,
        scan.outer_dir_length,
        u64::from(scan.outer_dir_offset) + u64::from(scan.outer_dir_length),
        scan.data.len(),
        scan.document_kind.as_str(),
        scan.variant.description(),
    );
    notes.push(outer);

    if let Some(dir) = &scan.outer {
        let note = format!(
            "outer CATIA_V5 CB0001 directory with {} stream(s)",
            dir.descriptors.len()
        );
        notes.push(note);
    }

    match &scan.inner {
        Some(dir) => {
            let note = format!(
                "nested V5_CFV2 at file offset {} with a CATIA_V5 CB0001 directory of {} stream(s)",
                dir.header_offset,
                dir.descriptors.len(),
            );
            notes.push(note);
        }
        None => {
            let note =
                "no nested V5_CFV2 sub-container (outer-preamble record families only)".to_owned();
            notes.push(note);
        }
    }

    if scan.brep.is_some() {
        let note = format!(
            "MainDataStream census: {} FBB group(s) \
                 containing {} face row(s), {} vertex record(s), {} edge-table delimiter(s)",
            scan.census.fbb_runs,
            scan.census.fbb_face_rows,
            scan.census.vertex_markers,
            scan.census.edge_delimiters,
        );
        notes.push(note);
    }
    if scan.census.a9_records > 0 || scan.census.e5_markers > 0 {
        let note = format!(
            "record-family census: {} a9 03, {} e5 0d 03",
            scan.census.a9_records, scan.census.e5_markers
        );
        notes.push(note);
    }
    if let Some(version) = &scan.last_save_version {
        let note = format!(
            "last saved by CATIA V{}R{} SP{} HF{} ({})",
            version.version,
            version.release,
            version.service_pack,
            version.hot_fix,
            version.build_date
        );
        notes.push(note);
    }
    let note = "container-level enumeration; `decode` applies the identified storage family's \
     standard, freeform, E5, zero-entity, or metadata-fallback route"
        .to_owned();
    notes.push(note);
    notes
}

#[cfg(test)]
mod naming_tests;

#[cfg(test)]
mod store_tests;

#[cfg(test)]
mod stream_tests;

#[cfg(test)]
mod tests;
