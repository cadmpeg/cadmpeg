// SPDX-License-Identifier: Apache-2.0
//! Single-pass, zero-copy HOOPS Stream Format record walker over the inflated
//! model stream.
//!
//! Every record is framed from its opcode, its own flags, and the stream
//! version pair `(major, minor)`. The walker never searches for the next
//! record and copies no bulk data; variable-length payloads borrow the stream.

mod records;

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::unknown::part::Cause;

use crate::dialect::Grammar;
use crate::stream::PRECISION_BYTE_VERSION;

/// Deepest segment nesting the walker accepts.
// resource-cap: MAX_SEGMENT_DEPTH = 2
pub(super) const MAX_SEGMENT_DEPTH: usize = 256;
/// Most vertices one shell, grid, curve, or primitive record may declare.
// resource-cap: MAX_SHELL_VERTICES = 2
pub(super) const MAX_SHELL_VERTICES: usize = 1 << 24;
/// Most entries one colour map may declare.
// resource-cap: MAX_COLOUR_MAP_ENTRIES = 2
const MAX_COLOUR_MAP_ENTRIES: u32 = 65_536;
/// Most pixels one image record may declare.
// resource-cap: MAX_IMAGE_PIXELS = 2
const MAX_IMAGE_PIXELS: u64 = 16_777_216;
/// Most entries one user index or poly-polyline batch may declare.
// resource-cap: MAX_RECORD_ITEMS = 2
const MAX_RECORD_ITEMS: u32 = 1_000_000;
/// Most bitmaps one terminal user-data block may hold.
// resource-cap: MAX_TRAILER_BITMAPS = 2
const MAX_TRAILER_BITMAPS: u32 = 64;

/// Maximum non-negative `i32` array count encoded as `u32`.
const NONNEG_MAX: u32 = i32::MAX.cast_unsigned();
/// Size of one `f32` in bytes.
const F32_BYTES: usize = 4;
/// Size of one XYZ `f32` triple in bytes.
const POINT_BYTES: usize = 12;

/// A walk failure: byte offset, opcode, optional flag value, reason, and cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WalkError {
    /// Offset of the first byte of the failing record.
    pub(super) offset: usize,
    /// Opcode byte of the failing record.
    pub(super) opcode: u8,
    /// Flag or discriminant value that failed, when the record has one.
    pub(super) flag: Option<u32>,
    /// What the walker could not frame.
    pub(super) reason: &'static str,
    /// How the stream is charged when the walk stops.
    pub(super) cause: Cause,
}

impl std::fmt::Display for WalkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.flag {
            Some(flag) => write!(
                f,
                "{} (opcode {:#04x}, flag {flag:#x}) at byte {}",
                self.reason, self.opcode, self.offset
            ),
            None => write!(
                f,
                "{} (opcode {:#04x}) at byte {}",
                self.reason, self.opcode, self.offset
            ),
        }
    }
}

/// Shell geometry borrowing the inflated stream.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shell<'a> {
    pub(super) vertex_count: u32,
    pub(super) points: Points<'a>,
    pub(super) faces: Faces<'a>,
    pub(super) normals: Option<Normals<'a>>,
}

/// Vertex storage of a shell or grid mesh.
#[derive(Debug, Clone, Copy)]
pub(super) enum Points<'a> {
    Raw(&'a [u8]),
    Quantized {
        bits: u8,
        bounds: [f32; 6],
        codes: &'a [u8],
    },
}

/// Face connectivity storage of a shell.
#[derive(Debug, Clone, Copy)]
pub(super) enum Faces<'a> {
    List { width: u8, values: &'a [u8] },
    Connectivity { stream: &'a [u8] },
}

/// All-vertex normals of a shell.
///
/// Scheme `0` stores raw `f32` XYZ triples for all vertices (`bits` is 32).
#[derive(Debug, Clone, Copy)]
pub(super) struct Normals<'a> {
    pub(super) scheme: u8,
    pub(super) bits: u8,
    pub(super) values: &'a [u8],
}

/// Grid mesh geometry borrowing the inflated stream.
#[derive(Debug, Clone, Copy)]
pub(super) struct Grid<'a> {
    pub(super) rows: u32,
    pub(super) columns: u32,
    pub(super) points: Points<'a>,
}

/// A repeat-object (`&`) instance record.
#[derive(Debug, Clone, Copy)]
pub(super) struct Instance {
    /// Object id of the source shell.
    pub(super) source: u64,
    /// Object id of this instance.
    pub(super) own: u64,
    /// Flag byte after the ids.
    pub(super) flags: u8,
    /// Nine matrix rows then the translation, metres.
    pub(super) matrix: [f32; 12],
}

/// A named camera (`}`) or segment camera (`>`).
#[derive(Debug, Clone, Copy)]
pub(super) struct ViewCamera<'a> {
    pub(super) projection: u8,
    /// Eleven required `f32`s followed by the projection-selected optional `f32`s.
    pub(super) values: &'a [u8],
    /// Present for named views (`}`).
    pub(super) name: Option<&'a [u8]>,
}

/// Value of one material channel (`"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MaterialValue<'a> {
    Rgb([u8; 3]),
    Text(&'a [u8]),
}

/// Parsed material record (`"`).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Material<'a> {
    pub(super) mask: u32,
    pub(super) channels: u32,
    pub(super) diffuse: Option<MaterialValue<'a>>,
    pub(super) specular: Option<MaterialValue<'a>>,
    pub(super) mirror: Option<MaterialValue<'a>>,
    pub(super) transmission: Option<MaterialValue<'a>>,
    pub(super) emission: Option<MaterialValue<'a>>,
    pub(super) gloss: Option<f32>,
    pub(super) index: Option<f32>,
    pub(super) environment: Option<&'a [u8]>,
    pub(super) bump: Option<&'a [u8]>,
}

impl<'a> Material<'a> {
    /// Returns the diffuse channel text when stored as a string.
    pub(super) fn diffuse_text(&self) -> Option<&'a [u8]> {
        match self.diffuse {
            Some(MaterialValue::Text(bytes)) => Some(bytes),
            _ => None,
        }
    }
}

/// A line/edge pattern or marker symbol (`-`, `0x0d`, `@`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NamedStyle<'a> {
    Index(u16),
    Name(&'a [u8]),
}

/// Optional text region attached to `T` or `x`.
#[derive(Debug, Clone, Copy)]
pub(super) struct TextRegion<'a> {
    pub(super) options: u8,
    pub(super) point_count: u8,
    pub(super) points: &'a [u8],
}

/// Quantization metadata for a poly-polyline point or leftover array.
#[derive(Debug, Clone, Copy)]
pub(super) struct AxisQuantization<'a> {
    pub(super) bits: u8,
    pub(super) bounds: &'a [u8],
}

/// A poly-polyline batch (`0x10`).
#[derive(Debug, Clone, Copy)]
pub(super) struct PolyPolyline<'a> {
    pub(super) flags: u16,
    pub(super) point_count: u32,
    pub(super) primitive_count: u32,
    pub(super) dimensions: u8,
    pub(super) lengths: &'a [u8],
    pub(super) points: &'a [u8],
    pub(super) leftovers: &'a [u8],
    pub(super) point_quantization: Option<AxisQuantization<'a>>,
    pub(super) leftover_quantization: Option<AxisQuantization<'a>>,
}

/// An image record (`i`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Image<'a> {
    pub(super) position: [f32; 3],
    pub(super) format_options: u32,
    pub(super) name: &'a [u8],
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) compression: u8,
    pub(super) data: &'a [u8],
    pub(super) alpha: Option<(u8, &'a [u8])>,
}

/// A texture definition (`t`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Texture<'a> {
    pub(super) name: &'a [u8],
    pub(super) image: &'a [u8],
    pub(super) flags: u32,
    pub(super) operands: &'a [u8],
}

/// A heuristics record (`H`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Heuristics<'a> {
    pub(super) mask: u32,
    pub(super) value: u32,
    pub(super) operands: &'a [u8],
}

/// A rendering options record (`R`).
#[derive(Debug, Clone, Copy)]
pub(super) struct RenderingOptions<'a> {
    pub(super) mask: u64,
    pub(super) value: u64,
    pub(super) extended2_mask: u32,
    pub(super) extended2_value: u32,
    pub(super) operands: &'a [u8],
}

/// A text font record (`F`).
#[derive(Debug, Clone, Copy)]
pub(super) struct TextFont<'a> {
    pub(super) mask: u32,
    pub(super) value: u32,
    pub(super) operands: &'a [u8],
}

/// Structure of an application data block (`[`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UserDataKind<'a> {
    Header {
        revision: u32,
        include_path: &'a [u8],
    },
    Trailer {
        revision: u32,
        bitmap_count: u32,
    },
}

/// An application data record (`[`).
#[derive(Debug, Clone, Copy)]
pub(super) struct UserData<'a> {
    pub(super) kind: UserDataKind<'a>,
    pub(super) declared_length: u32,
    pub(super) payload: &'a [u8],
}

/// One typed record from the model stream.
#[derive(Debug, Clone, Copy)]
pub(super) enum Record<'a> {
    UserData(UserData<'a>),
    Comment(&'a [u8]),
    FileInfo(u32),
    Bounds {
        is_info: bool,
        kind: u8,
        payload: &'a [u8],
    },
    ViewCamera(ViewCamera<'a>),
    Open(&'a [u8]),
    Close,
    Reopen(u32),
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
    TagImplicit,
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
    Font {
        format: u8,
        name: &'a [u8],
        encoding: u8,
        lookup: &'a [u8],
        data: &'a [u8],
    },
    TextFont(TextFont<'a>),
    TextAlignment(u8),
    FacePattern(u8),
    Window([f32; 4]),
    WindowPattern(u8),
    ClipRegion {
        options: u8,
        count: u32,
        points: &'a [u8],
    },
    Selectability {
        mask: u16,
        values: &'a [u8],
    },
    Priority(i32),
    Callback(&'a [u8]),
    Handedness(u8),
    Pause,
    Texture(Texture<'a>),
    Image(Image<'a>),
    DistantLight {
        direction: [f32; 3],
        options: Option<u8>,
    },
    NurbsCurve {
        options: u8,
        degree: u8,
        count: u32,
        control_points: &'a [u8],
        rest: &'a [u8],
    },
    Marker([f32; 3]),
    Line {
        points: &'a [u8],
    },
    Polyline {
        count: u32,
        points: &'a [u8],
    },
    Polygon {
        count: u32,
        points: &'a [u8],
    },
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
    PolyPolyline(PolyPolyline<'a>),
    Grid {
        flags: u8,
        grid: Grid<'a>,
        attributes: &'a [u8],
    },
    Shell {
        flags: u8,
        extended_flags: u16,
        refinement_index: Option<u32>,
        lod: u8,
        shell: Shell<'a>,
        attributes: &'a [u8],
    },
    NullShell {
        flags: u8,
        extended_flags: u16,
        lod: u8,
    },
    RepeatObject(Instance),
    GeometryAttributes,
    CloseGeometryAttributes,
    UnparsedTrailer {
        offset: usize,
        reason: &'static str,
    },
    End,
}

impl std::fmt::Display for Points<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Raw(bytes) => write!(f, "raw({}B)", bytes.len()),
            Self::Quantized {
                bits,
                bounds,
                codes,
            } => write!(f, "quant({bits}b, {:?}, {}B)", bounds, codes.len()),
        }
    }
}

impl std::fmt::Display for Faces<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::List { width, values } => write!(f, "list({width}b, {}B)", values.len()),
            Self::Connectivity { stream } => write!(f, "conn({}B)", stream.len()),
        }
    }
}

impl std::fmt::Display for Normals<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "normals(scheme={}, bits={}, {}B)",
            self.scheme,
            self.bits,
            self.values.len()
        )
    }
}

impl std::fmt::Display for MaterialValue<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rgb(rgb) => write!(f, "rgb({},{},{})", rgb[0], rgb[1], rgb[2]),
            Self::Text(bytes) => write!(f, "text({}B)", bytes.len()),
        }
    }
}

impl std::fmt::Display for NamedStyle<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Index(index) => write!(f, "index({index})"),
            Self::Name(bytes) => write!(f, "name({}B)", bytes.len()),
        }
    }
}

impl std::fmt::Display for AxisQuantization<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}b/{}B", self.bits, self.bounds.len())
    }
}

impl std::fmt::Display for Record<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UserData(data) => match data.kind {
                UserDataKind::Header {
                    revision,
                    include_path,
                } => write!(
                    f,
                    "user_data(header rev={revision}, include={}B, declared={}, payload={}B)",
                    include_path.len(),
                    data.declared_length,
                    data.payload.len()
                ),
                UserDataKind::Trailer {
                    revision,
                    bitmap_count,
                } => write!(
                    f,
                    "user_data(trailer rev={revision}, bitmaps={bitmap_count}, declared={}, payload={}B)",
                    data.declared_length,
                    data.payload.len()
                ),
            },
            Self::Comment(bytes) => write!(f, "comment({}B)", bytes.len()),
            Self::FileInfo(value) => write!(f, "file_info({value:#x})"),
            Self::Bounds {
                is_info,
                kind,
                payload,
            } => write!(f, "bounds(info={is_info}, kind={kind}, {}B)", payload.len()),
            Self::ViewCamera(cam) => write!(
                f,
                "camera(proj={}, {}B, name={:?})",
                cam.projection,
                cam.values.len(),
                cam.name.map(<[u8]>::len)
            ),
            Self::Open(name) => write!(f, "open({}B)", name.len()),
            Self::Close => f.write_str("close"),
            Self::Reopen(id) => write!(f, "reopen({id})"),
            Self::Reference(id) => write!(f, "reference({id})"),
            Self::Include { path, condition } => write!(
                f,
                "include({}B, cond={:?})",
                path.len(),
                condition.map(<[u8]>::len)
            ),
            Self::Style { path, condition } => write!(
                f,
                "style({}B, cond={:?})",
                path.len(),
                condition.map(<[u8]>::len)
            ),
            Self::Condition(bytes) => write!(f, "condition({}B)", bytes.len()),
            Self::TagImplicit => f.write_str("tag_implicit"),
            Self::UserOption(bytes) => write!(f, "user_option({}B)", bytes.len()),
            Self::UserOptionWide(bytes) => write!(f, "user_option_wide({}B)", bytes.len()),
            Self::UserValue(value) => write!(f, "user_value({value})"),
            Self::UserIndex {
                count,
                indices,
                values,
            } => write!(
                f,
                "user_index({count}, {}B, {}B)",
                indices.len(),
                values.len()
            ),
            Self::UserIndexData { count, entries } => {
                write!(f, "user_index_data({count}, {}B)", entries.len())
            }
            Self::ModellingMatrix(m) => write!(f, "modelling_matrix({m:?})"),
            Self::TextureMatrix(m) => write!(f, "texture_matrix({m:?})"),
            Self::Colour { mask, rgb } => write!(f, "colour({mask:#x}, {rgb:?})"),
            Self::ColourByIndex { mask, index } => write!(f, "colour_index({mask:#x}, {index})"),
            Self::ColourMap {
                format,
                count,
                colours,
            } => write!(f, "colour_map(fmt={format}, {count}, {}B)", colours.len()),
            Self::Material(m) => write!(
                f,
                "material(mask={:#x}, ch={:#x}, d={:?}, s={:?}, mr={:?}, tr={:?}, em={:?}, g={:?}, i={:?}, env={:?}, bump={:?})",
                m.mask,
                m.channels,
                m.diffuse.map(|v| v.to_string()),
                m.specular.map(|v| v.to_string()),
                m.mirror.map(|v| v.to_string()),
                m.transmission.map(|v| v.to_string()),
                m.emission.map(|v| v.to_string()),
                m.gloss,
                m.index,
                m.environment.map(<[u8]>::len),
                m.bump.map(<[u8]>::len),
            ),
            Self::Visibility { mask, value } => {
                write!(f, "visibility(mask={mask:#x}, value={value:#x})")
            }
            Self::Heuristics(h) => write!(
                f,
                "heuristics(mask={:#x}, value={:#x}, {}B)",
                h.mask,
                h.value,
                h.operands.len()
            ),
            Self::RenderingOptions(r) => write!(
                f,
                "rendering_options(mask={:#x}, value={:#x}, ext2={:#x}/{:#x}, {}B)",
                r.mask,
                r.value,
                r.extended2_mask,
                r.extended2_value,
                r.operands.len()
            ),
            Self::LineWeight { value, units } => write!(f, "line_weight({value}, {units:?})"),
            Self::EdgeWeight { value, units } => write!(f, "edge_weight({value}, {units:?})"),
            Self::MarkerSize { value, units } => write!(f, "marker_size({value}, {units:?})"),
            Self::LinePattern(style) => write!(f, "line_pattern({style})"),
            Self::EdgePattern(style) => write!(f, "edge_pattern({style})"),
            Self::MarkerSymbol(style) => write!(f, "marker_symbol({style})"),
            Self::LineStyle { name, definition } => {
                write!(f, "line_style({}B, {}B)", name.len(), definition.len())
            }
            Self::Glyph { name, definition } => {
                write!(f, "glyph({}B, {}B)", name.len(), definition.len())
            }
            Self::Font {
                format,
                name,
                encoding,
                lookup,
                data,
            } => write!(
                f,
                "font(fmt={format}, {}B, enc={encoding}, {}B, {}B)",
                name.len(),
                lookup.len(),
                data.len()
            ),
            Self::TextFont(tf) => write!(
                f,
                "text_font(mask={:#x}, value={:#x}, {}B)",
                tf.mask,
                tf.value,
                tf.operands.len()
            ),
            Self::TextAlignment(value) => write!(f, "text_alignment({value})"),
            Self::FacePattern(value) => write!(f, "face_pattern({value})"),
            Self::Window(bounds) => write!(f, "window({bounds:?})"),
            Self::WindowPattern(value) => write!(f, "window_pattern({value})"),
            Self::ClipRegion {
                options,
                count,
                points,
            } => write!(f, "clip_region(opt={options}, {count}, {}B)", points.len()),
            Self::Selectability { mask, values } => {
                write!(f, "selectability(mask={mask:#x}, {}B)", values.len())
            }
            Self::Priority(value) => write!(f, "priority({value})"),
            Self::Callback(bytes) => write!(f, "callback({}B)", bytes.len()),
            Self::Handedness(value) => write!(f, "handedness({value})"),
            Self::Pause => f.write_str("pause"),
            Self::Texture(t) => write!(
                f,
                "texture(name={}B, img={}B, flags={:#x}, {}B)",
                t.name.len(),
                t.image.len(),
                t.flags,
                t.operands.len()
            ),
            Self::Image(img) => write!(
                f,
                "image(pos={:?}, fmt={:#x}, name={}B, {}x{}, cmp={}, {}B, alpha={:?})",
                img.position,
                img.format_options,
                img.name.len(),
                img.width,
                img.height,
                img.compression,
                img.data.len(),
                img.alpha.map(|(k, b)| (k, b.len()))
            ),
            Self::DistantLight { direction, options } => {
                write!(f, "distant_light({direction:?}, {options:?})")
            }
            Self::NurbsCurve {
                options,
                degree,
                count,
                control_points,
                rest,
            } => write!(
                f,
                "nurbs_curve(opt={options:#x}, deg={degree}, {count}, {}B, {}B)",
                control_points.len(),
                rest.len()
            ),
            Self::Marker(point) => write!(f, "marker({point:?})"),
            Self::Line { points } => write!(f, "line({}B)", points.len()),
            Self::Polyline { count, points } => write!(f, "polyline({count}, {}B)", points.len()),
            Self::Polygon { count, points } => write!(f, "polygon({count}, {}B)", points.len()),
            Self::Circle { points, center } => write!(
                f,
                "circle({}B, center={:?})",
                points.len(),
                center.map(<[u8]>::len)
            ),
            Self::CircularArc { points, center } => write!(
                f,
                "circular_arc({}B, center={:?})",
                points.len(),
                center.map(<[u8]>::len)
            ),
            Self::Ellipse { points } => write!(f, "ellipse({}B)", points.len()),
            Self::EllipticalArc { points, limits } => {
                write!(f, "elliptical_arc({}B, {}B)", points.len(), limits.len())
            }
            Self::Text {
                encoding,
                anchor,
                text,
                region,
            } => write!(
                f,
                "text(enc={encoding:?}, {anchor:?}, {}B, region={:?})",
                text.len(),
                region.map(|r| (r.options, r.point_count, r.points.len()))
            ),
            Self::PolyPolyline(pp) => write!(
                f,
                "poly_polyline(flags={:#x}, pts={}, prims={}, dims={}, len={}B, data={}B, left={}B, pq={:?}, lq={:?})",
                pp.flags,
                pp.point_count,
                pp.primitive_count,
                pp.dimensions,
                pp.lengths.len(),
                pp.points.len(),
                pp.leftovers.len(),
                pp.point_quantization.map(|q| q.to_string()),
                pp.leftover_quantization.map(|q| q.to_string()),
            ),
            Self::Grid {
                flags,
                grid,
                attributes,
            } => write!(
                f,
                "grid(flags={flags:#x}, {}x{}, {}, {}B)",
                grid.rows,
                grid.columns,
                grid.points,
                attributes.len()
            ),
            Self::Shell {
                flags,
                extended_flags,
                refinement_index,
                lod,
                shell,
                attributes,
            } => write!(
                f,
                "shell(flags={flags:#x}, ext={extended_flags:#x}, ref={refinement_index:?}, lod={lod}, v={}, {}, {}, n={:?}, attr={}B)",
                shell.vertex_count,
                shell.points,
                shell.faces,
                shell.normals.map(|n| n.to_string()),
                attributes.len()
            ),
            Self::NullShell {
                flags,
                extended_flags,
                lod,
            } => write!(f, "null_shell(flags={flags:#x}, ext={extended_flags:#x}, lod={lod})"),
            Self::RepeatObject(inst) => write!(
                f,
                "repeat_object(src={}, own={}, flags={:#x}, {:?})",
                inst.source, inst.own, inst.flags, inst.matrix
            ),
            Self::GeometryAttributes => f.write_str("geometry_attributes"),
            Self::CloseGeometryAttributes => f.write_str("close_geometry_attributes"),
            Self::UnparsedTrailer { offset, reason } => write!(f, "unparsed-trailer({offset}:{reason})"),
            Self::End => f.write_str("end"),
        }
    }
}

/// The walker over one inflated stream.
pub(super) struct Walker<'a> {
    view: View<'a>,
    version: (u16, u16),
    mark: usize,
    opcode: u8,
    depth: usize,
    geometry_open: bool,
    finished: bool,
}

impl<'a> Walker<'a> {
    /// A walker at the start of `view` using the stream version in `grammar`.
    pub(super) fn new(view: View<'a>, grammar: Grammar) -> Self {
        Self {
            view,
            version: grammar.version(),
            mark: 0,
            opcode: 0,
            depth: 0,
            geometry_open: false,
            finished: false,
        }
    }

    /// Offset of the record the last [`Self::next`] call returned.
    pub(super) fn offset(&self) -> usize {
        self.mark
    }

    /// Offset just past the record the last [`Self::next`] call returned.
    pub(super) fn end(&self) -> usize {
        self.view.read_len()
    }

    fn version(&self) -> (u16, u16) {
        self.version
    }

    fn fail<T>(&self, reason: &'static str) -> Result<T, WalkError> {
        Err(WalkError {
            offset: self.mark,
            opcode: self.opcode,
            flag: None,
            reason,
            cause: Cause::Unreadable,
        })
    }

    fn fail_flag<T>(&self, flag: u32, reason: &'static str) -> Result<T, WalkError> {
        Err(WalkError {
            offset: self.mark,
            opcode: self.opcode,
            flag: Some(flag),
            reason,
            cause: Cause::Unreadable,
        })
    }

    fn undecoded<T>(&self, reason: &'static str) -> Result<T, WalkError> {
        Err(WalkError {
            offset: self.mark,
            opcode: self.opcode,
            flag: None,
            reason,
            cause: Cause::Undecoded,
        })
    }

    fn undecoded_flag<T>(&self, flag: u32, reason: &'static str) -> Result<T, WalkError> {
        Err(WalkError {
            offset: self.mark,
            opcode: self.opcode,
            flag: Some(flag),
            reason,
            cause: Cause::Undecoded,
        })
    }

    fn u8(&mut self) -> Result<u8, WalkError> {
        match self.view.u8() {
            Some(value) => Ok(value),
            None => self.fail("record is truncated"),
        }
    }

    fn u16(&mut self) -> Result<u16, WalkError> {
        match self.view.u16_le() {
            Some(value) => Ok(value),
            None => self.fail("record is truncated"),
        }
    }

    fn u32(&mut self) -> Result<u32, WalkError> {
        match self.view.u32_le() {
            Some(value) => Ok(value),
            None => self.fail("record is truncated"),
        }
    }

    fn i32(&mut self) -> Result<i32, WalkError> {
        Ok(self.u32()?.cast_signed())
    }

    fn u64(&mut self) -> Result<u64, WalkError> {
        match self.view.u64_le() {
            Some(value) => Ok(value),
            None => self.fail("record is truncated"),
        }
    }

    fn f32(&mut self) -> Result<f32, WalkError> {
        match self.view.f32_le() {
            Some(value) => Ok(value),
            None => self.fail("record is truncated"),
        }
    }

    fn f32s<const N: usize>(&mut self) -> Result<[f32; N], WalkError> {
        let mut values = [0.0_f32; N];
        for value in &mut values {
            *value = self.f32()?;
        }
        Ok(values)
    }

    fn nonneg_u32(&mut self) -> Result<u32, WalkError> {
        let value = self.u32()?;
        if value > NONNEG_MAX {
            return self.fail_flag(value, "negative array count");
        }
        Ok(value)
    }

    fn len32(&mut self) -> Result<usize, WalkError> {
        let value = self.nonneg_u32()?;
        match usize::try_from(value) {
            Ok(length) => Ok(length),
            Err(_) => self.fail("length exceeds the address space"),
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], WalkError> {
        match self.view.take(count) {
            Some(bytes) => Ok(bytes),
            None => self.fail("record is truncated"),
        }
    }

    fn take_array(&mut self, count: u32, width: usize) -> Result<&'a [u8], WalkError> {
        let Ok(index_count) = usize::try_from(count) else {
            return self.fail("length exceeds the address space");
        };
        if self
            .view
            .counted(u64_from_index(index_count), width)
            .is_none()
        {
            return self.fail("array exceeds the stream");
        }
        let Some(size) = index_count.checked_mul(width) else {
            return self.fail("array length overflows");
        };
        self.take(size)
    }

    fn skip(&mut self, count: usize) -> Result<(), WalkError> {
        self.take(count).map(|_| ())
    }

    fn pstr(&mut self) -> Result<&'a [u8], WalkError> {
        let length = usize::from(self.u8()?);
        self.take(length)
    }

    fn pstr_ext(&mut self) -> Result<&'a [u8], WalkError> {
        let length = match self.u8()? {
            255 => self.len32()?,
            n => usize::from(n),
        };
        self.take(length)
    }

    fn slice_from(&self, start: usize) -> &'a [u8] {
        let end = self.view.read_len();
        self.view.window().get(start..end).unwrap_or(&[])
    }

    fn precision_byte(&mut self, reason: &'static str) -> Result<(), WalkError> {
        if self.version >= PRECISION_BYTE_VERSION {
            let precision = self.u8()?;
            if precision != 0 {
                return self.undecoded_flag(u32::from(precision), reason);
            }
        }
        Ok(())
    }

    fn push_scope(&mut self) -> Result<(), WalkError> {
        self.depth += 1;
        if self.depth > MAX_SEGMENT_DEPTH {
            return self.undecoded("segment nesting exceeds the cap");
        }
        Ok(())
    }

    fn segment_ref(&mut self) -> Result<(&'a [u8], Option<&'a [u8]>), WalkError> {
        let first = self.u8()?;
        if self.version >= PRECISION_BYTE_VERSION {
            if first != 0 {
                return self.undecoded_flag(
                    u32::from(first),
                    "unsupported conditional segment reference",
                );
            }
            let path = self.pstr()?;
            return Ok((path, None));
        }
        if first == 0 && self.version >= (11, 50) {
            let path = self.pstr()?;
            let condition = self.pstr()?;
            return Ok((path, Some(condition)));
        }
        Ok((self.take(usize::from(first))?, None))
    }

    fn user_option(&mut self, wide: bool) -> Result<&'a [u8], WalkError> {
        let count = match self.u16()? {
            u16::MAX => self.len32()?,
            n => usize::from(n),
        };
        let width = if wide { 2 } else { 1 };
        if self.view.counted(u64_from_index(count), width).is_none() {
            return self.fail("record is truncated");
        }
        let Some(size) = count.checked_mul(width) else {
            return self.fail("length exceeds the address space");
        };
        self.take(size)
    }

    fn comment(&mut self) -> Result<&'a [u8], WalkError> {
        let rest = self.view.unread();
        let Some(pos) = rest.iter().position(|&b| b == b'\n') else {
            return self.fail("comment is missing line feed");
        };
        self.take(pos + 1)
    }

    /// The next record. After [`Record::End`] the stream is fully consumed.
    pub(super) fn next(&mut self) -> Result<Record<'a>, WalkError> {
        self.mark = self.view.read_len();
        if self.finished {
            return self.fail("walk continued past the end record");
        }
        let opcode = self.u8()?;
        self.opcode = opcode;
        match opcode {
            b'[' => self.user_data(),
            b'z' => {
                if self.geometry_open {
                    return self.fail("end record inside open geometry attributes");
                }
                if self.depth != 0 {
                    return self.fail("end record inside an open segment");
                }
                if !self.view.is_empty() {
                    return self.fail("bytes follow the end record");
                }
                self.finished = true;
                Ok(Record::End)
            }
            0 if self.geometry_open => {
                self.geometry_open = false;
                Ok(Record::CloseGeometryAttributes)
            }
            1 => Ok(Record::Pause),
            b':' => {
                if self.geometry_open {
                    return self.fail("geometry attributes are already open");
                }
                self.geometry_open = true;
                Ok(Record::GeometryAttributes)
            }
            b';' => Ok(Record::Comment(self.comment()?)),
            b'I' => Ok(Record::FileInfo(self.u32()?)),
            b'B' | b'b' => self.bounds(opcode == b'B'),
            b'}' | b'>' => self.view_camera(opcode == b'}'),
            b'(' => {
                let name = self.pstr()?;
                self.push_scope()?;
                Ok(Record::Open(name))
            }
            b')' => {
                if self.depth == 0 {
                    return self.fail("unbalanced segment close");
                }
                self.depth -= 1;
                Ok(Record::Close)
            }
            b's' => {
                let id = self.u32()?;
                self.push_scope()?;
                Ok(Record::Reopen(id))
            }
            b'r' => Ok(Record::Reference(self.u32()?)),
            b'<' => {
                let (path, condition) = self.segment_ref()?;
                Ok(Record::Include { path, condition })
            }
            b'{' => {
                let (path, condition) = self.segment_ref()?;
                Ok(Record::Style { path, condition })
            }
            b'?' => self.condition(),
            b'q' => Ok(Record::TagImplicit),
            b'U' => Ok(Record::UserOption(self.user_option(false)?)),
            0x16 => Ok(Record::UserOptionWide(self.user_option(true)?)),
            b'v' => Ok(Record::UserValue(self.u32()?)),
            b'n' => self.user_index(),
            b'm' => self.user_index_data(),
            b'%' => {
                self.precision_byte("unsupported modelling matrix precision")?;
                Ok(Record::ModellingMatrix(self.f32s::<12>()?))
            }
            b'$' => Ok(Record::TextureMatrix(self.f32s::<12>()?)),
            b'~' => {
                let mask = self.color_mask(false)?;
                let rgb = self.rgb8()?;
                Ok(Record::Colour { mask, rgb })
            }
            8 | 9 => {
                let mask = self.color_mask(false)?;
                let index = if opcode == 8 {
                    u16::from(self.u8()?)
                } else {
                    self.u16()?
                };
                Ok(Record::ColourByIndex { mask, index })
            }
            0x0c => self.colour_map(),
            b'"' => self.material(),
            b'V' => self.visibility(),
            b'H' => self.heuristics(),
            b'R' => self.rendering_options(),
            b'=' => {
                let (value, units) = self.size_with_units()?;
                Ok(Record::LineWeight { value, units })
            }
            0x0e => {
                let (value, units) = self.size_with_units()?;
                Ok(Record::EdgeWeight { value, units })
            }
            b'+' => {
                let (value, units) = self.size_with_units()?;
                Ok(Record::MarkerSize { value, units })
            }
            b'-' => Ok(Record::LinePattern(self.named_style(false)?)),
            0x0d => Ok(Record::EdgePattern(self.named_style(false)?)),
            b'@' => Ok(Record::MarkerSymbol(self.named_style(true)?)),
            b'J' => self.line_style_or_glyph(false),
            b'j' => self.line_style_or_glyph(true),
            b'f' => self.font(),
            b'F' => self.text_font(),
            b'*' => Ok(Record::TextAlignment(self.u8()?)),
            b'P' => {
                let pattern = self.u8()?;
                if pattern == 255 {
                    return self.undecoded_flag(u32::from(pattern), "named face pattern");
                }
                Ok(Record::FacePattern(pattern))
            }
            b'W' => {
                if self.version >= PRECISION_BYTE_VERSION {
                    return self.undecoded("unsupported window framing for stream version");
                }
                Ok(Record::Window(self.f32s::<4>()?))
            }
            b'p' => Ok(Record::WindowPattern(self.u8()?)),
            b'O' => self.clip_region(),
            b'!' => self.selectability(),
            b'0' => Ok(Record::Priority(self.i32()?)),
            0x07 => {
                let length = usize::from(self.u16()?);
                Ok(Record::Callback(self.take(length)?))
            }
            b'h' => {
                let value = self.u8()?;
                if value > 1 {
                    return self.undecoded_flag(u32::from(value), "unsupported world handedness");
                }
                Ok(Record::Handedness(value))
            }
            b't' => self.texture(),
            b'i' => self.image(),
            b'd' => self.distant_light(),
            b'N' => self.nurbs_curve(),
            b'X' | b'l' | b'L' | b'G' | b'C' | b'c' | b'T' | b'x' => self.primitive(opcode),
            b'E' | b'e' => self.ellipse(opcode),
            0x10 => self.poly_polyline(),
            b'M' => self.grid_mesh(),
            b'S' => self.shell(),
            b'&' => Ok(Record::RepeatObject(Instance {
                source: self.u64()?,
                own: self.u64()?,
                flags: self.u8()?,
                matrix: self.f32s::<12>()?,
            })),
            _ => self.undecoded("unknown opcode"),
        }
    }
}

/// Returns whether `opcode` is a non-zero HSF record opcode recognized by
/// [`Walker`].
pub(crate) const fn is_known_opcode(opcode: u8) -> bool {
    matches!(
        opcode,
        b'[' | b'z'
            | 1
            | b':'
            | b';'
            | b'I'
            | b'B'
            | b'b'
            | b'}'
            | b'>'
            | b'('
            | b')'
            | b's'
            | b'r'
            | b'<'
            | b'{'
            | b'?'
            | b'q'
            | b'U'
            | 0x16
            | b'v'
            | b'n'
            | b'm'
            | b'%'
            | b'$'
            | b'~'
            | 8
            | 9
            | 0x0c
            | b'"'
            | b'V'
            | b'H'
            | b'R'
            | b'='
            | 0x0e
            | b'+'
            | b'-'
            | 0x0d
            | b'@'
            | b'J'
            | b'j'
            | b'f'
            | b'F'
            | b'*'
            | b'P'
            | b'W'
            | b'p'
            | b'O'
            | b'!'
            | b'0'
            | 0x07
            | b'h'
            | b't'
            | b'i'
            | b'd'
            | b'N'
            | b'X'
            | b'l'
            | b'L'
            | b'G'
            | b'C'
            | b'c'
            | b'T'
            | b'x'
            | b'E'
            | b'e'
            | 0x10
            | b'M'
            | b'S'
            | b'&'
    )
}

#[cfg(test)]
mod tests;
