// SPDX-License-Identifier: Apache-2.0
//! Inventor-native validation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

mod records;
mod sheet_metal;

use records::{check_records, StoredTypes};

use cadmpeg_asm::brep::records::{BodyNativeKey, FaceNativeKey};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::{
    report::{
        check::{Check, Finding},
        Severity,
    },
    CadIr, NativeUnknownRecord,
};

use crate::design::{PmDcExpression, PmDcExpressionKind, PmDcParameter, PmDcUnit, PmDcUnitKind};
use crate::feature::{
    PmDcEntityStyleLink, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureTerminator, PmDcKernelEntityLink, PmDcPatternFeature, PmDcWorkPlane,
};
use crate::label::PmDcFeatureLabel;
use crate::sketch::{
    PmDcDirection, PmDcSketch, PmDcSketchConstraint, PmDcSketchConstraintKind, PmDcSketchEntity,
    PmDcSketchEntityKind, PmDcTransform, PointTail,
};

use crate::native::protein::{ProteinAssetRecord, ProteinRecord, ProteinRejectionRecord};
use crate::native::ufrx::{ExternalReferenceRecord, FamilyMembers, UfrxRecord};
use crate::native::{
    ActiveCarrierRecord, AssemblyOccurrenceRecord, AssemblyPlacementRecord, DatabaseIssueRecord,
    DatabaseRecord, MetaSectionRecord, MetaTypeRecord, PmAppDefaultStyleRecord,
    PmAppRenderingStyleRecord, PmGraphicsFaceRecord, PmGraphicsPrimaryColorStyleRecord,
    PmGraphicsStyleCollectionRecord, PropertyRecord, PropertySectionRecord, PropertySetIssueRecord,
    PropertySetRecord, RevisionRecord, RseRecordRecord, SegmentBulkIssueRecord, SegmentBulkRecord,
    SegmentMetaIssueRecord, SegmentMetaRecord, SegmentPairRecord, SegmentRegistryRecord,
    StorageBandRecord, StructuralIssueRecord, UnpairedSegmentRecord,
};
use crate::pmdc::PmDcReference;
use crate::record_identity::RecordIdentity;
use crate::record_issue::RecordIssue;

macro_rules! native_arenas {
    (
        required: [$( $rc:ident : $rf:ident : $rn:literal => $rt:ty ),* $(,)?],
        required_ext: [$( $rec:ident : $ren:literal ),* $(,)?],
        optional: [$( $oc:ident : $of:ident : $on:literal => $ot:ty ),* $(,)?],
        optional_ext: [$( $oec:ident : $oen:literal ),* $(,)?],
    ) => {
        pub(crate) mod arena {
            $( pub(crate) const $rc: &str = $rn; )*
            $( pub(crate) const $rec: &str = $ren; )*
            $( pub(crate) const $oc: &str = $on; )*
            $( pub(crate) const $oec: &str = $oen; )*
        }

        const ARENAS: &[&str] = &[
            $( arena::$rc, )*
            $( arena::$rec, )*
        ];

        const OPTIONAL_ARENAS: &[&str] = &[
            $( arena::$oc, )*
            $( arena::$oec, )*
        ];

        struct NativeData {
            $( $rf: Vec<$rt>, )*
            $( $of: Vec<$ot>, )*
            protein: ProteinRecord,
            ufrx: UfrxRecord,
            active_carrier: ActiveCarrierRecord,
        }

        impl NativeData {
            fn load(
                ctx: &DecodeContext<'_>,
                namespace: &cadmpeg_ir::native::NativeNamespace,
            ) -> Result<Self, cadmpeg_ir::native::NativeConvertError> {
                Ok(Self {
                    $( $rf: namespace.arena_as_for_decode(ctx, arena::$rc)?, )*
                    $( $of: namespace.arena_as_for_decode(ctx, arena::$oc)?, )*
                    protein: ProteinRecord::read(ctx, namespace)?,
                    ufrx: UfrxRecord::read(ctx, namespace)?,
                    active_carrier: ActiveCarrierRecord::read(namespace)?,
                })
            }

            #[cfg(test)]
            pub(crate) fn empty() -> Self {
                Self {
                    $( $rf: Vec::new(), )*
                    $( $of: Vec::new(), )*
                    protein: ProteinRecord::Absent { id: String::new() },
                    ufrx: UfrxRecord::Absent { id: String::new() },
                    active_carrier: ActiveCarrierRecord::NotApplicable { id: String::new() },
                }
            }
        }
    };
}

native_arenas! {
    required: [
        BODY_NATIVE_KEYS: body_native_keys: "body_native_keys" => BodyNativeKey,
        STORAGE_BANDS: storage_bands: "storage_bands" => StorageBandRecord,
        DATABASES: databases: "databases" => DatabaseRecord,
        DATABASE_ISSUES: database_issues: "database_issues" => DatabaseIssueRecord,
        SEGMENT_REGISTRY: registry: "segment_registry" => SegmentRegistryRecord,
        REVISIONS: revisions: "revisions" => RevisionRecord,
        SEGMENT_PAIRS: pairs: "segment_pairs" => SegmentPairRecord,
        SEGMENT_META: metadata: "segment_meta" => SegmentMetaRecord,
        META_SECTIONS: meta_sections: "meta_sections" => MetaSectionRecord,
        META_TYPES: meta_types: "meta_types" => MetaTypeRecord,
        SEGMENT_META_ISSUES: metadata_issues: "segment_meta_issues" => SegmentMetaIssueRecord,
        SEGMENT_BULK: bulk: "segment_bulk" => SegmentBulkRecord,
        RSE_RECORDS: records: "rse_records" => RseRecordRecord,
        SEGMENT_BULK_ISSUES: bulk_issues: "segment_bulk_issues" => SegmentBulkIssueRecord,
        UNPAIRED_SEGMENTS: unpaired: "unpaired_segments" => UnpairedSegmentRecord,
        STRUCTURAL_ISSUES: structural_issues: "structural_issues" => StructuralIssueRecord,
        PROPERTY_SETS: property_sets: "property_sets" => PropertySetRecord,
        PROPERTY_SECTIONS: property_sections: "property_sections" => PropertySectionRecord,
        PROPERTIES: properties: "properties" => PropertyRecord,
        PROPERTY_SET_ISSUES: property_issues: "property_set_issues" => PropertySetIssueRecord,
        PROTEIN_ASSETS: protein_assets: "protein_assets" => ProteinAssetRecord,
        PROTEIN_REJECTIONS: protein_rejections: "protein_rejections" => ProteinRejectionRecord,
        ASSEMBLY_OCCURRENCES: assembly_occurrences: "assembly_occurrences" => AssemblyOccurrenceRecord,
        ASSEMBLY_PLACEMENTS: assembly_placements: "assembly_placements" => AssemblyPlacementRecord,
        DESIGN_VIEW_REPRESENTATIONS: design_view_representations: "design_view_representations" => crate::native::DesignViewRepresentationRecord,
        DESIGN_VIEW_VISIBILITY: design_view_visibility: "design_view_visibility" => crate::native::DesignViewVisibilityOffRecord,
        ASSEMBLY_GROUNDINGS: assembly_groundings: "assembly_groundings" => crate::native::AssemblyGroundingRecord,
        ASSEMBLY_RECORD_ISSUES: assembly_record_issues: "assembly_record_issues" => RecordIssue,
        PM_APP_DEFAULT_STYLES: pm_app_default_styles: "pm_app_default_styles" => PmAppDefaultStyleRecord,
        PM_APP_RENDERING_STYLES: pm_app_rendering_styles: "pm_app_rendering_styles" => PmAppRenderingStyleRecord,
        PM_GRAPHICS_FACES: pm_graphics_faces: "pm_graphics_faces" => PmGraphicsFaceRecord,
        PM_GRAPHICS_STYLE_COLLECTIONS: pm_graphics_style_collections: "pm_graphics_style_collections" => PmGraphicsStyleCollectionRecord,
        PM_GRAPHICS_PRIMARY_COLOR_STYLES: pm_graphics_primary_color_styles: "pm_graphics_primary_color_styles" => PmGraphicsPrimaryColorStyleRecord,
        FACE_NATIVE_KEYS: face_native_keys: "face_native_keys" => FaceNativeKey,
        PRESENTATION_RECORD_ISSUES: presentation_record_issues: "presentation_record_issues" => RecordIssue,
        PM_DC_PARAMETERS: pm_dc_parameters: "pm_dc_parameters" => PmDcParameter,
        PM_DC_EXPRESSIONS: pm_dc_expressions: "pm_dc_expressions" => PmDcExpression,
        PM_DC_UNITS: pm_dc_units: "pm_dc_units" => PmDcUnit,
        PM_DC_PARAMETER_TABLES: pm_dc_parameter_tables: "pm_dc_parameter_tables" => crate::design::scope::PmDcParameterTable,
        PM_DC_MODEL_ROOTS: pm_dc_model_roots: "pm_dc_model_roots" => crate::design::scope::PmDcModelRoot,
        DESIGN_RECORD_ISSUES: design_record_issues: "design_record_issues" => RecordIssue,
        PM_DC_SKETCHES: pm_dc_sketches: "pm_dc_sketches" => PmDcSketch,
        PM_DC_SKETCH_ENTITIES: pm_dc_sketch_entities: "pm_dc_sketch_entities" => PmDcSketchEntity,
        PM_DC_SKETCH_CONSTRAINTS: pm_dc_sketch_constraints: "pm_dc_sketch_constraints" => PmDcSketchConstraint,
        PM_DC_TRANSFORMS: pm_dc_transforms: "pm_dc_transforms" => PmDcTransform,
        PM_DC_DIRECTIONS: pm_dc_directions: "pm_dc_directions" => PmDcDirection,
        SKETCH_RECORD_ISSUES: sketch_record_issues: "sketch_record_issues" => RecordIssue,
        PM_DC_FEATURES: pm_dc_features: "pm_dc_features" => PmDcFeature,
        PM_DC_PATTERN_FEATURES: pm_dc_pattern_features: "pm_dc_pattern_features" => PmDcPatternFeature,
        PM_DC_FEATURE_TERMINATORS: pm_dc_feature_terminators: "pm_dc_feature_terminators" => PmDcFeatureTerminator,
        PM_DC_FEATURE_PROPERTIES: pm_dc_feature_properties: "pm_dc_feature_properties" => PmDcFeatureProperty,
        PM_DC_FEATURE_DIMENSIONS: pm_dc_feature_dimensions: "pm_dc_feature_dimensions" => crate::feature::revolve::Dimension,
        PM_DC_FEATURE_LABELS: pm_dc_feature_labels: "pm_dc_feature_labels" => PmDcFeatureLabel,
        PM_DC_ENTITY_STYLE_LINKS: pm_dc_entity_style_links: "pm_dc_entity_style_links" => PmDcEntityStyleLink,
        PM_DC_KERNEL_ENTITY_LINKS: pm_dc_kernel_entity_links: "pm_dc_kernel_entity_links" => PmDcKernelEntityLink,
        PM_DC_WORK_PLANES: pm_dc_work_planes: "pm_dc_work_planes" => PmDcWorkPlane,
        FEATURE_RECORD_ISSUES: feature_record_issues: "feature_record_issues" => RecordIssue,
        UNKNOWNS: unknowns: "unknowns" => NativeUnknownRecord,
    ],
    required_ext: [
        ACTIVE_CARRIER: "active_carrier",
        EDGE_CONTINUITIES: "edge_continuities",
        EDGE_OWNERSHIPS: "edge_ownerships",
        EMBEDDED_REFERENCES: "embedded_references",
        EXTERNAL_REFERENCES: "external_references",
        FACE_SIDEDNESS: "face_sidedness",
        MESH_SURFACE_SENTINELS: "mesh_surface_sentinels",
        PROTEIN: "protein",
        PROTEIN_ENTRIES: "protein_entries",
        TOLERANT_COEDGE_PARAMETERS: "tolerant_coedge_parameters",
        TOLERANT_EDGE_TAILS: "tolerant_edge_tails",
        TOLERANT_VERTEX_TAILS: "tolerant_vertex_tails",
        TRANSFORM_HINTS: "transform_hints",
        UFRX: "ufrx",
        UFRX_MODEL_STATES: "ufrx_model_states",
        UFRX_OCCURRENCES: "ufrx_occurrences",
        VERTEX_OWNERSHIPS: "vertex_ownerships",
        WIRE_TOPOLOGIES: "wire_topologies",
    ],
    optional: [
        // Present when an AmRx segment carries a readable component-instance record.
        COMPONENT_INSTANCES: component_instances: "component_instances" => crate::native::ComponentInstanceRecord,
        // Optional: written when a parsed RSeDb extension holds database references;
        // databases arena does not store the extension reference count.
        DATABASE_REFERENCES: database_references: "database_references" => crate::native::DatabaseReferenceRecord,
        // Present when a readable PmDc segment holds a block definition record.
        PM_DC_SKETCH_BLOCK_DEFINITIONS: pm_dc_sketch_block_definitions: "pm_dc_sketch_block_definitions" => crate::sketch::block::PmDcBlockDefinition,
        // Present when a PmDc/AmDc segment (v15..=31) holds a spatial sketch record.
        PM_DC_SPATIAL_SKETCHES: pm_dc_spatial_sketches: "pm_dc_spatial_sketches" => crate::sketch::spatial::Record,
        // Present when a spatial sketch lists a readable ARC_TYPE member in its segment.
        PM_DC_SPATIAL_SKETCH_ARCS: pm_dc_spatial_sketch_arcs: "pm_dc_spatial_sketch_arcs" => crate::sketch::spatial::LocatedArc,
        // Present when a spatial sketch lists a readable spatial constraint member in its segment.
        PM_DC_SPATIAL_SKETCH_CONSTRAINTS: pm_dc_spatial_sketch_constraints: "pm_dc_spatial_sketch_constraints" => crate::sketch::spatial::LocatedConstraint,
        // Present when a spatial sketch lists a readable SPLINE_TYPE member in its segment.
        PM_DC_SPATIAL_SKETCH_SPLINES: pm_dc_spatial_sketch_splines: "pm_dc_spatial_sketch_splines" => crate::sketch::spatial::LocatedSpline,
        // Present when a spatial sketch lists a readable ROUTE_TYPE member in its segment.
        PM_DC_SPATIAL_SKETCH_ROUTES: pm_dc_spatial_sketch_routes: "pm_dc_spatial_sketch_routes" => crate::sketch::spatial::LocatedRoute,
        // Present when a spatial sketch lists a readable ELLIPSE_ARC_TYPE member in its segment.
        PM_DC_SPATIAL_SKETCH_ELLIPSE_ARCS: pm_dc_spatial_sketch_ellipse_arcs: "pm_dc_spatial_sketch_ellipse_arcs" => crate::sketch::spatial::LocatedEllipseArc,
        // Present when a spatial sketch lists a readable COPIED_CURVE_TYPE member in its segment.
        PM_DC_SPATIAL_SKETCH_COPIED_CURVES: pm_dc_spatial_sketch_copied_curves: "pm_dc_spatial_sketch_copied_curves" => crate::sketch::spatial::LocatedCopiedCurve,
        // Present when a readable PmDc segment holds a thread definition record.
        PM_DC_THREAD_DEFINITIONS: pm_dc_thread_definitions: "pm_dc_thread_definitions" => crate::feature::thread::Definition,
        // Optional: written only at Design depth when the active carrier's history chain decodes.
        FEATURE_HISTORY_STATES: feature_history_states: "feature_history_states" => crate::feature::history_states::FeatureHistoryState,
        // Present when a readable PmDc segment holds a sheet-metal style of supported prefix version.
        PM_DC_SHEET_METAL_STYLES: pm_dc_sheet_metal_styles: "pm_dc_sheet_metal_styles" => crate::feature::sheet_metal::style::Style,
        // Present when a readable PmDc segment holds a flange or contour-flange record.
        PM_DC_SHEET_METAL_FLANGES: pm_dc_sheet_metal_flanges: "pm_dc_sheet_metal_flanges" => crate::feature::sheet_metal::flange::Flange,
        // Optional: written only for FACE_TYPE records referenced as participants of a mirror feature.
        PM_DC_SHEET_METAL_FACES: pm_dc_sheet_metal_faces: "pm_dc_sheet_metal_faces" => crate::feature::sheet_metal::flange::Flange,
        // Present when a PmApp segment (supported version) holds an unfold-rule record.
        PM_APP_SHEET_METAL_UNFOLD_RULES: pm_app_sheet_metal_unfold_rules: "pm_app_sheet_metal_unfold_rules" => crate::feature::sheet_metal::unfold::Rule,
        // Optional: unfold::parse_selection returns Ok(None) for non-matching SELECTION_TYPE records.
        PM_APP_SHEET_METAL_UNFOLD_SELECTIONS: pm_app_sheet_metal_unfold_selections: "pm_app_sheet_metal_unfold_selections" => crate::feature::sheet_metal::unfold::Selection,
        // Optional: written only when a rectangular pattern references operand records.
        PM_DC_PATTERN_OPERANDS: pm_dc_pattern_operands: "pm_dc_pattern_operands" => crate::feature::pattern::NativeOperand,
        // Optional: written at Geometry depth when a wrapper property joins an external kernel link.
        BODY_WRAPPER_LINKS: body_wrapper_links: "body_wrapper_links" => crate::feature::body_selection::WrapperLink,
        // Optional: written when a composite result-set member joins an external kernel link.
        COMPOSITE_MEMBER_LINKS: composite_member_links: "composite_member_links" => crate::feature::composite::MemberLink,
        // Optional: written at Design depth when evaluations or current states name history states.
        HISTORY_STATES: history_states: "history_states" => crate::design_v11::evaluations::HistoryState,
        // Present when an AmDc segment holds a readable constraint node record.
        AM_DC_CONSTRAINTS: am_dc_constraints: "am_dc_constraints" => crate::native::AssemblyConstraintRecord,
        // Present when a readable AmDc segment holds a feature-item record.
        AM_DC_FEATURE_ITEMS: am_dc_feature_items: "am_dc_feature_items" => crate::record_identity::Located<crate::assembly::features::FeatureItemPayload>,
        // Present when a readable AmDc segment holds a work-axis record.
        AM_DC_WORK_AXES: am_dc_work_axes: "am_dc_work_axes" => PmDcFeatureProperty,
        // Present when a readable AmDc segment holds a work-plane record.
        AM_DC_WORK_PLANES: am_dc_work_planes: "am_dc_work_planes" => PmDcWorkPlane,
        // Present when a readable AmDc segment holds a work-point record.
        AM_DC_WORK_POINTS: am_dc_work_points: "am_dc_work_points" => PmDcFeatureProperty,
    ],
    optional_ext: [
        // Optional: written when drawing segments contain recognized drawing records.
        DRAWING_RECORDS: "drawing_records",
        // Optional: written when drawing metadata section 9 contains references.
        DRAWING_METADATA_REFERENCES: "drawing_metadata_references",
        // Checked in drawing::validate_native when document_kind is drawing and segments exist.
        DRAWING_REFERENCE_TABLES: "drawing_reference_tables",
        // Optional: written only when a drawing record or metadata table is refused.
        DRAWING_RECORD_ISSUES: "drawing_record_issues",
    ],
}

pub(crate) fn validate_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
) -> Result<Vec<Finding>, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(Vec::new());
    };
    let actual_arenas = namespace
        .arenas()
        .keys()
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .collect::<HashSet<_>>();
    let expected_arenas = ARENAS.iter().copied().collect::<HashSet<_>>();
    let allowed_arenas = ARENAS
        .iter()
        .chain(OPTIONAL_ARENAS)
        .copied()
        .collect::<HashSet<_>>();
    if !expected_arenas.is_subset(&actual_arenas) || !actual_arenas.is_subset(&allowed_arenas) {
        let mut missing = expected_arenas
            .difference(&actual_arenas)
            .copied()
            .collect::<Vec<_>>();
        let mut unexpected = actual_arenas
            .difference(&allowed_arenas)
            .copied()
            .collect::<Vec<_>>();
        missing.sort_unstable_by(Ord::cmp);
        unexpected.sort_unstable_by(Ord::cmp);
        return Ok(vec![finding(
            Check::NativeLinks,
            format!(
                "Inventor native namespace has missing arenas {missing:?} and unexpected arenas {unexpected:?}"
            ),
            None,
        )]);
    }
    let data = match NativeData::load(ctx, namespace) {
        Ok(data) => data,
        Err(error) => {
            return Ok(vec![error.into_finding(
                cadmpeg_ir::rule_name!("inventor/validate.native-records"),
                "Inventor native arenas are invalid",
            )?]);
        }
    };

    let mut findings = Vec::new();
    validate_databases(&data, &mut findings);
    validate_segments(&data, &mut findings);
    findings.extend(crate::drawing::validate_native(
        ctx,
        namespace,
        &data.records,
        &data.metadata,
        &data.registry,
        &data.meta_sections,
        document_kind(ir) == Some("drawing"),
    )?);
    validate_active_carrier(&data, &mut findings);
    for detail in crate::feature::history_states::validate(
        &data.feature_history_states,
        &data.pm_dc_features,
        &data.active_carrier,
    ) {
        findings.push(finding(Check::NativeLinks, detail, None));
    }
    let stored = StoredTypes::new(&data.records);
    validate_design(&data, &stored, &mut findings);
    validate_sketches(&data, &stored, &mut findings);
    validate_features(&data, &stored, &mut findings);
    unique(
        &mut findings,
        data.unknowns.iter().map(|record| record.id.as_str()),
        "ASM unknown-record id",
    );
    validate_properties(&data, &mut findings)?;
    validate_protein(&data, &mut findings);
    unique(
        &mut findings,
        data.protein_assets.iter().map(|record| record.id.as_str()),
        "Protein asset id",
    );
    validate_protein_assets(&data, &mut findings);
    validate_protein_rejections(&data, &mut findings);
    validate_protein_record_coverage(&data, &mut findings);
    let ufrx_joined = validate_ufrx(ir, &data, &mut findings);
    validate_assembly(ctx, ir, &data, ufrx_joined, &mut findings)?;
    validate_presentation(ir, &data, &stored, &mut findings);
    validate_body_links(ir, &data, &mut findings);
    validate_history_and_am_dc(&data, &stored, &mut findings);
    validate_optional_presence(&data, &mut findings);
    for issue in &data.structural_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor {}: {}", issue.scope, issue.detail),
            Some(issue.id.clone()),
        ));
    }
    for issue in &data.property_issues {
        findings.push(Finding {
            severity: Severity::Warning,
            ..finding(
                Check::NativeLinks,
                format!("Inventor property set {:?}: {}", issue.path, issue.detail),
                Some(issue.id.clone()),
            )
        });
    }
    Ok(findings)
}

fn validate_body_links(ir: &CadIr, data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.body_native_keys.iter().map(BodyNativeKey::id),
        "ASM body-native-key id",
    );
    unique(
        findings,
        data.body_native_keys
            .iter()
            .filter_map(|record| Some((record.source_brep.as_deref(), record.asm_body_key?))),
        "ASM non-null body Design key",
    );
    let neutral_bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    for record in &data.body_native_keys {
        if !neutral_bodies.contains(&record.body) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor ASM body-native-key record does not resolve to a neutral body".into(),
                Some(record.id()),
            ));
        }
    }
    if data.body_wrapper_links.is_empty() && data.composite_member_links.is_empty() {
        return;
    }
    let property_ids = data
        .pm_dc_feature_properties
        .iter()
        .map(crate::record_identity::Located::id)
        .collect::<HashSet<_>>();
    let link_ids = data
        .pm_dc_kernel_entity_links
        .iter()
        .map(crate::record_identity::Located::id)
        .collect::<HashSet<_>>();
    unique(
        findings,
        data.body_wrapper_links
            .iter()
            .map(|record| record.id.as_str()),
        "body wrapper link id",
    );
    for record in &data.body_wrapper_links {
        if !property_ids.contains(&record.wrapper) || !link_ids.contains(&record.link) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor body wrapper link does not resolve to its property and kernel link"
                    .into(),
                Some(record.id.clone()),
            ));
        }
    }
    unique(
        findings,
        data.composite_member_links
            .iter()
            .map(|record| record.id.as_str()),
        "composite member link id",
    );
    for record in &data.composite_member_links {
        if !property_ids.contains(&record.set) || !link_ids.contains(&record.link) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor composite member link does not resolve to its set and kernel link".into(),
                Some(record.id.clone()),
            ));
        }
    }
}

fn validate_history_and_am_dc(
    data: &NativeData,
    stored: &StoredTypes<'_>,
    findings: &mut Vec<Finding>,
) {
    unique(
        findings,
        data.history_states.iter().map(|state| state.id.as_str()),
        "history state id",
    );
    unique(
        findings,
        data.history_states.iter().map(|state| state.ordinal),
        "history state ordinal",
    );
    unique(
        findings,
        data.history_states.iter().map(|state| state.identifier),
        "history state identifier",
    );
    unique(
        findings,
        data.am_dc_constraints
            .iter()
            .map(|record| record.id.as_str()),
        "AmDc constraint id",
    );
    unique(
        findings,
        data.am_dc_constraints
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "AmDc constraint record key",
    );
    for record in &data.am_dc_constraints {
        if stored.type_at(record.segment_token.as_str(), record.record_ordinal)
            != Some(record.type_id.as_str())
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor AmDc constraint does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
    }
    records::repeated_records(findings, &data.am_dc_feature_items, "AmDc feature item");
    for item in &data.am_dc_feature_items {
        if !stored.stores(&item.identity) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor AmDc feature item does not resolve to its RSe record".into(),
                Some(item.id()),
            ));
        }
    }
    check_records(
        findings,
        stored,
        "AmDc work plane",
        &data.am_dc_work_planes,
        |plane, references| references.extend([plane.header.next, plane.header.context]),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "AmDc work axis",
        &data.am_dc_work_axes,
        add_property_references,
        |_| true,
    );
    check_records(
        findings,
        stored,
        "AmDc work point",
        &data.am_dc_work_points,
        add_property_references,
        |_| true,
    );
}

fn validate_optional_presence(data: &NativeData, findings: &mut Vec<Finding>) {
    fn issue_keys(issues: &[RecordIssue]) -> HashSet<(&str, u32)> {
        issues
            .iter()
            .map(|issue| (issue.segment_token.as_str(), issue.record_ordinal))
            .collect()
    }
    type OptionalArenaCheck<'a> = (
        &'static str,
        bool,
        &'a [&'static str],
        &'a [[u8; 16]],
        &'a [RecordIssue],
        &'a dyn Fn(u8) -> bool,
        bool,
    );
    if data.records.is_empty() {
        return;
    }
    let spatial_version = |v: u8| matches!(v, 15..=31);
    let any_version = |_: u8| true;
    let style_version = |v: u8| {
        crate::pmdc::record_version_supported(v)
            && crate::feature::sheet_metal::style::prefix_len(v).is_some()
    };
    let am_dc_version = |v: u8| {
        crate::pmdc::record_version_supported(v)
            && !crate::pmdc::class_offsets::stores_class_offsets(v)
    };
    let pmdc: &[&str] = &["pm_dc"];
    let amdc: &[&str] = &["am_dc"];
    let pmdc_amdc: &[&str] = &["pm_dc", "am_dc"];
    let pmapp: &[&str] = &["pm_app"];
    let amrx: &[&str] = &["am_rx"];
    let checks: [OptionalArenaCheck<'_>; 18] = [
        (
            arena::PM_DC_SHEET_METAL_FLANGES,
            data.pm_dc_sheet_metal_flanges.is_empty(),
            pmdc,
            &[
                crate::feature::sheet_metal::flange::TYPE,
                crate::feature::sheet_metal::flange::CONTOUR_TYPE,
            ],
            &data.feature_record_issues,
            &crate::pmdc::record_version_supported,
            false,
        ),
        (
            arena::PM_DC_SHEET_METAL_STYLES,
            data.pm_dc_sheet_metal_styles.is_empty(),
            pmdc,
            &[crate::feature::sheet_metal::style::TYPE],
            &data.feature_record_issues,
            &style_version,
            false,
        ),
        (
            arena::PM_DC_THREAD_DEFINITIONS,
            data.pm_dc_thread_definitions.is_empty(),
            pmdc,
            &[crate::feature::thread::TYPE],
            &data.feature_record_issues,
            &crate::pmdc::record_version_supported,
            false,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCHES,
            data.pm_dc_spatial_sketches.is_empty(),
            pmdc_amdc,
            &[crate::sketch::spatial::TYPE],
            &data.sketch_record_issues,
            &spatial_version,
            false,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCH_ARCS,
            data.pm_dc_spatial_sketch_arcs.is_empty(),
            pmdc_amdc,
            &[crate::sketch::spatial::ARC_TYPE],
            &data.sketch_record_issues,
            &spatial_version,
            true,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCH_CONSTRAINTS,
            data.pm_dc_spatial_sketch_constraints.is_empty(),
            pmdc_amdc,
            &[
                crate::sketch::spatial::POINT_ON_CURVE_TYPE,
                crate::sketch::spatial::FIXED_TYPE,
                crate::sketch::spatial::CENTER_POINT_TYPE,
            ],
            &data.sketch_record_issues,
            &spatial_version,
            true,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCH_SPLINES,
            data.pm_dc_spatial_sketch_splines.is_empty(),
            pmdc_amdc,
            &[crate::sketch::spatial::SPLINE_TYPE],
            &data.sketch_record_issues,
            &spatial_version,
            true,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCH_ROUTES,
            data.pm_dc_spatial_sketch_routes.is_empty(),
            pmdc_amdc,
            &[crate::sketch::spatial::ROUTE_TYPE],
            &data.sketch_record_issues,
            &spatial_version,
            true,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCH_ELLIPSE_ARCS,
            data.pm_dc_spatial_sketch_ellipse_arcs.is_empty(),
            pmdc_amdc,
            &[crate::sketch::spatial::ELLIPSE_ARC_TYPE],
            &data.sketch_record_issues,
            &spatial_version,
            true,
        ),
        (
            arena::PM_DC_SPATIAL_SKETCH_COPIED_CURVES,
            data.pm_dc_spatial_sketch_copied_curves.is_empty(),
            pmdc_amdc,
            &[crate::sketch::spatial::COPIED_CURVE_TYPE],
            &data.sketch_record_issues,
            &spatial_version,
            true,
        ),
        (
            arena::PM_DC_SKETCH_BLOCK_DEFINITIONS,
            data.pm_dc_sketch_block_definitions.is_empty(),
            pmdc,
            &[crate::sketch::block::DEFINITION_TYPE],
            &data.sketch_record_issues,
            &crate::pmdc::record_version_supported,
            false,
        ),
        (
            arena::PM_APP_SHEET_METAL_UNFOLD_RULES,
            data.pm_app_sheet_metal_unfold_rules.is_empty(),
            pmapp,
            &[crate::feature::sheet_metal::unfold::RULE_TYPE],
            &data.feature_record_issues,
            &crate::feature::sheet_metal::unfold::version_supported,
            false,
        ),
        (
            arena::COMPONENT_INSTANCES,
            data.component_instances.is_empty(),
            amrx,
            &[crate::assembly::COMPONENT_INSTANCE_TYPE],
            &data.assembly_record_issues,
            &crate::assembly::stores_component_instances,
            false,
        ),
        (
            arena::AM_DC_CONSTRAINTS,
            data.am_dc_constraints.is_empty(),
            amdc,
            &[
                crate::assembly::constraints::CONSTRAINT_NODE_TYPE,
                crate::assembly::constraints::CONSTRAINT_ANGLE_NODE_TYPE,
                crate::assembly::constraints::CONSTRAINT_INSERT_NODE_TYPE,
            ],
            &data.assembly_record_issues,
            &any_version,
            false,
        ),
        (
            arena::AM_DC_FEATURE_ITEMS,
            data.am_dc_feature_items.is_empty(),
            amdc,
            &[crate::design::ASSEMBLY_FEATURE_ITEM_TYPE],
            &data.design_record_issues,
            &am_dc_version,
            false,
        ),
        (
            arena::AM_DC_WORK_AXES,
            data.am_dc_work_axes.is_empty(),
            amdc,
            &[crate::sketch::spatial::WORK_AXIS_TYPE],
            &data.design_record_issues,
            &am_dc_version,
            false,
        ),
        (
            arena::AM_DC_WORK_PLANES,
            data.am_dc_work_planes.is_empty(),
            amdc,
            &[crate::feature::WORK_PLANE_TYPE],
            &data.design_record_issues,
            &am_dc_version,
            false,
        ),
        (
            arena::AM_DC_WORK_POINTS,
            data.am_dc_work_points.is_empty(),
            amdc,
            &[crate::sketch::spatial::WORK_POINT_TYPE],
            &data.design_record_issues,
            &am_dc_version,
            false,
        ),
    ];
    let mut type_targets = HashMap::new();
    let mut remaining = 0_usize;
    let mut need_spatial = false;
    for (index, &(_, empty, _, type_ids, _, _, only_spatial_members)) in checks.iter().enumerate() {
        if !empty {
            continue;
        }
        remaining = remaining.checked_add(1).unwrap_or(0);
        need_spatial |= only_spatial_members;
        for &id in type_ids {
            let prev = type_targets.insert(crate::pmdc::type_id_string(id), index);
            debug_assert!(prev.is_none(), "duplicate optional-arena type ID");
        }
    }
    if remaining == 0 {
        return;
    }
    let segments = data
        .metadata
        .iter()
        .map(|meta| {
            (
                meta.token.as_str(),
                (
                    meta.kind.as_str(),
                    crate::rse::meta_version_major(&meta.header_values),
                ),
            )
        })
        .collect::<HashMap<_, _>>();
    let spatial_members = if need_spatial && !data.pm_dc_spatial_sketches.is_empty() {
        data.pm_dc_spatial_sketches
            .iter()
            .flat_map(|sketch| {
                let token = sketch.identity.segment_token.as_str();
                sketch
                    .entities
                    .references()
                    .iter()
                    .filter_map(move |reference| Some((token, reference.record_ordinal()?)))
            })
            .collect::<HashSet<_>>()
    } else {
        HashSet::new()
    };
    let mut found = [false; 18];
    let mut issue_cache: HashMap<usize, HashSet<(&str, u32)>> = HashMap::new();
    for record in &data.records {
        let Some(&index) = type_targets.get(record.type_id.as_str()) else {
            continue;
        };
        if found[index] {
            continue;
        }
        let &(_, _, kinds, _, issues, version_ok, only_spatial_members) = &checks[index];
        let Some(&(kind, major)) = segments.get(record.token.as_str()) else {
            continue;
        };
        if !kinds.contains(&kind) || !version_ok(major) {
            continue;
        }
        let key = (record.token.as_str(), record.ordinal);
        if only_spatial_members && !spatial_members.contains(&key) {
            continue;
        }
        let keys = issue_cache
            .entry(index)
            .or_insert_with(|| issue_keys(issues));
        if keys.contains(&key) {
            continue;
        }
        found[index] = true;
        remaining = remaining.checked_sub(1).unwrap_or(0);
        if remaining == 0 {
            break;
        }
    }
    for (index, &(arena, _, _, _, _, _, _)) in checks.iter().enumerate() {
        if found[index] {
            findings.push(finding(
                Check::NativeLinks,
                format!("Inventor optional arena {arena} is empty despite readable source records"),
                None,
            ));
        }
    }
}

fn validate_design(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    check_records(
        findings,
        stored,
        "parameter",
        &data.pm_dc_parameters,
        |parameter, references| {
            references.extend([
                parameter.header.next,
                parameter.header.context,
                parameter.unit,
                parameter.formula,
            ]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "expression",
        &data.pm_dc_expressions,
        |expression, references| {
            references.push(expression.unit);
            match &expression.kind {
                PmDcExpressionKind::Value { .. } => {}
                PmDcExpressionKind::ParameterReference { operand, .. }
                | PmDcExpressionKind::Unary { operand, .. } => references.push(*operand),
                PmDcExpressionKind::Binary { left, right, .. } => {
                    references.extend([*left, *right]);
                }
                PmDcExpressionKind::Function { arguments, .. } => {
                    references.extend(arguments.references());
                }
            }
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "unit",
        &data.pm_dc_units,
        |unit, references| match &unit.kind {
            PmDcUnitKind::Definition {
                numerators,
                denominators,
                derived,
                ..
            } => {
                references.extend(numerators.references());
                references.extend(denominators.references());
                references.push(*derived);
            }
            PmDcUnitKind::Base { .. } => {}
        },
        |_| true,
    );
    validate_parameter_scopes(data, stored, findings);
    for issue in &data.design_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor design record: {}", issue.detail),
            Some(crate::record_identity::record_id(
                "record",
                &issue.segment_token,
                issue.record_ordinal,
            )),
        ));
    }
}

fn validate_parameter_scopes(
    data: &NativeData,
    stored: &StoredTypes<'_>,
    findings: &mut Vec<Finding>,
) {
    let table_type = crate::pmdc::type_id_string(crate::design::scope::PARAMETER_TABLE_TYPE);
    let root_type = crate::pmdc::type_id_string(crate::design::scope::MODEL_ROOT_TYPE);
    let names_type = |identity: &RecordIdentity, reference: PmDcReference, expected: &str| {
        reference.record_ordinal().is_none()
            || stored.target(identity.segment_token.as_str(), reference) == Some(expected)
    };
    check_records(
        findings,
        stored,
        "parameter table",
        &data.pm_dc_parameter_tables,
        |table, references| {
            references.push(table.next);
            references.extend(table.members.references());
            references.extend(table.names.iter().map(|named| named.reference));
        },
        |table| {
            table.identity.type_id.as_str() == table_type
                && names_type(&table.identity, table.context, &root_type)
        },
    );
    check_records(
        findings,
        stored,
        "model root",
        &data.pm_dc_model_roots,
        |root, references| {
            references.push(root.next);
            references.extend(root.members.references());
        },
        |root| {
            root.identity.type_id.as_str() == root_type
                && names_type(&root.identity, root.parameter_table, &table_type)
        },
    );
}

fn validate_sketches(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    let spatial_type = crate::pmdc::type_id_string(crate::sketch::spatial::TYPE);
    check_records(
        findings,
        stored,
        "spatial-sketch",
        &data.pm_dc_spatial_sketches,
        |record, references| {
            references.extend([record.header.next, record.header.context]);
            references.extend(record.entities.references());
        },
        |record| {
            // The flags extension word exists from segment major version 28.
            let extension = (record.save_version_major >= 28).then_some(0);
            matches!(record.save_version_major, 15..=31)
                && record.header.flags_extension == extension
                && record.entities.marker() == 8
                && record.header.stamps.is_empty()
                && record.identity.type_id.as_str() == spatial_type
        },
    );
    let names_spatial_sketch = |identity: &RecordIdentity, reference: PmDcReference| {
        stored.target(identity.segment_token.as_str(), reference) == Some(spatial_type.as_str())
    };
    check_records(
        findings,
        stored,
        "spatial-sketch arc",
        &data.pm_dc_spatial_sketch_arcs,
        |record, references| {
            references.extend([
                record.header.next,
                record.header.context,
                record.center_point,
            ]);
            references.extend(record.points.references());
        },
        |record| {
            matches!(record.save_version_major, 15..=31)
                && record.points.marker() == 2
                && names_spatial_sketch(&record.identity, named_sketch(&record.values))
        },
    );
    check_records(
        findings,
        stored,
        "spatial-sketch constraint",
        &data.pm_dc_spatial_sketch_constraints,
        |record, references| {
            references.extend([
                record.header.next,
                record.header.context,
                record.middle,
                record.sketch,
            ]);
            references.extend(record.entities.references());
            for list in &record.lists {
                references.extend(list.references());
            }
        },
        |record| {
            matches!(record.save_version_major, 15..=31)
                && record.state == -1
                && record.entities.marker() == 2
                && record.lists.iter().all(|list| list.marker() == 6)
                && names_spatial_sketch(&record.identity, record.sketch)
        },
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_splines,
        "spline",
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_routes,
        "route line",
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_ellipse_arcs,
        "ellipse arc",
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_copied_curves,
        "copied curve",
    );
    check_records(
        findings,
        stored,
        "sketch",
        &data.pm_dc_sketches,
        |sketch, references| {
            references.extend([
                sketch.header.next,
                sketch.header.context,
                sketch.transform,
                sketch.direction,
            ]);
            references.extend(sketch.entities.references());
            if let Some(list) = &sketch.auxiliary {
                references.extend(list.references());
            }
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "sketch-block-definition",
        &data.pm_dc_sketch_block_definitions,
        |definition, references| {
            references.extend([
                definition.header.next,
                definition.header.context,
                definition.transform,
                definition.direction,
                definition.insertion,
            ]);
            for list in [
                &definition.entities,
                &definition.auxiliary,
                &definition.instances,
            ] {
                references.extend(list.references());
            }
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "sketch-entity",
        &data.pm_dc_sketch_entities,
        add_entity_references,
        |_| true,
    );
    validate_point_tails(data, stored, findings);
    check_records(
        findings,
        stored,
        "transform",
        &data.pm_dc_transforms,
        |transform, references| {
            references.extend([transform.header.next, transform.header.context]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "sketch-constraint",
        &data.pm_dc_sketch_constraints,
        |constraint, references| references.extend(sketch_constraint_references(constraint)),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "direction",
        &data.pm_dc_directions,
        |direction, references| {
            references.extend([direction.header.next, direction.header.context]);
        },
        |_| true,
    );
    for issue in &data.sketch_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor sketch record: {}", issue.detail),
            Some(issue.id()),
        ));
    }
}

fn validate_point_tails(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    let entities = crate::record_identity::record_index(&data.pm_dc_sketch_entities);
    for entity in &data.pm_dc_sketch_entities {
        if !entity.tail_matches_version() {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor point tail form does not match save_version_major".into(),
                Some(entity.id()),
            ));
        }
        let PmDcSketchEntityKind::Point {
            tail: PointTail::Paired(paired),
            ..
        } = &entity.kind
        else {
            continue;
        };
        let token = entity.identity.segment_token.as_str();
        let resolves = paired.operands().iter().all(|reference| {
            reference
                .record_ordinal()
                .and_then(|ordinal| *entities.get(&(token, ordinal))?)
                .is_some_and(|operand| {
                    operand.identity.type_id.as_str()
                        == crate::pmdc::type_id_string(operand.kind.record_type_id())
                        && stored.stores(&operand.identity)
                })
        });
        if !resolves {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor point paired operand does not resolve to a sketch entity".into(),
                Some(entity.id()),
            ));
        }
    }
}

fn add_entity_references(
    entity: &crate::sketch::PmDcSketchEntityPayload,
    references: &mut Vec<PmDcReference>,
) {
    references.extend([entity.header.next, entity.header.context, entity.sketch]);
    match &entity.kind {
        PmDcSketchEntityKind::Point {
            endpoint_of,
            center_of,
            tail,
            ..
        } => {
            references.extend(endpoint_of.references());
            references.extend(center_of.references());
            match tail {
                PointTail::Absent => {}
                PointTail::Present {
                    associations,
                    links,
                    ..
                } => {
                    references.extend(associations.references());
                    if let Some(links) = links {
                        references.extend(links.references());
                    }
                }
                PointTail::Paired(paired) => references.extend(paired.operands()),
            }
        }
        PmDcSketchEntityKind::Spline { data } => {
            references.extend(data.points.references());
            for list in &data.auxiliary {
                references.extend(list.references());
            }
        }
        PmDcSketchEntityKind::MemberCurve { data } => {
            references.extend(data.points.references());
            for list in &data.auxiliary {
                references.extend(list.references());
            }
        }
        PmDcSketchEntityKind::Line {
            points, auxiliary, ..
        } => {
            references.extend(points.references());
            for list in auxiliary {
                references.extend(list.references());
            }
        }
        PmDcSketchEntityKind::Circle {
            points,
            auxiliary,
            center,
            ..
        }
        | PmDcSketchEntityKind::Ellipse {
            points,
            auxiliary,
            center,
            ..
        } => {
            references.extend(points.references());
            for list in auxiliary {
                references.extend(list.references());
            }
            references.push(*center);
        }
        PmDcSketchEntityKind::Polygon { reference, .. } => references.push(*reference),
        PmDcSketchEntityKind::BlockInstance {
            definition, group, ..
        } => references.extend([*definition, *group]),
        PmDcSketchEntityKind::BlockMember { instances, member } => {
            references.extend(instances.references());
            references.push(*member);
        }
    }
}

fn validate_features(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    sheet_metal::records(data, stored, findings);
    check_records(
        findings,
        stored,
        "feature",
        &data.pm_dc_features,
        |feature, references| {
            references.extend([feature.header.next, feature.header.context]);
            references.extend(feature.properties.references());
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "pattern-feature",
        &data.pm_dc_pattern_features,
        |feature, references| {
            references.extend([feature.header.next, feature.header.context]);
            references.extend(feature.properties.references());
            references.extend(feature.participants.references());
            references.extend(crate::feature::circpat::record_words(feature));
        },
        |_| true,
    );
    let properties_by_record = crate::record_identity::record_index(&data.pm_dc_feature_properties);
    let selection_list_type = crate::pmdc::type_id_string(crate::feature::SELECTION_LIST_TYPE);
    let kernel_links = crate::record_identity::record_index(&data.pm_dc_kernel_entity_links);
    let dimension_type = crate::pmdc::type_id_string(crate::feature::revolve::DIMENSION_TYPE);
    check_records(
        findings,
        stored,
        "feature dimension",
        &data.pm_dc_feature_dimensions,
        |dimension, references| references.push(dimension.parameter),
        |dimension| dimension.identity.type_id.as_str() == dimension_type,
    );
    check_records(
        findings,
        stored,
        "feature-property",
        &data.pm_dc_feature_properties,
        add_property_references,
        |property| {
            crate::feature::thicken::property_kind_matches_class(
                property.identity.type_id.as_str(),
                &property.kind,
            ) && crate::feature::motion::property_is_valid(property, |reference| {
                stored.target(property.identity.segment_token.as_str(), reference)
            })
        },
    );
    for property in &data.pm_dc_feature_properties {
        let type_at = |ordinal| stored.type_at(property.identity.segment_token.as_str(), ordinal);
        if !face_property_is_admitted(property, |ordinal| {
            *properties_by_record.get(&(property.identity.segment_token.as_str(), ordinal))?
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmDc face selection has an invalid record type, list, or member".into(),
                Some(property.id()),
            ));
        }
        if !crate::feature::sheet_metal::valid_references(property, type_at) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor sheet-metal property has an invalid record or operand type".into(),
                Some(property.id()),
            ));
        }
        if !crate::feature::loft_sweep::valid_references(property, type_at, |ordinal| {
            kernel_links
                .get(&(property.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .copied()
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor loft section control or reference type is invalid".into(),
                Some(property.id()),
            ));
        }
        if let Some(message) = fillet_continuity_type_error(&property.kind, type_at) {
            findings.push(finding(
                Check::NativeLinks,
                message.into(),
                Some(property.id()),
            ));
        }
        if !fillet_option_is_admitted(&property.kind, type_at) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmDc fillet edge-set option is not a Boolean record".into(),
                Some(property.id()),
            ));
        }
        if matches!(
            property.kind,
            PmDcFeaturePropertyKind::References {
                family: crate::feature::PmDcFeatureReferenceFamily::SelectionList,
                ..
            }
        ) != (property.identity.type_id.as_str() == selection_list_type)
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor selection list has the wrong PmDc record type".into(),
                Some(property.id()),
            ));
        }
    }
    check_records(
        findings,
        stored,
        "entity-style-link",
        &data.pm_dc_entity_style_links,
        |link, references| {
            references.extend([link.header.owner, link.header.parent, link.header.next]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "thread-definition",
        &data.pm_dc_thread_definitions,
        |thread, references| {
            references.extend([
                thread.header.owner,
                thread.header.parent,
                thread.header.next,
            ]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "feature-label",
        &data.pm_dc_feature_labels,
        |label, references| {
            references.extend([label.header.owner, label.header.parent, label.header.next]);
            references.extend(label.participants.references());
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "kernel entity link",
        &data.pm_dc_kernel_entity_links,
        |link, references| references.push(link.body),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "work plane",
        &data.pm_dc_work_planes,
        |plane, references| references.extend([plane.header.next, plane.header.context]),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "feature-terminator",
        &data.pm_dc_feature_terminators,
        |terminator, references| {
            references.extend([terminator.header.next, terminator.header.context]);
        },
        |_| true,
    );
    let labels = data
        .pm_dc_feature_labels
        .iter()
        .filter_map(|label| {
            Some((
                (
                    label.identity.segment_token.as_str(),
                    label.header.owner.index().checked_sub(1)?,
                ),
                label,
            ))
        })
        .collect::<HashMap<_, _>>();
    for source in &data.pm_dc_features {
        let token = source.identity.segment_token.as_str();
        let family = labels
            .get(&(token, source.identity.record_ordinal))
            .and_then(|label| {
                crate::feature::loft_sweep::slots::Family::from_class_id(label.class_id())
            });
        if family.is_some_and(|family| {
            !family.valid_slots(source, |ordinal| stored.type_at(token, ordinal))
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor loft or sweep property slot has an invalid record type".into(),
                Some(source.id()),
            ));
        }
    }
    let pattern_operands = if data.pm_dc_pattern_operands.is_empty() {
        crate::feature::pattern::Operands::default()
    } else {
        crate::feature::pattern::Operands::from_native(&data.pm_dc_pattern_operands, &data.records)
    };
    for operand in &data.pm_dc_pattern_operands {
        if !pattern_operands.matches_record(operand) {
            findings.push(finding(Check::NativeLinks, "Inventor rectangular-pattern operand does not resolve to a unique typed RSe record".into(), Some(operand.id())));
        }
    }
    for source in data
        .pm_dc_pattern_features
        .iter()
        .filter(|source| source.is_rectangular())
    {
        if pattern_operands
            .validate_suppression(source, &data.pm_dc_feature_properties)
            .is_err()
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor rectangular-pattern suppression does not match its instance counts"
                    .into(),
                Some(source.id()),
            ));
        }
    }
    for issue in &data.feature_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor feature record: {}", issue.detail),
            Some(issue.id()),
        ));
    }
}

fn add_property_references(
    property: &crate::feature::PmDcFeaturePropertyPayload,
    references: &mut Vec<PmDcReference>,
) {
    references.extend([property.header.next, property.header.context]);
    match &property.kind {
        PmDcFeaturePropertyKind::Derived { definition } => {
            references.extend(definition.references());
        }
        PmDcFeaturePropertyKind::SheetMetal { definition } => {
            references.extend(definition.typed_references().into_iter().map(|(r, _)| r));
        }
        PmDcFeaturePropertyKind::References { items, .. } => {
            references.extend(items.references());
        }
        PmDcFeaturePropertyKind::BodySet { items, .. } => {
            references.extend(
                items
                    .references()
                    .iter()
                    .filter(|reference| reference.qualified()),
            );
        }
        PmDcFeaturePropertyKind::SurfaceBody { body } => {
            if body.qualified() {
                references.push(*body);
            }
        }
        PmDcFeaturePropertyKind::ThickenSelection { faces, parameter } => {
            references.extend([*faces, *parameter]);
        }
        PmDcFeaturePropertyKind::ProfileSelection { entity_link, .. } => {
            references.push(*entity_link);
        }
        PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            condition,
            parameters,
            option,
            ..
        } => {
            references.extend([*entity_link, *condition, *option]);
            references.extend(parameters);
        }
        PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item,
            edge_items,
            group,
            ..
        } => {
            references.extend([*face_item, *group]);
            references.extend(edge_items.references());
        }
        PmDcFeaturePropertyKind::LoftFaceLoopGroup { items, owner, .. } => {
            references.extend(items.references());
            references.push(*owner);
        }
        PmDcFeaturePropertyKind::MappedPoint { curve, .. } => references.push(*curve),
        PmDcFeaturePropertyKind::Placement {
            transform,
            point,
            value,
        } => references.extend([*transform, *point, *value]),
        PmDcFeaturePropertyKind::VariableFilletSet {
            edges,
            stations,
            control,
        } => references.extend([*edges, *stations, *control]),
        PmDcFeaturePropertyKind::FilletStation {
            point,
            radius,
            edge,
        } => references.extend([*point, *radius, *edge]),
        PmDcFeaturePropertyKind::FilletStations { items, extra } => {
            references.extend(items.references());
            references.extend(extra.references());
        }
        PmDcFeaturePropertyKind::FilletEdgeSet {
            edges,
            radius,
            selection,
            continuity,
            option,
        } => {
            references.extend([*edges, *radius, *selection, *continuity]);
            references.extend(option);
        }
        PmDcFeaturePropertyKind::Mirror { .. }
        | PmDcFeaturePropertyKind::Enumeration { .. }
        | PmDcFeaturePropertyKind::WideEnumeration { .. }
        | PmDcFeaturePropertyKind::CircularPatternMode { .. }
        | PmDcFeaturePropertyKind::Boolean { .. }
        | PmDcFeaturePropertyKind::RdxVariable { .. }
        | PmDcFeaturePropertyKind::EdgeItem { .. }
        | PmDcFeaturePropertyKind::FaceItem { .. }
        | PmDcFeaturePropertyKind::TerminationFlag { .. } => {}
        PmDcFeaturePropertyKind::WorkAxis {
            references: axis, ..
        } => {
            references.extend(axis.references());
        }
        PmDcFeaturePropertyKind::PlaneSurface {
            references: surface,
            ..
        }
        | PmDcFeaturePropertyKind::ParametricSurface {
            references: surface,
            ..
        } => {
            references.extend(surface);
        }
        PmDcFeaturePropertyKind::WorkPoint {
            references: point, ..
        } => {
            for list in point {
                references.extend(list.references());
            }
        }
    }
}

fn face_property_is_admitted<'a>(
    property: &PmDcFeatureProperty,
    property_at: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    use crate::feature::{FACE_COLLECTION_TYPE, FACE_ITEM_TYPE};
    use crate::pmdc::type_id_eq;
    let valid_item = |item: &PmDcFeatureProperty| {
        type_id_eq(item.identity.type_id.as_str(), FACE_ITEM_TYPE)
            && matches!(&item.kind, PmDcFeaturePropertyKind::FaceItem { index_references }
                if index_references.marker() == 2)
    };
    match &property.kind {
        PmDcFeaturePropertyKind::FaceItem { .. } => valid_item(property),
        PmDcFeaturePropertyKind::References {
            family: crate::feature::PmDcFeatureReferenceFamily::FaceCollection,
            items,
        } => {
            type_id_eq(property.identity.type_id.as_str(), FACE_COLLECTION_TYPE)
                && items.marker() == 2
                && items.references().iter().all(|reference| {
                    reference
                        .record_ordinal()
                        .and_then(&property_at)
                        .is_some_and(valid_item)
                })
        }
        _ => {
            !type_id_eq(property.identity.type_id.as_str(), FACE_ITEM_TYPE)
                && !type_id_eq(property.identity.type_id.as_str(), FACE_COLLECTION_TYPE)
        }
    }
}

fn validate_presentation(
    ir: &CadIr,
    data: &NativeData,
    stored: &StoredTypes<'_>,
    findings: &mut Vec<Finding>,
) {
    unique(
        findings,
        data.pm_app_default_styles
            .iter()
            .map(|record| record.id.as_str()),
        "PmApp default-style id",
    );
    unique(
        findings,
        data.pm_app_rendering_styles
            .iter()
            .map(|record| record.id.as_str()),
        "PmApp rendering-style id",
    );
    unique(
        findings,
        data.pm_app_default_styles
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmApp default-style record key",
    );
    unique(
        findings,
        data.pm_app_rendering_styles
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmApp rendering-style record key",
    );
    unique(
        findings,
        data.pm_graphics_faces
            .iter()
            .map(|record| record.id.as_str()),
        "PmGraphics face id",
    );
    unique(
        findings,
        data.pm_graphics_faces
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmGraphics face record key",
    );
    unique(
        findings,
        data.pm_graphics_style_collections
            .iter()
            .map(PmGraphicsStyleCollectionRecord::id),
        "PmGraphics style-collection id",
    );
    unique(
        findings,
        data.pm_graphics_style_collections
            .iter()
            .map(|record| (record.segment_token(), record.record_ordinal())),
        "PmGraphics style-collection record key",
    );
    unique(
        findings,
        data.pm_graphics_primary_color_styles
            .iter()
            .map(|record| record.id.as_str()),
        "PmGraphics primary-color style id",
    );
    unique(
        findings,
        data.pm_graphics_primary_color_styles
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmGraphics primary-color style record key",
    );
    unique(
        findings,
        data.face_native_keys
            .iter()
            .map(cadmpeg_asm::brep::records::FaceNativeKey::id),
        "ASM face-native-key id",
    );
    unique(
        findings,
        data.face_native_keys
            .iter()
            .filter_map(|record| record.asm_face_key),
        "ASM non-null face Design key",
    );
    let neutral_faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| &face.id)
        .collect::<HashSet<_>>();
    for record in &data.face_native_keys {
        if !neutral_faces.contains(&record.face) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor ASM face-native-key record does not resolve to a neutral face".into(),
                Some(record.id()),
            ));
        }
    }

    let mut stored_ordinals = HashMap::<&str, Vec<u32>>::new();
    for record in &data.records {
        stored_ordinals
            .entry(record.token.as_str())
            .or_default()
            .push(record.ordinal);
    }
    let referencing_segments = data
        .pm_app_default_styles
        .iter()
        .map(|record| (record.segment_token.as_str(), record.segment_version_major))
        .chain(
            data.pm_graphics_faces
                .iter()
                .map(|record| (record.segment_token.as_str(), record.segment_version_major)),
        )
        .chain(
            data.pm_graphics_style_collections
                .iter()
                .map(|record| (record.segment_token(), record.segment_version_major)),
        )
        .collect::<HashMap<_, _>>();
    let mut reference_targets = crate::rse::RecordReferenceTargets::default();
    for (token, version) in referencing_segments {
        reference_targets.add_segment(
            token,
            version,
            stored_ordinals.get(token).into_iter().flatten().copied(),
        );
    }
    let target = |token: &str, index: u32| reference_targets.resolve(token, index);
    let rendering_keys = data
        .pm_app_rendering_styles
        .iter()
        .map(|record| (record.segment_token.as_str(), record.record_ordinal))
        .collect::<HashSet<_>>();
    for record in &data.pm_app_default_styles {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored
            .type_at(key.0, key.1)
            .is_some_and(|t| crate::pmdc::type_id_eq(t, crate::presentation::DEFAULT_STYLE_TYPE))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmApp default style does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
        let resolves = matches!(
            target(
                record.segment_token.as_str(),
                record.rendering_style_reference,
            ),
            Some(ordinal) if rendering_keys.contains(&(record.segment_token.as_str(), ordinal))
        );
        if record.rendering_style_reference != 0 && !resolves {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmApp default rendering-style reference does not resolve".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for record in &data.pm_app_rendering_styles {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored
            .type_at(key.0, key.1)
            .is_some_and(|t| crate::pmdc::type_id_eq(t, crate::presentation::RENDERING_STYLE_TYPE))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmApp rendering style does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for record in &data.pm_graphics_faces {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored
            .type_at(key.0, key.1)
            .is_some_and(|t| crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_FACE_TYPE))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmGraphics face does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
        for reference in std::iter::once(record.surface.index())
            .chain(std::iter::once(record.parent.index()))
            .chain(
                record
                    .edge_references
                    .references()
                    .iter()
                    .map(|reference| reference.index()),
            )
            .filter(|reference| *reference != 0)
        {
            let resolves =
                target(record.segment_token.as_str(), reference).is_some_and(|ordinal| {
                    stored
                        .type_at(record.segment_token.as_str(), ordinal)
                        .is_some()
                });
            if !resolves {
                findings.push(finding(
                    Check::NativeLinks,
                    format!("Inventor PmGraphics face reference {reference} does not resolve"),
                    Some(record.id.clone()),
                ));
            }
        }
        if record.styles.index() != 0 {
            let collection = target(record.segment_token.as_str(), record.styles.index())
                .and_then(|ordinal| stored.type_at(record.segment_token.as_str(), ordinal));
            if !collection.is_some_and(|t| {
                crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_STYLE_COLLECTION_TYPE)
            }) {
                findings.push(finding(
                    Check::NativeLinks,
                    "Inventor PmGraphics face style reference does not resolve to a style collection"
                        .into(),
                    Some(record.id.clone()),
                ));
            }
        }
    }
    for record in &data.pm_graphics_style_collections {
        let key = (record.segment_token(), record.record_ordinal());
        if !stored.type_at(key.0, key.1).is_some_and(|t| {
            crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_STYLE_COLLECTION_TYPE)
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmGraphics style collection does not resolve to its RSe record".into(),
                Some(record.id().to_owned()),
            ));
        }
        for reference in record.style_references.references() {
            let resolves = target(record.segment_token(), reference.index())
                .is_some_and(|ordinal| stored.type_at(record.segment_token(), ordinal).is_some());
            if !resolves {
                findings.push(finding(
                    Check::NativeLinks,
                    format!(
                        "Inventor PmGraphics style-collection reference {} does not resolve",
                        reference.index()
                    ),
                    Some(record.id().to_owned()),
                ));
            }
        }
    }
    for record in &data.pm_graphics_primary_color_styles {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored.type_at(key.0, key.1).is_some_and(|t| {
            crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_PRIMARY_COLOR_STYLE_TYPE)
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmGraphics primary-color style does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for issue in &data.presentation_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor presentation record: {}", issue.detail),
            Some(issue.id()),
        ));
    }
}

fn validate_active_carrier(data: &NativeData, findings: &mut Vec<Finding>) {
    let carrier = &data.active_carrier;
    if let ActiveCarrierRecord::Selected {
        id,
        segment_token,
        record_ordinal,
        ..
    } = carrier
    {
        let resolves = data.records.iter().any(|record| {
            record.token.as_str() == segment_token
                && record.ordinal == *record_ordinal
                && crate::pmdc::type_id_eq(
                    record.type_id.as_str(),
                    crate::kernel::KERNEL_RECORD_TYPE_ID,
                )
        });
        if !resolves {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor active carrier does not resolve to its typed RSe record".into(),
                Some(id.clone()),
            ));
        }
    }
}

fn validate_databases(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.storage_bands.iter().map(|record| record.band),
        "storage band",
    );
    unique(
        findings,
        data.storage_bands
            .iter()
            .map(|record| record.database_directory_id),
        "database directory id",
    );
    let storage = data
        .storage_bands
        .iter()
        .map(|record| record.band)
        .collect::<HashSet<_>>();
    let states = data
        .databases
        .iter()
        .map(|record| record.band)
        .chain(data.database_issues.iter().map(|record| record.band))
        .collect::<Vec<_>>();
    unique(findings, states.iter().copied(), "database state band");
    if storage != states.into_iter().collect() {
        findings.push(finding(
            Check::NativeLinks,
            "Inventor database states do not cover the storage bands exactly".into(),
            None,
        ));
    }
    for issue in &data.database_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!(
                "Inventor database band {} is unavailable: {}",
                issue.band, issue.detail
            ),
            Some(issue.id.clone()),
        ));
    }
}

fn validate_segments(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.registry.iter().map(|record| record.ordinal),
        "registry ordinal",
    );
    unique(
        findings,
        data.registry
            .iter()
            .map(|record| record.segment_id.as_str()),
        "registry segment id",
    );
    unique(
        findings,
        data.revisions.iter().map(|record| record.ordinal),
        "revision ordinal",
    );
    unique(
        findings,
        data.pairs.iter().map(|record| record.token.as_str()),
        "segment token",
    );
    unique(
        findings,
        data.pairs.iter().map(|record| record.metadata_directory_id),
        "metadata directory id",
    );
    unique(
        findings,
        data.pairs.iter().map(|record| record.bulk_directory_id),
        "bulk directory id",
    );
    let registry_ids = data
        .registry
        .iter()
        .map(|record| record.segment_id.as_str())
        .collect::<HashSet<_>>();
    for meta in &data.metadata {
        if !registry_ids.contains(meta.segment_id.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "Inventor segment metadata {} has no registry identity",
                    meta.id
                ),
                Some(meta.id.clone()),
            ));
        }
    }
    let pair_tokens = data
        .pairs
        .iter()
        .map(|record| record.token.as_str())
        .collect::<HashSet<_>>();
    validate_segment_states(
        findings,
        &pair_tokens,
        data.metadata.iter().map(|record| record.token.as_str()),
        data.metadata_issues
            .iter()
            .map(|record| record.token.as_str()),
        "metadata",
    );
    validate_segment_states(
        findings,
        &pair_tokens,
        data.bulk.iter().map(|record| record.token.as_str()),
        data.bulk_issues.iter().map(|record| record.token.as_str()),
        "bulk",
    );
    let metadata_by_token = data
        .metadata
        .iter()
        .map(|record| (record.token.as_str(), record))
        .collect::<BTreeMap<_, _>>();
    unique(
        findings,
        data.meta_sections
            .iter()
            .map(|record| (record.token.as_str(), record.number)),
        "metadata section number",
    );
    unique(
        findings,
        data.meta_types
            .iter()
            .map(|record| (record.token.as_str(), record.index)),
        "metadata type index",
    );
    for section in &data.meta_sections {
        if !section.long_references.is_empty()
            && (u8::from(section.number) != 7
                || usize::try_from(section.discriminator).ok()
                    != Some(section.long_references.len())
                || metadata_by_token
                    .get(section.token.as_str())
                    .is_none_or(|meta| crate::rse::meta_version_major(&meta.header_values) != 10))
        {
            findings.push(finding(Check::NativeLinks,
                "Long metadata references require section 7, segment major 10, and the declared entry count".into(),
                Some(section.id.clone())));
        }
    }
    let sections_by_token = data.meta_sections.iter().fold(
        HashMap::<&str, HashSet<u8>>::new(),
        |mut sections, record| {
            sections
                .entry(record.token.as_str())
                .or_default()
                .insert(u8::from(record.number));
            sections
        },
    );
    let types_by_token =
        data.meta_types
            .iter()
            .fold(HashMap::<&str, HashSet<u32>>::new(), |mut types, record| {
                types
                    .entry(record.token.as_str())
                    .or_default()
                    .insert(record.index);
                types
            });
    for (token, meta) in metadata_by_token {
        let expected_sections = (1_u8..=11).collect::<HashSet<_>>();
        if sections_by_token.get(token) != Some(&expected_sections)
            || cadmpeg_core::decode::u64_from_index(
                types_by_token.get(token).map_or(0, HashSet::len),
            ) != meta.type_count
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor metadata tables do not match their segment summary".into(),
                Some(meta.id.clone()),
            ));
        }
    }
    let type_keys = data
        .meta_types
        .iter()
        .map(|record| (record.token.as_str(), record.index, record.type_id.as_str()))
        .collect::<HashSet<_>>();
    let record_counts =
        data.records
            .iter()
            .fold(HashMap::<&str, u64>::new(), |mut counts, record| {
                let count = counts.entry(record.token.as_str()).or_default();
                if let Some(next) = count.checked_add(1) {
                    *count = next;
                } else {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor RSe record count overflows u64".into(),
                        Some(record.id.clone()),
                    ));
                }
                let type_count = types_by_token
                    .get(record.token.as_str())
                    .map_or(0, HashSet::len);
                if crate::records::selector_reading(record.selector(), type_count).index()
                    != record.type_index()
                {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor RSe record type index does not follow its selector".into(),
                        Some(record.id.clone()),
                    ));
                }
                if !type_keys.contains(&(
                    record.token.as_str(),
                    record.type_index(),
                    record.type_id.as_str(),
                )) {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor RSe record type does not resolve in its metadata table".into(),
                        Some(record.id.clone()),
                    ));
                }
                counts
            });
    unique(
        findings,
        data.records
            .iter()
            .map(|record| (record.token.as_str(), record.ordinal)),
        "segment record ordinal",
    );
    for bulk in &data.bulk {
        match &bulk.records {
            crate::native::SegmentBulkFrame::Framed { record_count, .. } => {
                if *record_count != record_counts.get(bulk.token.as_str()).copied().unwrap_or(0) {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor bulk record summary does not match its record arena".into(),
                        Some(bulk.id.clone()),
                    ));
                }
            }
            crate::native::SegmentBulkFrame::Unavailable { detail } => {
                findings.push(finding(
                    Check::NativeLinks,
                    format!("Inventor bulk records are unavailable: {detail}"),
                    Some(bulk.id.clone()),
                ));
            }
        }
    }
    let expanded_lengths = data
        .bulk
        .iter()
        .map(|bulk| (bulk.token.as_str(), bulk.expanded_len))
        .collect::<HashMap<_, _>>();
    for record in &data.records {
        let end = record.payload_offset.checked_add(record.payload_len());
        if end.is_none_or(|end| {
            end > expanded_lengths
                .get(record.token.as_str())
                .copied()
                .unwrap_or(0)
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor RSe record payload range exceeds its bulk stream".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for record in &data.unpaired {
        if pair_tokens.contains(record.token.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor segment is both paired and unpaired".into(),
                Some(record.id.clone()),
            ));
        }
    }
}

fn validate_segment_states<'a>(
    findings: &mut Vec<Finding>,
    pairs: &HashSet<&'a str>,
    parsed: impl IntoIterator<Item = &'a str>,
    issues: impl IntoIterator<Item = &'a str>,
    member: &str,
) {
    let states = parsed.into_iter().chain(issues).collect::<Vec<_>>();
    unique(
        findings,
        states.iter().copied(),
        &format!("segment {member} state"),
    );
    if states.into_iter().collect::<HashSet<_>>() != *pairs {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor segment {member} states do not cover paired segments exactly"),
            None,
        ));
    }
}

fn validate_properties(data: &NativeData, findings: &mut Vec<Finding>) -> Result<(), CodecError> {
    unique(
        findings,
        data.property_sets.iter().map(|record| record.path.as_str()),
        "property-set path",
    );
    let mut sections_by_set = HashMap::<&str, u64>::new();
    let mut properties_by_section = HashMap::<(&str, u32), u64>::new();
    for section in &data.property_sections {
        let count = sections_by_set.entry(&section.set_path).or_default();
        *count = count.checked_add(1).ok_or_else(|| {
            CodecError::malformed("Inventor property-set section count overflows")
        })?;
    }
    for property in &data.properties {
        let count = properties_by_section
            .entry((&property.set_path, property.section_ordinal))
            .or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor property count overflows"))?;
    }
    for set in &data.property_sets {
        if sections_by_set.get(set.path.as_str()).copied().unwrap_or(0) != set.section_count {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor property-set section count does not match its section arena".into(),
                Some(set.id.clone()),
            ));
        }
    }
    let set_paths = data
        .property_sets
        .iter()
        .map(|record| record.path.as_str())
        .collect::<HashSet<_>>();
    for section in &data.property_sections {
        if !set_paths.contains(section.set_path.as_str())
            || properties_by_section
                .get(&(section.set_path.as_str(), section.ordinal))
                .copied()
                .unwrap_or(0)
                != section.property_count
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor property section does not match its set or property arena".into(),
                Some(section.id.clone()),
            ));
        }
    }
    Ok(())
}

fn validate_protein(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.protein.entries().iter().map(|record| record.ordinal),
        "Protein entry ordinal",
    );
    let record = &data.protein;
    if let ProteinRecord::Malformed { id, detail, .. } = record {
        findings.push(Finding {
            severity: Severity::Warning,
            ..finding(
                Check::NativeLinks,
                format!("Inventor Protein stream is malformed: {detail}"),
                Some(id.clone()),
            )
        });
    }
}

fn validate_protein_assets(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.protein_assets
            .iter()
            .map(|record| (record.entry_name.as_str(), record.ordinal())),
        "Protein decoded-record position",
    );
    let entry_names = data
        .protein
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<HashSet<_>>();
    for asset in &data.protein_assets {
        if !entry_names.contains(asset.entry_name.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor Protein asset position is inconsistent or does not resolve to a package entry"
                    .into(),
                Some(asset.id.clone()),
            ));
        }
    }
}

fn validate_protein_rejections(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.protein_rejections
            .iter()
            .map(|record| record.id.as_str()),
        "Protein rejection id",
    );
    unique(
        findings,
        data.protein_rejections
            .iter()
            .map(|record| (record.entry_name.as_str(), record.ordinal)),
        "Protein rejected-record position",
    );
    let entry_names = data
        .protein
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<HashSet<_>>();
    let accepted_positions = data
        .protein_assets
        .iter()
        .map(|record| (record.entry_name.as_str(), record.ordinal()))
        .collect::<HashSet<_>>();
    for rejection in &data.protein_rejections {
        if !entry_names.contains(rejection.entry_name.as_str())
            || accepted_positions.contains(&(rejection.entry_name.as_str(), rejection.ordinal))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor Protein rejection position overlaps an asset or does not resolve to a package entry and detail"
                    .into(),
                Some(rejection.id.clone()),
            ));
        }
    }
}

fn validate_protein_record_coverage(data: &NativeData, findings: &mut Vec<Finding>) {
    let mut positions = BTreeMap::<&str, HashSet<u64>>::new();
    for (entry_name, ordinal) in data
        .protein_assets
        .iter()
        .map(|record| (record.entry_name.as_str(), record.ordinal()))
        .chain(
            data.protein_rejections
                .iter()
                .map(|record| (record.entry_name.as_str(), record.ordinal)),
        )
    {
        positions.entry(entry_name).or_default().insert(ordinal);
    }
    for (entry_name, ordinals) in positions {
        let contiguous = ordinals
            .iter()
            .copied()
            .max()
            .and_then(|maximum| maximum.checked_add(1))
            .and_then(|count| usize::try_from(count).ok())
            == Some(ordinals.len());
        if !contiguous {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "Inventor Protein logical-record positions are not contiguous for {entry_name:?}"
                ),
                None,
            ));
        }
    }
}

fn validate_ufrx(
    ir: &CadIr,
    data: &NativeData,
    findings: &mut Vec<Finding>,
) -> Result<(HashMap<u32, JoinedOccurrences>, FamilyMembers), CodecError> {
    unique(
        findings,
        data.ufrx
            .external_references()
            .iter()
            .map(ExternalReferenceRecord::ordinal),
        "external reference ordinal",
    );
    unique(
        findings,
        data.ufrx.model_states().iter().map(|record| record.ordinal),
        "UFRxDoc model-state ordinal",
    );
    unique(
        findings,
        data.ufrx
            .external_references()
            .iter()
            .map(|record| record.reference_id),
        "external reference id",
    );
    let record = &data.ufrx;
    if let UfrxRecord::Malformed { id, detail, .. } = record {
        findings.push(Finding {
            severity: Severity::Warning,
            ..finding(
                Check::NativeLinks,
                format!("Inventor UFRxDoc stream is malformed: {detail}"),
                Some(id.clone()),
            )
        });
    }
    let model_state_ordinals = data
        .ufrx
        .model_states()
        .iter()
        .map(|state| state.ordinal)
        .collect::<HashSet<_>>();
    if model_state_ordinals.len() != data.ufrx.model_states().len()
        || !u32::try_from(data.ufrx.model_states().len())
            .is_ok_and(|count| model_state_ordinals == (0..count).collect::<HashSet<_>>())
    {
        findings.push(finding(
            Check::NativeLinks,
            "Inventor UFRxDoc model-state ordinals are not contiguous".into(),
            None,
        ));
    }
    if let UfrxRecord::ParsedPrefix(payload) = record {
        if let Some(representation) = payload.representation.as_ref() {
            let representation_pair_present = representation.design_views.is_some();
            if !representation_pair_present
                && document_kind(ir).is_some_and(|kind| matches!(kind, "assembly" | "part"))
            {
                findings.push(finding(
                    Check::NativeLinks,
                    "Inventor UFRxDoc representation state is inconsistent".into(),
                    Some(payload.id.clone()),
                ));
            }
        }
    }
    unique(
        findings,
        data.ufrx
            .embedded_references()
            .iter()
            .map(|record| record.ordinal),
        "embedded reference ordinal",
    );
    unique(
        findings,
        data.ufrx
            .occurrences()
            .iter()
            .map(|occurrence| occurrence.occurrence_id),
        "UFRxDoc occurrence id",
    );
    let recorded = recorded_occurrences(data);
    let assembly_document = is_assembly_document(ir);
    let joined = match joined_occurrences(ir, data) {
        Ok(joined) => joined,
        Err(error) => {
            findings.push(finding(Check::NativeLinks, error.to_string(), None));
            return Err(error);
        }
    };
    let resolve = crate::native::ufrx::occurrence_resolver(data.ufrx.external_references());
    let members = FamilyMembers::of(data.ufrx.external_references());
    for occurrence in data
        .ufrx
        .occurrences()
        .iter()
        .filter(|occurrence| !occurrence.is_document_entry())
    {
        let resolved = resolve(occurrence).is_some_and(|reference| {
            !assembly_document
                || recorded.contains(&occurrence.occurrence_id)
                || members.allow_no_record(reference)
        });
        if !resolved {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor UFRxDoc occurrence does not resolve to its file and assembly records"
                    .into(),
                Some(occurrence.id.clone()),
            ));
        }
    }
    let gap_explained =
        missing_occurrence_count(data.ufrx.external_references(), &joined, &members)
            .is_some_and(|missing| missing <= data.ufrx.unread_occurrence_count());
    for reference in data.ufrx.external_references() {
        let agrees = match joined_to(reference, &joined).missing(reference, &members) {
            Some(missing) => missing == 0 || gap_explained,
            None => false,
        };
        if !agrees {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor external-reference occurrence count does not match its typed records"
                    .into(),
                Some(reference.id().clone()),
            ));
        }
    }
    Ok((joined, members))
}

/// The `UFRxDoc` occurrences that join one external reference.
#[derive(Debug, Default, Clone, Copy)]
struct JoinedOccurrences {
    listed: u64,
    /// Those of `listed` that have an `AmDc` occurrence. A document that is not an assembly stores
    /// none and counts them all.
    recorded: u64,
}

impl JoinedOccurrences {
    /// The occurrences that `reference` declares and the document does not list, or `None` when
    /// it lists more than are declared.
    fn missing(self, reference: &ExternalReferenceRecord, members: &FamilyMembers) -> Option<u64> {
        declared_occurrences(reference, members)?.checked_sub(self.listed)
    }

    /// The number of `AmDc` occurrences that the declared count of `reference` calls for.
    fn declared_records(
        self,
        reference: &ExternalReferenceRecord,
        members: &FamilyMembers,
    ) -> Result<u64, CodecError> {
        let declared = declared_occurrences(reference, members).unwrap_or_default();
        if members.allow_no_record(reference) {
            let unrecorded = self.listed.checked_sub(self.recorded).ok_or_else(|| {
                CodecError::malformed("Inventor recorded occurrences exceed listed occurrences")
            })?;
            Ok(if declared >= unrecorded {
                declared.abs_diff(unrecorded)
            } else {
                0
            })
        } else {
            Ok(declared)
        }
    }
}

/// The occurrences that `reference` declares: its count without the member references that it
/// is the factory of. `None` when the count is below the number of these references.
fn declared_occurrences(
    reference: &ExternalReferenceRecord,
    members: &FamilyMembers,
) -> Option<u64> {
    u64::from(reference.occurrence_count).checked_sub(members.count(reference))
}

/// The ids of the occurrences that have an `AmDc` occurrence.
fn recorded_occurrences(data: &NativeData) -> HashSet<u32> {
    data.assembly_occurrences
        .iter()
        .map(|occurrence| occurrence.occurrence_id)
        .collect()
}

fn joined_occurrences(
    ir: &CadIr,
    data: &NativeData,
) -> Result<HashMap<u32, JoinedOccurrences>, CodecError> {
    let recorded = recorded_occurrences(data);
    let assembly_document = is_assembly_document(ir);
    let resolve = crate::native::ufrx::occurrence_resolver(data.ufrx.external_references());
    let mut joined = HashMap::<_, JoinedOccurrences>::new();
    for occurrence in data
        .ufrx
        .occurrences()
        .iter()
        .filter(|occurrence| !occurrence.is_document_entry())
    {
        if let Some(reference) = resolve(occurrence) {
            let counts = joined.entry(reference.reference_id).or_default();
            counts.listed = counts.listed.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor listed occurrence count overflows")
            })?;
            if !assembly_document || recorded.contains(&occurrence.occurrence_id) {
                counts.recorded = counts.recorded.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("Inventor recorded occurrence count overflows")
                })?;
            }
        }
    }
    Ok(joined)
}

/// The occurrences that the references declare and no table entry joins. Each unread table
/// entry joins at most one reference, so the unread entries explain them only when they
/// suffice for all references together.
fn missing_occurrence_count(
    references: &[ExternalReferenceRecord],
    joined: &HashMap<u32, JoinedOccurrences>,
    members: &FamilyMembers,
) -> Option<u64> {
    references
        .iter()
        .filter_map(|reference| joined_to(reference, joined).missing(reference, members))
        .try_fold(0_u64, u64::checked_add)
}

/// The most unread table entries that can lack an `AmDc` occurrence and that the declared
/// counts call for: the missing occurrences of the references that allow it.
fn unrecorded_unread_count(
    references: &[ExternalReferenceRecord],
    joined: &HashMap<u32, JoinedOccurrences>,
    members: &FamilyMembers,
    unread: u64,
) -> u64 {
    references
        .iter()
        .filter(|reference| members.allow_no_record(reference))
        .filter_map(|reference| joined_to(reference, joined).missing(reference, members))
        .sum::<u64>()
        .min(unread)
}

fn joined_to(
    reference: &ExternalReferenceRecord,
    joined: &HashMap<u32, JoinedOccurrences>,
) -> JoinedOccurrences {
    let found = joined.get(&reference.reference_id).copied();
    found.unwrap_or_default()
}

fn validate_assembly(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    data: &NativeData,
    ufrx_joined: Result<(HashMap<u32, JoinedOccurrences>, FamilyMembers), CodecError>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    unique(
        findings,
        data.assembly_occurrences
            .iter()
            .map(|record| record.occurrence_id),
        "assembly occurrence id",
    );
    unique(
        findings,
        data.assembly_placements
            .iter()
            .map(|record| record.occurrence_id),
        "assembly placement occurrence id",
    );
    unique(
        findings,
        data.component_instances
            .iter()
            .map(|record| record.occurrence_id),
        "component instance occurrence id",
    );
    let occurrence_ids = data
        .assembly_occurrences
        .iter()
        .map(|record| record.occurrence_id)
        .chain(
            data.component_instances
                .iter()
                .map(|record| record.occurrence_id),
        )
        .collect::<HashSet<_>>();
    for placement in &data.assembly_placements {
        if !occurrence_ids.contains(&placement.occurrence_id) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor assembly placement does not resolve to a finite occurrence".into(),
                Some(placement.id.clone()),
            ));
        }
    }
    if is_assembly_document(ir) && !data.ufrx.external_references().is_empty() {
        let (joined, members) = ufrx_joined?;
        // An occurrence that names no external reference is declared by none.
        let recorded = recorded_occurrences(data);
        let unreferenced = data
            .ufrx
            .occurrences()
            .iter()
            .filter(|occurrence| {
                occurrence.is_document_entry() && recorded.contains(&occurrence.occurrence_id)
            })
            .count();
        let references = data.ufrx.external_references();
        let declared = references
            .iter()
            .map(|reference| joined_to(reference, &joined).declared_records(reference, &members))
            .chain([Ok(cadmpeg_core::decode::u64_from_index(unreferenced))])
            .try_fold(0_u64, |total, item| {
                total.checked_add(item?).ok_or_else(|| {
                    CodecError::malformed("Inventor declared occurrence count overflows")
                })
            })?;
        let recorded = cadmpeg_core::decode::u64_from_index(data.assembly_occurrences.len());
        let unread = data.ufrx.unread_occurrence_count();
        let explained = recorded
            .checked_add(unrecorded_unread_count(
                references, &joined, &members, unread,
            ))
            .ok_or_else(|| {
                CodecError::malformed("Inventor explained occurrence count overflows")
            })?;
        if explained < declared || recorded > declared {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "Inventor external references declare {declared} occurrences, but the typed assembly table contains {}",
                    data.assembly_occurrences.len()
                ),
                None,
            ));
        }
    }
    for issue in &data.assembly_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!(
                "Inventor assembly record {}:{} is unavailable: {}",
                issue.segment_token, issue.record_ordinal, issue.detail
            ),
            Some(issue.id()),
        ));
    }
    let active_design_view = data.ufrx.active_design_view();
    let record_ordinals = crate::rse::RecordReferenceTargets::from_records(
        data.records
            .iter()
            .map(|record| (record.token.as_str(), record.ordinal)),
        &segment_majors(data),
    );
    let mut projected = crate::assembly::project_assembly(
        ctx,
        &data.ufrx,
        &data.component_instances,
        &data.database_references,
        &data.assembly_occurrences,
        &data.assembly_placements,
        crate::assembly::OccurrenceStates {
            active_design_view,
            representations: &data.design_view_representations,
            visibility_off: &data.design_view_visibility,
            groundings: &data.assembly_groundings,
            record_ordinals: Some(&record_ordinals),
            // Decides only the cause of an occurrence that is left out.
            every_record_read: false,
            unread_entries: data.ufrx.unread_occurrence_count(),
        },
    )?;
    projected
        .occurrences
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    if ir.model.occurrences != projected.occurrences {
        findings.push(finding(
            Check::NativeLinks,
            "Inventor neutral occurrences do not match the typed assembly records".into(),
            None,
        ));
    }
    if !ir.scope().design || !is_assembly_document(ir) {
        return Ok(());
    }
    findings.extend(assembly_scope_findings(ir, &projected.grounded));
    Ok(())
}

fn segment_majors(data: &NativeData) -> HashMap<&str, u8> {
    let unique_segments = cadmpeg_core::decode::unique_keys(
        data.registry.iter().map(|entry| entry.segment_id.as_str()),
    );
    data.metadata
        .iter()
        .filter(|meta| unique_segments.contains(meta.segment_id.as_str()))
        .map(|meta| {
            (
                meta.token.as_str(),
                crate::rse::meta_version_major(&meta.header_values),
            )
        })
        .collect()
}

pub(crate) fn assembly_scope_findings(
    ir: &CadIr,
    grounded: &std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
) -> Vec<Finding> {
    let authored = !ir.design.parameters.is_empty()
        || ir.design.scopes.iter().any(|scope| !scope.roots.is_empty());
    let matches = match (
        crate::design_v11::assembly::scope_for(ir, grounded, authored),
        ir.design.scopes.as_slice(),
    ) {
        (Ok(None), []) => true,
        (Ok(Some(expected)), [scope]) => {
            scope.definition == expected.definition
                && scope.occurrences == expected.occurrences
                && scope.unproduced == expected.unproduced
        }
        _ => false,
    };
    if matches {
        return Vec::new();
    }
    vec![finding(
        Check::NativeLinks,
        "Inventor assembly design scope does not match the typed assembly records".into(),
        None,
    )]
}

fn is_assembly_document(ir: &CadIr) -> bool {
    document_kind(ir) == Some("assembly")
}

fn document_kind(ir: &CadIr) -> Option<&str> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get("document_kind"))
        .map(String::as_str)
}

fn named_sketch(values: &[u32]) -> PmDcReference {
    PmDcReference::from_packed(values.get(1).copied().unwrap_or(0))
}

fn validate_spatial_curve_members<T>(
    findings: &mut Vec<Finding>,
    stored: &StoredTypes<'_>,
    records: &[crate::record_identity::Located<T>],
    kind: &str,
) where
    T: crate::sketch::spatial::SpatialCurveMember + crate::record_identity::RecordPayload,
{
    let spatial_type = crate::pmdc::type_id_string(crate::sketch::spatial::TYPE);
    check_records(
        findings,
        stored,
        &format!("spatial-sketch {kind}"),
        records,
        |member, references| {
            references.extend([member.header().next, member.header().context]);
            references.extend(member.points().references());
        },
        |record| {
            matches!(record.save_version_major(), 15..=31)
                && record.points().marker() == 2
                && stored.target(
                    record.identity.segment_token.as_str(),
                    named_sketch(record.values()),
                ) == Some(spatial_type.as_str())
        },
    );
}

fn unique<T: Eq + std::hash::Hash>(
    findings: &mut Vec<Finding>,
    values: impl IntoIterator<Item = T>,
    field: &str,
) {
    let mut seen = HashSet::new();
    for value in values {
        if !seen.insert(value) {
            findings.push(finding(
                Check::NativeLinks,
                format!("Inventor native data repeats a {field}"),
                None,
            ));
        }
    }
}

fn finding(check: Check, message: String, entity: Option<String>) -> Finding {
    Finding {
        entity,
        ..Finding::new(
            check,
            cadmpeg_ir::rule_name!("inventor/validate.native-records"),
            Severity::Error,
            message,
        )
    }
}

pub(crate) fn sketch_constraint_references(
    constraint: &crate::sketch::PmDcSketchConstraintPayload,
) -> Vec<PmDcReference> {
    let header = &constraint.header;
    let mut references = vec![header.content.next, header.content.context, header.group];
    references.extend(header.parameter);
    for (key, _) in header.scalar_map.entries() {
        references.push(*key);
    }
    let hint_codes = matches!(
        constraint.kind,
        PmDcSketchConstraintKind::Coincident { .. }
            | PmDcSketchConstraintKind::Tangent { .. }
            | PmDcSketchConstraintKind::Perpendicular { .. }
    );
    for (key, value) in header.reference_map.entries() {
        references.push(*key);
        if !hint_codes {
            references.push(*value);
        }
    }
    references.extend(
        crate::sketch::operand_references(&constraint.kind)
            .into_iter()
            .map(|(_, reference)| reference),
    );
    match constraint.kind {
        PmDcSketchConstraintKind::HorizontalDistance { parameter, .. }
        | PmDcSketchConstraintKind::VerticalDistance { parameter, .. } => {
            references.push(parameter);
        }
        PmDcSketchConstraintKind::Diameter { reference, .. } => {
            references.push(reference);
        }
        PmDcSketchConstraintKind::BlockGroup { ref members } => {
            references.extend(members.references());
        }
        PmDcSketchConstraintKind::PolygonControl {
            reference, vertex, ..
        } => references.extend([reference, vertex[0], vertex[1]]),
        PmDcSketchConstraintKind::PolygonRelation {
            reference, polygon, ..
        } => references.extend([reference, polygon[0], polygon[1]]),
        _ => {}
    }
    references
}

pub(crate) fn fillet_option_is_admitted<'a>(
    kind: &PmDcFeaturePropertyKind,
    type_at: impl Fn(u32) -> Option<&'a str>,
) -> bool {
    let PmDcFeaturePropertyKind::FilletEdgeSet {
        option: Some(option),
        ..
    } = kind
    else {
        return true;
    };
    option
        .record_ordinal()
        .and_then(type_at)
        .is_none_or(|type_id| type_id == crate::pmdc::type_id_string(crate::feature::BOOLEAN_TYPE))
}

fn fillet_continuity_type_error<'a>(
    kind: &PmDcFeaturePropertyKind,
    type_at: impl Fn(u32) -> Option<&'a str>,
) -> Option<&'static str> {
    let PmDcFeaturePropertyKind::FilletEdgeSet { continuity, .. } = kind else {
        return None;
    };
    let boolean_type = crate::pmdc::type_id_string(crate::feature::BOOLEAN_TYPE);
    continuity
        .record_ordinal()
        .and_then(type_at)
        .is_some_and(|type_id| type_id != boolean_type)
        .then_some("Inventor PmDc fillet continuity is not a Boolean record")
}

#[cfg(test)]
mod tests;
