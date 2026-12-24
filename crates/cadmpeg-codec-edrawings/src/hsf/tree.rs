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

use cadmpeg_core::decode::View;
use cadmpeg_ir::pmi::TextStyle;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::unknown::part::Cause;

use super::shape::MILLIMETRES_PER_METRE;
use super::walk::{
    Heuristics, Instance, Material, NamedStyle, Record, RenderingOptions, Shell, TextFont,
    TextRegion, UserData, UserDataKind, ViewCamera, WalkError, Walker,
};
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
/// ASCII bytes of the `UserIndexData` key that carries a UTF-8 name.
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

/// Metadata extracted from the opening application-data header block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HeaderMeta<'a> {
    pub(super) revision: u32,
    pub(super) include_path: &'a [u8],
    pub(super) writer: &'a [u8],
    pub(super) declared_length: u32,
    pub(super) payload: &'a [u8],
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

/// A shell record with its header metadata and attribute bytes.
#[derive(Debug, Clone, Copy)]
pub(super) struct StoredShell<'a> {
    pub(super) flags: u8,
    pub(super) extended_flags: u16,
    pub(super) lod: u8,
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

/// One record inside a segment or reopened scope, with its stream byte span.
#[derive(Debug, Clone, Copy)]
pub(super) struct SegmentRecord<'a> {
    pub(super) span: Span,
    pub(super) kind: RecordKind<'a>,
}

/// Non-bulk record payloads and byte ranges for bulk records in stream order.
#[derive(Debug, Clone, Copy)]
pub(super) enum RecordKind<'a> {
    UserData(UserData<'a>),
    Comment(&'a [u8]),
    FileInfo(u32),
    Bounds {
        is_info: bool,
        kind: u8,
        payload: &'a [u8],
    },
    ViewCamera(ViewCamera<'a>),
    Reference(u32),
    Include {
        path: &'a [u8],
        condition: Option<&'a [u8]>,
    },
    Style {
        path: &'a [u8],
        condition: Option<&'a [u8]>,
    },
    Condition(&'a [u8]),
    Slot {
        id: u32,
        kind: SlotKind,
        closed_segment: Option<SegmentId>,
    },
    UserOption(&'a [u8]),
    UserOptionWide(&'a [u8]),
    UserValue(u32),
    UserIndex {
        count: u32,
        indices: &'a [u8],
        values: &'a [u8],
    },
    UserIndexData {
        count: u32,
        entries: &'a [u8],
    },
    ModellingMatrix([f32; 12]),
    TextureMatrix([f32; 12]),
    Colour {
        mask: u32,
        rgb: [u8; 3],
    },
    ColourByIndex {
        mask: u32,
        index: u16,
    },
    ColourMap {
        format: u8,
        count: u32,
        colours: &'a [u8],
    },
    Material(Material<'a>),
    Visibility {
        mask: u32,
        value: u32,
    },
    Heuristics(Heuristics<'a>),
    RenderingOptions(RenderingOptions<'a>),
    LineWeight {
        value: f32,
        units: Option<u8>,
    },
    EdgeWeight {
        value: f32,
        units: Option<u8>,
    },
    MarkerSize {
        value: f32,
        units: Option<u8>,
    },
    LinePattern(NamedStyle<'a>),
    EdgePattern(NamedStyle<'a>),
    MarkerSymbol(NamedStyle<'a>),
    LineStyle {
        name: &'a [u8],
        definition: &'a [u8],
    },
    Glyph {
        name: &'a [u8],
        definition: &'a [u8],
    },
    Font(Span),
    TextFont(TextFont<'a>),
    TextAlignment(u8),
    FacePattern(u8),
    Window([f32; 4]),
    WindowPattern(u8),
    ClipRegion(Span),
    Selectability {
        mask: u16,
        values: &'a [u8],
    },
    Priority(i32),
    Callback(&'a [u8]),
    Handedness(u8),
    Pause,
    Texture(Span),
    Image(Span),
    DistantLight {
        direction: [f32; 3],
        options: Option<u8>,
    },
    NurbsCurve(Span),
    Marker([f32; 3]),
    Line {
        points: &'a [u8],
    },
    Polyline(Span),
    Polygon(Span),
    Circle {
        points: &'a [u8],
        center: Option<&'a [u8]>,
    },
    CircularArc {
        points: &'a [u8],
        center: Option<&'a [u8]>,
    },
    Ellipse {
        points: &'a [u8],
    },
    EllipticalArc {
        points: &'a [u8],
        limits: &'a [u8],
    },
    Text {
        encoding: Option<u8>,
        anchor: [f32; 3],
        text: &'a [u8],
        region: Option<TextRegion<'a>>,
    },
    PolyPolyline(Span),
    Grid {
        rows: u32,
        columns: u32,
        span: Span,
    },
    ShellRef {
        id: Option<u32>,
        span: Span,
    },
    NullShell {
        flags: u8,
        extended_flags: u16,
        lod: u8,
    },
    RepeatRef(u32),
    GeometryAttributes,
    CloseGeometryAttributes,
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
    pub(super) records: usize,
    /// The error that stopped the walk early, if the stream was only read in part.
    pub(super) stop: Option<WalkError>,
    /// Trailing user-data block that could not be parsed; earlier records were kept.
    pub(super) unparsed_trailer: Option<(usize, &'static str)>,
}

impl std::fmt::Display for HeaderMeta<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "rev={} decl={} payload={}B inc={}B writer={}B",
            self.revision,
            self.declared_length,
            self.payload.len(),
            self.include_path.len(),
            self.writer.len()
        )
    }
}

impl std::fmt::Display for StoredShell<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "shell(flags={:#x},ext={:#x},lod={},verts={},attr={}B)",
            self.flags,
            self.extended_flags,
            self.lod,
            self.shell.vertex_count,
            self.attributes.len()
        )
    }
}

impl std::fmt::Display for ReopenedObject<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "reopened(id={},{}..{},records={})",
            self.id,
            self.span.start,
            self.span.end,
            self.records.len()
        )
    }
}

impl std::fmt::Display for RecordKind<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UserData(u) => write!(f, "user-data({}:{})", u.declared_length, u.payload.len()),
            Self::Comment(b) => write!(f, "comment({})", b.len()),
            Self::FileInfo(v) => write!(f, "file-info({v})"),
            Self::Bounds {
                is_info,
                kind,
                payload,
            } => write!(f, "bounds({is_info},{kind},{})", payload.len()),
            Self::ViewCamera(c) => write!(f, "view-camera({})", c.projection),
            Self::Reference(id) => write!(f, "reference({id})"),
            Self::Include { path, condition } => {
                write!(
                    f,
                    "include({},{})",
                    path.len(),
                    condition.map_or(0, <[u8]>::len)
                )
            }
            Self::Style { path, condition } => {
                write!(
                    f,
                    "style({},{})",
                    path.len(),
                    condition.map_or(0, <[u8]>::len)
                )
            }
            Self::Condition(b) => write!(f, "condition({})", b.len()),
            Self::Slot {
                id,
                kind,
                closed_segment,
            } => write!(
                f,
                "slot({id},{kind:?},{})",
                closed_segment.map_or(0, |s| s.0)
            ),
            Self::UserOption(b) => write!(f, "user-option({})", b.len()),
            Self::UserOptionWide(b) => write!(f, "user-option-wide({})", b.len()),
            Self::UserValue(v) => write!(f, "user-value({v})"),
            Self::UserIndex {
                count,
                indices,
                values,
            } => write!(f, "user-index({count},{},{})", indices.len(), values.len()),
            Self::UserIndexData { count, entries } => {
                write!(f, "user-index-data({count},{})", entries.len())
            }
            Self::ModellingMatrix(m) => write!(f, "modelling-matrix({})", m[9]),
            Self::TextureMatrix(m) => write!(f, "texture-matrix({})", m[9]),
            Self::Colour { mask, rgb } => write!(f, "colour({mask:#x},{rgb:?})"),
            Self::ColourByIndex { mask, index } => write!(f, "colour-index({mask:#x},{index})"),
            Self::ColourMap {
                format,
                count,
                colours,
            } => write!(f, "colour-map({format},{count},{})", colours.len()),
            Self::Material(m) => write!(f, "material({:#x})", m.mask),
            Self::Visibility { mask, value } => write!(f, "visibility({mask:#x},{value:#x})"),
            Self::Heuristics(h) => write!(f, "heuristics({:#x})", h.mask),
            Self::RenderingOptions(r) => write!(f, "rendering-options({:#x})", r.mask),
            Self::LineWeight { value, units } => write!(f, "line-weight({value},{units:?})"),
            Self::EdgeWeight { value, units } => write!(f, "edge-weight({value},{units:?})"),
            Self::MarkerSize { value, units } => write!(f, "marker-size({value},{units:?})"),
            Self::LinePattern(s) => write!(f, "line-pattern({s})"),
            Self::EdgePattern(s) => write!(f, "edge-pattern({s})"),
            Self::MarkerSymbol(s) => write!(f, "marker-symbol({s})"),
            Self::LineStyle { name, definition } => {
                write!(f, "line-style({},{})", name.len(), definition.len())
            }
            Self::Glyph { name, definition } => {
                write!(f, "glyph({},{})", name.len(), definition.len())
            }
            Self::Font(s) => write!(f, "font({}..{})", s.start, s.end),
            Self::TextFont(t) => write!(f, "text-font({:#x})", t.mask),
            Self::TextAlignment(a) => write!(f, "text-alignment({a})"),
            Self::FacePattern(p) => write!(f, "face-pattern({p})"),
            Self::Window(w) => write!(f, "window({},{})", w[0], w[1]),
            Self::WindowPattern(p) => write!(f, "window-pattern({p})"),
            Self::ClipRegion(s) => write!(f, "clip-region({}..{})", s.start, s.end),
            Self::Selectability { mask, values } => {
                write!(f, "selectability({mask:#x},{})", values.len())
            }
            Self::Priority(p) => write!(f, "priority({p})"),
            Self::Callback(b) => write!(f, "callback({})", b.len()),
            Self::Handedness(h) => write!(f, "handedness({h})"),
            Self::Pause => f.write_str("pause"),
            Self::Texture(s) => write!(f, "texture({}..{})", s.start, s.end),
            Self::Image(s) => write!(f, "image({}..{})", s.start, s.end),
            Self::DistantLight { direction, options } => {
                write!(f, "distant-light({},{options:?})", direction[0])
            }
            Self::NurbsCurve(s) => write!(f, "nurbs-curve({}..{})", s.start, s.end),
            Self::Marker(p) => write!(f, "marker({},{},{})", p[0], p[1], p[2]),
            Self::Line { points } => write!(f, "line({})", points.len()),
            Self::Polyline(s) => write!(f, "polyline({}..{})", s.start, s.end),
            Self::Polygon(s) => write!(f, "polygon({}..{})", s.start, s.end),
            Self::Circle { points, center } => {
                write!(
                    f,
                    "circle({},{})",
                    points.len(),
                    center.map_or(0, <[u8]>::len)
                )
            }
            Self::CircularArc { points, center } => {
                write!(
                    f,
                    "circular-arc({},{})",
                    points.len(),
                    center.map_or(0, <[u8]>::len)
                )
            }
            Self::Ellipse { points } => write!(f, "ellipse({})", points.len()),
            Self::EllipticalArc { points, limits } => {
                write!(f, "elliptical-arc({},{})", points.len(), limits.len())
            }
            Self::Text {
                encoding,
                anchor,
                text,
                region,
            } => write!(
                f,
                "text({encoding:?},{},{},{})",
                anchor[0],
                text.len(),
                region.is_some()
            ),
            Self::PolyPolyline(s) => write!(f, "poly-polyline({}..{})", s.start, s.end),
            Self::Grid {
                rows,
                columns,
                span,
            } => write!(f, "grid({rows}x{columns},{}..{})", span.start, span.end),
            Self::ShellRef { id, span } => {
                write!(f, "shell-ref({id:?},{}..{})", span.start, span.end)
            }
            Self::NullShell {
                flags,
                extended_flags,
                lod,
            } => write!(f, "null-shell({flags:#x},{extended_flags:#x},{lod})"),
            Self::RepeatRef(id) => write!(f, "repeat-ref({id})"),
            Self::GeometryAttributes => f.write_str("geometry-attributes"),
            Self::CloseGeometryAttributes => f.write_str("close-geometry-attributes"),
        }
    }
}

impl std::fmt::Display for SegmentRecord<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "@{}..{}: {}", self.span.start, self.span.end, self.kind)
    }
}

impl std::fmt::Display for SegmentTree<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "hsf {} segments={} objects={} reopened={} records={}",
            self.grammar.major,
            self.segments.len(),
            self.objects.len(),
            self.reopened.len(),
            self.records
        )?;
        if let Some(header) = self.header {
            write!(f, " {header}")?;
        }
        if let Some(root) = self.segments.get(self.root.0) {
            write!(f, " root={}..{}", root.span.start, root.span.end)?;
        }
        Ok(())
    }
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
        let (value, remainder) = if let Some(double) = after.strip_prefix("``") {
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
            let text = std::str::from_utf8(trimmed).ok()?.trim();
            return (!text.is_empty()).then(|| text.to_owned());
        }
    }
    None
}

/// Extracts the second leading `pstr` (the writer string) from a header block
/// payload starting at the `0xbe` marker byte.
fn header_writer(payload: &[u8]) -> &[u8] {
    let mut view = View::over_retained(payload);
    let Some(_marker) = view.u8() else {
        return &[];
    };
    let Some(first_len) = view.u8() else {
        return &[];
    };
    if view.take(usize::from(first_len)).is_none() {
        return &[];
    }
    let Some(second_len) = view.u8() else {
        return &[];
    };
    view.take(usize::from(second_len)).unwrap_or(&[])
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
    /// the stop.
    pub(super) fn collect(view: View<'a>, grammar: Grammar) -> Self {
        let stream = view.window();
        let mut builder = TreeBuilder {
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
                records: 0,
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
            if let Err(reason) = builder.record(record, span) {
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
        builder.tree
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

    /// Looks up a stored object (`S` or `&`) by object id.
    #[cfg(test)]
    pub(super) fn object(&self, id: u32) -> Option<&StoredObject<'a>> {
        self.objects.get(&id)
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
                            | RecordKind::EllipticalArc { .. }
                            | RecordKind::PolyPolyline(_)
                            | RecordKind::Grid { .. }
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
        self.tree.records += 1;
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
            Record::NullShell {
                flags,
                extended_flags,
                lod,
            } => {
                self.previous_slot = SlotKind::Shell;
                self.push_record(
                    RecordKind::NullShell {
                        flags,
                        extended_flags,
                        lod,
                    },
                    span,
                );
            }
            Record::Visibility { mask, value } => {
                self.previous_slot = SlotKind::Text;
                self.push_record(RecordKind::Visibility { mask, value }, span);
            }
            Record::Texture(_) => {
                self.previous_slot = SlotKind::Texture;
                self.push_record(RecordKind::Texture(span), span);
            }
            Record::Shell {
                flags,
                extended_flags,
                refinement_index: Some(id),
                lod,
                shell,
                attributes,
            } => {
                let stored = StoredShell {
                    flags,
                    extended_flags,
                    lod,
                    shell,
                    attributes,
                };
                self.insert_object(id, Object::Shell(stored), span)?;
            }
            Record::Shell {
                refinement_index: None,
                ..
            } => {
                self.push_record(RecordKind::ShellRef { id: None, span }, span);
            }
            Record::RepeatObject(instance) => {
                let id =
                    u32::try_from(instance.own).map_err(|_| "shell instance id exceeds 32 bits")?;
                self.insert_object(id, Object::Instance(instance), span)?;
                self.push_record(RecordKind::RepeatRef(id), span);
            }
            Record::Text {
                encoding,
                anchor,
                text,
                region,
            } => {
                if let Some(Frame::Reopen(id)) = self.stack.last().copied() {
                    if !self.tree.objects.contains_key(&id) && !self.tree.texts.contains_key(&id) {
                        if let Some(decoded) = decode_text(encoding, text) {
                            if self.tree.texts.len() < MAX_OBJECTS {
                                self.tree.texts.insert(id, decoded);
                            } else {
                                return Err("text object count exceeds the cap");
                            }
                        }
                    }
                }
                self.push_record(
                    RecordKind::Text {
                        encoding,
                        anchor,
                        text,
                        region,
                    },
                    span,
                );
            }
            Record::UserData(user_data) => {
                if let UserDataKind::Header {
                    revision,
                    include_path,
                } = user_data.kind
                {
                    if self.tree.header.is_none() {
                        let writer = header_writer(user_data.payload);
                        self.tree.header = Some(HeaderMeta {
                            revision,
                            include_path,
                            writer,
                            declared_length: user_data.declared_length,
                            payload: user_data.payload,
                        });
                    }
                }
                self.push_record(RecordKind::UserData(user_data), span);
            }
            Record::Comment(bytes) => self.push_record(RecordKind::Comment(bytes), span),
            Record::FileInfo(value) => self.push_record(RecordKind::FileInfo(value), span),
            Record::Bounds {
                is_info,
                kind,
                payload,
            } => self.push_record(
                RecordKind::Bounds {
                    is_info,
                    kind,
                    payload,
                },
                span,
            ),
            Record::ViewCamera(camera) => self.push_record(RecordKind::ViewCamera(camera), span),
            Record::Reference(id) => self.push_record(RecordKind::Reference(id), span),
            Record::Include { path, condition } => {
                self.push_record(RecordKind::Include { path, condition }, span);
            }
            Record::Style { path, condition } => {
                self.push_record(RecordKind::Style { path, condition }, span);
            }
            Record::Condition(bytes) => self.push_record(RecordKind::Condition(bytes), span),
            Record::UserOption(bytes) => self.push_record(RecordKind::UserOption(bytes), span),
            Record::UserOptionWide(bytes) => {
                self.push_record(RecordKind::UserOptionWide(bytes), span);
            }
            Record::UserValue(value) => self.push_record(RecordKind::UserValue(value), span),
            Record::UserIndex {
                count,
                indices,
                values,
            } => self.push_record(
                RecordKind::UserIndex {
                    count,
                    indices,
                    values,
                },
                span,
            ),
            Record::UserIndexData { count, entries } => {
                self.push_record(RecordKind::UserIndexData { count, entries }, span);
            }
            Record::ModellingMatrix(m) => self.push_record(RecordKind::ModellingMatrix(m), span),
            Record::TextureMatrix(m) => self.push_record(RecordKind::TextureMatrix(m), span),
            Record::Colour { mask, rgb } => {
                self.push_record(RecordKind::Colour { mask, rgb }, span);
            }
            Record::ColourByIndex { mask, index } => {
                self.push_record(RecordKind::ColourByIndex { mask, index }, span);
            }
            Record::ColourMap {
                format,
                count,
                colours,
            } => self.push_record(
                RecordKind::ColourMap {
                    format,
                    count,
                    colours,
                },
                span,
            ),
            Record::Material(mat) => self.push_record(RecordKind::Material(mat), span),
            Record::Heuristics(h) => self.push_record(RecordKind::Heuristics(h), span),
            Record::RenderingOptions(r) => {
                self.push_record(RecordKind::RenderingOptions(r), span);
            }
            Record::LineWeight { value, units } => {
                self.push_record(RecordKind::LineWeight { value, units }, span);
            }
            Record::EdgeWeight { value, units } => {
                self.push_record(RecordKind::EdgeWeight { value, units }, span);
            }
            Record::MarkerSize { value, units } => {
                self.push_record(RecordKind::MarkerSize { value, units }, span);
            }
            Record::LinePattern(style) => self.push_record(RecordKind::LinePattern(style), span),
            Record::EdgePattern(style) => self.push_record(RecordKind::EdgePattern(style), span),
            Record::MarkerSymbol(style) => self.push_record(RecordKind::MarkerSymbol(style), span),
            Record::LineStyle { name, definition } => {
                self.push_record(RecordKind::LineStyle { name, definition }, span);
            }
            Record::Glyph { name, definition } => {
                self.push_record(RecordKind::Glyph { name, definition }, span);
            }
            Record::Font { .. } => self.push_record(RecordKind::Font(span), span),
            Record::TextFont(font) => self.push_record(RecordKind::TextFont(font), span),
            Record::TextAlignment(align) => {
                self.push_record(RecordKind::TextAlignment(align), span);
            }
            Record::FacePattern(pattern) => {
                self.push_record(RecordKind::FacePattern(pattern), span);
            }
            Record::Window(bounds) => self.push_record(RecordKind::Window(bounds), span),
            Record::WindowPattern(pattern) => {
                self.push_record(RecordKind::WindowPattern(pattern), span);
            }
            Record::ClipRegion { .. } => self.push_record(RecordKind::ClipRegion(span), span),
            Record::Selectability { mask, values } => {
                self.push_record(RecordKind::Selectability { mask, values }, span);
            }
            Record::Priority(priority) => self.push_record(RecordKind::Priority(priority), span),
            Record::Callback(bytes) => self.push_record(RecordKind::Callback(bytes), span),
            Record::Handedness(value) => self.push_record(RecordKind::Handedness(value), span),
            Record::Pause => self.push_record(RecordKind::Pause, span),
            Record::Image(_) => self.push_record(RecordKind::Image(span), span),
            Record::DistantLight { direction, options } => {
                self.push_record(RecordKind::DistantLight { direction, options }, span);
            }
            Record::NurbsCurve { .. } => self.push_record(RecordKind::NurbsCurve(span), span),
            Record::Marker(point) => self.push_record(RecordKind::Marker(point), span),
            Record::Line { points } => self.push_record(RecordKind::Line { points }, span),
            Record::Polyline { .. } => self.push_record(RecordKind::Polyline(span), span),
            Record::Polygon { .. } => self.push_record(RecordKind::Polygon(span), span),
            Record::Circle { points, center } => {
                self.push_record(RecordKind::Circle { points, center }, span);
            }
            Record::CircularArc { points, center } => {
                self.push_record(RecordKind::CircularArc { points, center }, span);
            }
            Record::Ellipse { points } => self.push_record(RecordKind::Ellipse { points }, span),
            Record::EllipticalArc { points, limits } => {
                self.push_record(RecordKind::EllipticalArc { points, limits }, span);
            }
            Record::PolyPolyline(_) => self.push_record(RecordKind::PolyPolyline(span), span),
            Record::Grid { grid, .. } => self.push_record(
                RecordKind::Grid {
                    rows: grid.rows,
                    columns: grid.columns,
                    span,
                },
                span,
            ),
            Record::GeometryAttributes => self.push_record(RecordKind::GeometryAttributes, span),
            Record::CloseGeometryAttributes => {
                self.push_record(RecordKind::CloseGeometryAttributes, span);
            }
            Record::End | Record::UnparsedTrailer { .. } => {}
        }
        if !preserve_slot
            && !matches!(
                record,
                Record::NullShell { .. } | Record::Visibility { .. } | Record::Texture(_)
            )
        {
            self.previous_slot = SlotKind::Other;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
