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
    Instance, Material, NamedStyle, Record, RenderingOptions, Shell, TextFont, TextRegion,
    UserData, UserDataKind, WalkError, Walker,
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
    Comment,
    FileInfo,
    Bounds,
    ViewCamera,
    Reference,
    Include {
        path: &'a [u8],
    },
    Style {
        path: &'a [u8],
    },
    Condition,
    Slot {
        id: u32,
        kind: SlotKind,
        closed_segment: Option<SegmentId>,
    },
    UserOption(&'a [u8]),
    UserOptionWide(&'a [u8]),
    UserValue,
    UserIndex,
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
    Heuristics,
    RenderingOptions(RenderingOptions<'a>),
    LineWeight {
        value: f32,
    },
    EdgeWeight,
    MarkerSize,
    LinePattern(NamedStyle<'a>),
    EdgePattern(NamedStyle<'a>),
    MarkerSymbol,
    LineStyle {
        name: &'a [u8],
        definition: &'a [u8],
    },
    Glyph,
    Font(Span),
    TextFont(TextFont<'a>),
    TextAlignment(u8),
    FacePattern,
    Window,
    WindowPattern,
    ClipRegion(Span),
    Selectability,
    Priority,
    Callback,
    Handedness,
    Pause,
    Texture(Span),
    Image(Span),
    DistantLight,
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
        span: Span,
    },
    ShellRef {
        id: Option<u32>,
        span: Span,
    },
    NullShell,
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
        write!(f, "rev={} inc={}B", self.revision, self.include_path.len())
    }
}

impl std::fmt::Display for StoredShell<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "shell(verts={})", self.shell.vertex_count)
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
            Self::UserData(u) => write!(f, "user-data({})", u.payload.len()),
            Self::Comment => f.write_str("comment"),
            Self::FileInfo => f.write_str("file-info"),
            Self::Bounds => f.write_str("bounds"),
            Self::ViewCamera => f.write_str("view-camera"),
            Self::Reference => f.write_str("reference"),
            Self::Include { path } => write!(f, "include({})", path.len()),
            Self::Style { path } => write!(f, "style({})", path.len()),
            Self::Condition => f.write_str("condition"),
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
            Self::UserValue => f.write_str("user-value"),
            Self::UserIndex => f.write_str("user-index"),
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
            } => {
                write!(f, "colour-map({format},{count},{})", colours.len())
            }
            Self::Material(m) => write!(
                f,
                "material({:#x},{:?},{:?},{:?},{:?},{:?},{:?})",
                m.mask, m.specular, m.mirror, m.transmission, m.emission, m.gloss, m.index
            ),
            Self::Visibility { mask, value } => write!(f, "visibility({mask:#x},{value:#x})"),
            Self::Heuristics => f.write_str("heuristics"),
            Self::RenderingOptions(r) => {
                write!(
                    f,
                    "rendering-options({:#x},{:#x},{})",
                    r.mask,
                    r.value,
                    r.operands.len()
                )
            }
            Self::LineWeight { value } => write!(f, "line-weight({value})"),
            Self::EdgeWeight => f.write_str("edge-weight"),
            Self::MarkerSize => f.write_str("marker-size"),
            Self::LinePattern(s) => write!(f, "line-pattern({s:?})"),
            Self::EdgePattern(s) => write!(f, "edge-pattern({s:?})"),
            Self::MarkerSymbol => f.write_str("marker-symbol"),
            Self::LineStyle { name, definition } => {
                write!(f, "line-style({},{})", name.len(), definition.len())
            }
            Self::Glyph => f.write_str("glyph"),
            Self::Font(s) => write!(f, "font({}..{})", s.start, s.end),
            Self::TextFont(t) => {
                write!(
                    f,
                    "text-font({:#x},{:#x},{})",
                    t.mask,
                    t.value,
                    t.operands.len()
                )
            }
            Self::TextAlignment(a) => write!(f, "text-alignment({a})"),
            Self::FacePattern => f.write_str("face-pattern"),
            Self::Window => f.write_str("window"),
            Self::WindowPattern => f.write_str("window-pattern"),
            Self::ClipRegion(s) => write!(f, "clip-region({}..{})", s.start, s.end),
            Self::Selectability => f.write_str("selectability"),
            Self::Priority => f.write_str("priority"),
            Self::Callback => f.write_str("callback"),
            Self::Handedness => f.write_str("handedness"),
            Self::Pause => f.write_str("pause"),
            Self::Texture(s) => write!(f, "texture({}..{})", s.start, s.end),
            Self::Image(s) => write!(f, "image({}..{})", s.start, s.end),
            Self::DistantLight => f.write_str("distant-light"),
            Self::NurbsCurve(s) => write!(f, "nurbs-curve({}..{})", s.start, s.end),
            Self::Marker(p) => write!(f, "marker({},{},{})", p[0], p[1], p[2]),
            Self::Line { points } => write!(f, "line({})", points.len()),
            Self::Polyline(s) => write!(f, "polyline({}..{})", s.start, s.end),
            Self::Polygon(s) => write!(f, "polygon({}..{})", s.start, s.end),
            Self::Circle { points } => write!(f, "circle({})", points.len()),
            Self::CircularArc { points } => write!(f, "circular-arc({})", points.len()),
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
                region.map_or(0, |r| usize::from(r.point_count) + r.points.len())
            ),
            Self::PolyPolyline(s) => write!(f, "poly-polyline({}..{})", s.start, s.end),
            Self::Grid { span } => write!(f, "grid({}..{})", span.start, span.end),
            Self::ShellRef { id, span } => {
                write!(f, "shell-ref({id:?},{}..{})", span.start, span.end)
            }
            Self::NullShell => f.write_str("null-shell"),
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
            Record::NullShell => {
                self.previous_slot = SlotKind::Shell;
                self.push_record(RecordKind::NullShell, span);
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
                refinement_index: Some(id),
                shell,
                attributes,
            } => {
                let stored = StoredShell { shell, attributes };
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
                        self.tree.header = Some(HeaderMeta {
                            revision,
                            include_path,
                        });
                    }
                }
                self.push_record(RecordKind::UserData(user_data), span);
            }
            Record::Comment => self.push_record(RecordKind::Comment, span),
            Record::FileInfo => self.push_record(RecordKind::FileInfo, span),
            Record::Bounds => self.push_record(RecordKind::Bounds, span),
            Record::ViewCamera => self.push_record(RecordKind::ViewCamera, span),
            Record::Reference => self.push_record(RecordKind::Reference, span),
            Record::Include { path } => {
                self.push_record(RecordKind::Include { path }, span);
            }
            Record::Style { path } => {
                self.push_record(RecordKind::Style { path }, span);
            }
            Record::Condition => self.push_record(RecordKind::Condition, span),
            Record::UserOption(bytes) => self.push_record(RecordKind::UserOption(bytes), span),
            Record::UserOptionWide(bytes) => {
                self.push_record(RecordKind::UserOptionWide(bytes), span);
            }
            Record::UserValue => self.push_record(RecordKind::UserValue, span),
            Record::UserIndex => self.push_record(RecordKind::UserIndex, span),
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
            Record::Heuristics => self.push_record(RecordKind::Heuristics, span),
            Record::RenderingOptions(r) => {
                self.push_record(RecordKind::RenderingOptions(r), span);
            }
            Record::LineWeight { value } => {
                self.push_record(RecordKind::LineWeight { value }, span);
            }
            Record::EdgeWeight => self.push_record(RecordKind::EdgeWeight, span),
            Record::MarkerSize => self.push_record(RecordKind::MarkerSize, span),
            Record::LinePattern(style) => self.push_record(RecordKind::LinePattern(style), span),
            Record::EdgePattern(style) => self.push_record(RecordKind::EdgePattern(style), span),
            Record::MarkerSymbol => self.push_record(RecordKind::MarkerSymbol, span),
            Record::LineStyle { name, definition } => {
                self.push_record(RecordKind::LineStyle { name, definition }, span);
            }
            Record::Glyph => self.push_record(RecordKind::Glyph, span),
            Record::Font => self.push_record(RecordKind::Font(span), span),
            Record::TextFont(font) => self.push_record(RecordKind::TextFont(font), span),
            Record::TextAlignment(align) => {
                self.push_record(RecordKind::TextAlignment(align), span);
            }
            Record::FacePattern => self.push_record(RecordKind::FacePattern, span),
            Record::Window => self.push_record(RecordKind::Window, span),
            Record::WindowPattern => self.push_record(RecordKind::WindowPattern, span),
            Record::ClipRegion { .. } => self.push_record(RecordKind::ClipRegion(span), span),
            Record::Selectability => self.push_record(RecordKind::Selectability, span),
            Record::Priority => self.push_record(RecordKind::Priority, span),
            Record::Callback => self.push_record(RecordKind::Callback, span),
            Record::Handedness => self.push_record(RecordKind::Handedness, span),
            Record::Pause => self.push_record(RecordKind::Pause, span),
            Record::Image(_) => self.push_record(RecordKind::Image(span), span),
            Record::DistantLight => self.push_record(RecordKind::DistantLight, span),
            Record::NurbsCurve { .. } => self.push_record(RecordKind::NurbsCurve(span), span),
            Record::Marker(point) => self.push_record(RecordKind::Marker(point), span),
            Record::Line { points } => self.push_record(RecordKind::Line { points }, span),
            Record::Polyline { .. } => self.push_record(RecordKind::Polyline(span), span),
            Record::Polygon { .. } => self.push_record(RecordKind::Polygon(span), span),
            Record::Circle { points } => {
                self.push_record(RecordKind::Circle { points }, span);
            }
            Record::CircularArc { points } => {
                self.push_record(RecordKind::CircularArc { points }, span);
            }
            Record::Ellipse { points } => self.push_record(RecordKind::Ellipse { points }, span),
            Record::EllipticalArc { points, limits } => {
                self.push_record(RecordKind::EllipticalArc { points, limits }, span);
            }
            Record::PolyPolyline(_) => self.push_record(RecordKind::PolyPolyline(span), span),
            Record::Grid => self.push_record(RecordKind::Grid { span }, span),
            Record::GeometryAttributes => self.push_record(RecordKind::GeometryAttributes, span),
            Record::CloseGeometryAttributes => {
                self.push_record(RecordKind::CloseGeometryAttributes, span);
            }
            Record::End | Record::UnparsedTrailer { .. } => {}
        }
        if !preserve_slot
            && !matches!(
                record,
                Record::NullShell | Record::Visibility { .. } | Record::Texture(_)
            )
        {
            self.previous_slot = SlotKind::Other;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
