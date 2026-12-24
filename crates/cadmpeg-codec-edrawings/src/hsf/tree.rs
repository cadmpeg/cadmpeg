// SPDX-License-Identifier: Apache-2.0
//! Single-pass segment tree over a HOOPS Stream Format model stream.
//!
//! One walk produces every segment with its name, parent, children, byte span,
//! and ordered non-bulk records. Bulk payloads (shells, grids, fonts, clip
//! regions, textures, images, polylines, polygons, poly-polylines, and NURBS
//! curves) stay byte ranges into the inflated stream. Object records (`S` and
//! `&`) and reopened side-object scopes (`s`) sit beside the tree keyed by
//! object id, and every `q` slot records the sequential object id it claims.

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::unknown::part::Cause;

use super::walk::{Instance, Material, Record, Shell, TextFont, WalkError, Walker};
use crate::dialect::Grammar;

/// Most segments one model stream may open (including the virtual root).
// resource-cap: MAX_SEGMENTS = 2
pub(super) const MAX_SEGMENTS: usize = 1_000_000;
/// Most object slots one stream may declare.
// resource-cap: MAX_SLOTS = 2
pub(super) const MAX_SLOTS: usize = 8_000_000;
/// Most objects the store keeps.
// resource-cap: MAX_OBJECTS = 2
pub(super) const MAX_OBJECTS: usize = 8_000_000;
/// ASCII bytes of the `UserIndexData` key that carries a UTF-8 name.
#[allow(dead_code)]
const INDEX_KEY_NAME: &[u8; 4] = b"name";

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

/// One segment in the model stream hierarchy.
#[derive(Debug, Default)]
pub(super) struct Segment<'a> {
    pub(super) name: String,
    pub(super) parent: Option<SegmentId>,
    pub(super) children: Vec<SegmentId>,
    pub(super) depth: usize,
    #[allow(dead_code)]
    pub(super) span: Span,
    pub(super) records: Vec<SegmentRecord<'a>>,
}

/// One reopened side-object scope (`s <id> ... )`).
#[derive(Debug)]
pub(super) struct ReopenedObject<'a> {
    #[allow(dead_code)]
    pub(super) id: u32,
    #[allow(dead_code)]
    pub(super) span: Span,
    pub(super) records: Vec<SegmentRecord<'a>>,
}

/// An object record stored beside the tree and the bytes of its record.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredObject<'a> {
    pub(super) object: Object<'a>,
    pub(super) span: Span,
}

/// A shell record.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredShell<'a> {
    pub(super) shell: Shell<'a>,
}

/// An object of the store.
#[derive(Debug, Clone, Copy)]
pub(super) enum Object<'a> {
    /// A shell (`S`).
    Shell(StoredShell<'a>),
    /// A repeat-object instance (`&`).
    Instance(Instance),
}

/// One record inside a segment or reopened scope, with its stream byte span.
#[derive(Debug, Clone, Copy)]
pub(super) struct SegmentRecord<'a> {
    #[allow(dead_code)]
    pub(super) span: Span,
    pub(super) kind: RecordKind<'a>,
}

/// Non-bulk record payloads and byte ranges for bulk records in stream order.
#[derive(Debug, Clone, Copy)]
pub(super) enum RecordKind<'a> {
    ViewCamera,
    Include {
        path: &'a [u8],
    },
    Slot {
        id: u32,
        kind: SlotKind,
        closed_segment: Option<SegmentId>,
    },
    UserOption(&'a [u8]),
    UserOptionWide(&'a [u8]),
    ModellingMatrix([f32; 12]),
    Colour {
        rgb: [u8; 3],
    },
    Material(Material<'a>),
    TextFont(TextFont<'a>),
    Texture(Span),
    Image(Span),
    Marker([f32; 3]),
    Line {
        points: &'a [u8],
    },
    Polyline,
    Polygon,
    Circle,
    CircularArc,
    Ellipse,
    EllipticalArc,
    Text {
        encoding: Option<u8>,
        anchor: [f32; 3],
        text: &'a [u8],
    },
    PolyPolyline,
    Grid,
    Other,
}

/// The parsed segment tree and side tables of one inflated model stream.
#[derive(Debug)]
pub(super) struct SegmentTree<'a> {
    pub(super) grammar: Grammar,
    pub(super) stream: &'a [u8],
    pub(super) header: Option<()>,
    pub(super) segments: Vec<Segment<'a>>,
    pub(super) objects: BTreeMap<u32, StoredObject<'a>>,
    pub(super) reopened: BTreeMap<u32, ReopenedObject<'a>>,
    pub(super) texts: BTreeMap<u32, String>,
    pub(super) duplicate_objects: Vec<(u32, Span)>,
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

/// Decodes a `Text` record payload according to its encoding byte.
pub(super) fn decode_text(encoding: Option<u8>, bytes: &[u8]) -> String {
    match encoding {
        Some(5) => utf16(bytes),
        Some(10) => String::from_utf8_lossy(bytes).into_owned(),
        _ => latin1(bytes),
    }
}

/// Parses `key=value` fields separated by commas. Backtick-quoted values may
/// contain commas.
pub(super) fn option_fields(text: &str) -> Vec<(&str, &str)> {
    let mut fields = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let (value, remainder) = if let Some(quoted) = after.strip_prefix('`') {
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
#[allow(dead_code)]
pub(super) fn user_index_name(count: u32, entries: &[u8]) -> Option<String> {
    let mut view = View::over_retained(entries);
    for _ in 0..count {
        let key = view.take(4)?;
        let len = usize::try_from(view.u32_le()?).ok()?;
        let value = view.take(len)?;
        if key == INDEX_KEY_NAME {
            let trimmed = value.strip_suffix(&[0]).unwrap_or(value);
            let text = std::str::from_utf8(trimmed).ok()?.trim();
            return (!text.is_empty()).then(|| text.to_owned());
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
    /// Walks `view` once and returns its segment tree and object store.
    pub(super) fn collect(view: View<'a>, grammar: Grammar) -> Result<Self, WalkError> {
        let stream = view.window();
        let mut builder = TreeBuilder {
            tree: SegmentTree {
                grammar,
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
                unparsed_trailer: None,
            },
            stack: vec![Frame::Segment(SegmentId(0))],
            next_slot: 0,
            previous_slot: SlotKind::Other,
            closed: None,
        };
        let mut walker = Walker::new(view, grammar);
        loop {
            let record = walker.next()?;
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
            builder.record(record, span).map_err(|reason| WalkError {
                offset: walker.offset(),
                opcode: 0,
                flag: None,
                reason,
                cause: Cause::Undecoded,
            })?;
        }
        Ok(builder.tree)
    }

    /// Returns the virtual root segment id.
    #[allow(clippy::unused_self)]
    pub(super) const fn root(&self) -> SegmentId {
        SegmentId(0)
    }

    /// Returns the segment at `id`.
    pub(super) fn segment(&self, id: SegmentId) -> Option<&Segment<'a>> {
        self.segments.get(id.0)
    }

    /// Returns the direct children of segment `id`.
    #[allow(dead_code)]
    pub(super) fn children(&self, id: SegmentId) -> &[SegmentId] {
        self.segment(id).map_or(&[], |s| s.children.as_slice())
    }

    /// Returns the first direct child of `parent` whose name equals `name`.
    #[allow(dead_code)]
    pub(super) fn child_named(&self, parent: SegmentId, name: &str) -> Option<SegmentId> {
        self.children(parent)
            .iter()
            .copied()
            .find(|&child| self.segment(child).is_some_and(|s| s.name == name))
    }

    /// Looks up a stored object (`S` or `&`) by object id.
    #[allow(dead_code)]
    pub(super) fn object(&self, id: u32) -> Option<&StoredObject<'a>> {
        self.objects.get(&id)
    }

    /// Looks up a reopened side-object scope (`s`) by object id.
    #[allow(dead_code)]
    pub(super) fn reopened_object(&self, id: u32) -> Option<&ReopenedObject<'a>> {
        self.reopened.get(&id)
    }

    /// Looks up a decoded text object by object id.
    #[allow(dead_code)]
    pub(super) fn text(&self, id: u32) -> Option<&str> {
        self.texts.get(&id).map(String::as_str)
    }

    /// Returns the raw stream bytes covered by `span`.
    #[allow(dead_code)]
    pub(super) fn slice(&self, span: Span) -> &'a [u8] {
        self.stream.get(span.start..span.end).unwrap_or(&[])
    }

    /// Counts reopened side-object scopes holding image or geometry primitives.
    #[cfg(test)]
    pub(super) fn annotation_object_count(&self) -> usize {
        self.reopened
            .values()
            .filter(|object| {
                object.records.iter().any(|record| {
                    matches!(
                        record.kind,
                        RecordKind::Image(_)
                            | RecordKind::Marker(_)
                            | RecordKind::Line { .. }
                            | RecordKind::Polyline
                            | RecordKind::Polygon
                            | RecordKind::Circle
                            | RecordKind::CircularArc
                            | RecordKind::Ellipse
                            | RecordKind::EllipticalArc
                            | RecordKind::PolyPolyline
                            | RecordKind::Grid
                    )
                })
            })
            .count()
    }
}

struct TreeBuilder<'a> {
    tree: SegmentTree<'a>,
    stack: Vec<Frame>,
    next_slot: u32,
    previous_slot: SlotKind,
    closed: Option<SegmentId>,
}

impl<'a> TreeBuilder<'a> {
    fn has_object_id(&self, id: u32) -> bool {
        self.tree.objects.contains_key(&id)
            || self.tree.texts.contains_key(&id)
            || self.tree.reopened.contains_key(&id)
    }

    fn push_record(&mut self, kind: RecordKind<'a>, span: Span) {
        let record = SegmentRecord { span, kind };
        match self.stack.last().copied() {
            Some(Frame::Segment(id)) => {
                if let Some(segment) = self.tree.segments.get_mut(id.0) {
                    segment.records.push(record);
                }
            }
            Some(Frame::Reopen(id)) => {
                if let Some(object) = self.tree.reopened.get_mut(&id) {
                    object.records.push(record);
                }
            }
            Some(Frame::DuplicateReopen) | None => {}
        }
    }

    fn insert_object(
        &mut self,
        id: u32,
        object: Object<'a>,
        span: Span,
    ) -> Result<(), &'static str> {
        if self.tree.objects.len() >= MAX_OBJECTS {
            return Err("object count exceeds the cap");
        }
        if self.has_object_id(id) {
            self.tree.duplicate_objects.push((id, span));
        } else {
            self.tree.objects.insert(id, StoredObject { object, span });
        }
        Ok(())
    }

    fn record(&mut self, record: Record<'a>, span: Span) -> Result<(), &'static str> {
        let closed = self.closed.take();
        let preserve_slot = matches!(record, Record::Close | Record::TagImplicit);
        match record {
            Record::Open(name) => {
                if self.tree.segments.len() >= MAX_SEGMENTS {
                    return Err("segment count exceeds the cap");
                }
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
                    self.tree.duplicate_objects.push((id, span));
                    self.stack.push(Frame::DuplicateReopen);
                } else {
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
                    return Err("object slot count exceeds the cap");
                }
                self.next_slot = id + 1;
                self.push_record(
                    RecordKind::Slot {
                        id,
                        kind: self.previous_slot,
                        closed_segment: closed,
                    },
                    span,
                );
            }
            Record::NullShell => {
                self.previous_slot = SlotKind::Shell;
            }
            Record::Visibility => {
                self.previous_slot = SlotKind::Text;
            }
            Record::Texture(_) => {
                self.previous_slot = SlotKind::Texture;
                self.push_record(RecordKind::Texture(span), span);
            }
            Record::Shell {
                refinement_index: Some(id),
                shell,
            } => {
                let stored = StoredShell { shell };
                self.insert_object(id, Object::Shell(stored), span)?;
            }
            Record::Shell {
                refinement_index: None,
                ..
            } => {}
            Record::RepeatObject(instance) => {
                let id =
                    u32::try_from(instance.own).map_err(|_| "shell instance id exceeds 32 bits")?;
                self.insert_object(id, Object::Instance(instance), span)?;
            }
            Record::Text {
                encoding,
                anchor,
                text,
            } => {
                if let Some(Frame::Reopen(id)) = self.stack.last().copied() {
                    if self.tree.objects.contains_key(&id) || self.tree.texts.contains_key(&id) {
                        self.tree.duplicate_objects.push((id, span));
                    } else if self.tree.texts.len() < MAX_OBJECTS {
                        self.tree.texts.insert(id, decode_text(encoding, text));
                    } else {
                        return Err("text object count exceeds the cap");
                    }
                }
                self.push_record(
                    RecordKind::Text {
                        encoding,
                        anchor,
                        text,
                    },
                    span,
                );
            }
            Record::UserDataHeader => {
                if self.tree.header.is_none() {
                    self.tree.header = Some(());
                }
            }
            Record::ViewCamera => self.push_record(RecordKind::ViewCamera, span),
            Record::Include { path } => {
                self.push_record(RecordKind::Include { path }, span);
            }
            Record::UserOption(bytes) => self.push_record(RecordKind::UserOption(bytes), span),
            Record::UserOptionWide(bytes) => {
                self.push_record(RecordKind::UserOptionWide(bytes), span);
            }
            Record::ModellingMatrix(m) => self.push_record(RecordKind::ModellingMatrix(m), span),
            Record::Colour { rgb } => {
                self.push_record(RecordKind::Colour { rgb }, span);
            }
            Record::Material(mat) => self.push_record(RecordKind::Material(mat), span),
            Record::TextFont(font) => self.push_record(RecordKind::TextFont(font), span),
            Record::Image(_) => self.push_record(RecordKind::Image(span), span),
            Record::Marker(point) => self.push_record(RecordKind::Marker(point), span),
            Record::Line { points } => self.push_record(RecordKind::Line { points }, span),
            Record::Polyline => self.push_record(RecordKind::Polyline, span),
            Record::Polygon => self.push_record(RecordKind::Polygon, span),
            Record::Circle => self.push_record(RecordKind::Circle, span),
            Record::CircularArc => self.push_record(RecordKind::CircularArc, span),
            Record::Ellipse => self.push_record(RecordKind::Ellipse, span),
            Record::EllipticalArc => self.push_record(RecordKind::EllipticalArc, span),
            Record::PolyPolyline => self.push_record(RecordKind::PolyPolyline, span),
            Record::Grid => self.push_record(RecordKind::Grid, span),
            Record::UserData
            | Record::Comment
            | Record::FileInfo
            | Record::Bounds
            | Record::Reference
            | Record::Style
            | Record::Condition
            | Record::UserValue
            | Record::UserIndex
            | Record::UserIndexData
            | Record::TextureMatrix
            | Record::ColourByIndex
            | Record::ColourMap
            | Record::Heuristics
            | Record::RenderingOptions
            | Record::LineWeight
            | Record::EdgeWeight
            | Record::MarkerSize
            | Record::LinePattern
            | Record::EdgePattern
            | Record::MarkerSymbol
            | Record::LineStyle
            | Record::Glyph
            | Record::Font
            | Record::TextAlignment
            | Record::FacePattern
            | Record::Window
            | Record::WindowPattern
            | Record::ClipRegion
            | Record::Selectability
            | Record::Priority
            | Record::Callback
            | Record::Handedness
            | Record::Pause
            | Record::DistantLight
            | Record::NurbsCurve
            | Record::GeometryAttributes
            | Record::CloseGeometryAttributes
            | Record::UnparsedTrailer { .. }
            | Record::End => {
                self.push_record(RecordKind::Other, span);
            }
        }
        if !preserve_slot
            && !matches!(
                record,
                Record::NullShell | Record::Visibility | Record::Texture(_)
            )
        {
            self.previous_slot = SlotKind::Other;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
