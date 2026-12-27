// SPDX-License-Identifier: Apache-2.0
//! Unified typed table model shared by both `SketchUp` container readers
//! (`skp:vff` and `skp:classic`).
//!
//! All coordinates and lengths in this model remain in `SketchUp`'s native
//! right-handed Z-up inch coordinate frame. High-volume topology arrays use
//! compact `u32` indices and contiguous [`Span`] slices into per-definition
//! arenas so large models avoid per-face heap allocations.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU64;
use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;

#[cfg(test)]
pub(crate) mod builder;
pub(crate) mod normalise;

macro_rules! define_idx {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub(crate) struct $name(pub(crate) u32);

        impl $name {
            /// Wraps a `usize` index when it fits in `u32`.
            pub(crate) fn from_usize(index: usize) -> Option<Self> {
                u32::try_from(index).ok().map(Self)
            }

            /// Returns the index as `usize`.
            pub(crate) fn index(self) -> usize {
                index_from_u32(self.0)
            }
        }
    };
    (id $name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub(crate) struct $name(pub(crate) u32);

        impl $name {
            /// Wraps a `usize` index when it fits in `u32`.
            pub(crate) fn from_usize(index: usize) -> Option<Self> {
                u32::try_from(index).ok().map(Self)
            }
        }
    };
}

define_idx!(DefIdx, "Dense index into [`SkpModel::definitions`].");
define_idx!(VertexIdx, "Dense index into [`Definition::vertices`].");
define_idx!(EdgeIdx, "Dense index into [`Definition::edges`].");
define_idx!(FaceIdx, "Dense index into [`Definition::faces`].");
define_idx!(
    UvMappingIdx,
    "Dense index into [`Definition::uv_mappings`]."
);
define_idx!(CurveIdx, "Dense index into [`Definition::curves`].");
define_idx!(InstanceIdx, "Dense index into [`Definition::instances`].");
define_idx!(id TextIdx, "Dense index into [`Definition::texts`].");
define_idx!(id DimIdx, "Dense index into [`Definition::dimensions`].");
define_idx!(
    id GuideLineIdx,
    "Dense index into [`Definition::guide_lines`]."
);
define_idx!(
    id GuidePointIdx,
    "Dense index into [`Definition::guide_points`]."
);
define_idx!(
    SectionPlaneIdx,
    "Dense index into [`Definition::section_planes`]."
);
define_idx!(LayerIdx, "Dense index into [`SkpModel::layers`].");
define_idx!(
    LayerFolderIdx,
    "Dense index into [`SkpModel::layer_folders`]."
);
define_idx!(LineStyleIdx, "Dense index into [`SkpModel::line_styles`].");
define_idx!(MaterialIdx, "Dense index into [`SkpModel::materials`].");
define_idx!(StyleIdx, "Dense index into [`SkpModel::styles`].");
define_idx!(SceneIdx, "Dense index into [`SkpModel::scenes`].");
define_idx!(FontIdx, "Dense index into [`SkpModel::fonts`].");

impl DefIdx {
    /// Index of the model root definition.
    pub(crate) const ROOT: Self = Self(0);
}

/// Contiguous slice range inside one flat arena vector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct Span {
    /// First element offset in the arena.
    pub(crate) start: u32,
    /// Number of elements in the slice.
    pub(crate) len: u32,
}

impl Span {
    /// Empty span at offset zero.
    pub(crate) const EMPTY: Self = Self { start: 0, len: 0 };

    /// Constructs a span from `usize` offset and length when both fit in `u32`.
    pub(crate) fn from_usize(start: usize, len: usize) -> Option<Self> {
        let start = u32::try_from(start).ok()?;
        let len = u32::try_from(len).ok()?;
        let _end = start.checked_add(len)?;
        Some(Self { start, len })
    }

    /// True when the span holds zero elements.
    pub(crate) const fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Converts the span into a checked `Range<usize>`.
    pub(crate) fn range(self) -> Option<Range<usize>> {
        let start = index_from_u32(self.start);
        let len = index_from_u32(self.len);
        let end = start.checked_add(len)?;
        Some(start..end)
    }

    /// Slices `arena` safely, returning `&[]` if empty or out of bounds.
    pub(crate) fn slice<T>(self, arena: &[T]) -> &[T] {
        if self.len == 0 {
            return &[];
        }
        self.range()
            .and_then(|range| arena.get(range))
            .unwrap_or(&[])
    }
}

/// Compact per-entity display and locking flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct DrawFlags(u8);

impl DrawFlags {
    pub(crate) const HIDDEN: u8 = 1 << 0;
    pub(crate) const SOFT: u8 = 1 << 1;
    pub(crate) const SMOOTH: u8 = 1 << 2;
    pub(crate) const CASTS_SHADOWS: u8 = 1 << 3;
    pub(crate) const RECEIVES_SHADOWS: u8 = 1 << 4;
    pub(crate) const LOCKED: u8 = 1 << 5;

    /// Wraps raw flag bits.
    pub(crate) const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    /// Returns raw flag bits.
    pub(crate) const fn bits(self) -> u8 {
        self.0
    }

    /// True when `mask` has all requested bits set.
    pub(crate) const fn contains(self, mask: u8) -> bool {
        (self.0 & mask) == mask
    }

    /// Sets or clears one bit mask.
    pub(crate) const fn with(self, mask: u8, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | mask)
        } else {
            Self(self.0 & !mask)
        }
    }

    /// True when the entity is hidden.
    pub(crate) const fn is_hidden(self) -> bool {
        self.contains(Self::HIDDEN)
    }

    /// True when an edge is soft.
    pub(crate) const fn is_soft(self) -> bool {
        self.contains(Self::SOFT)
    }

    /// True when an edge is smooth.
    pub(crate) const fn is_smooth(self) -> bool {
        self.contains(Self::SMOOTH)
    }

    /// True when the entity casts shadows.
    pub(crate) const fn casts_shadows(self) -> bool {
        self.contains(Self::CASTS_SHADOWS)
    }

    /// True when the entity is locked.
    pub(crate) const fn is_locked(self) -> bool {
        self.contains(Self::LOCKED)
    }
}

/// Source container family that produced a [`SkpModel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkpFamily {
    Classic,
    Vff,
}

/// Straight RGBA color with 8-bit channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Rgba {
    pub(crate) r: u8,
    pub(crate) g: u8,
    pub(crate) b: u8,
    pub(crate) a: u8,
}

impl Rgba {
    /// Converts to a 4-byte `[r, g, b, a]` array.
    pub(crate) const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// Affine 3D transform preserving `SketchUp`'s native 13-double components.
///
/// The three rows hold the transformed basis axes in inches, `translation`
/// holds the origin offset in inches, and `w_scale` holds the homogeneous
/// multiplier (`1/w`, `1.0` when neutral) applied across all rows and
/// translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SkpTransform {
    /// Linear 3x3 rows in `SketchUp`'s row-major serialized order.
    pub(crate) rows: [[f64; 3]; 3],
    /// Origin translation `[tx, ty, tz]` in inches.
    pub(crate) translation: [f64; 3],
    /// Homogeneous scale multiplier (`1/w`, `1.0` when neutral).
    pub(crate) w_scale: f64,
}

impl Default for SkpTransform {
    fn default() -> Self {
        Self::identity()
    }
}

impl SkpTransform {
    /// Identity transform.
    pub(crate) const fn identity() -> Self {
        Self {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0, 0.0, 0.0],
            w_scale: 1.0,
        }
    }

    /// Builds a transform from `SketchUp`'s 13-double representation:
    /// `[r00, r01, r02, r10, r11, r12, r20, r21, r22, tx, ty, tz, w_scale]`.
    pub(crate) const fn from_skp_13(v: [f64; 13]) -> Self {
        Self {
            rows: [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]],
            translation: [v[9], v[10], v[11]],
            w_scale: v[12],
        }
    }

    /// Converts to column-vector row-major 3x4 rows without applying `w_scale`.
    pub(crate) const fn to_affine_rows(self) -> [[f64; 4]; 3] {
        [
            [
                self.rows[0][0],
                self.rows[0][1],
                self.rows[0][2],
                self.translation[0],
            ],
            [
                self.rows[1][0],
                self.rows[1][1],
                self.rows[1][2],
                self.translation[1],
            ],
            [
                self.rows[2][0],
                self.rows[2][1],
                self.rows[2][2],
                self.translation[2],
            ],
        ]
    }

    /// Converts to column-vector row-major 3x4 rows, multiplying by `w_scale`
    /// when `w_scale` is finite and non-zero.
    pub(crate) fn to_affine_rows_normalized(self) -> [[f64; 4]; 3] {
        let rows = self.to_affine_rows();
        if !self.w_scale.is_finite() || self.w_scale == 0.0 || self.w_scale == 1.0 {
            return rows;
        }
        rows.map(|row| row.map(|coeff| coeff * self.w_scale))
    }
}

/// One chronological save-history entry recorded in document metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SaveHistoryEntry {
    pub(crate) client: String,
    pub(crate) timestamp: Option<u32>,
    pub(crate) token: Option<[u8; 8]>,
}

/// Document header and container metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelMetadata {
    pub(crate) family: SkpFamily,
    pub(crate) version: String,
    pub(crate) vff_version: Option<(u16, u16)>,
    pub(crate) schema_version: Option<(u16, u16)>,
    pub(crate) guid: Option<[u8; 16]>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) saved_path: Option<String>,
    pub(crate) saved_timestamp: Option<u32>,
    pub(crate) save_history: Vec<SaveHistoryEntry>,
    pub(crate) units_name: Option<String>,
    pub(crate) model_thumbnail_path: Option<String>,
    pub(crate) preview_thumbnail_path: Option<String>,
    pub(crate) preview_thumbnail_png: Option<Vec<u8>>,
    pub(crate) vff_header_field: Option<u32>,
    pub(crate) classic_header_flag: Option<u32>,
}

impl ModelMetadata {
    /// Creates metadata with required family and application version text.
    pub(crate) fn new(family: SkpFamily, version: impl Into<String>) -> Self {
        Self {
            family,
            version: version.into(),
            vff_version: None,
            schema_version: None,
            guid: None,
            name: None,
            description: None,
            saved_path: None,
            saved_timestamp: None,
            save_history: Vec::new(),
            units_name: None,
            model_thumbnail_path: None,
            preview_thumbnail_path: None,
            preview_thumbnail_png: None,
            vff_header_field: None,
            classic_header_flag: None,
        }
    }
}

/// Typed reference from a source `entity_id` to one arena slot in [`SkpModel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EntityRef {
    Definition(DefIdx),
    Vertex(DefIdx, VertexIdx),
    Edge(DefIdx, EdgeIdx),
    Face(DefIdx, FaceIdx),
    Curve(DefIdx, CurveIdx),
    Instance(DefIdx, InstanceIdx),
    Text(DefIdx, TextIdx),
    Dimension(DefIdx, DimIdx),
    GuideLine(DefIdx, GuideLineIdx),
    GuidePoint(DefIdx, GuidePointIdx),
    SectionPlane(DefIdx, SectionPlaneIdx),
    Layer(LayerIdx),
    LayerFolder(LayerFolderIdx),
    LineStyle(LineStyleIdx),
    Material(MaterialIdx),
    Style(StyleIdx),
    Scene(SceneIdx),
    Font(FontIdx),
}

/// Per-record diagnostic emitted when a reader skips or repairs one damaged
/// record without aborting the whole model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelDiagnostic {
    pub(crate) kind: DiagnosticKind,
    pub(crate) context: String,
    pub(crate) entity_id: Option<u64>,
}

/// Classification of non-fatal reader diagnostics stored in [`SkpModel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum DiagnosticKind {
    TruncatedRecord,
    MalformedRecord,
    DanglingReference,
    CycleSkipped,
    DuplicateEntityId,
    NestingExceeded,
    XmlError,
    TextureError,
    ScanCapped,
    ResourceSkipped,
}

/// One vertex in a definition's local inch coordinate frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Vertex {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) pos: [f64; 3],
}

/// One edge joining two vertices inside the same definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Edge {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) start: VertexIdx,
    pub(crate) end: VertexIdx,
    pub(crate) curve: Option<CurveIdx>,
    pub(crate) material: Option<MaterialIdx>,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// One oriented use of an edge inside a face loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EdgeUse {
    pub(crate) edge: EdgeIdx,
    pub(crate) reversed: bool,
}

/// One closed boundary loop belonging to a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Loop {
    pub(crate) edge_uses: Span,
    pub(crate) is_outer: bool,
}

/// Converts a stored `SketchUp` transparency value (`0.0` opaque, `1.0` clear)
/// into linear opacity (`0.0` clear, `1.0` opaque). When `use_alpha` is `false`
/// or `stored_transparency` is absent or non-finite, returns `1.0`.
pub(crate) fn opacity_from_transparency(use_alpha: bool, stored_transparency: Option<f64>) -> f64 {
    if !use_alpha {
        return 1.0;
    }
    match stored_transparency {
        Some(t) if t.is_finite() => (1.0 - t.clamp(0.0, 1.0)).clamp(0.0, 1.0),
        _ => 1.0,
    }
}

/// One registered classification schema (e.g. `IFC 2x3`, `IFC4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassificationSchema {
    pub(crate) name: String,
    pub(crate) dir_path: Option<String>,
    pub(crate) member_path: Option<String>,
}

/// Texture placement data attached to one side of a face.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UvMapping {
    /// Four UV control points `(point_3d, uvq_3d)` when stored explicitly.
    pub(crate) samples: Vec<([f64; 3], [f64; 3])>,
    /// Optional 4x4 projective/affine texture transform matrix whose top-left
    /// 3x3 stores the row-major plane-to-texture mapping `(u, v, q)`.
    pub(crate) matrix: Option<[f64; 16]>,
    /// Optional face plane vector stored alongside texture coordinates.
    pub(crate) plane_vec: Option<[f64; 3]>,
    /// Source tag or format discriminant when preserved for diagnostics.
    pub(crate) source_tag: Option<u16>,
}

/// One planar face inside a definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Face {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    /// Plane equation `(nx, ny, nz, d)` with `n . p + d = 0` in inches.
    pub(crate) plane: [f64; 4],
    /// Span into [`Definition::loops`]; first entry is the outer loop.
    pub(crate) loops: Span,
    pub(crate) front_material: Option<MaterialIdx>,
    pub(crate) back_material: Option<MaterialIdx>,
    pub(crate) front_uv: Option<UvMappingIdx>,
    pub(crate) back_uv: Option<UvMappingIdx>,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// Kind of edge curve entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CurveKind {
    Plain,
    Arc,
}

/// Geometric parameters of an arc or circle curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArcParams {
    pub(crate) center: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) x_axis: [f64; 3],
    pub(crate) y_axis: [f64; 3],
    pub(crate) radius: f64,
    /// Semi-minor axis length when the stored arc frame is non-uniformly scaled.
    pub(crate) minor_radius: Option<f64>,
    pub(crate) start_angle: f64,
    pub(crate) end_angle: f64,
    pub(crate) num_segments: u32,
}

/// One curve or arc curve grouping edges inside a definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Curve {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) kind: CurveKind,
    /// Ordered edge membership span into [`Definition::curve_edges`].
    pub(crate) edges: Span,
    pub(crate) first_edge: Option<EdgeIdx>,
    pub(crate) last_edge: Option<EdgeIdx>,
    pub(crate) edge_count: u32,
    pub(crate) closed: bool,
    pub(crate) arc: Option<ArcParams>,
    pub(crate) attr_dicts: Span,
}

/// Placement kind distinguishing component instances, groups, and images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstanceKind {
    Component,
    Group,
    Image,
}

/// One placed component instance, group, or image inside a definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Instance {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) kind: InstanceKind,
    pub(crate) definition: DefIdx,
    /// Original definition entity id when preserved for diagnostics.
    pub(crate) raw_def_entity_id: Option<u64>,
    pub(crate) transform: SkpTransform,
    pub(crate) name: Option<String>,
    pub(crate) guid: Option<[u8; 16]>,
    pub(crate) material: Option<MaterialIdx>,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// One text annotation entity inside a definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Text {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) body: String,
    pub(crate) anchor: [f64; 3],
    pub(crate) vector: [f64; 3],
    pub(crate) up: Option<[f64; 3]>,
    pub(crate) attached_entity_id: Option<u64>,
    pub(crate) font: Option<FontIdx>,
    pub(crate) arrow_type: Option<u32>,
    pub(crate) leader_type: Option<u32>,
    pub(crate) has_leader: bool,
    pub(crate) screen_position: Option<[f64; 2]>,
    pub(crate) material: Option<MaterialIdx>,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// Kind of dimension annotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DimensionKind {
    Linear,
    Radial,
    Diameter,
    /// Reserved for future/unknown dimension subtypes (exercised in unit tests).
    #[cfg(test)]
    Unknown(u32),
}

/// One attachment point of a dimension annotation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DimConnection {
    pub(crate) point: [f64; 3],
    pub(crate) target_entity_id: Option<u64>,
    pub(crate) vertex_entity_id: Option<u64>,
    pub(crate) instance_path: Vec<u64>,
}

/// One linear, radial, or diameter dimension entity inside a definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dimension {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) kind: DimensionKind,
    pub(crate) start: DimConnection,
    pub(crate) end: Option<DimConnection>,
    pub(crate) normal: Option<[f64; 3]>,
    pub(crate) x_axis: Option<[f64; 3]>,
    pub(crate) offset: Option<f64>,
    /// Leader angle in radians for radial and diameter dimensions.
    pub(crate) radial_angle: Option<f64>,
    pub(crate) text: Option<String>,
    pub(crate) arrow_type: Option<u32>,
    pub(crate) align_mode: Option<u32>,
    pub(crate) font: Option<FontIdx>,
    pub(crate) material: Option<MaterialIdx>,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// One construction/guide line inside a definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GuideLine {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) point: [f64; 3],
    pub(crate) direction: [f64; 3],
    /// Start offset along `direction` (`|param| >= 1e20` means unbounded).
    pub(crate) start_param: f64,
    /// End offset along `direction` (`|param| >= 1e20` means unbounded).
    pub(crate) end_param: f64,
    pub(crate) stipple: Option<u32>,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// One construction/guide point inside a definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GuidePoint {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) position: [f64; 3],
    pub(crate) from_position: Option<[f64; 3]>,
    pub(crate) display_as_line: bool,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// One section plane entity inside a definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SectionPlane {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) plane: [f64; 4],
    pub(crate) name: Option<String>,
    pub(crate) symbol: Option<String>,
    pub(crate) active: bool,
    pub(crate) layer: Option<LayerIdx>,
    pub(crate) flags: DrawFlags,
    pub(crate) attr_dicts: Span,
}

/// Kind of entity container definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefinitionKind {
    Root,
    Component,
    Group,
    Image,
}

/// Component definition insertion and rendering behaviour flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DefBehaviour {
    pub(crate) snap_to: u32,
    pub(crate) no_scale_mask: u32,
    flags: u8,
}

impl DefBehaviour {
    const CUTS_OPENING: u8 = 0x01;
    const IS_2D: u8 = 0x02;
    const ALWAYS_FACE_CAMERA: u8 = 0x04;
    const SHADOWS_FACE_SUN: u8 = 0x08;

    fn set_flag(&mut self, bit: u8, enabled: bool) {
        if enabled {
            self.flags |= bit;
        } else {
            self.flags &= !bit;
        }
    }

    pub(crate) fn cuts_opening(self) -> bool {
        self.flags & Self::CUTS_OPENING != 0
    }

    pub(crate) fn set_cuts_opening(&mut self, enabled: bool) {
        self.set_flag(Self::CUTS_OPENING, enabled);
    }

    pub(crate) fn is_2d(self) -> bool {
        self.flags & Self::IS_2D != 0
    }

    pub(crate) fn set_is_2d(&mut self, enabled: bool) {
        self.set_flag(Self::IS_2D, enabled);
    }

    pub(crate) fn always_face_camera(self) -> bool {
        self.flags & Self::ALWAYS_FACE_CAMERA != 0
    }

    pub(crate) fn set_always_face_camera(&mut self, enabled: bool) {
        self.set_flag(Self::ALWAYS_FACE_CAMERA, enabled);
    }

    pub(crate) fn shadows_face_sun(self) -> bool {
        self.flags & Self::SHADOWS_FACE_SUN != 0
    }

    pub(crate) fn set_shadows_face_sun(&mut self, enabled: bool) {
        self.set_flag(Self::SHADOWS_FACE_SUN, enabled);
    }
}

/// One reusable definition (the model root is always `DefIdx::ROOT`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Definition {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) kind: DefinitionKind,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) guid: Option<[u8; 16]>,
    pub(crate) path: Option<String>,
    pub(crate) load_time: Option<u32>,
    pub(crate) internal: bool,
    pub(crate) behaviour: DefBehaviour,
    pub(crate) thumbnail_path: Option<String>,
    pub(crate) active_section_plane: Option<SectionPlaneIdx>,
    pub(crate) bounds: Option<[[f64; 3]; 2]>,
    pub(crate) vertices: Vec<Vertex>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) edge_uses: Vec<EdgeUse>,
    pub(crate) loops: Vec<Loop>,
    pub(crate) faces: Vec<Face>,
    pub(crate) uv_mappings: Vec<UvMapping>,
    pub(crate) curve_edges: Vec<EdgeIdx>,
    pub(crate) curves: Vec<Curve>,
    pub(crate) instances: Vec<Instance>,
    pub(crate) texts: Vec<Text>,
    pub(crate) dimensions: Vec<Dimension>,
    pub(crate) guide_lines: Vec<GuideLine>,
    pub(crate) guide_points: Vec<GuidePoint>,
    pub(crate) section_planes: Vec<SectionPlane>,
    pub(crate) attr_dicts: Span,
}

impl Definition {
    /// Creates an empty definition of the given kind.
    pub(crate) fn new(entity_id: u64, kind: DefinitionKind, name: impl Into<String>) -> Self {
        Self {
            entity_id,
            persistent_id: None,
            kind,
            name: name.into(),
            description: String::new(),
            guid: None,
            path: None,
            load_time: None,
            internal: false,
            behaviour: DefBehaviour::default(),
            thumbnail_path: None,
            active_section_plane: None,
            bounds: None,
            vertices: Vec::new(),
            edges: Vec::new(),
            edge_uses: Vec::new(),
            loops: Vec::new(),
            faces: Vec::new(),
            uv_mappings: Vec::new(),
            curve_edges: Vec::new(),
            curves: Vec::new(),
            instances: Vec::new(),
            texts: Vec::new(),
            dimensions: Vec::new(),
            guide_lines: Vec::new(),
            guide_points: Vec::new(),
            section_planes: Vec::new(),
            attr_dicts: Span::EMPTY,
        }
    }
}

/// One tag (layer) definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layer {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) name: String,
    pub(crate) visible: bool,
    pub(crate) color: Option<Rgba>,
    pub(crate) material: Option<MaterialIdx>,
    pub(crate) line_style: Option<LineStyleIdx>,
    pub(crate) folder: Option<LayerFolderIdx>,
    pub(crate) attr_dicts: Span,
}

/// One tag folder organizing tags and nested folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayerFolder {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) name: String,
    pub(crate) visible: bool,
    pub(crate) parent: Option<LayerFolderIdx>,
    pub(crate) subfolders: Vec<LayerFolderIdx>,
    pub(crate) layers: Vec<LayerIdx>,
}

/// One dash line style assignable to tags.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LineStyle {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) name: String,
    pub(crate) pattern: String,
    pub(crate) width_scale: Option<f64>,
    pub(crate) length_scale: Option<f64>,
    pub(crate) line_type: Option<u32>,
    pub(crate) user_flag: bool,
}

/// Texture image metadata and optional embedded bytes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Texture {
    pub(crate) filename: Option<String>,
    pub(crate) member_path: Option<String>,
    pub(crate) width_inches: Option<f64>,
    pub(crate) height_inches: Option<f64>,
    pub(crate) color_mode: Option<u32>,
    pub(crate) mime: Option<String>,
    pub(crate) image_bytes: Option<Vec<u8>>,
}

/// Optional PBR texture and scalar slots for modern `SketchUp` materials.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PbrProperties {
    pub(crate) metallic_enabled: Option<bool>,
    pub(crate) metallic_factor: Option<f64>,
    pub(crate) metallic_texture: Option<Texture>,
    pub(crate) roughness_enabled: Option<bool>,
    pub(crate) roughness_factor: Option<f64>,
    pub(crate) roughness_texture: Option<Texture>,
    pub(crate) normal_enabled: Option<bool>,
    pub(crate) normal_scale: Option<f64>,
    pub(crate) normal_style: Option<u32>,
    pub(crate) normal_texture: Option<Texture>,
    pub(crate) ao_enabled: Option<bool>,
    pub(crate) ao_strength: Option<f64>,
    pub(crate) ao_texture: Option<Texture>,
}

/// One material definition with optional texture and PBR slots.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Material {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) name: String,
    pub(crate) display_name: Option<String>,
    pub(crate) color: Option<Rgba>,
    pub(crate) avg_color: Option<Rgba>,
    pub(crate) kind: Option<u32>,
    pub(crate) use_alpha: bool,
    /// Linear opacity (`0.0` clear, `1.0` opaque), converted from stored
    /// transparency via [`opacity_from_transparency`] when `use_alpha` is true.
    pub(crate) alpha: Option<f64>,
    pub(crate) colorized: bool,
    pub(crate) colorize_type: Option<u32>,
    pub(crate) texture: Option<Texture>,
    pub(crate) member_dir: Option<String>,
    pub(crate) xml: Option<String>,
    pub(crate) pbr: Option<PbrProperties>,
    pub(crate) attr_dicts: Span,
}

/// One display style record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) guid: Option<[u8; 16]>,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) path: Option<String>,
    pub(crate) member_path: Option<String>,
    pub(crate) xml: Option<String>,
    pub(crate) properties: BTreeMap<String, String>,
}

/// Camera viewpoint shared by the model and scenes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Camera {
    pub(crate) eye: [f64; 3],
    pub(crate) target: [f64; 3],
    pub(crate) up: [f64; 3],
    pub(crate) perspective: bool,
    pub(crate) fov_deg: Option<f64>,
    pub(crate) height: Option<f64>,
    pub(crate) aspect_ratio: Option<f64>,
    pub(crate) fov_is_height: Option<bool>,
    pub(crate) clip_near: Option<f64>,
    pub(crate) clip_far: Option<f64>,
    pub(crate) is_2d: bool,
    pub(crate) scale_2d: Option<f64>,
    pub(crate) center_2d: Option<[f64; 2]>,
    pub(crate) image_width: Option<f64>,
    pub(crate) description: Option<String>,
}

/// Coordinate axes origin and basis vectors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Axes {
    pub(crate) origin: [f64; 3],
    pub(crate) x: [f64; 3],
    pub(crate) y: [f64; 3],
    pub(crate) z: [f64; 3],
}

/// Solar shadow and geographic location settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ShadowInfo {
    pub(crate) shadow_time: Option<u32>,
    pub(crate) daylight_savings: Option<bool>,
    pub(crate) city: Option<String>,
    pub(crate) country: Option<String>,
    pub(crate) longitude: Option<f64>,
    pub(crate) latitude: Option<f64>,
    pub(crate) tz_offset_hours: Option<f64>,
    pub(crate) north_vector: Option<[f64; 3]>,
    pub(crate) north_angle_deg: Option<f64>,
    pub(crate) display_shadows: Option<bool>,
    pub(crate) display_north: Option<bool>,
    pub(crate) display_on_all_faces: Option<bool>,
    pub(crate) display_on_ground_plane: Option<bool>,
    pub(crate) edges_cast_shadows: Option<bool>,
    pub(crate) light: Option<u32>,
    pub(crate) dark: Option<u32>,
    pub(crate) use_sun_for_all_shading: Option<bool>,
}

/// Model or scene rendering options.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RenderingOptions {
    pub(crate) render_mode: Option<u32>,
    pub(crate) display_color_by_layer: Option<bool>,
    pub(crate) edge_display_mode: Option<u32>,
    pub(crate) edge_color_mode: Option<u32>,
    pub(crate) draw_hidden_geometry: Option<bool>,
    pub(crate) draw_hidden_objects: Option<bool>,
    pub(crate) background_color: Option<Rgba>,
    pub(crate) face_front_color: Option<Rgba>,
    pub(crate) face_back_color: Option<Rgba>,
    pub(crate) sky_color: Option<Rgba>,
    pub(crate) horizon_color: Option<Rgba>,
    pub(crate) ground_color: Option<Rgba>,
    pub(crate) display_fog: Option<bool>,
    pub(crate) fog_color: Option<Rgba>,
    pub(crate) values: BTreeMap<String, AttrValue>,
}

/// One scene (page) saving camera, visibility, style, and shadow state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Scene {
    pub(crate) entity_id: u64,
    pub(crate) persistent_id: Option<NonZeroU64>,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) flags: u32,
    pub(crate) camera: Option<Camera>,
    pub(crate) shadows: Option<ShadowInfo>,
    pub(crate) rendering_options: Option<RenderingOptions>,
    pub(crate) axes: Option<Axes>,
    pub(crate) style: Option<StyleIdx>,
    pub(crate) hidden_layer_ids: Vec<u64>,
    pub(crate) hidden_entity_ids: Vec<u64>,
    pub(crate) active_section_id: Option<u64>,
    pub(crate) include_in_animation: bool,
    pub(crate) transition_time: Option<f64>,
    pub(crate) delay_time: Option<f64>,
    pub(crate) attr_dicts: Span,
}

/// One font definition shared by text and dimension annotations.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Font {
    pub(crate) entity_id: u64,
    pub(crate) face_name: String,
    pub(crate) italic: bool,
    pub(crate) bold: bool,
    pub(crate) point_size: Option<u32>,
    pub(crate) use_world_size: bool,
    pub(crate) world_size: Option<f64>,
}

/// One named options provider (such as `UnitsOptions` or `PrintOptions`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OptionsProvider {
    pub(crate) name: String,
    pub(crate) entries: BTreeMap<String, AttrValue>,
}

/// Document-level text style defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TextStyle {
    pub(crate) font: Option<FontIdx>,
    pub(crate) arrow_type: Option<u32>,
    pub(crate) align: Option<u32>,
    pub(crate) leader_type: Option<u32>,
    pub(crate) display_leader: Option<bool>,
    pub(crate) color: Option<Rgba>,
    pub(crate) leader_color: Option<Rgba>,
}

/// Document-level dimension style defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DimStyle {
    pub(crate) font: Option<FontIdx>,
    pub(crate) has_3d: Option<bool>,
    pub(crate) show_units: Option<bool>,
    pub(crate) ext_offset: Option<f64>,
    pub(crate) ext_overshoot: Option<f64>,
    pub(crate) line_weight: Option<u32>,
    pub(crate) arrow_type: Option<u32>,
    pub(crate) arrow_size: Option<f64>,
    pub(crate) color: Option<Rgba>,
    pub(crate) text_color: Option<Rgba>,
    pub(crate) align_mode: Option<u32>,
}

/// Typed value stored in an attribute dictionary or options provider.
///
/// Nested arrays index into [`SkpModel::attr_array_items`] through [`Span`]
/// to avoid recursive heap allocations.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AttrValue {
    Nil,
    Bool(bool),
    Int32(i32),
    Float64(f64),
    Length(f64),
    String(String),
    Time(u32),
    Point3d([f64; 3]),
    Vector3d([f64; 3]),
    Array(Span),
}

/// One key-value entry inside an [`AttrDict`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AttrEntry {
    pub(crate) key: String,
    pub(crate) value: AttrValue,
}

/// One named attribute dictionary stored in [`SkpModel::attr_dicts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttrDict {
    pub(crate) name: String,
    pub(crate) entries: Span,
}

// resource-cap: MAX_DIAGNOSTICS = 4
const MAX_DIAGNOSTICS: usize = 4096;

/// Complete decoded `SketchUp` document table model consumed by every neutral
/// IR conversion slice.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SkpModel {
    pub(crate) metadata: ModelMetadata,
    /// Definitions arena; `definitions[0]` (`DefIdx::ROOT`) is always the root.
    pub(crate) definitions: Vec<Definition>,
    pub(crate) layers: Vec<Layer>,
    pub(crate) active_layer: Option<LayerIdx>,
    pub(crate) layer_folders: Vec<LayerFolder>,
    pub(crate) line_styles: Vec<LineStyle>,
    pub(crate) materials: Vec<Material>,
    pub(crate) styles: Vec<Style>,
    pub(crate) selected_style: Option<StyleIdx>,
    pub(crate) working_style_xml: Option<String>,
    pub(crate) scenes: Vec<Scene>,
    pub(crate) active_scene: Option<SceneIdx>,
    pub(crate) fonts: Vec<Font>,
    pub(crate) camera: Option<Camera>,
    pub(crate) axes: Option<Axes>,
    pub(crate) shadows: Option<ShadowInfo>,
    pub(crate) options: Vec<OptionsProvider>,
    pub(crate) rendering_options: Option<RenderingOptions>,
    pub(crate) text_style: Option<TextStyle>,
    pub(crate) dim_style: Option<DimStyle>,
    pub(crate) classification_schemas: Vec<ClassificationSchema>,
    pub(crate) attr_dicts: Vec<AttrDict>,
    pub(crate) attr_entries: Vec<AttrEntry>,
    pub(crate) attr_array_items: Vec<AttrValue>,
    pub(crate) model_attr_dicts: Span,
    /// Archive texture member paths whose image bytes were already charged to
    /// the decode context's retained-byte budget during VFF parsing.
    pub(crate) charged_texture_members: HashSet<String>,
    /// Archive texture member paths skipped because they exceeded the retained-byte budget.
    pub(crate) over_budget_textures: Vec<String>,
    /// O(1) index from source `entity_id` to arena slot.
    pub(crate) entity_index: HashMap<u64, EntityRef>,
    /// Non-fatal per-record diagnostics collected while populating the model.
    pub(crate) diagnostics: Vec<ModelDiagnostic>,
    /// Count of diagnostics dropped after [`MAX_DIAGNOSTICS`].
    pub(crate) dropped_diagnostics: u64,
}

impl SkpModel {
    /// Creates an empty model containing the root definition at `DefIdx::ROOT`.
    pub(crate) fn new(metadata: ModelMetadata) -> Self {
        let root = Definition::new(0, DefinitionKind::Root, "");
        Self {
            metadata,
            definitions: vec![root],
            layers: Vec::new(),
            active_layer: None,
            layer_folders: Vec::new(),
            line_styles: Vec::new(),
            materials: Vec::new(),
            styles: Vec::new(),
            selected_style: None,
            working_style_xml: None,
            scenes: Vec::new(),
            active_scene: None,
            fonts: Vec::new(),
            camera: None,
            axes: None,
            shadows: None,
            options: Vec::new(),
            rendering_options: None,
            text_style: None,
            dim_style: None,
            classification_schemas: Vec::new(),
            attr_dicts: Vec::new(),
            attr_entries: Vec::new(),
            attr_array_items: Vec::new(),
            model_attr_dicts: Span::EMPTY,
            charged_texture_members: HashSet::new(),
            over_budget_textures: Vec::new(),
            entity_index: HashMap::new(),
            diagnostics: Vec::new(),
            dropped_diagnostics: 0,
        }
    }

    /// Returns the root definition (`DefIdx::ROOT`).
    #[cfg(test)]
    pub(crate) fn root(&self) -> Option<&Definition> {
        self.definitions.first()
    }

    /// Looks up one definition by dense index.
    pub(crate) fn definition(&self, idx: DefIdx) -> Option<&Definition> {
        self.definitions.get(idx.index())
    }

    /// Looks up an entity reference by source `entity_id`.
    pub(crate) fn entity(&self, entity_id: u64) -> Option<EntityRef> {
        self.entity_index.get(&entity_id).copied()
    }

    /// Registers a source `entity_id`, recording a duplicate diagnostic if the
    /// id already points at another entity.
    pub(crate) fn index_entity(&mut self, entity_id: u64, target: EntityRef) {
        if entity_id == 0 {
            return;
        }
        if self.entity_index.contains_key(&entity_id) {
            self.push_diagnostic(
                DiagnosticKind::DuplicateEntityId,
                "duplicate source entity id ignored",
                Some(entity_id),
            );
            return;
        }
        self.entity_index.insert(entity_id, target);
    }

    /// Returns the slice of attribute dictionaries referenced by `span`.
    pub(crate) fn dicts(&self, span: Span) -> &[AttrDict] {
        span.slice(&self.attr_dicts)
    }

    /// Returns the slice of entries inside one attribute dictionary.
    pub(crate) fn dict_entries(&self, dict: &AttrDict) -> &[AttrEntry] {
        dict.entries.slice(&self.attr_entries)
    }

    /// Returns the slice of items inside an [`AttrValue::Array`] span.
    pub(crate) fn attr_array(&self, span: Span) -> &[AttrValue] {
        span.slice(&self.attr_array_items)
    }

    /// Finds an options provider by exact name (for example `"UnitsOptions"`).
    pub(crate) fn options_provider(&self, name: &str) -> Option<&OptionsProvider> {
        self.options.iter().find(|provider| provider.name == name)
    }

    /// Appends attribute dictionaries into [`Self::attr_dicts`] and returns
    /// their contiguous span, or [`Span::EMPTY`] if appending would overflow
    /// `u32` indices.
    pub(crate) fn push_attr_dicts(
        &mut self,
        dicts: Vec<(String, Vec<(String, AttrValue)>)>,
    ) -> Span {
        if dicts.is_empty() {
            return Span::EMPTY;
        }
        let dict_start = self.attr_dicts.len();
        let entry_base = self.attr_entries.len();
        let total_entries = dicts
            .iter()
            .try_fold(0usize, |acc, (_, entries)| acc.checked_add(entries.len()));
        let Some(total_entries) = total_entries else {
            return Span::EMPTY;
        };
        if Span::from_usize(dict_start, dicts.len()).is_none()
            || Span::from_usize(entry_base, total_entries).is_none()
        {
            return Span::EMPTY;
        }
        let dict_count = dicts.len();
        for (name, entries) in dicts {
            let entry_start = self.attr_entries.len();
            let entry_count = entries.len();
            for (key, value) in entries {
                self.attr_entries.push(AttrEntry { key, value });
            }
            let entry_span = Span::from_usize(entry_start, entry_count).unwrap_or(Span::EMPTY);
            self.attr_dicts.push(AttrDict {
                name,
                entries: entry_span,
            });
        }
        Span::from_usize(dict_start, dict_count).unwrap_or(Span::EMPTY)
    }

    /// Appends array items into [`Self::attr_array_items`] and returns their
    /// span, or [`Span::EMPTY`] if appending would overflow `u32` indices.
    pub(crate) fn push_attr_array(&mut self, items: impl IntoIterator<Item = AttrValue>) -> Span {
        let items: Vec<AttrValue> = items.into_iter().collect();
        if items.is_empty() {
            return Span::EMPTY;
        }
        let start = self.attr_array_items.len();
        let Some(span) = Span::from_usize(start, items.len()) else {
            return Span::EMPTY;
        };
        self.attr_array_items.extend(items);
        span
    }

    /// Charges retained memory and entity count for a newly admitted record batch.
    pub(crate) fn charge_batch(
        ctx: &DecodeContext<'_>,
        bytes: u64,
        entities: u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        if bytes > 0 {
            ctx.retain_bytes(bytes, operation)?;
        }
        if entities > 0 {
            ctx.charge_entities(entities, operation)?;
        }
        Ok(())
    }

    /// Records a diagnostic entry without aborting decode, capped at
    /// [`MAX_DIAGNOSTICS`] entries.
    pub(crate) fn push_diagnostic(
        &mut self,
        kind: DiagnosticKind,
        context: impl Into<String>,
        entity_id: Option<u64>,
    ) {
        if self.diagnostics.len() >= MAX_DIAGNOSTICS {
            if let Some(next) = self.dropped_diagnostics.checked_add(1) {
                self.dropped_diagnostics = next;
            }
            return;
        }
        self.diagnostics.push(ModelDiagnostic {
            kind,
            context: context.into(),
            entity_id,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::builder::ModelBuilder;
    use super::*;

    #[test]
    fn builder_populates_consistent_tables_and_spans() {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.571");
        let layer = b.add_layer(
            10,
            "Walls",
            true,
            Some(Rgba {
                r: 200,
                g: 100,
                b: 50,
                a: 255,
            }),
        );
        let mat = b.add_material(
            20,
            "Brick",
            Rgba {
                r: 180,
                g: 80,
                b: 60,
                a: 255,
            },
        );
        let root = DefIdx::ROOT;
        let v0 = b.add_vertex(root, 100, [0.0, 0.0, 0.0]);
        let v1 = b.add_vertex(root, 101, [10.0, 0.0, 0.0]);
        let v2 = b.add_vertex(root, 102, [0.0, 10.0, 0.0]);
        let e0 = b.add_edge(root, 200, v0, v1, DrawFlags::default(), Some(layer));
        let e1 = b.add_edge(root, 201, v1, v2, DrawFlags::default(), Some(layer));
        let e2 = b.add_edge(root, 202, v2, v0, DrawFlags::default(), Some(layer));
        let f0 = b.add_face(
            root,
            300,
            [0.0, 0.0, 1.0, 0.0],
            &[&[(e0, false), (e1, false), (e2, false)]],
            [Some(mat), None],
            Some(layer),
        );
        let dict_span = b.push_attrs(vec![(
            "GeoReference".to_owned(),
            vec![("UsesGeoReferencing".to_owned(), AttrValue::Bool(true))],
        )]);
        b.set_model_attrs(dict_span);
        let model = b.build();

        assert_eq!(model.definitions.len(), 1);
        let def = model.root().expect("root definition exists");
        assert_eq!(def.vertices.len(), 3);
        assert_eq!(def.edges.len(), 3);
        assert_eq!(def.faces.len(), 1);
        let face = &def.faces[f0.index()];
        let loops = face.loops.slice(&def.loops);
        assert_eq!(loops.len(), 1);
        assert!(loops[0].is_outer);
        assert_eq!(loops[0].edge_uses.slice(&def.edge_uses).len(), 3);
        assert_eq!(model.entity(300), Some(EntityRef::Face(root, f0)));
        assert_eq!(model.entity(10), Some(EntityRef::Layer(layer)));
        assert_eq!(model.entity(20), Some(EntityRef::Material(mat)));
        assert_eq!(model.dicts(model.model_attr_dicts).len(), 1);
    }

    #[test]
    fn transform_preserves_basis_translation_and_w_scale() {
        let t = SkpTransform::from_skp_13([
            2.0, 0.5, 0.0, 0.0, 3.0, -1.0, 0.0, 0.0, 4.0, 10.0, 20.0, 30.0, 2.0,
        ]);
        let raw = t.to_affine_rows();
        assert_eq!(raw[0], [2.0, 0.5, 0.0, 10.0]);
        assert_eq!(raw[1], [0.0, 3.0, -1.0, 20.0]);
        assert_eq!(raw[2], [0.0, 0.0, 4.0, 30.0]);
        let norm = t.to_affine_rows_normalized();
        assert_eq!(norm[0], [4.0, 1.0, 0.0, 20.0]);
        assert_eq!(norm[1], [0.0, 6.0, -2.0, 40.0]);
        assert_eq!(norm[2], [0.0, 0.0, 8.0, 60.0]);
    }
}
