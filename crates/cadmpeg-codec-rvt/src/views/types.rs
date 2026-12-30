// SPDX-License-Identifier: Apache-2.0
//! Typed intermediate records for the `views` module.

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::DocKey;

/// Top-level collection of views-module records attached to [`crate::model::RvtModel`].
#[derive(Debug, Default)]
pub(crate) struct ViewsData {
    pub(crate) views: BTreeMap<u64, ViewRecord>,
    pub(crate) viewers: BTreeMap<u64, ViewerRecord>,
    pub(crate) model_clip_boxes: BTreeMap<u64, BoundedSpace>,
    pub(crate) db_drawings: BTreeMap<u64, Vec<u64>>,
    pub(crate) viewports: BTreeMap<u64, ViewportRecord>,
    pub(crate) viewport_styles: BTreeMap<u64, ViewportStyle>,
    pub(crate) extent_elems: BTreeSet<u64>,
    pub(crate) revisions: BTreeMap<u64, RevisionRecord>,
    pub(crate) revision_sequence: Vec<u64>,
    pub(crate) guide_grids: BTreeSet<u64>,
    pub(crate) schedule_instances: BTreeSet<u64>,
    pub(crate) schedules: BTreeMap<u64, ScheduleRecord>,
    pub(crate) grids: BTreeMap<u64, GridRecord>,
    pub(crate) grid_chains: BTreeSet<u64>,
    pub(crate) scope_boxes: BTreeSet<u64>,
    pub(crate) curves: BTreeMap<u64, CurveLineRecord>,
    pub(crate) filled_regions: BTreeSet<u64>,
    pub(crate) filled_region_styles: BTreeSet<u64>,
    pub(crate) revision_clouds: BTreeSet<u64>,
    pub(crate) matchlines: BTreeSet<u64>,
    pub(crate) legend_components: BTreeSet<u64>,
    pub(crate) dimensions: BTreeMap<u64, DimensionRecord>,
    pub(crate) tags: BTreeMap<u64, TagRecord>,
    pub(crate) text_notes: BTreeMap<u64, TextNoteRecord>,
    pub(crate) text_note_styles: BTreeMap<u64, TextStyleRecord>,
    pub(crate) model_texts: BTreeMap<u64, ModelTextRecord>,
    pub(crate) model_text_styles: BTreeMap<u64, ModelTextStyle>,
    pub(crate) fonts: BTreeMap<u64, FontRecord>,
    pub(crate) dim_styles: BTreeSet<u64>,
    pub(crate) imports: BTreeMap<u64, ImportRecord>,
    pub(crate) import_symbols: BTreeMap<u64, ImportSymbolRecord>,
    pub(crate) images: BTreeSet<u64>,
    pub(crate) image_symbols: BTreeMap<u64, ImageSymbolRecord>,
    pub(crate) image_holders: BTreeMap<u64, ImageHolderRecord>,
    pub(crate) point_clouds: BTreeSet<u64>,
    pub(crate) point_cloud_types: BTreeMap<u64, PointCloudTypeRecord>,
    pub(crate) decals: BTreeSet<u64>,
    pub(crate) decal_types: BTreeMap<u64, DecalTypeRecord>,
    pub(crate) non_emitted_view_helpers: BTreeMap<String, usize>,
    pub(crate) settings_only_counts: BTreeMap<String, usize>,
}

/// Kind of Revit `DBView*` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewKind {
    Plan,
    ThreeD,
    Section,
    Drafting,
    Sheet,
    Legend,
    Schedule,
    Report,
    Other,
}

impl ViewKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::ThreeD => "three_d",
            Self::Section => "section",
            Self::Drafting => "drafting",
            Self::Sheet => "sheet",
            Self::Legend => "legend",
            Self::Schedule => "schedule",
            Self::Report => "report",
            Self::Other => "other",
        }
    }
}

/// View plane origin and basis vectors in model feet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewPlane {
    pub(crate) origin_ft: [f64; 3],
    pub(crate) horz_dir: [f64; 3],
    pub(crate) vert_dir: [f64; 3],
    pub(crate) view_dir: [f64; 3],
}

/// Plan view cut/clip elevations relative to the associated level, in feet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewRange {
    pub(crate) bottom: f64,
    pub(crate) cut_plane: f64,
    pub(crate) view_depth: f64,
    pub(crate) top: f64,
}

/// Stored `Viewer` or `ModelClipBox` bounded frame in model feet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BoundedSpace {
    pub(crate) origin_ft: [f64; 3],
    pub(crate) basis: [[f64; 3]; 3],
    /// `[min, max]` ordered low-then-high along X, Y, Z in local frame feet.
    pub(crate) bounds_ft: [[f64; 2]; 3],
    /// `[min_active, max_active]` matching `bounds_ft`.
    pub(crate) active: [[bool; 2]; 3],
    pub(crate) is_on: Option<bool>,
}

/// Annotation crop margins on the sheet, in feet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AnnotationCrop {
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) top: f64,
    pub(crate) bottom: f64,
}

/// Sheet metadata stored on a sheet `DBViewDrafting`.
#[derive(Debug, Clone, Default)]
pub(crate) struct SheetMeta {
    pub(crate) number: String,
    pub(crate) date: Option<String>,
    pub(crate) drawn_by: Option<String>,
    pub(crate) checked_by: Option<String>,
    pub(crate) designed_by: Option<String>,
    pub(crate) approved_by: Option<String>,
    pub(crate) issue_date: Option<String>,
    pub(crate) scheduled: Option<bool>,
    pub(crate) guide_grid_id: Option<u64>,
    pub(crate) revision_ids: Vec<u64>,
}

/// Parsed view (`DBView*`).
#[derive(Debug, Clone)]
pub(crate) struct ViewRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) class_name: String,
    pub(crate) kind: ViewKind,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) scale: Option<f64>,
    pub(crate) plane: Option<ViewPlane>,
    pub(crate) viewer_id: Option<u64>,
    pub(crate) template_id: Option<u64>,
    pub(crate) is_template: Option<bool>,
    pub(crate) assoc_level_id: Option<u64>,
    pub(crate) gen_elem_id: Option<u64>,
    pub(crate) view_range: Option<ViewRange>,
    pub(crate) detail_level: Option<i64>,
    pub(crate) discipline: Option<i64>,
    pub(crate) display_mode: Option<i64>,
    pub(crate) phase_id: Option<u64>,
    pub(crate) phase_filter_id: Option<u64>,
    pub(crate) parts_visibility: Option<i64>,
    pub(crate) hidden_element_ids: Vec<u64>,
    pub(crate) excluded_category_ids: Vec<i64>,
    pub(crate) use_true_north: Option<bool>,
    pub(crate) sheet: Option<SheetMeta>,
}

/// Parsed `Viewer`, `Viewer3d`, `Section`, `InteriorElev`, or `InteriorElevArrow`.
#[derive(Debug, Clone)]
pub(crate) struct ViewerRecord {
    pub(crate) parent_view_id: Option<u64>,
    pub(crate) model_clip_box_id: Option<u64>,
    pub(crate) bounded_space: Option<BoundedSpace>,
    pub(crate) crop_on: bool,
    pub(crate) annotation_crop_active: bool,
    pub(crate) annotation_crop: Option<AnnotationCrop>,
    pub(crate) reflected: Option<bool>,
    pub(crate) target_pos_ft: Option<[f64; 3]>,
    pub(crate) proj_method: Option<i64>,
    pub(crate) proj_dist_ft: Option<f64>,
}

/// Parsed `Viewport`.
#[derive(Debug, Clone)]
pub(crate) struct ViewportRecord {
    pub(crate) id: u64,
    pub(crate) sheet_id: Option<u64>,
    pub(crate) view_id: Option<u64>,
    pub(crate) attr_id: Option<u64>,
    pub(crate) detail_number: Option<String>,
    pub(crate) offset_ft: Option<[f64; 3]>,
    pub(crate) scale: Option<f64>,
    pub(crate) orientation: Option<i64>,
}

/// Parsed `ViewportAttributes`.
#[derive(Debug, Clone)]
pub(crate) struct ViewportStyle {
    pub(crate) show_label: Option<i64>,
    pub(crate) show_extension_line: Option<bool>,
}

/// Parsed `ProjectRevision`.
#[derive(Debug, Clone)]
pub(crate) struct RevisionRecord {
    pub(crate) number: Option<String>,
}

/// Parsed `DBViewSchedule`.
#[derive(Debug, Clone)]
pub(crate) struct ScheduleRecord {
    pub(crate) name: String,
    pub(crate) category_id: Option<i64>,
    pub(crate) itemized: Option<bool>,
    pub(crate) flags: u8,
    pub(crate) fields: Vec<ScheduleField>,
    pub(crate) filters: Vec<ScheduleFilter>,
    pub(crate) sorts: Vec<ScheduleSort>,
    pub(crate) rows: Vec<Vec<ScheduleCell>>,
    pub(crate) rows_truncated: bool,
}

impl ScheduleRecord {
    pub(crate) const FLAG_KEY_SCHEDULE: u8 = 1 << 0;
    pub(crate) const FLAG_MATERIAL_TAKEOFF: u8 = 1 << 1;
    pub(crate) const FLAG_INCLUDES_LINKED_FILES: u8 = 1 << 2;
    pub(crate) const FLAG_FILTER_BY_SHEET: u8 = 1 << 3;

    pub(crate) const fn is_key_schedule(&self) -> bool {
        self.flags & Self::FLAG_KEY_SCHEDULE != 0
    }
    pub(crate) const fn is_material_takeoff(&self) -> bool {
        self.flags & Self::FLAG_MATERIAL_TAKEOFF != 0
    }
    pub(crate) const fn includes_linked_files(&self) -> bool {
        self.flags & Self::FLAG_INCLUDES_LINKED_FILES != 0
    }
    pub(crate) const fn filter_by_sheet(&self) -> bool {
        self.flags & Self::FLAG_FILTER_BY_SHEET != 0
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ScheduleField {
    pub(crate) id: i64,
    pub(crate) heading: String,
    pub(crate) param_id: Option<i64>,
    pub(crate) hidden: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ScheduleFilter {
    pub(crate) field_id: i64,
    pub(crate) filter_type: i64,
    pub(crate) value_summary: String,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ScheduleSort {
    pub(crate) field_id: i64,
    pub(crate) descending: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum ScheduleCell {
    Text(String),
    Editable,
    Blank,
    Computed(String),
    Other(i64),
}

/// Geometry of a grid line (in model feet).
#[derive(Debug, Clone)]
pub(crate) enum GridGeometry {
    Line {
        start_ft: [f64; 2],
        end_ft: [f64; 2],
        reach_z_ft: [f64; 2],
    },
    Arc {
        center_ft: [f64; 2],
        radius_ft: f64,
        start_ft: [f64; 2],
        middle_ft: [f64; 2],
        end_ft: [f64; 2],
        anticlockwise: bool,
        reach_z_ft: [f64; 2],
    },
}

/// Parsed `Grid`.
#[derive(Debug, Clone)]
pub(crate) struct GridRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) name: String,
    pub(crate) geometry: Option<GridGeometry>,
}

/// Curve geometry extracted in feet from `GLine`, `GArc`, `GEllipse`, or spline.
#[derive(Debug, Clone)]
pub(crate) enum RawCurve3d {
    Line {
        start_ft: [f64; 3],
        end_ft: [f64; 3],
    },
    Arc {
        center_ft: [f64; 3],
        x_vec: [f64; 3],
        y_vec: [f64; 3],
        radius_ft: f64,
        param_range: [f64; 2],
    },
    Ellipse,
    Polyline {
        points_ft: Vec<[f64; 3]>,
    },
}

/// Kind of `CurveElem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CurveElemKind {
    DetailLine,
    ModelLine,
    AreaBoundary,
    RoomSeparation,
    SpaceSeparation,
    HostSketch,
}

/// Parsed `CurveElem`.
#[derive(Debug, Clone)]
pub(crate) struct CurveLineRecord {
    pub(crate) kind: CurveElemKind,
    pub(crate) owner_view_id: Option<u64>,
    pub(crate) curve: Option<RawCurve3d>,
}

/// Dimension variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DimKind {
    Linear,
    Angular,
    Radial,
    ArcLength,
    SpotElevation,
    SpotCoordinate,
    SpotSlope,
}

impl DimKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Angular => "angular",
            Self::Radial => "radial",
            Self::ArcLength => "arc_length",
            Self::SpotElevation => "spot_elevation",
            Self::SpotCoordinate => "spot_coordinate",
            Self::SpotSlope => "spot_slope",
        }
    }
}

/// One segment of a multi-segment or single-segment dimension.
#[derive(Debug, Clone, Default)]
pub(crate) struct DimSegment {
    pub(crate) value: Option<f64>,
    pub(crate) prefix: Option<String>,
    pub(crate) suffix: Option<String>,
    pub(crate) above: Option<String>,
    pub(crate) below: Option<String>,
    pub(crate) value_override: Option<String>,
}

/// Parsed dimension (`LinearDimString`, `AngularDim`, `RadialDim`, `ArcLengthDim`, `SpotElevation`).
#[derive(Debug, Clone)]
pub(crate) struct DimensionRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) class_name: String,
    pub(crate) kind: DimKind,
    pub(crate) owner_view_id: Option<u64>,
    pub(crate) style_id: Option<u64>,
    pub(crate) origin_ft: Option<[f64; 3]>,
    pub(crate) segments: Vec<DimSegment>,
    pub(crate) ref_elem_ids: Vec<u64>,
    pub(crate) display_elevation: Option<f64>,
}

/// Parsed tag (`IndependentTag`, `RoomTag`, `KeynoteTag`, `BeamSystemTag`, `ElectricalCircuitTag`, `TagNote`).
#[derive(Debug, Clone)]
pub(crate) struct TagRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) class_name: String,
    pub(crate) owner_view_id: Option<u64>,
    pub(crate) symbol_id: Option<u64>,
    pub(crate) tagged_elem_ids: Vec<u64>,
    pub(crate) head_pos_ft: Option<[f64; 3]>,
    pub(crate) rotation_rad: Option<f64>,
    pub(crate) text: Option<String>,
    pub(crate) has_leader: bool,
}

/// One leader curve attached to a text note.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LeaderRecord {}

/// Parsed `TextNote`.
#[derive(Debug, Clone)]
pub(crate) struct TextNoteRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) owner_view_id: Option<u64>,
    pub(crate) attr_id: Option<u64>,
    pub(crate) text: Option<String>,
    pub(crate) font_name: Option<String>,
    pub(crate) rtf_font_size_pt: Option<f64>,
    pub(crate) origin_ft: Option<[f64; 3]>,
    pub(crate) base_vec: Option<[f64; 3]>,
    pub(crate) height_ft: Option<f64>,
    pub(crate) width_ft: Option<f64>,
    pub(crate) line_width_ft: Option<f64>,
    pub(crate) no_wrapping: bool,
    pub(crate) leaders: Vec<LeaderRecord>,
}

/// Parsed `TextNoteAttributes` or `TagNoteAttributes`.
#[derive(Debug, Clone)]
pub(crate) struct TextStyleRecord {
    pub(crate) font_id: Option<u64>,
}

/// Parsed `Text3dElem` (model text).
#[derive(Debug, Clone)]
pub(crate) struct ModelTextRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) attr_id: Option<u64>,
    pub(crate) host_id: Option<u64>,
    pub(crate) extrusion_height_ft: Option<f64>,
    pub(crate) text: Option<String>,
    pub(crate) font_name: Option<String>,
    pub(crate) height_ft: Option<f64>,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) origin_ft: Option<[f64; 3]>,
}

/// Parsed `Text3dAttrSymbol`.
#[derive(Debug, Clone)]
pub(crate) struct ModelTextStyle {
    pub(crate) font_id: Option<u64>,
}

/// Parsed `FontElem`.
#[derive(Debug, Clone)]
pub(crate) struct FontRecord {
    pub(crate) name: Option<String>,
    pub(crate) size_ft: Option<f64>,
}

/// Parsed `ImportInstance`.
#[derive(Debug, Clone)]
pub(crate) struct ImportRecord {
    pub(crate) id: u64,
    pub(crate) doc: DocKey,
    pub(crate) symbol_id: Option<u64>,
    pub(crate) path: Option<String>,
    pub(crate) file_name: Option<String>,
}

/// Parsed `ImportSymbol` or `MasterImportSymbol`.
#[derive(Debug, Clone)]
pub(crate) struct ImportSymbolRecord {
    pub(crate) name: Option<String>,
    pub(crate) master_symbol_id: Option<u64>,
    pub(crate) path: Option<String>,
    pub(crate) file_name: Option<String>,
}

/// Parsed `ImageSymbol` (raster image or PDF page).
#[derive(Debug, Clone)]
pub(crate) struct ImageSymbolRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) page_number: Option<i64>,
    pub(crate) image_holder_id: Option<u64>,
    pub(crate) path: Option<String>,
    pub(crate) embedded_bytes: Option<Vec<u8>>,
}

/// Parsed `ImageHolder` carrying embedded `ARasterImage` payload bytes.
#[derive(Debug, Clone)]
pub(crate) struct ImageHolderRecord {
    pub(crate) embedded_bytes: Option<Vec<u8>>,
}

/// Parsed `PointCloudType`.
#[derive(Debug, Clone)]
pub(crate) struct PointCloudTypeRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) path: Option<String>,
}

/// Parsed `DecalType`.
#[derive(Debug, Clone)]
pub(crate) struct DecalTypeRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) path: Option<String>,
}
