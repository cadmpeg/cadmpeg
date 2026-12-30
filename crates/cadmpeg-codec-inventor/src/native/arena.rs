// SPDX-License-Identifier: Apache-2.0
//! Single home for Inventor native arena names.

pub(crate) const BODY_NATIVE_KEYS: &str = "body_native_keys";
pub(crate) const STORAGE_BANDS: &str = "storage_bands";
pub(crate) const DATABASES: &str = "databases";
pub(crate) const DATABASE_ISSUES: &str = "database_issues";
pub(crate) const SEGMENT_REGISTRY: &str = "segment_registry";
pub(crate) const REVISIONS: &str = "revisions";
pub(crate) const SEGMENT_PAIRS: &str = "segment_pairs";
pub(crate) const SEGMENT_META: &str = "segment_meta";
pub(crate) const META_SECTIONS: &str = "meta_sections";
pub(crate) const META_TYPES: &str = "meta_types";
pub(crate) const SEGMENT_META_ISSUES: &str = "segment_meta_issues";
pub(crate) const SEGMENT_BULK: &str = "segment_bulk";
pub(crate) const RSE_RECORDS: &str = "rse_records";
pub(crate) const SEGMENT_BULK_ISSUES: &str = "segment_bulk_issues";
pub(crate) const UNPAIRED_SEGMENTS: &str = "unpaired_segments";
pub(crate) const STRUCTURAL_ISSUES: &str = "structural_issues";
pub(crate) const PROPERTY_SETS: &str = "property_sets";
pub(crate) const PROPERTY_SECTIONS: &str = "property_sections";
pub(crate) const PROPERTIES: &str = "properties";
pub(crate) const PROPERTY_SET_ISSUES: &str = "property_set_issues";
pub(crate) const PROTEIN_ASSETS: &str = "protein_assets";
pub(crate) const PROTEIN_REJECTIONS: &str = "protein_rejections";
pub(crate) const ASSEMBLY_OCCURRENCES: &str = "assembly_occurrences";
pub(crate) const ASSEMBLY_PLACEMENTS: &str = "assembly_placements";
pub(crate) const DESIGN_VIEW_REPRESENTATIONS: &str = "design_view_representations";
pub(crate) const DESIGN_VIEW_VISIBILITY: &str = "design_view_visibility";
pub(crate) const ASSEMBLY_GROUNDINGS: &str = "assembly_groundings";
pub(crate) const ASSEMBLY_RECORD_ISSUES: &str = "assembly_record_issues";
pub(crate) const PM_APP_DEFAULT_STYLES: &str = "pm_app_default_styles";
pub(crate) const PM_APP_RENDERING_STYLES: &str = "pm_app_rendering_styles";
pub(crate) const PM_GRAPHICS_FACES: &str = "pm_graphics_faces";
pub(crate) const PM_GRAPHICS_STYLE_COLLECTIONS: &str = "pm_graphics_style_collections";
pub(crate) const PM_GRAPHICS_PRIMARY_COLOR_STYLES: &str = "pm_graphics_primary_color_styles";
pub(crate) const FACE_NATIVE_KEYS: &str = "face_native_keys";
pub(crate) const PRESENTATION_RECORD_ISSUES: &str = "presentation_record_issues";
pub(crate) const PM_DC_PARAMETERS: &str = "pm_dc_parameters";
pub(crate) const PM_DC_EXPRESSIONS: &str = "pm_dc_expressions";
pub(crate) const PM_DC_UNITS: &str = "pm_dc_units";
pub(crate) const PM_DC_PARAMETER_TABLES: &str = "pm_dc_parameter_tables";
pub(crate) const PM_DC_MODEL_ROOTS: &str = "pm_dc_model_roots";
pub(crate) const DESIGN_RECORD_ISSUES: &str = "design_record_issues";
pub(crate) const PM_DC_SKETCHES: &str = "pm_dc_sketches";
pub(crate) const PM_DC_SKETCH_ENTITIES: &str = "pm_dc_sketch_entities";
pub(crate) const PM_DC_SKETCH_CONSTRAINTS: &str = "pm_dc_sketch_constraints";
pub(crate) const PM_DC_TRANSFORMS: &str = "pm_dc_transforms";
pub(crate) const PM_DC_DIRECTIONS: &str = "pm_dc_directions";
pub(crate) const SKETCH_RECORD_ISSUES: &str = "sketch_record_issues";
pub(crate) const PM_DC_FEATURES: &str = "pm_dc_features";
pub(crate) const PM_DC_PATTERN_FEATURES: &str = "pm_dc_pattern_features";
pub(crate) const PM_DC_FEATURE_TERMINATORS: &str = "pm_dc_feature_terminators";
pub(crate) const PM_DC_FEATURE_PROPERTIES: &str = "pm_dc_feature_properties";
pub(crate) const PM_DC_FEATURE_DIMENSIONS: &str = "pm_dc_feature_dimensions";
pub(crate) const PM_DC_FEATURE_LABELS: &str = "pm_dc_feature_labels";
pub(crate) const PM_DC_ENTITY_STYLE_LINKS: &str = "pm_dc_entity_style_links";
pub(crate) const PM_DC_KERNEL_ENTITY_LINKS: &str = "pm_dc_kernel_entity_links";
pub(crate) const PM_DC_WORK_PLANES: &str = "pm_dc_work_planes";
pub(crate) const FEATURE_RECORD_ISSUES: &str = "feature_record_issues";
pub(crate) const UNKNOWNS: &str = "unknowns";
pub(crate) const ACTIVE_CARRIER: &str = "active_carrier";
pub(crate) const EDGE_CONTINUITIES: &str = "edge_continuities";
pub(crate) const EDGE_OWNERSHIPS: &str = "edge_ownerships";
pub(crate) const EMBEDDED_REFERENCES: &str = "embedded_references";
pub(crate) const EXTERNAL_REFERENCES: &str = "external_references";
pub(crate) const FACE_SIDEDNESS: &str = "face_sidedness";
pub(crate) const MESH_SURFACE_SENTINELS: &str = "mesh_surface_sentinels";
pub(crate) const PROTEIN: &str = "protein";
pub(crate) const PROTEIN_ENTRIES: &str = "protein_entries";
pub(crate) const TOLERANT_COEDGE_PARAMETERS: &str = "tolerant_coedge_parameters";
pub(crate) const TOLERANT_EDGE_TAILS: &str = "tolerant_edge_tails";
pub(crate) const TOLERANT_VERTEX_TAILS: &str = "tolerant_vertex_tails";
pub(crate) const TRANSFORM_HINTS: &str = "transform_hints";
pub(crate) const UFRX: &str = "ufrx";
pub(crate) const UFRX_MODEL_STATES: &str = "ufrx_model_states";
pub(crate) const UFRX_OCCURRENCES: &str = "ufrx_occurrences";
pub(crate) const VERTEX_OWNERSHIPS: &str = "vertex_ownerships";
pub(crate) const WIRE_TOPOLOGIES: &str = "wire_topologies";
// Present when an AmRx segment carries a readable component-instance record.
pub(crate) const COMPONENT_INSTANCES: &str = "component_instances";
// Optional: written when a parsed RSeDb extension holds database references;
// databases arena does not store the extension reference count.
pub(crate) const DATABASE_REFERENCES: &str = "database_references";
// Present when a readable PmDc segment holds a block definition record.
pub(crate) const PM_DC_SKETCH_BLOCK_DEFINITIONS: &str = "pm_dc_sketch_block_definitions";
// Present when a PmDc/AmDc segment (v15..=31) holds a spatial sketch record.
pub(crate) const PM_DC_SPATIAL_SKETCHES: &str = "pm_dc_spatial_sketches";
// Present when a spatial sketch lists a readable ARC_TYPE member in its segment.
pub(crate) const PM_DC_SPATIAL_SKETCH_ARCS: &str = "pm_dc_spatial_sketch_arcs";
// Present when a spatial sketch lists a readable spatial constraint member in its segment.
pub(crate) const PM_DC_SPATIAL_SKETCH_CONSTRAINTS: &str = "pm_dc_spatial_sketch_constraints";
// Present when a spatial sketch lists a readable SPLINE_TYPE member in its segment.
pub(crate) const PM_DC_SPATIAL_SKETCH_SPLINES: &str = "pm_dc_spatial_sketch_splines";
// Present when a spatial sketch lists a readable ROUTE_TYPE member in its segment.
pub(crate) const PM_DC_SPATIAL_SKETCH_ROUTES: &str = "pm_dc_spatial_sketch_routes";
// Present when a spatial sketch lists a readable ELLIPSE_ARC_TYPE member in its segment.
pub(crate) const PM_DC_SPATIAL_SKETCH_ELLIPSE_ARCS: &str = "pm_dc_spatial_sketch_ellipse_arcs";
// Present when a spatial sketch lists a readable COPIED_CURVE_TYPE member in its segment.
pub(crate) const PM_DC_SPATIAL_SKETCH_COPIED_CURVES: &str = "pm_dc_spatial_sketch_copied_curves";
// Present when a readable PmDc segment with supported thread version holds a thread definition record (failures also emit feature_record_issues).
pub(crate) const PM_DC_THREAD_DEFINITIONS: &str = "pm_dc_thread_definitions";
// Optional: written only at Design depth when the active carrier's history chain decodes.
pub(crate) const FEATURE_HISTORY_STATES: &str = "feature_history_states";
// Present when a readable PmDc segment holds a sheet-metal style of supported prefix version.
pub(crate) const PM_DC_SHEET_METAL_STYLES: &str = "pm_dc_sheet_metal_styles";
// Present when a readable PmDc segment holds a flange or contour-flange record.
pub(crate) const PM_DC_SHEET_METAL_FLANGES: &str = "pm_dc_sheet_metal_flanges";
// Optional: written only for FACE_TYPE records referenced as participants of a mirror feature.
pub(crate) const PM_DC_SHEET_METAL_FACES: &str = "pm_dc_sheet_metal_faces";
// Present when a PmApp segment (supported version) holds an unfold-rule record.
pub(crate) const PM_APP_SHEET_METAL_UNFOLD_RULES: &str = "pm_app_sheet_metal_unfold_rules";
// Optional: unfold::parse_selection returns Ok(None) for non-matching SELECTION_TYPE records.
pub(crate) const PM_APP_SHEET_METAL_UNFOLD_SELECTIONS: &str =
    "pm_app_sheet_metal_unfold_selections";
// Optional: written only when a rectangular pattern references operand records.
pub(crate) const PM_DC_PATTERN_OPERANDS: &str = "pm_dc_pattern_operands";
// Optional: written at Geometry depth when a wrapper property joins an external kernel link.
pub(crate) const BODY_WRAPPER_LINKS: &str = "body_wrapper_links";
// Optional: written when a composite result-set member joins an external kernel link.
pub(crate) const COMPOSITE_MEMBER_LINKS: &str = "composite_member_links";
// Optional: written at Design depth when evaluations or current states name history states.
pub(crate) const HISTORY_STATES: &str = "history_states";
// Present when an AmDc segment holds a readable constraint node record and Epoch::of(save_major) is Some.
pub(crate) const AM_DC_CONSTRAINTS: &str = "am_dc_constraints";
// Present when a readable AmDc segment holds a feature-item record.
pub(crate) const AM_DC_FEATURE_ITEMS: &str = "am_dc_feature_items";
// Present when a readable AmDc segment holds a work-axis record.
pub(crate) const AM_DC_WORK_AXES: &str = "am_dc_work_axes";
// Present when a readable AmDc segment holds a work-plane record.
pub(crate) const AM_DC_WORK_PLANES: &str = "am_dc_work_planes";
// Present when a readable AmDc segment holds a work-point record.
pub(crate) const AM_DC_WORK_POINTS: &str = "am_dc_work_points";
// Optional: written when drawing segments contain recognized drawing records.
pub(crate) const DRAWING_RECORDS: &str = "drawing_records";
// Optional: written when drawing metadata section 9 contains references.
pub(crate) const DRAWING_METADATA_REFERENCES: &str = "drawing_metadata_references";
// Checked in drawing::validate_native when a parsed non-Application drawing segment exists.
pub(crate) const DRAWING_REFERENCE_TABLES: &str = "drawing_reference_tables";
// Optional: written only when a drawing record or metadata table is refused.
pub(crate) const DRAWING_RECORD_ISSUES: &str = "drawing_record_issues";
