//! Phase 2 of the Design graph: sketches, ASM history binding, features and
//! constraints.
//!
//! Phase 2 reads the product prerequisites and the decoded geometry. It does
//! not write the session; the caller merges [`DesignOutputs`].

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::Asset;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::evaluation::FeatureInputTopology;
use cadmpeg_ir::features::parameters::DesignParameter;
use cadmpeg_ir::features::Feature;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::products::{AssemblyJoint, Occurrence};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::sketches::{
    Sketch, SketchConstraint, SketchEntity, SpatialSketch, SpatialSketchConstraint,
    SpatialSketchEntity,
};
use cadmpeg_ir::subd::SubdSurface;
use cadmpeg_ir::topology::{Body, Face, Region, Shell};
use cadmpeg_ir::units::Tolerances;

use super::prereqs::{
    append_related_record_headers, collect_related_indices, history_ref_width, ProductPrereqs,
};
use super::{push_loss_vec, F3dLossCode, MeshProjection};
use crate::container::{self, ContainerScan};
use crate::history::binding::MAX_HISTORY_BINDING_WORK;
use crate::history_records::AsmHistory;
use crate::native::F3dNative;
use crate::records::{
    bodies::DesignBodyBounds,
    canvas::DesignCanvasImage,
    configuration::DesignConfiguration as NativeDesignConfiguration,
    decal::{DesignDecalImage, DesignRecordHeader},
    dimension_locus_arenas::{DesignDimensionLocusPairs, DesignDimensionNullLocusPairs},
    dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionLocusGroup,
        DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
    },
    entity_header::DesignFeatureTimeline,
    feature::{
        scope::DesignParameterScope, surface_ops::DesignSurfaceTrimOperation,
        work_geometry::DesignEdgeTreatmentVertexOperand,
    },
    parameters::DesignParameterCompanion,
    references::{LostEdgeReference, PersistentReference},
    sketch_geometry::{
        SketchCurveIdentity, SketchGeometryGroup, SketchPoint, SketchSurface, SketchText,
    },
    sketch_links::{PersistentDesignLink, PersistentSubentityTag},
    sketch_placement::DesignSketchPlacement,
    sketch_relations::SketchRelation,
    topology::{
        body_recipe::DesignBodyRecipeOperand, construction::DesignConstructionOperandGroup,
        construction::DesignConstructionOperandIdentity, edge_identity::DesignEdgeIdentityOperand,
        edge_identity::DesignEdgeOperand, entity_selection::DesignEntitySelectionOperand,
        entity_selection::DesignLoftLegacyBodyCarrier,
        extrude_selection::DesignExtrudeSelectionGroup,
        extrude_selection::DesignExtrudeSelectionMember, face::DesignFaceOperand,
        face::DesignFaceSourceGroup, fillet::DesignFilletRadiusGroup,
        historical_context::AsmFaceBoundary,
    },
};
use std::collections::HashMap;

/// Everything phase 2 reads.
pub(super) struct DesignInputs<'a> {
    pub(super) ctx: &'a DecodeContext<'a>,
    pub(super) scan: &'a ContainerScan<'a>,
    pub(super) prereqs: &'a ProductPrereqs,
    /// The decoded phase-1 timelines. Phase 2 does not run without them.
    pub(super) timelines: &'a [DesignFeatureTimeline],
    pub(super) products: DesignProducts<'a>,
    pub(super) geometry: DesignGeometry<'a>,
}

/// Product structure that Design features name.
pub(super) struct DesignProducts<'a> {
    pub(super) occurrences: &'a [Occurrence],
    pub(super) assembly_joints: &'a [AssemblyJoint],
    pub(super) definitions: &'a [cadmpeg_ir::products::ProductDefinition],
    pub(super) component_definitions_by_record:
        &'a std::collections::BTreeMap<(String, u64), cadmpeg_ir::ids::ProductDefinitionId>,
}

/// Decoded geometry that Design features bind to.
pub(super) struct DesignGeometry<'a> {
    pub(super) primary_brep: Option<&'a str>,
    pub(super) bodies: &'a [Body],
    pub(super) regions: &'a [Region],
    pub(super) shells: &'a [Shell],
    pub(super) faces: &'a [Face],
    pub(super) surfaces: &'a [Surface],
    pub(super) subds: &'a [SubdSurface],
    pub(super) assets: &'a [Asset],
    pub(super) tolerances: &'a Tolerances,
    pub(super) persistent_design_links: &'a [PersistentDesignLink],
    pub(super) persistent_subentity_tags: &'a [PersistentSubentityTag],
    /// Mesh bodies, projected before phase 2 on both paths.
    pub(super) mesh_projection: &'a MeshProjection,
    pub(super) path: DesignPath,
}

/// Session path as phase 2 sees it. Phase 2 discards the history projection
/// caches on the geometry path only.
#[derive(Clone, Copy)]
pub(super) enum DesignPath {
    /// A B-rep was transferred.
    Geometry,
    /// No B-rep.
    Bodyless,
}

/// A contained phase-2 failure. A document that carries one keeps its product
/// and geometry records and holds none of the records phase 2 produces.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DesignIntentFailure {
    /// Globally unique deterministic identifier for this native record.
    pub(crate) id: String,
    /// The error that stopped design-intent decoding.
    pub(crate) reason: String,
}

/// Native Design records that phase 2 produces.
#[derive(Debug, Default)]
pub(super) struct DesignNative {
    pub(super) history_body_consumers: crate::history::history_bodies::ConsumerContext,
    asm_histories: Vec<AsmHistory>,
    asm_face_boundaries: Vec<AsmFaceBoundary>,
    persistent_references: Vec<PersistentReference>,
    lost_edge_references: Vec<LostEdgeReference>,
    sketch_relations: Vec<SketchRelation>,
    sketch_points: Vec<SketchPoint>,
    sketch_texts: Vec<SketchText>,
    sketch_curve_identities: Vec<SketchCurveIdentity>,
    sketch_surfaces: Vec<SketchSurface>,
    sketch_geometry_groups: Vec<SketchGeometryGroup>,
    pub(super) design_parameter_companions: Vec<DesignParameterCompanion>,
    design_face_source_groups: Vec<DesignFaceSourceGroup>,
    design_canvas_images: Vec<DesignCanvasImage>,
    design_decal_images: Vec<DesignDecalImage>,
    design_construction_operand_groups: Vec<DesignConstructionOperandGroup>,
    design_loft_legacy_body_carriers: Vec<DesignLoftLegacyBodyCarrier>,
    design_extrude_selection_groups: Vec<DesignExtrudeSelectionGroup>,
    design_construction_operand_identities: Vec<DesignConstructionOperandIdentity>,
    design_edge_identity_operands: Vec<DesignEdgeIdentityOperand>,
    design_fillet_radius_groups: Vec<DesignFilletRadiusGroup>,
    design_extrude_selection_members: Vec<DesignExtrudeSelectionMember>,
    design_entity_selection_operands: Vec<DesignEntitySelectionOperand>,
    design_profile_curve_selections:
        Vec<crate::records::topology::entity_selection::DesignProfileCurveSelection>,
    design_body_recipe_operands: Vec<DesignBodyRecipeOperand>,
    design_body_reference_tails: Vec<crate::records::body_reference_tail::DesignBodyReferenceTail>,
    design_edge_operands: Vec<DesignEdgeOperand>,
    design_edge_treatment_vertex_operands: Vec<DesignEdgeTreatmentVertexOperand>,
    design_face_operands: Vec<DesignFaceOperand>,
    design_sketch_placements: Vec<DesignSketchPlacement>,
    design_placement_constructions:
        Vec<crate::records::placement_construction::DesignPlacementConstruction>,
    pub(super) design_dimension_recipe_records: Vec<DesignDimensionRecipeRecord>,
    pub(super) design_dimension_locus_pairs: DesignDimensionLocusPairs,
    pub(super) design_dimension_annotation_frames: Vec<DesignDimensionAnnotationFrame>,
    design_dimension_presentation_frames: Vec<DesignDimensionPresentationFrame>,
    pub(super) design_dimension_locus_groups: Vec<DesignDimensionLocusGroup>,
    pub(super) design_dimension_null_locus_pairs: DesignDimensionNullLocusPairs,
    design_body_bounds: Vec<DesignBodyBounds>,
    pub(super) design_configurations: Vec<NativeDesignConfiguration>,
    /// Count of root records that no table document receives.
    pub(super) configuration_roots_unbound: usize,
    /// Phase-1 scopes with their design-intent bindings. Supersedes the
    /// product-prerequisite scopes in native storage.
    design_parameter_scopes: Vec<DesignParameterScope>,
    /// While phase 2 runs, every header it reads, starting from the phase-1
    /// headers. Phase 2 returns only the headers it added.
    design_record_headers: Vec<DesignRecordHeader>,
    /// Surface-trim operations of the admitted scopes.
    design_surface_trim_operations: Vec<DesignSurfaceTrimOperation>,
    design_sheet_metal_settings:
        Vec<crate::records::sheet_metal_settings::DesignSheetMetalSettings>,
    sketch_text_extrude_candidates:
        Vec<crate::design::sketch_text_extrude::SketchTextExtrudeCandidate>,
}

impl DesignNative {
    /// Move every record into native storage, after the product prerequisites.
    /// Record headers join the phase-1 headers.
    pub(super) fn store(self, native: &mut F3dNative) {
        let Self {
            history_body_consumers: _,
            asm_histories,
            asm_face_boundaries,
            persistent_references,
            lost_edge_references,
            sketch_relations,
            sketch_points,
            sketch_texts,
            sketch_curve_identities,
            sketch_surfaces,
            sketch_geometry_groups,
            design_parameter_companions,
            design_face_source_groups,
            design_canvas_images,
            design_decal_images,
            design_construction_operand_groups,
            design_loft_legacy_body_carriers,
            design_extrude_selection_groups,
            design_construction_operand_identities,
            design_edge_identity_operands,
            design_fillet_radius_groups,
            design_extrude_selection_members,
            design_entity_selection_operands,
            design_profile_curve_selections,
            design_body_recipe_operands,
            design_body_reference_tails,
            design_edge_operands,
            design_edge_treatment_vertex_operands,
            design_face_operands,
            design_sketch_placements,
            design_placement_constructions,
            design_dimension_recipe_records,
            design_dimension_locus_pairs,
            design_dimension_annotation_frames,
            design_dimension_presentation_frames,
            design_dimension_locus_groups,
            design_dimension_null_locus_pairs,
            design_body_bounds,
            design_configurations,
            configuration_roots_unbound: _,
            design_parameter_scopes,
            design_record_headers,
            design_surface_trim_operations,
            design_sheet_metal_settings,
            sketch_text_extrude_candidates: _,
        } = self;
        native.asm_histories = asm_histories;
        native.asm_face_boundaries = asm_face_boundaries;
        native.persistent_references = persistent_references;
        native.lost_edge_references = lost_edge_references;
        native.sketch_relations = sketch_relations;
        native.sketch_points = sketch_points;
        native.sketch_texts = sketch_texts;
        native.sketch_curve_identities = sketch_curve_identities;
        native.sketch_surfaces = sketch_surfaces;
        native.sketch_geometry_groups = sketch_geometry_groups;
        native.design_parameter_companions = design_parameter_companions;
        native.design_face_source_groups = design_face_source_groups;
        native.design_canvas_images = design_canvas_images;
        native.design_decal_images = design_decal_images;
        native.design_construction_operand_groups = design_construction_operand_groups;
        native.design_loft_legacy_body_carriers = design_loft_legacy_body_carriers;
        native.design_extrude_selection_groups = design_extrude_selection_groups;
        native.design_construction_operand_identities = design_construction_operand_identities;
        native.design_edge_identity_operands = design_edge_identity_operands;
        native.design_fillet_radius_groups = design_fillet_radius_groups;
        native.design_extrude_selection_members = design_extrude_selection_members;
        native.design_entity_selection_operands = design_entity_selection_operands;
        native.design_profile_curve_selections = design_profile_curve_selections;
        native.design_body_recipe_operands = design_body_recipe_operands;
        native.design_body_reference_tails = design_body_reference_tails;
        native.design_edge_operands = design_edge_operands;
        native.design_edge_treatment_vertex_operands = design_edge_treatment_vertex_operands;
        native.design_face_operands = design_face_operands;
        native.design_sketch_placements = design_sketch_placements;
        native.design_placement_constructions = design_placement_constructions;
        native.design_dimension_recipe_records = design_dimension_recipe_records;
        native.design_dimension_locus_pairs = design_dimension_locus_pairs;
        native.design_dimension_annotation_frames = design_dimension_annotation_frames;
        native.design_dimension_presentation_frames = design_dimension_presentation_frames;
        native.design_dimension_locus_groups = design_dimension_locus_groups;
        native.design_dimension_null_locus_pairs = design_dimension_null_locus_pairs;
        native.design_body_bounds = design_body_bounds;
        native.design_configurations = design_configurations;
        native.design_parameter_scopes = design_parameter_scopes;
        native.design_record_headers.extend(design_record_headers);
        native.design_record_headers.sort_by(|a, b| a.id.cmp(&b.id));
        native.design_surface_trim_operations = design_surface_trim_operations;
        native.design_sheet_metal_settings = design_sheet_metal_settings;
    }
}

/// Neutral Design arenas that phase 2 produces. Geometry arenas are absent:
/// phase 2 reads them and does not change them.
#[derive(Debug, Default)]
pub(super) struct DesignModel {
    pub(super) features: Vec<Feature>,
    pub(super) history_bodies: Vec<cadmpeg_ir::history_body::HistoryBody>,
    pub(super) parameters: Vec<DesignParameter>,
    /// Canvas and decal assets that the geometry assets do not hold yet.
    pub(super) assets: Vec<Asset>,
    pub(super) feature_input_topologies: Vec<FeatureInputTopology>,
    pub(super) feature_result_topologies:
        Vec<cadmpeg_ir::features::evaluation::FeatureResultTopology>,
    pub(super) sketches: Vec<Sketch>,
    pub(super) sketch_entities: Vec<SketchEntity>,
    pub(super) sketch_constraints: Vec<SketchConstraint>,
    pub(super) spatial_sketches: Vec<SpatialSketch>,
    pub(super) spatial_sketch_entities: Vec<SpatialSketchEntity>,
    pub(super) spatial_sketch_constraints: Vec<SpatialSketchConstraint>,
}

impl DesignModel {
    /// Move every arena into the neutral model.
    pub(super) fn store(self, model: &mut Model) {
        let Self {
            features,
            history_bodies,
            parameters,
            assets,
            feature_input_topologies,
            feature_result_topologies,
            sketches,
            sketch_entities,
            sketch_constraints,
            spatial_sketches,
            spatial_sketch_entities,
            spatial_sketch_constraints,
        } = self;
        model.features = features;
        model.history_bodies = history_bodies;
        model.parameters = parameters;
        model.assets.extend(assets);
        model.feature_input_topologies = feature_input_topologies;
        model.feature_result_topologies = feature_result_topologies;
        model.sketches = sketches;
        model.sketch_entities = sketch_entities;
        model.sketch_constraints = sketch_constraints;
        model.spatial_sketches = spatial_sketches;
        model.spatial_sketch_entities = spatial_sketch_entities;
        model.spatial_sketch_constraints = spatial_sketch_constraints;
    }
}

/// Everything phase 2 produces.
#[derive(Debug)]
pub(super) struct DesignOutputs {
    pub(super) native: DesignNative,
    pub(super) model: DesignModel,
    /// Losses in decode order. They follow the geometry losses.
    pub(super) losses: Vec<LossNote>,
    /// Parts the design decode gave up.
    pub(super) given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
}

/// Add design assets that neither the geometry nor earlier design assets hold.
fn extend_design_assets(
    geometry: &[Asset],
    assets: &mut Vec<Asset>,
    incoming: Vec<Asset>,
) -> Result<(), CodecError> {
    for asset in incoming {
        match geometry
            .iter()
            .chain(assets.iter())
            .find(|existing| existing.id == asset.id)
        {
            Some(existing) if existing != &asset => {
                return Err(CodecError::malformed(format_args!(
                    "F3D embedded asset {} has conflicting projections",
                    asset.id.as_str()
                )));
            }
            Some(_) => {}
            None => assets.push(asset),
        }
    }
    Ok(())
}

/// Part kind of an ASM history partition whose states do not read.
pub(super) const HISTORY_PART: &str = "asm-history";

/// The history of one BREP stream. A history whose states do not read is
/// given up over its partition, from its start to the end of the stream,
/// into `given_up`.
fn decode_asm_history(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    history_brep: &container::BrepFacts,
    remaining_retained_bytes: &mut u64,
    binding_work: &WorkBudget,
    given_up: &mut Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    chamfer_senses: &mut crate::history::ChamferSenses,
) -> Result<Option<AsmHistory>, CodecError> {
    let bytes = scan.entry_bytes(&history_brep.name)?;
    match crate::history::decode_with_senses(
        ctx,
        bytes,
        &history_brep.name,
        history_ref_width(history_brep),
        remaining_retained_bytes,
        binding_work,
        Some(chamfer_senses),
    ) {
        Ok(history) => Ok(history),
        Err(failure) => {
            given_up.push(scan.give_up_entry_span(
                ctx,
                &history_brep.name,
                HISTORY_PART,
                failure.start..bytes.len(),
                [cadmpeg_core::decode::ArenaClass::Design],
                (
                    cadmpeg_ir::unknown::part::Cause::Unreadable.of(&failure.error),
                    failure.error,
                ),
            )?);
            Ok(None)
        }
    }
}

#[cfg(test)]
thread_local! {
    static INJECTED_FAILURE: std::cell::Cell<Option<fn() -> CodecError>> =
        const { std::cell::Cell::new(None) };
}

/// Make the next phase-2 run on this thread fail with `failure()`.
#[cfg(test)]
pub(crate) fn inject_failure(failure: fn() -> CodecError) {
    INJECTED_FAILURE.with(|slot| slot.set(Some(failure)));
}

/// Decode design intent over the product prerequisites.
pub(super) fn decode(inputs: &DesignInputs<'_>) -> Result<DesignOutputs, CodecError> {
    #[cfg(test)]
    if let Some(failure) = INJECTED_FAILURE.with(std::cell::Cell::take) {
        return Err(failure());
    }
    let &DesignInputs {
        ctx,
        scan,
        prereqs,
        timelines,
        ref products,
        ref geometry,
    } = inputs;
    let mut design = DesignNative {
        design_parameter_scopes: prereqs.design_parameter_scopes.clone(),
        design_record_headers: prereqs.record_headers(),
        ..DesignNative::default()
    };
    let mut model = DesignModel::default();
    let mut losses = Vec::new();
    let mut remaining_retained_bytes = prereqs.history_retained_allowance;
    let mut remaining_binding_work = MAX_HISTORY_BINDING_WORK;
    let mut unbound_histories = 0_usize;
    let (history_res, pre_sketch_res) = crate::scoped::scope(|scope| {
        let h_pre = scope.spawn(move || -> Result<_, CodecError> {
            let persistent_references =
                crate::design::decode::sketch::decode_persistent_references(scan)?;
            let lost_edge_references =
                crate::design::decode::sketch::decode_lost_edge_references(scan)?;
            let mut given_up_frames = Vec::new();
            let sketch_relations = crate::design::decode::sketch::decode_sketch_relations(
                scan,
                &prereqs.design_record_headers,
                &mut given_up_frames,
            )?;
            let mut sketch_losses = Vec::new();
            let mut sketch_points = crate::design::decode::sketch::decode_sketch_points(
                scan,
                &mut sketch_losses,
                &mut given_up_frames,
            )?;
            let sketch_texts =
                crate::design::decode::sketch::decode_sketch_texts(scan, &mut given_up_frames)?;
            let mut sketch_curve_identities =
                crate::design::decode::sketch::decode_sketch_curve_identities(
                    scan,
                    &mut sketch_losses,
                    &mut given_up_frames,
                )?;
            let mut sketch_surfaces =
                crate::design::decode::sketch::decode_sketch_surfaces(scan, &mut sketch_losses)?;
            let sketch_geometry_groups =
                crate::design::decode::sketch::decode_sketch_geometry_groups(
                    scan,
                    &sketch_points,
                    &sketch_curve_identities,
                    &mut sketch_losses,
                    &mut given_up_frames,
                )?;
            let mut sketch_relations = sketch_relations;
            crate::design::decode::sketch::bind_sketch_graph(
                &prereqs.design_entity_headers,
                &mut sketch_points,
                &mut sketch_curve_identities,
                &mut sketch_surfaces,
                &mut sketch_relations,
                &mut sketch_losses,
            )?;
            crate::design::sketch_project::retain_construction(
                &sketch_points,
                &mut sketch_curve_identities,
                &sketch_relations,
                &sketch_texts,
            );
            let mut design_body_bounds = crate::design::decode::body::decode_body_bounds(
                scan,
                &prereqs.design_entity_headers,
                &mut given_up_frames,
            )?;
            crate::design::decode::body::bind_body_bounds(
                &mut design_body_bounds,
                &prereqs.design_body_bindings,
            )?;
            Ok((
                persistent_references,
                lost_edge_references,
                sketch_relations,
                sketch_points,
                sketch_texts,
                sketch_curve_identities,
                sketch_surfaces,
                sketch_geometry_groups,
                sketch_losses,
                design_body_bounds,
                given_up_frames,
            ))
        });
        let history_res = (|| -> Result<_, CodecError> {
            let mut histories = Vec::new();
            let mut given_up = Vec::new();
            let mut chamfer_senses = crate::history::ChamferSenses::default();
            for history_brep in container::history_breps(scan) {
                let binding_work = WorkBudget::new(remaining_binding_work);
                let history = decode_asm_history(
                    ctx,
                    scan,
                    history_brep,
                    &mut remaining_retained_bytes,
                    &binding_work,
                    &mut given_up,
                    &mut chamfer_senses,
                )?;
                unbound_histories += usize::from(binding_work.exhausted());
                remaining_binding_work = binding_work.remaining();
                if let Some(history) = history {
                    histories.push(history);
                }
            }
            Ok((histories, given_up, chamfer_senses))
        })();
        let pre_sketch_res = h_pre.join().unwrap_or_else(|_| {
            Err(CodecError::malformed(
                "pre-history sketch decode thread failed",
            ))
        });
        (history_res, pre_sketch_res)
    });
    let (asm_histories, history_given_up, chamfer_senses) = history_res?;
    design.asm_histories = asm_histories;
    let (
        persistent_references,
        lost_edge_references,
        sketch_relations,
        sketch_points,
        sketch_texts,
        sketch_curve_identities,
        sketch_surfaces,
        sketch_geometry_groups,
        sketch_losses,
        pre_body_bounds,
        given_up_frames,
    ) = pre_sketch_res?;
    let mut given_up = crate::design::decode::record::give_up_frames(ctx, scan, given_up_frames)?;
    given_up.extend(history_given_up);
    if unbound_histories != 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::HistoryBindingWorkExceeded,
            format_args!(
                "{unbound_histories} ASM history stream(s) keep their bulletin boards and history records without historical topology because binding exceeded the local work cap MAX_HISTORY_BINDING_WORK ({MAX_HISTORY_BINDING_WORK} decoded history records)."
            ),
        );
    }
    design.persistent_references = persistent_references;
    design.lost_edge_references = lost_edge_references;
    design.sketch_relations = sketch_relations;
    let RelatedDesignOutcome {
        untyped_tracking_paths,
        losses: profile_losses,
        given_up: related_given_up,
        owner_sources,
    } = extend_related_design_records(ctx, scan, prereqs, timelines, geometry, &mut design)?;
    given_up.extend(related_given_up);
    losses.extend(profile_losses);
    losses.extend(
        crate::design::decode::operands::body_recipes::body_recipe_serialization_form_losses(
            &design.design_body_recipe_operands,
        ),
    );
    if untyped_tracking_paths != 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::ConstructionTrackingPathUntyped,
            format_args!(
                "{untyped_tracking_paths} construction tracking path reference(s) remain source-only because no matching indexed registration was admitted."
            ),
        );
    }
    for history in &mut design.asm_histories {
        if history.states().len() > crate::history::KEEP_MATERIALIZED_MAX_STATES {
            history.release_topologies();
        }
    }
    design.sketch_points = sketch_points;
    design.sketch_texts = sketch_texts;
    design.sketch_curve_identities = sketch_curve_identities;
    design.sketch_surfaces = sketch_surfaces;
    design.sketch_geometry_groups = sketch_geometry_groups;
    losses.extend(sketch_losses);
    let placements = crate::design::decode::placement_construction::decode(ctx, scan)?;
    design.design_placement_constructions = placements.records;
    crate::design::decode::placement_construction::coils::bind(
        scan,
        &mut design.design_parameter_scopes,
        &design.design_record_headers,
        &design.design_placement_constructions,
    )?;
    if placements.unparsed != 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::PlacementConstructionUntyped,
            format_args!(
                "{} placement construction record(s) remain source-only because their registration or bounded member layout is unsupported or ambiguous.",
                placements.unparsed
            ),
        );
    }

    let foot_origin_placements =
        crate::design::decode::placement_construction::work_planes::foot_origin_placements(
            &design.design_sketch_placements,
            &design.design_parameter_scopes,
            &design.design_placement_constructions,
        );
    losses.extend(
        crate::design::decode::placement_construction::work_planes::bind(
            &mut design.design_parameter_scopes,
            &design.design_placement_constructions,
        ),
    );
    losses.extend(
        crate::design::decode::placement_construction::work_planes::class_pair_inferred_axis_losses(
            &design.design_parameter_scopes,
            &design.design_placement_constructions,
            &prereqs.design_work_plane_inferred_axes,
        ),
    );
    losses.extend(
        crate::design::decode::placement_construction::work_planes::bind_feature_names(
            scan,
            &mut design.design_parameter_scopes,
        ),
    );
    losses.extend(
        crate::design::decode::placement_construction::cylinders::bind(
            &mut design.design_parameter_scopes,
            &design.design_placement_constructions,
        ),
    );
    losses.extend(
        crate::design::decode::placement_construction::spheres::bind(
            &mut design.design_parameter_scopes,
            &design.design_placement_constructions,
        ),
    );
    crate::design::decode::operands::work_constructions::bind_work_point_input_carriers(
        scan,
        &mut design.design_parameter_scopes,
        &design.design_record_headers,
        &prereqs.construction_recipes,
        &design.design_edge_operands,
        &design.sketch_points,
    )?;
    crate::design::decode::operands::work_constructions::bind_hole_location_sketch_points(
        scan,
        &mut design.design_parameter_scopes,
        &design.design_record_headers,
        &design.sketch_points,
    )?;
    crate::design::decode::operands::extrude_selections::bind_extrude_selection_geometry(
        &mut design.design_extrude_selection_members,
        &design.design_extrude_selection_groups,
        &design.design_parameter_scopes,
        &design.sketch_points,
        &design.sketch_curve_identities,
    );
    let dimension_inputs = crate::design::decode::dimension_frames::DimensionDecodeInputs {
        scan,
        placements: &design.design_sketch_placements,
        parameters: &prereqs.design_parameters,
        owners: &prereqs.design_parameter_owners,
        companions: &design.design_parameter_companions,
        scopes: &design.design_parameter_scopes,
        headers: &design.design_record_headers,
        points: &design.sketch_points,
        curves: &design.sketch_curve_identities,
    };
    design.design_dimension_locus_pairs =
        crate::design::decode::dimension_frames::decode_dimension_locus_pairs(&dimension_inputs)?
            .try_into()
            .map_err(|error: String| CodecError::malformed(format_args!("{error}")))?;
    design.design_dimension_annotation_frames =
        crate::design::decode::dimension_frames::decode_dimension_annotation_frames(
            &dimension_inputs,
            &prereqs.design_entity_headers,
        )?;
    design.design_dimension_presentation_frames =
        crate::design::decode::dimension_frames::decode_dimension_presentation_frames(
            &dimension_inputs,
            &prereqs.design_entity_headers,
        )?;
    design.design_dimension_locus_groups =
        crate::design::decode::dimension_frames::decode_dimension_locus_groups(
            &dimension_inputs,
            &prereqs.design_entity_headers,
        )?;
    design.design_dimension_null_locus_pairs =
        crate::design::decode::dimension_frames::decode_dimension_null_locus_pairs(
            &dimension_inputs,
            &design.design_dimension_locus_pairs,
            &design.design_dimension_locus_groups,
        )?
        .try_into()
        .map_err(|error: String| CodecError::malformed(format_args!("{error}")))?;
    crate::design::dimensions::remove_dimension_frame_relations(
        &mut design.sketch_relations,
        &design.design_dimension_locus_pairs,
        &design.design_dimension_locus_groups,
        &design.design_dimension_null_locus_pairs,
    );
    crate::design::dimensions::bind_dimension_loci(
        crate::design::dimensions::DimensionLocusInputs {
            placements: &design.design_sketch_placements,
            owners: &prereqs.design_parameter_owners,
            pairs: &design.design_dimension_locus_pairs,
            groups: &design.design_dimension_locus_groups,
            annotation_frames: &design.design_dimension_annotation_frames,
            null_pairs: &design.design_dimension_null_locus_pairs,
        },
        &mut design.sketch_points,
        &mut design.sketch_curve_identities,
    )?;
    design.design_body_bounds = pre_body_bounds;
    let configurations =
        crate::design::configurations::decode_configurations(ctx, scan, &mut given_up)?;
    design.design_configurations = configurations.documents;
    design.configuration_roots_unbound = configurations.unbound_roots;
    design
        .design_sheet_metal_settings
        .clone_from(&prereqs.design_sheet_metal_settings);
    given_up.extend(crate::design::decode::record::give_up_frames(
        ctx,
        scan,
        prereqs.design_sheet_metal_settings_given_up.iter().cloned(),
    )?);
    let projection_parameters = crate::design::decode::parameters::parameters_for_projection(
        &prereqs.design_parameters,
        &prereqs.design_parameter_owner_unparsed,
    );
    losses.extend(
        crate::design::decode::operands::extrude_extent::report_missing_terminations(
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
        ),
    );
    crate::history::sheet_metal::bind(
        &mut design.design_parameter_scopes,
        &design.design_edge_operands,
        &design.design_sheet_metal_settings,
        &design.asm_histories,
    );
    let mut derived_snapshots = crate::history::history_bodies::derived_base_snapshots(
        ctx,
        scan,
        &mut design.design_parameter_scopes,
        &design.asm_histories,
        &prereqs.design_body_bindings,
        &mut losses,
    )?;
    let projected = crate::design::feature_project::project_parameter_design_with_edge_identities(
        ctx,
        &crate::design::feature_project::ProjectInputs {
            native: &projection_parameters,
            source_parameters: &prereqs.design_parameters,
            owners: &prereqs.design_parameter_owners,
            scopes: &design.design_parameter_scopes,
            timelines,
            construction_groups: &design.design_construction_operand_groups,
            fillet_radius_groups: &design.design_fillet_radius_groups,
            edge_operands: &design.design_edge_operands,
            edge_identity_operands: &design.design_edge_identity_operands,
            edge_treatment_vertex_operands: &design.design_edge_treatment_vertex_operands,
            entity_selection_operands: &design.design_entity_selection_operands,
            design_types: &prereqs.design_types,
            curve_identities: &design.sketch_curve_identities,
            face_operands: &design.design_face_operands,
            face_source_groups: &design.design_face_source_groups,
            body_recipe_operands: &design.design_body_recipe_operands,
            placements: &design.design_sketch_placements,
            foot_origin: Some(&foot_origin_placements),
            placement_constructions: &design.design_placement_constructions,
            body_bindings: &prereqs.design_body_bindings,
            component_naming_spaces: &prereqs.design_component_naming_spaces,
            histories: &design.asm_histories,
            face_boundaries: &design.asm_face_boundaries,
            sheet_metal_settings: &design.design_sheet_metal_settings,
            construction_recipes: &prereqs.construction_recipes,
            persistent_subentity_tags: geometry.persistent_subentity_tags,
        },
    )?;
    losses.extend(
        crate::design::decode::operands::construction_groups::construction_closing_flag_losses(
            &design.design_construction_operand_groups,
        ),
    );
    losses.extend(projected.unruled_flange_thickness_loss());
    losses.extend(projected.projection_losses);
    losses.extend(
        crate::design::decode::operands::fillets::fixed_fillet_assignment_losses(
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
        ),
    );
    losses.extend(
        crate::design::decode::operands::fillets::fillet_set_list_losses(
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_fillet_radius_groups,
            &prereqs.design_parameter_owners,
        ),
    );
    model.features = projected.features;
    model.parameters = projected.parameters;
    if projected.unordered_parameter_scopes != 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::ParameterOrderBudgetExceeded,
            format_args!(
                "{} Design parameter owner scope(s) keep their unique ordinal slots and drop their same-scope dependency edges because ordering exceeded the local work cap PARAMETER_ORDER_WORK ({}).",
                projected.unordered_parameter_scopes,
                crate::design::feature_project::PARAMETER_ORDER_WORK,
            ),
        );
    }
    let tails = crate::design::decode::body_reference_tails::decode(ctx, scan)?;
    design.design_body_reference_tails = tails.records;
    let body_tail_nodes = tails.nodes;
    if tails.unparsed != 0 {
        push_loss_vec(
            &mut losses,
            F3dLossCode::BodyReferenceTailUntyped,
            format_args!(
                "{} whole-body reference tail(s) remain source-only because no complete standard reference-run frame was admitted.",
                tails.unparsed
            ),
        );
    }

    let indices = crate::design::decode::sheet_metal_settings::linked_record_indices(
        &design.design_sheet_metal_settings,
    );
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    design.design_surface_trim_operations =
        crate::design::decode::surface_trim::decode_surface_trim_operations(
            scan,
            &design.design_parameter_scopes,
        )?;
    crate::design::feature_project::bind_surface_trim_cell_selections(
        &mut model.features,
        &design.design_parameter_scopes,
        &design.design_surface_trim_operations,
        &mut losses,
    );
    super::mesh_import::bind_features(
        ctx,
        scan,
        &mut model.features,
        &design.design_parameter_scopes,
        geometry.mesh_projection,
        &mut losses,
    )?;

    let mut forms = crate::design::feature_project::form_cages::FormProjection::new(scan);
    forms.project(
        ctx,
        &design.design_parameter_scopes,
        &mut model.features,
        geometry.subds,
        &mut losses,
    )?;
    for scope in &mut design.design_parameter_scopes {
        scope.form_cages = forms.cages.remove(&scope.id).unwrap_or_default();
    }
    let canvas_assets = crate::design::decode::canvas::project_canvas_images(
        ctx,
        scan,
        &design.design_parameter_scopes,
        &design.design_canvas_images,
        &mut model.features,
    )?;
    extend_design_assets(geometry.assets, &mut model.assets, canvas_assets)?;
    let decal_assets = crate::design::decode::decal::project_decal_images(
        ctx,
        scan,
        &design.design_parameter_scopes,
        &design.design_decal_images,
        crate::design::decode::decal::DecalTargets {
            groups: &design.design_construction_operand_groups,
            operands: &design.design_body_recipe_operands,
        },
        &mut model.features,
        &mut losses,
    )?;
    extend_design_assets(geometry.assets, &mut model.assets, decal_assets)?;
    let mut scope_histories = crate::history::scope_histories::bind_scope_histories(
        &design.design_parameter_scopes,
        &prereqs.design_body_bindings,
        &design.design_body_recipe_operands,
        crate::history::edge_recipe_scope::Sources {
            operands: &design.design_edge_operands,
            recipes: &prereqs.construction_recipes,
            tags: geometry.persistent_subentity_tags,
        },
        &design.asm_histories,
        &mut losses,
    );
    let _lineage_scopes = crate::history::compact_lineage::bind(
        crate::history::compact_lineage::Inputs {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            identities: &design.design_construction_operand_identities,
            operands: &design.design_edge_identity_operands,
            recipes: &design.design_body_recipe_operands,
            owners: &owner_sources,
            histories: &design.asm_histories,
        },
        &mut scope_histories,
    );
    let mut edge_groups = crate::design::edge_resolve::group_edges::resolve(
        ctx,
        crate::design::edge_resolve::group_edges::Sources {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            radius_groups: &design.design_fillet_radius_groups,
            operands: &design.design_edge_operands,
            identities: &design.design_edge_identity_operands,
            vertices: &design.design_edge_treatment_vertex_operands,
            owners: &prereqs.design_parameter_owners,
            parameters: &prereqs.design_parameters,
            boundaries: &design.asm_face_boundaries,
        },
        &design.asm_histories,
        &mut losses,
    )?;
    let fillet_bindings = crate::history::fillet_blends::bind_treatment_edges(
        &mut edge_groups.treatments,
        &mut design.asm_histories,
        &scope_histories,
    );
    losses.extend(fillet_bindings.notes);
    // A fillet or chamfer that took the one history in which its edges
    // resolve reads its input topology and outputs from that history.
    scope_histories.extend(fillet_bindings.inferred_scope_histories);
    crate::design::edge_resolve::fragment_fallback::apply(
        &mut edge_groups.treatments,
        &design.design_edge_operands,
        &design.design_edge_identity_operands,
        &design.asm_face_boundaries,
        &mut losses,
    );
    let edge_groups = edge_groups.into_groups();
    crate::design::edge_resolve::arena::copy_treatments(&mut model.features, &edge_groups);
    crate::design::edge_resolve::group_edges::bind(
        &mut design.design_construction_operand_groups,
        &edge_groups,
        &design.design_edge_operands,
        &design.design_edge_identity_operands,
    );
    model.feature_input_topologies =
        crate::history::input_topologies::project_feature_input_topologies_with_senses(
            &model.features,
            &design.design_parameter_scopes,
            &mut design.asm_histories,
            &design.design_edge_operands,
            &scope_histories,
            &chamfer_senses,
        );
    let mut bound_outputs = crate::history::feature_outputs::bind_feature_outputs(
        &mut model.features,
        &design.design_parameter_scopes,
        &mut design.asm_histories,
        geometry.bodies,
        &scope_histories,
        geometry.primary_brep,
    )?;
    losses.extend(bound_outputs.losses);
    for scope in &mut design.design_parameter_scopes {
        scope.output_bodies = bound_outputs.bodies.remove(&scope.id).unwrap_or_default();
    }
    let feature_ids = model
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect::<std::collections::HashSet<_>>();
    derived_snapshots.retain(|snapshot| {
        snapshot
            .produced_by
            .as_ref()
            .is_some_and(|id| feature_ids.contains(id))
    });
    let snapshot_ids = derived_snapshots
        .iter()
        .map(|snapshot| &snapshot.id)
        .collect::<std::collections::HashSet<_>>();
    for scope in &mut design.design_parameter_scopes {
        if let Some(source) = &mut scope.derived_base_source {
            if source
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| !snapshot_ids.contains(&snapshot.history_body))
            {
                source.snapshot = None;
            }
        }
    }
    let loft_result_kinds = crate::history::history_bodies::loft_result_kinds(
        ctx,
        scan,
        crate::history::history_bodies::Inputs {
            features: &model.features,
            scopes: &design.design_parameter_scopes,
            histories: &design.asm_histories,
            bindings: &scope_histories,
            primary_brep: geometry.primary_brep,
            groups: &design.design_construction_operand_groups,
            operands: &design.design_body_recipe_operands,
            recipes: &prereqs.construction_recipes,
        },
        &mut losses,
    );
    crate::history::feature_outputs::bind_sweep_result_modes(&mut model.features, geometry.bodies);
    losses.extend(crate::history::loft_solid::bind(
        &mut model.features,
        &loft_result_kinds,
        geometry.bodies,
    ));
    losses.extend(crate::design::feature_project::sweep_fallback::project(
        &mut model.features,
        &crate::design::feature_project::sweep_fallback::Inputs {
            scan: inputs.scan,
            ctx,
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            owners: &prereqs.design_parameter_owners,
            parameters: &prereqs.design_parameters,
            edges: &design.design_edge_operands,
            edge_identities: &design.design_edge_identity_operands,
            faces: &design.design_face_operands,
        },
        &bound_outputs.sweep_kinds,
    )?);
    losses.extend(crate::history::pipe_section::projection::project(
        scan,
        &prereqs.design_types,
        &design.design_record_headers,
        &mut model.features,
        &crate::history::pipe_section::PipeSectionInputs {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            owners: &prereqs.design_parameter_owners,
            bodies: geometry.bodies,
            regions: geometry.regions,
            faces: geometry.faces,
            surfaces: geometry.surfaces,
            linear_tolerance: geometry.tolerances.linear.get(),
        },
    )?);
    let body_selection_inputs = crate::history::body_selections::FeatureBodySelectionInputs {
        scopes: &design.design_parameter_scopes,
        groups: &design.design_construction_operand_groups,
        body_recipe_operands: &design.design_body_recipe_operands,
        construction_recipes: &prereqs.construction_recipes,
        persistent_design_links: geometry.persistent_design_links,
        histories: &design.asm_histories,
        scope_histories: &scope_histories,
        bodies: geometry.bodies,
        regions: geometry.regions,
        shells: geometry.shells,
        faces: geometry.faces,
        body_tail_nodes: &body_tail_nodes,
        body_bindings: &prereqs.design_body_bindings,
    };
    let (selection_losses, operand_refusals) =
        crate::history::body_selections::bind_feature_body_selections_with_refusals(
            &mut model.features,
            &body_selection_inputs,
        );
    losses.extend(selection_losses);
    let (tool_losses, replaced_tools, tool_results) = crate::history::combine_history_tools::bind(
        &mut model.features,
        &design.design_parameter_scopes,
        &prereqs.design_body_bindings,
        (&design.asm_histories, &scope_histories),
    );
    losses.extend(tool_losses);
    losses.extend(
        crate::history::body_selections::native_combine_operand_refusal_notes(
            &model.features,
            operand_refusals,
        ),
    );
    model
        .feature_result_topologies
        .extend(crate::history::bind_generated_body_selections(
            &mut model.features,
            &body_selection_inputs,
            &scope_histories,
            geometry.primary_brep,
            &mut losses,
        ));
    losses.extend(crate::history::combine_history_tools::apply_result_states(
        &mut model.features,
        &mut model.feature_result_topologies,
        (tool_results, replaced_tools),
    ));
    crate::history::tail_generated_bodies::bind(
        &mut model.features,
        &body_selection_inputs,
        &model.feature_result_topologies,
    );
    losses.extend(crate::history::tail_bodies::unbound_tail_notes(
        &model.features,
        &body_selection_inputs,
    ));

    // After the body selections: a Split names its input-state bodies there.
    let (history_bodies, remaining_work) = crate::history::history_bodies::fill(
        ctx,
        scan,
        crate::history::history_bodies::Inputs {
            features: &model.features,
            scopes: &design.design_parameter_scopes,
            histories: &design.asm_histories,
            bindings: &scope_histories,
            primary_brep: geometry.primary_brep,
            groups: &design.design_construction_operand_groups,
            operands: &design.design_body_recipe_operands,
            recipes: &prereqs.construction_recipes,
        },
        geometry.bodies,
        derived_snapshots,
        &mut losses,
    )?;
    model.history_bodies = history_bodies;
    design.history_body_consumers.remaining_work = remaining_work;
    crate::history::body_writers::attach(
        &model.features,
        (&design.design_parameter_scopes, &design.asm_histories),
        &scope_histories,
        &mut model.feature_input_topologies,
    );
    losses.extend(
        crate::history::face_selections::bind_feature_face_selections(
            &mut model.features,
            &mut model.feature_input_topologies,
            crate::history::face_selections::FeatureFaceSelectionInputs {
                scopes: &design.design_parameter_scopes,
                groups: &design.design_construction_operand_groups,
                operands: &design.design_face_operands,
                entity_operands: &design.design_entity_selection_operands,
                body_recipe_operands: &design.design_body_recipe_operands,
                histories: &mut design.asm_histories,
                scope_histories: &scope_histories,
            },
        ),
    );
    losses.extend(crate::history::thread_face::bind(
        &mut model.features,
        &crate::history::thread_face::Inputs {
            scopes: &design.design_parameter_scopes,
            topologies: &model.feature_input_topologies,
            histories: &design.asm_histories,
            faces: geometry.faces,
            primary_brep: geometry.primary_brep,
        },
    ));
    losses.extend(crate::design::feature_project::shell_fallback::project(
        &mut model.features,
        &crate::design::feature_project::shell_fallback::Inputs {
            scan,
            ctx,
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            owners: &prereqs.design_parameter_owners,
            parameters: &prereqs.design_parameters,
            faces: &design.design_face_operands,
        },
    )?);
    crate::history::path_selections::bind_feature_path_selections(
        &mut model.features,
        &design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        &design.design_entity_selection_operands,
    );
    crate::design::feature_project::revolve::bind_revolve_face_axes(
        &mut model.features,
        &design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        &design.design_entity_selection_operands,
        &design.design_face_operands,
        (geometry.faces, geometry.surfaces),
        &prereqs.design_types,
    );
    let planar = crate::design::sketch_project::project_sketch_design(
        ctx,
        &crate::design::sketch_project::SketchProjectInputs::new(
            &design.design_sketch_placements,
            &design.sketch_points,
            &design.sketch_curve_identities,
            &design.sketch_relations,
            &design.sketch_texts,
        )
        .with_foot_origin(&foot_origin_placements),
        geometry.tolerances.linear.get(),
    )?;
    model.sketches = planar.sketches;
    model.sketch_entities = planar.entities;
    let unprofiled_at = losses.len();
    let unprofiled = planar.unprofiled;
    let spatial = crate::design::sketch_project::project_spatial_sketch_design(
        ctx,
        (&design.design_sketch_placements, &foot_origin_placements),
        &design.sketch_points,
        &design.sketch_curve_identities,
        &design.sketch_surfaces,
        &design.sketch_relations,
        crate::design::feature_project::SpatialProfileSearch {
            linear_tolerance: geometry.tolerances.linear.get(),
            work: crate::design::feature_project::SPATIAL_PROFILE_SEARCH_WORK,
        },
    )?;
    model.spatial_sketches = spatial.sketches;
    model.spatial_sketch_entities = spatial.entities;
    losses.extend(spatial.losses);
    crate::design::datum::arena::bind_work_point_sketch_point_constructions(
        &mut model.features,
        &design.design_parameter_scopes,
        &model.sketch_entities,
        &model.spatial_sketch_entities,
    );
    crate::design::feature_project::hole::bind_hole_sketch_point_profiles(
        &mut model.features,
        &design.design_parameter_scopes,
        &model.sketch_entities,
    );
    let mut extrusions = crate::design::extrusions::read(
        ctx,
        &design.design_parameter_scopes,
        &crate::design::extrusions::Sources {
            timelines,
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_operands,
            placements: &design.design_sketch_placements,
            owners: &prereqs.design_parameter_owners,
            parameters: &projection_parameters,
        },
    )?;
    let mut revolutions = crate::design::revolutions::read(
        &design.design_parameter_scopes,
        &crate::design::revolutions::Sources {
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_operands,
            axes: crate::design::feature_project::revolve::AxisSources {
                edges: &design.design_edge_operands,
                entities: &design.design_entity_selection_operands,
                placements: &design.design_sketch_placements,
                curves: &design.sketch_curve_identities,
                foot_origin: &foot_origin_placements,
                types: &prereqs.design_types,
            },
            body: (geometry.faces, geometry.surfaces),
        },
    );
    losses.extend(
        crate::design::sketch_text_extrude::bind_sketch_text_extrude_profiles(
            &mut extrusions,
            &design.sketch_text_extrude_candidates,
            &design.sketch_texts,
            &model.sketch_entities,
        ),
    );
    crate::design::feature_project::sweep_loft::bind_loft_sketch_point_sections(
        &mut model.features,
        &crate::design::feature_project::LoftPointSources {
            groups: &design.design_construction_operand_groups,
            entity_operands: &design.design_entity_selection_operands,
            sketch_points: &design.sketch_points,
            sketches: &model.sketches,
            sketch_entities: &model.sketch_entities,
        },
    );
    let profile_work = crate::design::geometry::ProfileGeometryWork::new();
    crate::design::profile_select::bind_sweep_sketch_selections(
        &mut model.features,
        &crate::design::profile_select::SketchCurveSelectionResolution {
            scopes: &design.design_parameter_scopes,
            profile_curves: &design.design_profile_curve_selections,
            groups: &design.design_construction_operand_groups,
            operands: &design.design_entity_selection_operands,
            placements: &design.design_sketch_placements,
            curve_identities: &design.sketch_curve_identities,
            sketches: &model.sketches,
            sketch_entities: &model.sketch_entities,
            spatial_sketches: &model.spatial_sketches,
            spatial_sketch_entities: &model.spatial_sketch_entities,
        },
    )?;
    crate::design::profile_select::bind_split_face_sketch_selections(
        &mut model.features,
        &crate::design::profile_select::SketchCurveSelectionResolution {
            scopes: &design.design_parameter_scopes,
            profile_curves: &design.design_profile_curve_selections,
            groups: &design.design_construction_operand_groups,
            operands: &design.design_entity_selection_operands,
            placements: &design.design_sketch_placements,
            curve_identities: &design.sketch_curve_identities,
            sketches: &model.sketches,
            sketch_entities: &model.sketch_entities,
            spatial_sketches: &model.spatial_sketches,
            spatial_sketch_entities: &model.spatial_sketch_entities,
        },
    );
    crate::design::profile_select::bind_path_pattern_sketch_selections(
        &mut model.features,
        &crate::design::profile_select::SketchCurveSelectionResolution {
            scopes: &design.design_parameter_scopes,
            profile_curves: &design.design_profile_curve_selections,
            groups: &design.design_construction_operand_groups,
            operands: &design.design_entity_selection_operands,
            placements: &design.design_sketch_placements,
            curve_identities: &design.sketch_curve_identities,
            sketches: &model.sketches,
            sketch_entities: &model.sketch_entities,
            spatial_sketches: &model.spatial_sketches,
            spatial_sketch_entities: &model.spatial_sketch_entities,
        },
    );
    crate::design::profile_select::bind_surface_trim_sketch_selections(
        &mut model.features,
        &crate::design::profile_select::SketchCurveSelectionResolution {
            scopes: &design.design_parameter_scopes,
            profile_curves: &design.design_profile_curve_selections,
            groups: &design.design_construction_operand_groups,
            operands: &design.design_entity_selection_operands,
            placements: &design.design_sketch_placements,
            curve_identities: &design.sketch_curve_identities,
            sketches: &model.sketches,
            sketch_entities: &model.sketch_entities,
            spatial_sketches: &model.spatial_sketches,
            spatial_sketch_entities: &model.spatial_sketch_entities,
        },
    );
    losses.extend(
        crate::design::profile_select::bind_loft_and_revolve_sketch_selections(
            ctx,
            &profile_work,
            scan,
            &mut design.design_construction_operand_groups,
            &design.design_record_headers,
            &crate::design::profile_select::SketchProfileResolution {
                profile_curves: &design.design_profile_curve_selections,
                entities: &prereqs.design_entity_headers,
                entity_selection_operands: &design.design_entity_selection_operands,
                placements: &design.design_sketch_placements,
                curve_identities: &design.sketch_curve_identities,
                sketches: &model.sketches,
                sketch_entities: &model.sketch_entities,
                spatial_sketches: &model.spatial_sketches,
                spatial_sketch_entities: &model.spatial_sketch_entities,
                linear_tolerance: geometry.tolerances.linear.get(),
                angular_tolerance: geometry.tolerances.angular.get(),
            },
            (
                &design.design_parameter_scopes,
                &mut revolutions,
                &mut model.features,
            ),
        )?,
    );
    crate::design::revolutions::orient(
        &mut revolutions,
        &model.sketches,
        &model.sketch_entities,
        (
            geometry.tolerances.linear.get(),
            geometry.tolerances.angular.get(),
        ),
    );
    crate::design::feature_project::revolve::orient_revolve_axes(
        &mut model.features,
        &design.design_parameter_scopes,
        &model.sketches,
        &model.sketch_entities,
        (
            geometry.tolerances.linear.get(),
            geometry.tolerances.angular.get(),
        ),
    );
    crate::design::feature_project::sketch_geometry::bind_sketch_feature_geometry(
        &mut model.features,
        &design.design_parameter_scopes,
        &design.design_sketch_placements,
        &model.sketches,
        &model.spatial_sketches,
    )?;
    super::mesh_operations::bind_features(
        ctx,
        scan,
        &mut model.features,
        super::mesh_operations::MeshOperationInputs {
            scopes: &design.design_parameter_scopes,
            owners: &prereqs.design_parameter_owners,
            parameters: &prereqs.design_parameters,
            placements: &design.design_sketch_placements,
            sketches: &model.sketches,
            foot_origin: &foot_origin_placements,
        },
        &mut losses,
    )?;
    super::mesh_operations::convert::bind_features(
        ctx,
        scan,
        &mut model.features,
        &design.design_parameter_scopes,
        &mut losses,
    )?;
    super::mesh_operations::combine::bind_features(
        ctx,
        scan,
        &mut model.features,
        &design.design_parameter_scopes,
        &mut losses,
    )?;
    super::mesh_operations::separate::bind_features(
        ctx,
        scan,
        &mut model.features,
        &design.design_parameter_scopes,
        &mut losses,
    )?;
    super::mesh_operations::tessellate::bind_features(
        ctx,
        scan,
        &mut model.features,
        &super::mesh_operations::tessellate::TessellateInputs {
            scopes: &design.design_parameter_scopes,
            owners: &prereqs.design_parameter_owners,
            parameters: &prereqs.design_parameters,
        },
        &mut losses,
    )?;
    super::mesh_operations::plane_cut::bind_features(
        ctx,
        scan,
        &mut model.features,
        &design.design_parameter_scopes,
        &mut losses,
    )?;
    losses.extend(crate::design::sketch_names::bind_sketch_names(
        &model.features,
        &design.design_parameter_scopes,
        &design.design_sketch_placements,
        &mut model.sketches,
        &mut model.spatial_sketches,
    ));
    model.spatial_sketch_constraints =
        crate::design::sketch_project::project_spatial_sketch_constraints(
            &design.design_sketch_placements,
            &design.sketch_relations,
            &design.sketch_points,
            &design.sketch_curve_identities,
            &design.sketch_surfaces,
            &model.spatial_sketch_entities,
        );
    losses.extend(
        crate::design::profile_select::face_profile_sets::bind_extrude_face_profile_sets(
            &mut extrusions,
            &crate::design::profile_select::face_profile_sets::FaceProfileSetResolution {
                groups: &design.design_construction_operand_groups,
                operands: &design.design_face_operands,
                histories: &design.asm_histories,
                scope_histories: &scope_histories,
                linear_tolerance: geometry.tolerances.linear.get(),
                ctx,
            },
        )?,
    );
    losses.extend(
        crate::design::profile_select::bind_extrude_profile_selections(
            &mut extrusions,
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &design.design_extrude_selection_groups,
                members: &design.design_extrude_selection_members,
                sketches: &model.sketches,
                curve_resolution: &crate::design::profile_select::SketchCurveSelectionResolution {
                    scopes: &design.design_parameter_scopes,
                    profile_curves: &design.design_profile_curve_selections,
                    groups: &design.design_construction_operand_groups,
                    operands: &design.design_entity_selection_operands,
                    placements: &design.design_sketch_placements,
                    curve_identities: &design.sketch_curve_identities,
                    sketches: &model.sketches,
                    sketch_entities: &model.sketch_entities,
                    spatial_sketches: &model.spatial_sketches,
                    spatial_sketch_entities: &model.spatial_sketch_entities,
                },
                resolution: crate::design::profile_select::ExtrudeProfileResolution {
                    entities: &model.sketch_entities,
                    spatial_sketches: &model.spatial_sketches,
                    spatial_entities: &model.spatial_sketch_entities,
                    histories: &design.asm_histories,
                    scope_histories: &scope_histories,
                    linear_tolerance: geometry.tolerances.linear.get(),
                    angular_tolerance: geometry.tolerances.angular.get(),
                    profile_work: &profile_work,
                    ctx,
                },
            },
        )?,
    );
    crate::design::extrusions::arena(&mut model.features, &extrusions);
    losses.extend(profile_work.losses());
    let unprofiled = crate::design::profile_select::unprofiled_region_losses(
        ctx,
        unprofiled,
        &model.sketches,
        &model.sketch_entities,
        geometry.tolerances.linear.get(),
    )?;
    losses.splice(
        unprofiled_at..unprofiled_at,
        crate::design::profile_select::unprofiled_curve_losses(
            unprofiled,
            &model.features,
            &model.sketch_entities,
        ),
    );
    let mut oriented_starts = crate::history::extrude_start_offset::orient_historical_starts(
        &mut model.features,
        &model.sketches,
        &design.design_parameter_scopes,
        &scope_histories,
        &design.asm_histories,
        geometry.tolerances.angular.get(),
    );
    let (targets, target_losses) = crate::history::extrude_target::bind(
        &extrusions,
        &model.sketches,
        &mut crate::history::extrude_target::Inputs {
            groups: &design.design_construction_operand_groups,
            operands: &mut design.design_face_operands,
            histories: &design.asm_histories,
            scope_histories: &scope_histories,
            linear_tolerance: geometry.tolerances.linear.get(),
            angular_tolerance: geometry.tolerances.angular.get(),
        },
    )?;
    losses.extend(target_losses);
    crate::history::extrude_target::arena(&mut model.features, &targets);
    design.history_body_consumers.tails = crate::history::body_history_tail::collect(
        &model.features,
        &design.asm_histories,
        &bound_outputs.placements,
        geometry.primary_brep,
    );
    let mut extrude_face_resolution = crate::design::face_resolve::ExtrudeFaceResolution {
        faces: geometry.faces,
        surfaces: geometry.surfaces,
        groups: &design.design_construction_operand_groups,
        operands: &mut design.design_face_operands,
        linear_tolerance: geometry.tolerances.linear.get(),
        angular_tolerance: geometry.tolerances.angular.get(),
    };
    crate::design::face_resolve::bind_extrude_start_planes(
        &mut model.features,
        &model.sketches,
        &mut extrude_face_resolution,
        &mut oriented_starts,
    );
    losses.extend(
        crate::history::extrude_start_offset::unoriented_start_losses(
            &model.features,
            &oriented_starts,
        ),
    );
    crate::design::face_resolve::bind_extrude_target_faces(
        &mut model.features,
        &model.sketches,
        &mut extrude_face_resolution,
    );
    model.sketch_constraints = crate::design::constraints::project_sketch_constraints(
        ctx,
        &design.design_sketch_placements,
        &prereqs.design_parameters,
        (
            &design.sketch_points,
            &design.sketch_curve_identities,
            &design.sketch_texts,
        ),
        &design.sketch_relations,
        &model.sketch_entities,
    )?;
    let constraint_inputs = crate::design::dimensions::DimensionConstraintInputs {
        placements: &design.design_sketch_placements,
        parameters: &prereqs.design_parameters,
        owners: &prereqs.design_parameter_owners,
        pairs: &design.design_dimension_locus_pairs,
        groups: &design.design_dimension_locus_groups,
        annotation_frames: &design.design_dimension_annotation_frames,
        null_pairs: &design.design_dimension_null_locus_pairs,
        companions: &design.design_parameter_companions,
        recipe_records: &design.design_dimension_recipe_records,
        points: &design.sketch_points,
        curves: &design.sketch_curve_identities,
        entities: &model.sketch_entities,
    };
    let dimension_constraints = if design.design_dimension_presentation_frames.is_empty() {
        crate::design::dimensions::project_dimension_constraints(
            &constraint_inputs,
            &model.spatial_sketches,
            geometry.tolerances.linear.get(),
        )
    } else {
        crate::design::dimensions::project_dimension_constraints_with_presentations(
            &constraint_inputs,
            &design.design_dimension_presentation_frames,
            &model.spatial_sketches,
            geometry.tolerances.linear.get(),
        )
    };
    model.sketch_constraints.extend(dimension_constraints);
    crate::design::dimensions::mark_driven_parameters(
        &mut model.parameters,
        &constraint_inputs,
        &design.design_dimension_presentation_frames,
    );
    let spatial_dimension_constraints =
        crate::design::dimensions::project_spatial_dimension_constraints(
            &constraint_inputs,
            &model.spatial_sketches,
            &model.spatial_sketch_entities,
            geometry.tolerances.linear.get(),
        );
    model
        .spatial_sketch_constraints
        .extend(spatial_dimension_constraints);
    crate::design::dimensions::bind_offset_dimension_parameters(
        &mut model.sketch_constraints,
        &prereqs.design_parameters,
    );
    model.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    model
        .spatial_sketch_constraints
        .sort_by(|a, b| a.id.cmp(&b.id));
    crate::history::face_admission::admit_feature_input_faces(
        &mut model.features,
        &model.feature_input_topologies,
        geometry.faces,
        &mut losses,
    )?;
    let selected = crate::design::swept_selections::read(
        (&extrusions, &targets),
        &revolutions,
        &crate::design::swept_selections::Sources {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_operands,
            bodies: &design.design_body_recipe_operands,
            sketches: &model.sketches,
            entities: &model.sketch_entities,
        },
    )?;
    selected.state(
        &mut design.design_parameter_scopes,
        &mut design.design_construction_operand_groups,
    );
    crate::design::swept_selections::bind_operand_regions(
        &mut design.design_parameter_scopes,
        &crate::design::swept_selections::OperandSources {
            groups: &design.design_construction_operand_groups,
            placements: &design.design_sketch_placements,
            curves: &design.sketch_curve_identities,
            sketches: &model.sketches,
            entities: &model.sketch_entities,
        },
    );
    crate::history::input_states::bind(
        &mut design.design_parameter_scopes,
        &crate::history::input_states::Sources {
            groups: &design.design_construction_operand_groups,
            faces: &design.design_face_operands,
            edges: &design.design_edge_operands,
            identities: &design.design_edge_identity_operands,
            entities: &design.design_entity_selection_operands,
        },
        &mut design.asm_histories,
        &scope_histories,
    );
    if matches!(geometry.path, DesignPath::Geometry) {
        crate::history::discard_projection_caches(&mut design.asm_histories);
    }
    let occurrence_paths = crate::design::components::paths::LocalOccurrencePaths::new(
        &prereqs.design_component_occurrences,
        prereqs
            .xref_table()
            .map_or(&[], |table| table.references.as_slice()),
        products.definitions,
        products.occurrences,
        &design.design_parameter_scopes,
    );
    losses.extend(crate::design::position::bind_occurrences(
        &mut model.features,
        &design.design_parameter_scopes,
        &occurrence_paths,
    ));
    losses.extend(crate::design::components::paths::bind_feature_paths(
        &mut model.features,
        &occurrence_paths,
    ));
    losses.extend(crate::design::components::placed::read(
        &mut design.design_parameter_scopes,
        &model.features,
        &crate::design::components::placed::Sources {
            references: prereqs
                .xref_table()
                .map_or(&[], |table| table.references.as_slice()),
            paths: &occurrence_paths,
            carriers: &prereqs.design_component_occurrences,
            occurrences: products.occurrences,
        },
    ));
    crate::design::components::placed::arena(&mut model.features, &design.design_parameter_scopes)?;
    losses.extend(
        crate::design::components::project_copy_paste_transfer_features(
            &mut model.features,
            &design.design_parameter_scopes,
            &prereqs.design_component_occurrences,
            products.occurrences,
            products.definitions,
            products.component_definitions_by_record,
        ),
    );
    let mut types_by_stream = std::collections::HashMap::new();
    let bound_at_merge = design
        .design_parameter_scopes
        .iter()
        .filter(|scope| {
            let stream = crate::ids::native_stream(&scope.id).unwrap_or_default();
            let types = types_by_stream.entry(stream).or_insert_with(|| {
                stream
                    .strip_prefix("f3d:")
                    .and_then(crate::ids::decode_identity_key_component)
                    .map(|entry| {
                        crate::design::decode::meta::stream_types_by_entity(
                            &prereqs.design_types,
                            &entry,
                        )
                    })
                    .unwrap_or_default()
            });
            crate::design::decode::scopes::assembly_v3::joint_binds_after_merge(scope, types)
        })
        .map(|scope| scope.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let bound_now = products
        .assembly_joints
        .iter()
        .filter(|joint| {
            !joint
                .native_ref
                .as_deref()
                .is_some_and(|scope| bound_at_merge.contains(scope))
        })
        .cloned()
        .collect::<Vec<_>>();
    crate::design::assembly::bind_assembly_joint_features(&mut model.features, &bound_now);
    crate::history::input_topologies::retain_selected_edge_geometry(
        inputs.ctx,
        &model.features,
        &mut model.feature_input_topologies,
    )?;
    crate::history::input_topologies::retain_selected_face_owners(
        inputs.ctx,
        &model.features,
        &mut model.feature_input_topologies,
    )?;
    crate::history::input_topologies::retain_selected_face_geometry(
        inputs.ctx,
        &model.features,
        &mut model.feature_input_topologies,
    )?;
    losses.extend(
        crate::design::decode::operands::sketch_profiles::sketchless_profile_selection_losses(
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
            &model.features,
        )?,
    );
    let phase_one_headers = prereqs
        .design_record_headers
        .iter()
        .chain(&prereqs.design_owner_record_headers)
        .map(|header| header.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    design
        .design_record_headers
        .retain(|header| !phase_one_headers.contains(header.id.as_str()));
    design.history_body_consumers.bindings = scope_histories;
    Ok(DesignOutputs {
        native: design,
        model,
        losses,
        given_up,
    })
}

/// Indexed records named by parameter scopes: every scope reference and the
/// record named by a reference-bearing compact Thread trailer, which need not
/// occur in the scope reference table.
pub(super) fn scope_related_indices(
    scopes: &[crate::records::feature::scope::DesignParameterScope],
) -> Vec<(String, u32)> {
    collect_related_indices(scopes.iter().flat_map(|scope| {
        let stream = crate::ids::native_stream(&scope.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        let thread_trailer = scope
            .thread_construction()
            .and_then(|construction| construction.form.hole_reference())
            .map(|reference| reference.value.get());
        scope
            .reference_members()
            .values()
            .copied()
            .chain(thread_trailer)
            .chain(
                scope.joint_origin_frame().filter(|frame| frame.carrier.is_some())
                    .and_then(|_| scope.joint_origin_reference()),
            )
            .chain(scope.split_face_operation().filter(|operation| operation.carrier_frame.is_some()).and_then(|operation| operation.direction_reference.local_record_index()))
            .chain(scope.move_operation().map(|operation| operation.transform_record_index))
            .chain(scope.move_operation().and_then(|operation| operation.face_group.as_ref().map(|group| group.value)))
            .chain(
                scope
                    .path_pattern_settings()
                    .and_then(|settings| settings.settings_record_index),
            )
            .chain(
                scope
                    .occurrence_transfer
                    .as_ref()
                    .into_iter()
                    .flat_map(crate::records::feature::occurrence_transfer::DesignOccurrenceTransfer::record_indices),
            )
            .chain(scope.occurrence_transfer_intent.iter().flat_map(|intent| {
                [
                    intent.relation_record_index,
                    intent.occurrence_record_index,
                    intent.component_record_index.and_then(|index| u32::try_from(index).ok()),
                    intent.source_owner_component_record_index,
                    intent.target_owner_component_record_index,
                ]
                .into_iter()
                .flatten()
            }))
            .map(move |record_index| (stream, record_index))
    }))
}

/// Indexed records named by parameter owners: the scope, parameter and
/// companion records. The legacy owner forms store scope `0` as a sentinel
/// that names no record.
pub(super) fn owner_related_indices(
    owners: &[crate::records::parameters::DesignParameterOwner],
) -> Vec<(String, u32)> {
    collect_related_indices(owners.iter().flat_map(|owner| {
        let stream = crate::ids::native_stream(owner.id()).unwrap_or(crate::ids::DEFAULT_STREAM);
        [
            Some(owner.scope_record_index()).filter(|scope| *scope != 0),
            Some(owner.parameter_record_index()),
            Some(owner.companion_record_index()),
        ]
        .into_iter()
        .flatten()
        .map(move |record_index| (stream, record_index))
    }))
}

/// Counts, losses and owner sources that `extend_related_design_records`
/// returns beside the records it adds.
struct RelatedDesignOutcome {
    /// Construction tracking path references that stay source-only.
    untyped_tracking_paths: usize,
    /// Profile and edge-selection loss notes.
    losses: Vec<LossNote>,
    /// Sketch-container records given up as parts.
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    /// Source namespaces that compact construction owners select, by operand
    /// group id.
    owner_sources: HashMap<String, Vec<String>>,
}

fn extend_related_design_records(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    prereqs: &ProductPrereqs,
    timelines: &[DesignFeatureTimeline],
    geometry: &DesignGeometry<'_>,
    design: &mut DesignNative,
) -> Result<RelatedDesignOutcome, CodecError> {
    let indices = collect_related_indices(design.sketch_relations.iter().flat_map(|relation| {
        let scope = crate::ids::native_stream(&relation.id).unwrap_or(crate::ids::DEFAULT_STREAM);
        relation
            .all_member_indices()
            .map(move |record_index| (scope, record_index))
    }));
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    let indices = owner_related_indices(&prereqs.design_parameter_owners);
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    design.design_parameter_companions =
        crate::design::decode::parameters::decode_parameter_companions(
            scan,
            &prereqs.design_parameter_owners,
            &design.design_record_headers,
        )?;
    design.design_face_source_groups =
        crate::design::decode::operands::face_sources::decode_face_source_groups(
            ctx,
            scan,
            &prereqs.design_types,
            &design.design_parameter_scopes,
        )?;
    design.design_canvas_images =
        crate::design::decode::canvas::decode_canvas_images(scan, &design.design_parameter_scopes)?;
    design.design_decal_images =
        crate::design::decode::decal::decode_decal_images(scan, &design.design_parameter_scopes)?;
    crate::design::decode::operands::fillets::disambiguate_fixed_fillet_parameters(
        &mut design.design_parameter_scopes,
        &prereqs.design_parameter_owners,
    );
    let mut existing = design
        .design_record_headers
        .iter()
        .filter_map(|record| Some((crate::ids::native_stream(&record.id)?, record.record_index)))
        .collect::<std::collections::HashSet<_>>();
    let mut scope_headers = Vec::new();
    for scope in &design.design_parameter_scopes {
        let Some(stream) = crate::ids::native_stream(&scope.id) else {
            continue;
        };
        if !existing.contains(&(stream, scope.record_index)) {
            existing.insert((stream, scope.record_index));
            let id = format!("{stream}:design-record-header#{}", scope.byte_offset());
            scope_headers.push(crate::records::decal::DesignRecordHeader {
                id,
                record_index: scope.record_index,
                class_tag: scope.class_tag.clone(),
                byte_offset: scope.byte_offset(),
            });
        }
        if let Some(operation) = scope.copy_paste_bodies_operation() {
            if !existing.contains(&(stream, operation.relation_record_index)) {
                existing.insert((stream, operation.relation_record_index));
                let id = format!(
                    "{stream}:design-record-header#{}",
                    operation.relation_byte_offset()
                );
                scope_headers.push(crate::records::decal::DesignRecordHeader {
                    id,
                    record_index: operation.relation_record_index,
                    class_tag: operation.relation_class_tag.clone(),
                    byte_offset: operation.relation_byte_offset(),
                });
            }
        }
    }
    drop(existing);
    design.design_record_headers.extend(scope_headers);
    let indices = scope_related_indices(&design.design_parameter_scopes);
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    for scope in design
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.kind() == crate::records::feature::scope::DesignFeatureKind::MoveFace)
    {
        let Some(operation) = scope.move_operation() else {
            continue;
        };
        let invalid = || CodecError::malformed("MoveFace selected transform header is invalid");
        let start = usize::try_from(operation.form_offset)
            .ok()
            .and_then(|offset| offset.checked_sub(operation.relative_form_offset()?))
            .ok_or_else(invalid)?;
        let stream = crate::ids::native_stream(&scope.id).ok_or_else(invalid)?;
        let entry = scan
            .design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
            .ok_or_else(invalid)?;
        let bytes = scan.entry_bytes(&entry.name)?;
        let (tag, after_tag) =
            crate::bytes::lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)
                .ok_or_else(invalid)?;
        if cadmpeg_core::decode::View::u32_le_at(bytes, after_tag)
            != Some(operation.transform_record_index)
        {
            return Err(invalid());
        }
        let selected = DesignRecordHeader {
            id: format!("{stream}:design-record-header#{start}"),
            record_index: operation.transform_record_index,
            class_tag: tag.to_owned().try_into().map_err(|_| invalid())?,
            byte_offset: cadmpeg_core::decode::u64_from_index(start),
        };
        if let Some(header) = design.design_record_headers.iter_mut().find(|header| {
            crate::ids::native_stream(&header.id) == Some(stream)
                && header.record_index == selected.record_index
        }) {
            *header = selected;
        } else {
            design.design_record_headers.push(selected);
        }
    }
    design
        .design_record_headers
        .sort_by(|left, right| left.id.cmp(&right.id));
    crate::design::decode::deleted_members::mark_deleted_members(
        scan,
        &mut design.design_parameter_scopes,
        &mut design.design_record_headers,
    )?;
    crate::design::decode::derived_base::mark_derived_base_owners(
        scan,
        &mut design.design_parameter_scopes,
    )?;
    crate::design::decode::body_consumers::mark_join_consumed_bodies(
        scan,
        &prereqs.design_body_bindings,
        &mut design.design_parameter_scopes,
    )?;
    let mut profile_losses =
        crate::design::decode::operands::sketch_profiles::bind_sketch_profiles(
            scan,
            &mut design.design_parameter_scopes,
            &design.design_record_headers,
            &prereqs.design_entity_headers,
            &mut design.sketch_text_extrude_candidates,
        )?;
    design.design_construction_operand_groups =
        crate::design::decode::operands::construction_groups::decode_construction_operand_groups(
            scan,
            &mut design.design_parameter_scopes,
            &design.design_record_headers,
        )?;
    crate::design::decode::scopes::pipe::bind_constructions(
        scan,
        &crate::design::decode::scopes::pipe::PipeSources {
            types: &prereqs.design_types,
            headers: &design.design_record_headers,
            owners: &prereqs.design_parameter_owners,
            groups: &design.design_construction_operand_groups,
        },
        &mut design.design_parameter_scopes,
    )?;
    design.design_loft_legacy_body_carriers =
        crate::design::decode::operands::loft_carriers::decode_loft_legacy_body_carriers(
            scan,
            &design.design_parameter_scopes,
            &design.design_record_headers,
        )?;
    crate::design::decode::scopes::mirror::bind_mirror_constructions(
        ctx,
        scan,
        &mut design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        &design.design_record_headers,
        &prereqs.design_parameter_owners,
        &prereqs.construction_recipes,
    )?;
    design.design_extrude_selection_groups =
        crate::design::decode::operands::extrude_selections::decode_extrude_selection_groups(
            scan,
            &design.design_parameter_scopes,
            &design.design_record_headers,
        )?;
    let indices = collect_related_indices(
        design
            .design_extrude_selection_groups
            .iter()
            .flat_map(|group| {
                let stream =
                    crate::ids::native_stream(&group.id).unwrap_or(crate::ids::DEFAULT_STREAM);
                group
                    .members()
                    .iter()
                    .map(move |record_index| (stream, record_index.value))
            })
            .chain(
                design
                    .design_construction_operand_groups
                    .iter()
                    .flat_map(|group| {
                        let stream = crate::ids::native_stream(&group.id)
                            .unwrap_or(crate::ids::DEFAULT_STREAM);
                        group
                            .members()
                            .iter()
                            .map(|member| member.value)
                            .chain(
                                group
                                    .frame
                                    .trailing_records()
                                    .iter()
                                    .map(|record| &record.value)
                                    .flat_map(|record_index| {
                                        std::iter::once(*record_index)
                                            .chain(record_index.checked_add(1))
                                            .chain(record_index.checked_add(2))
                                            .chain(record_index.checked_add(3))
                                    }),
                            )
                            .chain(
                                group
                                    .frame
                                    .auxiliary_records
                                    .iter()
                                    .map(|record| &record.value)
                                    .flat_map(|record_index| {
                                        std::iter::once(*record_index)
                                            .chain(record_index.checked_add(1))
                                            .chain(record_index.checked_add(2))
                                    }),
                            )
                            .map(move |record_index| (stream, record_index))
                    }),
            ),
    );
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    crate::design::decode::operands::construction_groups::bind_construction_operand_trailing_records(
        scan,
        &mut design.design_construction_operand_groups,
        &design.design_record_headers,
    )?;
    crate::design::decode::operands::construction_groups::bind_construction_operand_paths(
        scan,
        &mut design.design_construction_operand_groups,
        &design.design_record_headers,
    )?;
    let (identities, untyped_tracking_paths) =
        crate::design::decode::operands::construction_groups::decode_construction_operand_identities(
            scan,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
        )?;
    design.design_construction_operand_identities = identities;
    let indices = collect_related_indices(
        crate::design::decode::operands::entity_selections::tracking_path_record_indices(
            &design.design_construction_operand_identities,
        ),
    );
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    let scopes = design
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| {
            Some((
                (crate::ids::native_stream(&scope.id)?, scope.record_index),
                scope,
            ))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let identified_groups = design
        .design_construction_operand_identities
        .iter()
        .filter_map(|identity| {
            Some((
                crate::ids::native_stream(&identity.id)?,
                identity.group_record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    design.design_edge_identity_operands =
        crate::design::decode::operands::edge_operands::decode_edge_identity_operands(
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
        )?;
    let identity_member_groups = design
        .design_edge_identity_operands
        .iter()
        .filter_map(|operand| {
            Some((
                crate::ids::native_stream(&operand.id)?,
                operand.group_record_index,
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    let decoded_groups = crate::design::decode::scopes::fillet_set::decoded_group_keys(
        &design.design_construction_operand_groups,
    );
    design.design_construction_operand_groups.retain(|group| {
        let Some(stream) = crate::ids::native_stream(&group.id) else {
            return true;
        };
        let scope = scopes.get(&(stream, group.scope_record_index)).copied();
        crate::design::decode::operands::face_operand_frames::construction_operand_group_is_retained(
            scope,
            identified_groups.contains(&(stream, group.record_index))
                || identity_member_groups.contains(&(stream, group.record_index)),
        )
    });
    design.design_fillet_radius_groups =
        crate::design::decode::operands::fillets::decode_fillet_radius_groups(
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &prereqs.design_parameter_owners,
            &prereqs.design_parameters,
        );
    let chamfer_set_conflicts = crate::design::decode::scopes::chamfer_set::chamfer_set_conflicts(
        &design.design_parameter_scopes,
        &prereqs.design_parameter_owners,
    );
    profile_losses.extend(
        crate::design::decode::scopes::chamfer_set::chamfer_set_conflict_loss(
            &chamfer_set_conflicts,
        ),
    );
    let fillet_set_conflicts =
        crate::design::decode::scopes::fillet_set::retain_consistent_fillet_sets(
            &mut design.design_parameter_scopes,
            &decoded_groups,
            &design.design_fillet_radius_groups,
            &prereqs.design_parameter_owners,
        );
    profile_losses.extend(
        crate::design::decode::scopes::fillet_set::fillet_set_conflict_loss(&fillet_set_conflicts),
    );
    crate::design::decode::operands::construction_groups::bind_lost_edge_groups(
        &mut design.design_construction_operand_groups,
        &design.design_construction_operand_identities,
        &design.lost_edge_references,
    );
    let indices = collect_related_indices(
        design
            .design_construction_operand_identities
            .iter()
            .flat_map(|identity| {
                let stream =
                    crate::ids::native_stream(&identity.id).unwrap_or(crate::ids::DEFAULT_STREAM);
                identity
                    .wrappers()
                    .iter()
                    .map(|wrapper| wrapper.record_index)
                    .chain(std::iter::once(identity.following_record_index()))
                    .map(move |record_index| (stream, record_index))
            })
            .chain(
                design
                    .design_construction_operand_groups
                    .iter()
                    .filter_map(|group| {
                        let stream = crate::ids::native_stream(&group.id)?;
                        Some(
                            group
                                .members()
                                .iter()
                                .map(|member| member.value)
                                .map(move |record_index| (stream, record_index)),
                        )
                    })
                    .flatten(),
            ),
    );
    append_related_record_headers(scan, &mut design.design_record_headers, &indices)?;
    design.design_extrude_selection_members =
        crate::design::decode::operands::extrude_selections::decode_extrude_selection_members(
            scan,
            &design.design_parameter_scopes,
            &design.design_extrude_selection_groups,
            &design.design_record_headers,
        )?;
    design.design_entity_selection_operands =
        crate::design::decode::operands::entity_selections::decode_entity_selection_operands(
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
        )?;
    design.design_profile_curve_selections =
        crate::design::decode::operands::sketch_profiles::decode_profile_curve_selections(
            ctx,
            scan,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
        )?;
    crate::history::selection::bind_entity_selection_history(
        &mut design.design_entity_selection_operands,
        &design.design_parameter_scopes,
        &design.asm_histories,
    );
    crate::history::selection::bind_hole_selection_history(
        &mut design.design_parameter_scopes,
        &design.asm_histories,
    );
    design.design_body_recipe_operands =
        crate::design::decode::operands::body_recipes::decode_body_recipe_operands(
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
            &prereqs.construction_recipes,
        )?;
    crate::design::decode::operands::extrude_roles::release_extrude_body_target_groups(
        &mut design.design_construction_operand_groups,
        &design.design_body_recipe_operands,
    );
    crate::design::decode::operands::body_recipes::bind_body_recipe_operand_candidates(
        &mut design.design_body_recipe_operands,
        &prereqs.construction_recipes,
        geometry.persistent_subentity_tags,
        &design.design_parameter_scopes,
    );
    profile_losses.extend(crate::history::linked_states::inferred_history_losses(
        &design.design_body_recipe_operands,
        &design.design_parameter_scopes,
        &design.asm_histories,
    ));
    let body_recipe_histories = if design
        .asm_histories
        .iter()
        .all(|history| history.states().len() <= crate::history::KEEP_MATERIALIZED_MAX_STATES)
    {
        crate::history::binding_histories::BindingHistories::Shared(&design.asm_histories)
    } else {
        crate::history::binding_histories::BindingHistories::Release(&mut design.asm_histories)
    };
    crate::history::body_recipe_operands::bind_body_recipe_operand_history_candidates(
        &mut design.design_body_recipe_operands,
        &prereqs.construction_recipes,
        &design.design_parameter_scopes,
        body_recipe_histories,
    )?;
    crate::design::decode::operands::extrude_selections::bind_extrude_selection_identities(
        &mut design.design_extrude_selection_members,
        &design.design_construction_operand_identities,
    );
    crate::history::selection::bind_extrude_selection_history(
        &mut design.design_extrude_selection_members,
        &prereqs.design_component_naming_spaces,
        &prereqs.design_body_bindings,
        &design.asm_histories,
    );
    design.design_edge_operands =
        crate::design::decode::operands::edge_operands::decode_edge_operands(
            ctx,
            scan,
            &design.design_parameter_scopes,
            &design.design_construction_operand_groups,
            &design.design_record_headers,
            &prereqs.construction_recipes,
        )?;
    crate::design::decode::operands::operand_candidates::bind_edge_operand_candidates(
        &mut design.design_edge_operands,
        &prereqs.construction_recipes,
        geometry.persistent_subentity_tags,
    );
    let mut scope_histories = crate::history::scope_histories::bind_scope_histories(
        &design.design_parameter_scopes,
        &prereqs.design_body_bindings,
        &design.design_body_recipe_operands,
        crate::history::edge_recipe_scope::Sources {
            operands: &design.design_edge_operands,
            recipes: &prereqs.construction_recipes,
            tags: geometry.persistent_subentity_tags,
        },
        &design.asm_histories,
        &mut Vec::new(),
    );
    let owner_sources = crate::design::decode::operands::compact_owner::source_selectors(
        scan,
        &design.design_construction_operand_groups,
        &design.design_construction_operand_identities,
        &prereqs.design_body_bindings,
    )?;
    let lineage_scopes = crate::history::compact_lineage::bind(
        crate::history::compact_lineage::Inputs {
            scopes: &design.design_parameter_scopes,
            groups: &design.design_construction_operand_groups,
            identities: &design.design_construction_operand_identities,
            operands: &design.design_edge_identity_operands,
            recipes: &design.design_body_recipe_operands,
            owners: &owner_sources,
            histories: &design.asm_histories,
        },
        &mut scope_histories,
    );
    crate::history::selection::bind_circular_pattern_axes(
        &mut design.design_parameter_scopes,
        &design.asm_histories,
        &scope_histories,
    );
    let (edge_operand_res, treatment_vertex_res, face_res) = crate::scoped::scope(|scope| {
        let edge_identities = &mut design.design_edge_identity_operands;
        let construction_identities = &design.design_construction_operand_identities;
        let scopes = &design.design_parameter_scopes;
        let groups = &design.design_construction_operand_groups;
        let headers = &design.design_record_headers;
        let histories = &design.asm_histories;
        let scope_histories_ref = &scope_histories;
        let lineage_scopes_ref = &lineage_scopes;
        let edge_operands = &mut design.design_edge_operands;
        let recipes = &prereqs.construction_recipes;
        let design_types = &prereqs.design_types;
        let subentity_tags = geometry.persistent_subentity_tags;

        let h_edge_id = scope.spawn(move || {
            crate::history::selection::bind_edge_identity_history(
                edge_identities,
                construction_identities,
                scopes,
                crate::history::binding_histories::BindingHistories::Shared(histories),
                scope_histories_ref,
                lineage_scopes_ref,
            );
        });
        let h_edge_op = scope.spawn(move || {
            crate::history::edge_operand_history::bind_edge_operand_history_candidates_with_notes(
                edge_operands,
                scopes,
                recipes,
                crate::history::binding_histories::BindingHistories::Shared(histories),
                scope_histories_ref,
            )
        });
        let h_vertex = scope.spawn(move || -> Result<_, CodecError> {
            let mut vertex_operands =
                crate::design::decode::operands::edge_operands::decode_edge_treatment_vertex_operands(
                    scan, scopes, groups, headers, recipes,
                )?;
            crate::design::decode::operands::edge_operands::bind_edge_treatment_vertex_candidates(
                &mut vertex_operands,
                subentity_tags,
            );
            crate::history::vertex_recipes::bind_edge_treatment_vertex_history(
                &mut vertex_operands,
                scopes,
                histories,
                scope_histories_ref,
            )?;
            Ok(vertex_operands)
        });
        let face_res = (|| -> Result<_, CodecError> {
            let (mut face_operands, face_operand_losses) =
                crate::design::decode::operands::face_operands::decode_face_operands(
                    ctx,
                    scan,
                    scopes,
                    groups,
                    headers,
                    recipes,
                    design_types,
                )?;
            crate::design::decode::operands::operand_candidates::bind_face_operand_candidates(
                &mut face_operands,
                recipes,
                subentity_tags,
            );
            let face_history_losses =
                crate::history::face_operand_history::bind_face_operand_history_candidates(
                    ctx,
                    &mut face_operands,
                    scopes,
                    groups,
                    recipes,
                    crate::history::binding_histories::BindingHistories::Shared(histories),
                    scope_histories_ref,
                )?;
            Ok((face_operands, face_operand_losses, face_history_losses))
        })();
        drop(h_edge_id.join());
        let edge_operand_res = h_edge_op
            .join()
            .unwrap_or_else(|_| Err(CodecError::malformed("edge operand history binding failed")));
        let treatment_vertex_res = h_vertex.join().unwrap_or_else(|_| {
            Err(CodecError::malformed(
                "edge treatment vertex history binding failed",
            ))
        });
        (edge_operand_res, treatment_vertex_res, face_res)
    });
    let (face_boundaries, edge_selection_notes) = edge_operand_res?;
    design.asm_face_boundaries = face_boundaries;
    design.design_edge_treatment_vertex_operands = treatment_vertex_res?;
    let (face_operands, face_operand_losses, face_history_losses) = face_res?;
    design.design_face_operands = face_operands;
    profile_losses.extend(face_operand_losses);
    profile_losses.extend(face_history_losses);
    crate::design::decode::operands::work_constructions::bind_work_plane_constructions(
        scan,
        &mut design.design_parameter_scopes,
        &design.design_record_headers,
        &prereqs.construction_recipes,
        &prereqs.design_parameter_owners,
        &prereqs.design_parameters,
    )?;
    crate::design::decode::operands::edge_operands::bind_vertex_recipe_candidates(
        &mut design.design_parameter_scopes,
        geometry.persistent_subentity_tags,
    );
    crate::history::vertex_recipes::bind_vertex_recipe_history(
        &mut design.design_parameter_scopes,
        timelines,
        &design.asm_histories,
    )?;
    crate::history::selection::bind_mirror_selection_planes(
        &mut design.design_parameter_scopes,
        &design.design_construction_operand_groups,
        &design.design_entity_selection_operands,
        &design.design_face_operands,
        &design.design_construction_operand_identities,
        &design.asm_histories,
        &prereqs.design_types,
    );
    profile_losses.extend(
        crate::history::selection::bind_edge_identity_bounded_face_rules(
            &mut design.design_edge_identity_operands,
            &design.design_face_operands,
        ),
    );
    let mut placement_given_up = Vec::new();
    design.design_sketch_placements = crate::design::decode::sketch::decode_sketch_placements(
        scan,
        &design.design_parameter_scopes,
        &prereqs.design_entity_headers,
        &mut profile_losses,
        &mut placement_given_up,
    )?;
    let given_up = crate::design::decode::record::give_up_frames(ctx, scan, placement_given_up)?;
    let mut stream_lengths = std::collections::HashMap::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let stream = crate::ids::native_scope(&entry.name);
        stream_lengths.insert(stream, bytes.len());
    }
    design.design_parameter_companions =
        crate::design::decode::parameters::bind_parameter_companion_payloads(
            std::mem::take(&mut design.design_parameter_companions),
            &crate::design::decode::parameters::ParameterCompanionInputs {
                parameters: &prereqs.design_parameters,
                owners: &prereqs.design_parameter_owners,
                scopes: &design.design_parameter_scopes,
                entities: &prereqs.design_entity_headers,
                headers: &design.design_record_headers,
                recipes: &prereqs.construction_recipes,
                stream_lengths: &stream_lengths,
            },
        )?;
    design.design_dimension_recipe_records =
        crate::design::decode::dimension_frames::decode_dimension_recipe_records(
            scan,
            &prereqs.design_parameters,
            &prereqs.design_parameter_owners,
            &design.design_parameter_companions,
            &prereqs.construction_recipes,
        )?;
    crate::design::decode::dimension_frames::bind_dimension_recipe_reference_candidates(
        &mut design.design_dimension_recipe_records,
        geometry.persistent_subentity_tags,
    );
    crate::design::decode::dimension_frames::bind_dimension_recipe_edge_operands(
        &mut design.design_dimension_recipe_records,
        &design.design_edge_operands,
    );
    profile_losses.extend(edge_selection_notes);
    Ok(RelatedDesignOutcome {
        untyped_tracking_paths,
        losses: profile_losses,
        given_up,
        owner_sources,
    })
}
