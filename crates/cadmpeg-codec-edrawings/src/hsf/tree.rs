// SPDX-License-Identifier: Apache-2.0
//! Single-pass segment tree over a HOOPS Stream Format model stream.
//!
//! One walk produces every segment with its name, parent, children, byte span,
//! and ordered non-bulk records. Bulk payloads (shells, grids, fonts, clip
//! regions, textures, images, polylines, polygons, poly-polylines, and NURBS
//! curves) stay byte ranges into the inflated stream. Object records (`S` and
//! `&`) and reopened side-object scopes (`s`) sit beside the tree keyed by
//! object id, and every `q` slot records the sequential object id it claims.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::pmi::TextStyle;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::unknown::part::Cause;

use super::shape::MILLIMETRES_PER_METRE;
use super::walk::{Instance, Record, Shell, TextFont, UserDataKind, WalkError, Walker};
use crate::dialect::Grammar;

/// Font `size_units` code for standard object-space units in `F` records.
const FONT_SIZE_UNIT_OBJECT: u8 = 0;
/// Font `size_units` code for object-space metres in observed `F` records.
const FONT_SIZE_UNIT_OBJECT_METRES: u8 = 6;
/// JPEG magic header.
const JPEG_MAGIC: [u8; 3] = [0xff, 0xd8, 0xff];
/// PNG magic header.
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Reopened side-object ids and text slot ids handled by drawings, structure,
/// or annotations so unconsumed entries are counted once.
#[derive(Debug, Default)]
pub(super) struct ClaimedSide {
    pub(super) objects: BTreeSet<u32>,
    pub(super) texts: BTreeSet<u32>,
}

/// Most segments one model stream may open (including the virtual root).
// resource-cap: MAX_SEGMENTS = 2
pub(super) const MAX_SEGMENTS: usize = 1_000_000;
/// Most object slots one stream may declare.
// resource-cap: MAX_SLOTS = 2
pub(super) const MAX_SLOTS: usize = 8_000_000;
/// Most objects the store keeps.
// resource-cap: MAX_OBJECTS = 2
pub(super) const MAX_OBJECTS: usize = 8_000_000;
/// Most duplicate object spans kept for individual give-up parts.
// resource-cap: MAX_DUPLICATE_OBJECTS = 2
const MAX_DUPLICATE_OBJECTS: usize = 1_000;
/// Operation label for retained segment-tree storage.
const RETAIN_TREE: &str = "edrawings_segment_tree";
/// Operation label for admitted segment-tree entities.
const ADMIT_TREE: &str = "edrawings_segment_tree_item";
/// Amortized overhead charged per `BTreeMap` entry in the segment tree.
const BTREE_ENTRY_OVERHEAD: usize = 64;
/// ASCII bytes of the `UserIndexData` key that carries a UTF-8 name.
const INDEX_KEY_NAME: &[u8; 4] = b"name";

/// Converts a compact non-zero slot `closed_segment` reference to [`SegmentId`].
pub(super) fn slot_segment(closed: Option<NonZeroU32>) -> Option<SegmentId> {
    closed.and_then(|id| usize::try_from(id.get()).ok().map(SegmentId))
}

fn compact_segment(id: Option<SegmentId>) -> Option<NonZeroU32> {
    id.and_then(|seg| u32::try_from(seg.0).ok())
        .and_then(NonZeroU32::new)
}

fn utf8_len_latin1(bytes: &[u8]) -> usize {
    bytes.iter().map(|&b| if b < 0x80 { 1 } else { 2 }).sum()
}

/// Byte range within the inflated model stream.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) end: usize,
}

/// Index of a segment in [`SegmentTree::segments`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct SegmentId(pub(super) usize);

/// What the object slot `q` that follows refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SlotKind {
    /// A null shell placeholder.
    Shell,
    /// A visibility record opening a text slot.
    Text,
    /// A texture definition.
    Texture,
    /// Anything else.
    Other,
}

/// Metadata extracted from the opening application-data header block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HeaderMeta<'a> {
    pub(super) revision: u32,
    pub(super) include_path: &'a [u8],
}

/// One segment in the model stream hierarchy.
#[derive(Debug, Default)]
pub(super) struct Segment<'a> {
    pub(super) name: String,
    pub(super) parent: Option<SegmentId>,
    pub(super) children: Vec<SegmentId>,
    pub(super) depth: usize,
    pub(super) span: Span,
    pub(super) records: Vec<SegmentRecord<'a>>,
}

/// One reopened side-object scope (`s <id> ... )`).
#[derive(Debug)]
pub(super) struct ReopenedObject<'a> {
    pub(super) id: u32,
    pub(super) span: Span,
    pub(super) records: Vec<SegmentRecord<'a>>,
}

/// An object record stored beside the tree and the bytes of its record.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredObject<'a> {
    pub(super) object: Object<'a>,
    pub(super) span: Span,
}

/// A shell record stored beside the tree.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredShell<'a> {
    pub(super) shell: Shell<'a>,
    pub(super) attributes: &'a [u8],
}

/// An object of the store.
#[derive(Debug, Clone, Copy)]
pub(super) enum Object<'a> {
    /// A shell (`S`).
    Shell(StoredShell<'a>),
    /// A repeat-object instance (`&`).
    Instance(Instance),
}

/// One record inside a segment or reopened scope.
#[derive(Debug, Clone, Copy)]
pub(super) struct SegmentRecord<'a> {
    pub(super) kind: RecordKind<'a>,
}

/// Kept record payloads and byte ranges for stream records in stream order.
/// Unread record kinds are walked without storing an entry.
#[derive(Debug, Clone, Copy)]
pub(super) enum RecordKind<'a> {
    ViewCamera,
    Include {
        path: &'a [u8],
    },
    Style {
        path: &'a [u8],
    },
    Slot {
        id: u32,
        kind: SlotKind,
        closed_segment: Option<NonZeroU32>,
    },
    UserOption(&'a [u8]),
    UserOptionWide(&'a [u8]),
    UserIndexData(Span),
    ModellingMatrix(Span),
    TextureMatrix(Span),
    Colour {
        mask: u32,
        rgb: [u8; 3],
    },
    ColourByIndex {
        mask: u32,
        index: u16,
    },
    ColourMap(Span),
    Material(Span),
    Visibility {
        mask: u32,
        value: u32,
    },
    RenderingOptions(Span),
    LineWeight {
        value: f32,
    },
    LinePattern(Span),
    EdgePattern(Span),
    LineStyle(Span),
    TextFont(Span),
    TextAlignment(u8),
    ClipRegion(Span),
    Texture(Span),
    Image(Span),
    NurbsCurve(Span),
    Marker([f32; 3]),
    Line {
        points: &'a [u8],
    },
    Polyline(Span),
    Polygon(Span),
    Circle {
        points: &'a [u8],
    },
    CircularArc {
        points: &'a [u8],
    },
    Ellipse {
        points: &'a [u8],
    },
    EllipticalArc(Span),
    Text(Span),
    PolyPolyline(Span),
    Grid,
}

/// The parsed segment tree and side tables of one inflated model stream.
#[derive(Debug)]
pub(super) struct SegmentTree<'a> {
    pub(super) grammar: Grammar,
    root: SegmentId,
    pub(super) stream: &'a [u8],
    pub(super) header: Option<HeaderMeta<'a>>,
    pub(super) segments: Vec<Segment<'a>>,
    pub(super) objects: BTreeMap<u32, StoredObject<'a>>,
    pub(super) reopened: BTreeMap<u32, ReopenedObject<'a>>,
    pub(super) texts: BTreeMap<u32, String>,
    pub(super) duplicate_objects: Vec<(u32, Span)>,
    /// Duplicate object records beyond [`MAX_DUPLICATE_OBJECTS`].
    pub(super) duplicate_object_overflow: usize,
    /// The error that stopped the walk early, if the stream was only read in part.
    pub(super) stop: Option<WalkError>,
    /// Trailing user-data block that could not be parsed; earlier records were kept.
    pub(super) unparsed_trailer: Option<(usize, &'static str)>,
}

/// Decodes Latin-1 bytes into text.
pub(super) fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Decodes UTF-16LE bytes; a trailing odd byte and bad pairs become U+FFFD.
pub(super) fn utf16(bytes: &[u8]) -> String {
    let mut view = View::over_retained(bytes);
    let units = std::iter::from_fn(|| view.u16_le());
    char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Decodes a `Text` record payload strictly according to its encoding byte.
/// Never inserts replacement characters for malformed Unicode.
pub(super) fn decode_text(encoding: Option<u8>, bytes: &[u8]) -> Option<String> {
    match encoding {
        None if bytes.is_ascii() => std::str::from_utf8(bytes).ok().map(str::to_owned),
        None => None,
        Some(0) => Some(latin1(bytes)),
        Some(5 | 8) => {
            if !bytes.len().is_multiple_of(2) {
                return None;
            }
            let mut view = View::over_retained(bytes);
            let units = std::iter::from_fn(|| view.u16_le());
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()
        }
        Some(6) => {
            if !bytes.len().is_multiple_of(4) {
                return None;
            }
            let mut view = View::over_retained(bytes);
            std::iter::from_fn(|| view.u32_le())
                .map(char::from_u32)
                .collect()
        }
        Some(10) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        Some(_) => None,
    }
}

/// Decoded `TextFont` (`F`) fields shared across annotations and drawings.
#[derive(Debug, Default, Clone)]
pub(super) struct DecodedFont {
    pub(super) family: Option<String>,
    pub(super) height_mm: Option<f64>,
    pub(super) rotation_rad: Option<f64>,
}

impl DecodedFont {
    /// Converts this font into a neutral [`TextStyle`] when at least one field is set.
    pub(super) fn to_text_style(&self) -> Option<TextStyle> {
        let style = TextStyle {
            height: self.height_mm.and_then(PositiveLength::new),
            font_family: self.family.clone(),
        };
        (!style.is_empty()).then_some(style)
    }
}

/// Parses the operands of an HSF `TextFont` (`F`) record, merging into `base`.
pub(super) fn apply_text_font(font: &TextFont<'_>, version: (u16, u16), base: &mut DecodedFont) {
    let mut view = View::over_retained(font.operands);
    let enabled = font.mask & font.value;
    if enabled & 1 != 0 {
        let Some(len) = view.u8() else { return };
        let Some(name_bytes) = view.take(usize::from(len)) else {
            return;
        };
        let raw = latin1(name_bytes);
        let family = raw.trim().trim_matches('`').trim();
        if !family.is_empty() {
            base.family = Some(family.to_owned());
        }
    }
    if enabled & 2 != 0 {
        let Some(size) = view.f32_le() else { return };
        let Some(units) = view.u8() else { return };
        if matches!(units, FONT_SIZE_UNIT_OBJECT | FONT_SIZE_UNIT_OBJECT_METRES)
            && size.is_finite()
            && size > 0.0
        {
            base.height_mm = Some(f64::from(size) * MILLIMETRES_PER_METRE);
        }
    }
    if enabled & 4 != 0 && view.take(5).is_none() {
        return;
    }
    if enabled & 8 != 0 && view.take(1).is_none() {
        return;
    }
    if enabled & 16 != 0 {
        let Some(degrees) = view.f32_le() else { return };
        if degrees.is_finite() {
            base.rotation_rad = Some(f64::from(degrees).to_radians());
        }
    }
    for (bit, len) in [
        (32_u32, 4_usize),
        (64, 4),
        (256, 5),
        (512, 4),
        (0x1_0000, 5),
        (0x20_0000, 1),
    ] {
        if enabled & bit != 0 && view.take(len).is_none() {
            return;
        }
    }
    let ext_len = if version >= (13, 25) { 6 } else { 1 };
    for bit in [0x10_0000_u32, 0x40_0000] {
        if font.mask & bit != 0 && view.take(ext_len).is_none() {
            return;
        }
    }
}

/// Identifies the MIME media type of a supported embedded image payload.
pub(super) fn image_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&JPEG_MAGIC) {
        Some("image/jpeg")
    } else if bytes.starts_with(&PNG_MAGIC) {
        Some("image/png")
    } else {
        None
    }
}

/// Parses an RGB colour map (`0x0c`) payload when `format == 0`.
pub(super) fn decode_colour_map(format: u8, count: u32, colours: &[u8]) -> Option<Vec<[u8; 3]>> {
    if format != 0 {
        return None;
    }
    let n = usize::try_from(count).ok()?;
    let expected = n.checked_mul(3)?;
    if colours.len() < expected {
        return None;
    }
    let mut view = View::over_retained(colours);
    let mut table = Vec::with_capacity(n);
    for _ in 0..n {
        table.push([view.u8()?, view.u8()?, view.u8()?]);
    }
    Some(table)
}

/// Parses three whitespace-separated finite floats clamped to `0..=1`.
pub(super) fn parse_rgb_floats(value: &str) -> Option<[f64; 3]> {
    let mut iter = value
        .split_whitespace()
        .map(|part| part.parse::<f64>().ok().filter(|v| v.is_finite()));
    let (r, g, b) = (iter.next()??, iter.next()??, iter.next()??);
    Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
}

/// Parses one finite float clamped to `0..=1`.
pub(super) fn parse_unit_float(value: &str) -> Option<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
}

/// Builds the `/`-joined path of `seg_id` without a leading slash by walking
/// parent links on demand.
pub(super) fn segment_path(tree: &SegmentTree<'_>, seg_id: SegmentId) -> String {
    let mut parts = Vec::new();
    let mut cursor = Some(seg_id);
    while let Some(id) = cursor {
        if id == tree.root() {
            break;
        }
        let Some(seg) = tree.segment(id) else {
            break;
        };
        parts.push(seg.name.as_str());
        cursor = seg.parent;
    }
    parts.reverse();
    parts.join("/")
}

/// Decodes a `UserOption` or `UserOptionWide` record, yielding its text and
/// whether a narrow record carried non-ASCII bytes whose code page is assumed.
fn decode_option(kind: RecordKind<'_>) -> Option<(Cow<'_, str>, bool)> {
    match kind {
        RecordKind::UserOption(bytes) => {
            if bytes.is_ascii() {
                std::str::from_utf8(bytes)
                    .ok()
                    .map(|text| (Cow::Borrowed(text), false))
            } else {
                Some((Cow::Owned(latin1(bytes)), true))
            }
        }
        RecordKind::UserOptionWide(bytes) => Some((Cow::Owned(utf16(bytes)), false)),
        _ => None,
    }
}

/// Visits every `(key, value, encoding_assumed)` field of a `UserOption` or
/// `UserOptionWide` record. Returns whether `kind` was an option record.
pub(super) fn for_each_option(kind: RecordKind<'_>, mut f: impl FnMut(&str, &str, bool)) -> bool {
    let Some((text, assumed)) = decode_option(kind) else {
        return false;
    };
    for (key, value) in option_fields(&text) {
        f(key, value, assumed);
    }
    true
}

/// Parses `key=value` fields separated by commas, handling both single- and
/// double-backtick quoted values.
pub(super) fn option_fields(text: &str) -> Vec<(&str, &str)> {
    let mut fields = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let (value, remainder) = if let Some(tail) = after.strip_prefix("``,") {
            ("", tail)
        } else if after == "``" {
            ("", "")
        } else if let Some(double) = after.strip_prefix("``") {
            match double.split_once("``") {
                Some((value, tail)) => (value, tail.strip_prefix(',').unwrap_or(tail)),
                None => (double, ""),
            }
        } else if let Some(quoted) = after.strip_prefix('`') {
            match quoted.split_once('`') {
                Some((value, tail)) => (value, tail.strip_prefix(',').unwrap_or(tail)),
                None => (quoted, ""),
            }
        } else {
            match after.split_once(',') {
                Some((value, tail)) => (value, tail),
                None => (after, ""),
            }
        };
        fields.push((key.trim(), value));
        rest = remainder;
    }
    fields
}

/// Reads the UTF-8 `name` entry from a `UserIndexData` (`m`) payload.
pub(super) fn user_index_name(count: u32, entries: &[u8]) -> Option<String> {
    let mut view = View::over_retained(entries);
    for _ in 0..count {
        let key = view.take(4)?;
        let len = usize::try_from(view.u32_le()?).ok()?;
        let value = view.take(len)?;
        if key == INDEX_KEY_NAME {
            let trimmed = value.strip_suffix(&[0]).unwrap_or(value);
            if let Ok(text) = std::str::from_utf8(trimmed) {
                let text = text.trim();
                if !text.is_empty() {
                    return Some(text.to_owned());
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Segment(SegmentId),
    Reopen(u32),
    DuplicateReopen,
}

impl<'a> SegmentTree<'a> {
    /// Walks `view` once and returns its segment tree and object store. When
    /// the walk or a resource cap stops before the end of the stream, the
    /// segments and objects read so far are kept and [`Self::stop`] records
    /// the stop. Retained memory and entities are charged to `ctx`.
    pub(super) fn collect(
        ctx: &DecodeContext<'_>,
        view: View<'a>,
        grammar: Grammar,
    ) -> Result<Self, CodecError> {
        let stream = view.window();
        let mut builder = TreeBuilder {
            ctx,
            tree: SegmentTree {
                grammar,
                root: SegmentId(0),
                stream,
                header: None,
                segments: vec![Segment {
                    name: String::new(),
                    parent: None,
                    children: Vec::new(),
                    depth: 0,
                    span: Span {
                        start: 0,
                        end: stream.len(),
                    },
                    records: Vec::new(),
                }],
                objects: BTreeMap::new(),
                reopened: BTreeMap::new(),
                texts: BTreeMap::new(),
                duplicate_objects: Vec::new(),
                duplicate_object_overflow: 0,
                stop: None,
                unparsed_trailer: None,
            },
            stack: vec![Frame::Segment(SegmentId(0))],
            next_slot: 0,
            previous_slot: SlotKind::Other,
            closed: None,
        };
        let mut walker = Walker::new(view, grammar);
        loop {
            let record = match walker.next() {
                Ok(record) => record,
                Err(error) => {
                    builder.close_open_frames(error.offset);
                    builder.tree.stop = Some(error);
                    break;
                }
            };
            if matches!(record, Record::End) {
                break;
            }
            if let Record::UnparsedTrailer { offset, reason } = record {
                builder.tree.unparsed_trailer = Some((offset, reason));
                break;
            }
            let span = Span {
                start: walker.offset(),
                end: walker.end(),
            };
            if let Err(reason) = builder.record(record, span)? {
                let offset = walker.offset();
                let opcode = stream.get(offset).copied().unwrap_or(0);
                builder.close_open_frames(offset);
                builder.tree.stop = Some(WalkError {
                    offset,
                    opcode,
                    flag: None,
                    reason,
                    cause: Cause::Undecoded,
                });
                break;
            }
        }
        Ok(builder.tree)
    }

    /// Re-parses the single record stored at `span`.
    pub(super) fn parse_record(&self, span: Span) -> Option<Record<'a>> {
        Walker::new(View::over_retained(self.slice(span)), self.grammar)
            .next()
            .ok()
    }

    /// Returns the virtual root segment id.
    pub(super) const fn root(&self) -> SegmentId {
        self.root
    }

    /// Returns the segment at `id`.
    pub(super) fn segment(&self, id: SegmentId) -> Option<&Segment<'a>> {
        self.segments.get(id.0)
    }

    /// Returns the direct children of segment `id`.
    pub(super) fn children(&self, id: SegmentId) -> &[SegmentId] {
        self.segment(id).map_or(&[], |s| s.children.as_slice())
    }

    /// Returns the first direct child of `parent` whose name equals `name`.
    pub(super) fn child_named(&self, parent: SegmentId, name: &str) -> Option<SegmentId> {
        self.children(parent)
            .iter()
            .copied()
            .find(|&child| self.segment(child).is_some_and(|s| s.name == name))
    }

    /// Looks up a reopened side-object scope (`s`) by object id.
    pub(super) fn reopened_object(&self, id: u32) -> Option<&ReopenedObject<'a>> {
        self.reopened.get(&id)
    }

    /// Looks up a decoded text object by object id.
    pub(super) fn text(&self, id: u32) -> Option<&str> {
        self.texts.get(&id).map(String::as_str)
    }

    /// Returns the raw stream bytes covered by `span`.
    pub(super) fn slice(&self, span: Span) -> &'a [u8] {
        self.stream.get(span.start..span.end).unwrap_or(&[])
    }

    /// Counts reopened side-object scopes holding image or geometry primitives
    /// whose ids are not in `excluded`.
    pub(super) fn annotation_object_count(&self, excluded: &BTreeSet<u32>) -> usize {
        self.reopened
            .values()
            .filter(|object| !excluded.contains(&object.id))
            .filter(|object| {
                object.records.iter().any(|record| {
                    matches!(
                        record.kind,
                        RecordKind::Image(_)
                            | RecordKind::Marker(_)
                            | RecordKind::Line { .. }
                            | RecordKind::Polyline(_)
                            | RecordKind::Polygon(_)
                            | RecordKind::Circle { .. }
                            | RecordKind::CircularArc { .. }
                            | RecordKind::Ellipse { .. }
                            | RecordKind::EllipticalArc(_)
                            | RecordKind::PolyPolyline(_)
                            | RecordKind::Grid
                    )
                })
            })
            .count()
    }
}

struct TreeBuilder<'a, 'c, 'r> {
    ctx: &'c DecodeContext<'r>,
    tree: SegmentTree<'a>,
    stack: Vec<Frame>,
    next_slot: u32,
    previous_slot: SlotKind,
    closed: Option<SegmentId>,
}

impl<'a> TreeBuilder<'a, '_, '_> {
    fn close_open_frames(&mut self, end: usize) {
        while let Some(frame) = self.stack.pop() {
            match frame {
                Frame::Segment(id) => {
                    if let Some(segment) = self.tree.segments.get_mut(id.0) {
                        segment.span.end = end;
                    }
                }
                Frame::Reopen(id) => {
                    if let Some(object) = self.tree.reopened.get_mut(&id) {
                        object.span.end = end;
                    }
                }
                Frame::DuplicateReopen => {}
            }
        }
    }

    fn has_object_id(&self, id: u32) -> bool {
        self.tree.objects.contains_key(&id)
            || self.tree.texts.contains_key(&id)
            || self.tree.reopened.contains_key(&id)
    }

    fn charge(&self, bytes: usize) -> Result<(), CodecError> {
        self.ctx.retain_bytes(u64_from_index(bytes), RETAIN_TREE)?;
        self.ctx.charge_entities(1, ADMIT_TREE)
    }

    fn push_record(&mut self, kind: RecordKind<'a>) -> Result<(), CodecError> {
        let record = SegmentRecord { kind };
        let ctx = self.ctx;
        let charge_record = || -> Result<(), CodecError> {
            ctx.retain_bytes(
                u64_from_index(std::mem::size_of::<SegmentRecord<'a>>()),
                RETAIN_TREE,
            )?;
            ctx.charge_entities(1, ADMIT_TREE)
        };
        match self.stack.last().copied() {
            Some(Frame::Segment(id)) => {
                if let Some(segment) = self.tree.segments.get_mut(id.0) {
                    charge_record()?;
                    segment.records.push(record);
                }
            }
            Some(Frame::Reopen(id)) => {
                if let Some(object) = self.tree.reopened.get_mut(&id) {
                    charge_record()?;
                    object.records.push(record);
                }
            }
            Some(Frame::DuplicateReopen) | None => {}
        }
        Ok(())
    }

    fn record_duplicate(&mut self, id: u32, span: Span) -> Result<(), CodecError> {
        if self.tree.duplicate_objects.len() < MAX_DUPLICATE_OBJECTS {
            self.charge(std::mem::size_of::<(u32, Span)>())?;
            self.tree.duplicate_objects.push((id, span));
        } else {
            self.tree.duplicate_object_overflow += 1;
        }
        Ok(())
    }

    fn insert_object(
        &mut self,
        id: u32,
        object: Object<'a>,
        span: Span,
    ) -> Result<Result<(), &'static str>, CodecError> {
        if self.has_object_id(id) {
            self.record_duplicate(id, span)?;
        } else {
            if self.tree.objects.len() >= MAX_OBJECTS {
                return Ok(Err("object count exceeds the cap"));
            }
            self.charge(std::mem::size_of::<StoredObject<'a>>() + BTREE_ENTRY_OVERHEAD)?;
            self.tree.objects.insert(id, StoredObject { object, span });
        }
        Ok(Ok(()))
    }

    fn record(
        &mut self,
        record: Record<'a>,
        span: Span,
    ) -> Result<Result<(), &'static str>, CodecError> {
        let closed = self.closed.take();
        let preserve_slot = matches!(record, Record::Close | Record::TagImplicit);
        match record {
            Record::Open(name) => {
                if self.tree.segments.len() >= MAX_SEGMENTS {
                    return Ok(Err("segment count exceeds the cap"));
                }
                self.charge(
                    std::mem::size_of::<Segment<'a>>()
                        + std::mem::size_of::<SegmentId>()
                        + utf8_len_latin1(name),
                )?;
                let parent = self.stack.iter().rev().find_map(|frame| match frame {
                    Frame::Segment(id) => Some(*id),
                    Frame::Reopen(_) | Frame::DuplicateReopen => None,
                });
                let depth = parent
                    .and_then(|id| self.tree.segments.get(id.0))
                    .map_or(1, |s| s.depth + 1);
                let id = SegmentId(self.tree.segments.len());
                self.tree.segments.push(Segment {
                    name: latin1(name),
                    parent,
                    children: Vec::new(),
                    depth,
                    span,
                    records: Vec::new(),
                });
                if let Some(parent_id) = parent {
                    if let Some(parent_seg) = self.tree.segments.get_mut(parent_id.0) {
                        parent_seg.children.push(id);
                    }
                }
                self.stack.push(Frame::Segment(id));
            }
            Record::Close => match self.stack.pop() {
                Some(Frame::Segment(id)) => {
                    if let Some(segment) = self.tree.segments.get_mut(id.0) {
                        segment.span.end = span.end;
                    }
                    self.closed = Some(id);
                }
                Some(Frame::Reopen(id)) => {
                    if let Some(object) = self.tree.reopened.get_mut(&id) {
                        object.span.end = span.end;
                    }
                }
                Some(Frame::DuplicateReopen) | None => {}
            },
            Record::Reopen(id) => {
                if self.has_object_id(id) {
                    self.record_duplicate(id, span)?;
                    self.stack.push(Frame::DuplicateReopen);
                } else {
                    if self.tree.reopened.len() >= MAX_OBJECTS {
                        return Ok(Err("reopened object count exceeds the cap"));
                    }
                    self.charge(std::mem::size_of::<ReopenedObject<'a>>() + BTREE_ENTRY_OVERHEAD)?;
                    self.tree.reopened.insert(
                        id,
                        ReopenedObject {
                            id,
                            span,
                            records: Vec::new(),
                        },
                    );
                    self.stack.push(Frame::Reopen(id));
                }
            }
            Record::TagImplicit => {
                self.closed = closed;
                let id = self.next_slot;
                if !matches!(usize::try_from(id), Ok(count) if count < MAX_SLOTS) {
                    return Ok(Err("object slot count exceeds the cap"));
                }
                self.next_slot = id + 1;
                self.push_record(RecordKind::Slot {
                    id,
                    kind: self.previous_slot,
                    closed_segment: compact_segment(closed),
                })?;
            }
            Record::NullShell => {
                self.previous_slot = SlotKind::Shell;
            }
            Record::Visibility { mask, value } => {
                self.previous_slot = SlotKind::Text;
                self.push_record(RecordKind::Visibility { mask, value })?;
            }
            Record::Texture(_) => {
                self.previous_slot = SlotKind::Texture;
                self.push_record(RecordKind::Texture(span))?;
            }
            Record::Shell {
                refinement_index: Some(id),
                shell,
                attributes,
            } => {
                let stored = StoredShell { shell, attributes };
                if let Err(reason) = self.insert_object(id, Object::Shell(stored), span)? {
                    return Ok(Err(reason));
                }
            }
            Record::RepeatObject(instance) => {
                let Ok(id) = u32::try_from(instance.own) else {
                    return Ok(Err("shell instance id exceeds 32 bits"));
                };
                if let Err(reason) = self.insert_object(id, Object::Instance(instance), span)? {
                    return Ok(Err(reason));
                }
            }
            Record::Text { encoding, text, .. } => {
                if let Some(Frame::Reopen(id)) = self.stack.last().copied() {
                    if !self.tree.objects.contains_key(&id) && !self.tree.texts.contains_key(&id) {
                        if let Some(decoded) = decode_text(encoding, text) {
                            if self.tree.texts.len() < MAX_OBJECTS {
                                self.charge(
                                    std::mem::size_of::<String>()
                                        + decoded.len()
                                        + BTREE_ENTRY_OVERHEAD,
                                )?;
                                self.tree.texts.insert(id, decoded);
                            } else {
                                return Ok(Err("text object count exceeds the cap"));
                            }
                        }
                    }
                }
                self.push_record(RecordKind::Text(span))?;
            }
            Record::UserData(user_data) => {
                if let UserDataKind::Header {
                    revision,
                    include_path,
                } = user_data.kind
                {
                    if self.tree.header.is_none() {
                        self.tree.header = Some(HeaderMeta {
                            revision,
                            include_path,
                        });
                    }
                }
            }
            Record::ViewCamera => self.push_record(RecordKind::ViewCamera)?,
            Record::Include { path } => self.push_record(RecordKind::Include { path })?,
            Record::Style { path } => self.push_record(RecordKind::Style { path })?,
            Record::UserOption(bytes) => self.push_record(RecordKind::UserOption(bytes))?,
            Record::UserOptionWide(bytes) => {
                self.push_record(RecordKind::UserOptionWide(bytes))?;
            }
            Record::UserIndexData { .. } => self.push_record(RecordKind::UserIndexData(span))?,
            Record::ModellingMatrix(_) => self.push_record(RecordKind::ModellingMatrix(span))?,
            Record::TextureMatrix(_) => self.push_record(RecordKind::TextureMatrix(span))?,
            Record::Colour { mask, rgb } => self.push_record(RecordKind::Colour { mask, rgb })?,
            Record::ColourByIndex { mask, index } => {
                self.push_record(RecordKind::ColourByIndex { mask, index })?;
            }
            Record::ColourMap { .. } => self.push_record(RecordKind::ColourMap(span))?,
            Record::Material(_) => self.push_record(RecordKind::Material(span))?,
            Record::RenderingOptions(_) => self.push_record(RecordKind::RenderingOptions(span))?,
            Record::LineWeight { value } => self.push_record(RecordKind::LineWeight { value })?,
            Record::LinePattern(_) => self.push_record(RecordKind::LinePattern(span))?,
            Record::EdgePattern(_) => self.push_record(RecordKind::EdgePattern(span))?,
            Record::LineStyle { .. } => self.push_record(RecordKind::LineStyle(span))?,
            Record::TextFont(_) => self.push_record(RecordKind::TextFont(span))?,
            Record::TextAlignment(align) => self.push_record(RecordKind::TextAlignment(align))?,
            Record::ClipRegion { .. } => self.push_record(RecordKind::ClipRegion(span))?,
            Record::Image(_) => self.push_record(RecordKind::Image(span))?,
            Record::NurbsCurve { .. } => self.push_record(RecordKind::NurbsCurve(span))?,
            Record::Marker(point) => self.push_record(RecordKind::Marker(point))?,
            Record::Line { points } => self.push_record(RecordKind::Line { points })?,
            Record::Polyline { .. } => self.push_record(RecordKind::Polyline(span))?,
            Record::Polygon { .. } => self.push_record(RecordKind::Polygon(span))?,
            Record::Circle { points } => self.push_record(RecordKind::Circle { points })?,
            Record::CircularArc { points } => {
                self.push_record(RecordKind::CircularArc { points })?;
            }
            Record::Ellipse { points } => self.push_record(RecordKind::Ellipse { points })?,
            Record::EllipticalArc { .. } => self.push_record(RecordKind::EllipticalArc(span))?,
            Record::PolyPolyline(_) => self.push_record(RecordKind::PolyPolyline(span))?,
            Record::Grid => self.push_record(RecordKind::Grid)?,
            Record::Shell {
                refinement_index: None,
                ..
            }
            | Record::Comment
            | Record::FileInfo
            | Record::Bounds
            | Record::Reference
            | Record::Condition
            | Record::UserValue
            | Record::UserIndex
            | Record::Heuristics
            | Record::EdgeWeight
            | Record::MarkerSize
            | Record::MarkerSymbol
            | Record::Glyph
            | Record::Font
            | Record::FacePattern
            | Record::Window
            | Record::WindowPattern
            | Record::Selectability
            | Record::Priority
            | Record::Callback
            | Record::Handedness
            | Record::Pause
            | Record::DistantLight
            | Record::GeometryAttributes
            | Record::CloseGeometryAttributes
            | Record::End
            | Record::UnparsedTrailer { .. } => {}
        }
        if !preserve_slot
            && !matches!(
                record,
                Record::NullShell | Record::Visibility { .. } | Record::Texture(_)
            )
        {
            self.previous_slot = SlotKind::Other;
        }
        Ok(Ok(()))
    }
}

#[cfg(test)]
mod tests;
